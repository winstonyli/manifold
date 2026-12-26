//! The `print` row of `gate asks` (spec 2026-12-24-menu-print-design, section 2): headless `PRINT` on a page holding a
//! known word makes a PDF card, the tab's child, whose file (in the instance's own profile folder, never the real one)
//! holds the word. The file is read with the workspace's PDFium, from its cache only: a machine without it fails the
//! row naming that, and nothing is downloaded. Then a page that calls `print()` on load and again from a timer, three
//! times, in a tab the user typed an address into, makes one card: a page's turn is spent by its first print.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use crate::check::check;
use crate::http::{self, response};
use crate::probes::quit;
use crate::state::{State, PDF};

use super::kinds::{navigate, Kinds};
use super::{bring_up, launch_seeded, Run};
use crate::native_win;

/// A word no page or toolbar holds by chance.
const WORD: &str = "manifoldprintword";
const TITLE: &str = "A page to print";

/// A page that prints on load, then three more times from a timer, then (a second and a half after the last) asks the
/// server for `/done`, so the check knows the timers ran and the engine has had time to finish any print they started.
const ON_LOAD: &str = "<!doctype html><title>On load</title><h1>onloadword</h1><script>print();var n=0,t=setInterval(    function(){print();if(++n==3){clearInterval(t);setTimeout(function(){fetch('/done')},1500)}},300)</script>";

/// The text of every page of the PDF at `path`.
fn pdf_text(path: &Path) -> Result<String, String> {
    if !pdfium_auto::is_pdfium_cached() {
        return Err("PDFium is not cached on this machine (the gate downloads nothing)".to_owned());
    }
    let pdfium = pdfium_auto::bind_pdfium_silent().map_err(|e| e.to_string())?;
    let doc = pdfium.load_pdf_from_file(path, None).map_err(|e| e.to_string())?;
    let mut text = String::new();
    for page in doc.pages().iter() {
        text.push_str(&page.text().map_err(|e| e.to_string())?.all());
        text.push('\n');
    }
    Ok(text)
}

/// How many PDF cards the state has.
fn pdf_cards(s: &crate::state::State) -> usize {
    s.cards().iter().filter(|c| c["type"] == PDF).count()
}

impl Run<'_> {
    /// A new tab typed to `/onload` makes one more card, not four: the load's `print()` has the typed load's turn and
    /// the timer's three have none. Nothing later adds a card by the time `/done` is asked for.
    fn print_on_load(&self, inst: &mut crate::instance::Instance, base: &str, done: &AtomicUsize) -> io::Result<()> {
        let v = self.view;
        let before = pdf_cards(&inst.export_state("print-onload-before")?);
        // A new tab opens in the background; `NEXTTAB` focuses it.
        for line in ["NEWTAB", "WAITTABS", "NEXTTAB"] {
            inst.send(line)?;
        }
        navigate(inst, &format!("{base}/onload"))?;
        let s = inst.export_until("print-onload", |s| pdf_cards(s) > before)?;
        check(&format!("asks {v} print: a page printing on load makes a card"), pdf_cards(&s) == before + 1);
        crate::instance::poll("the page's timers", crate::instance::STEP_TIMEOUT, || done.load(Ordering::SeqCst) > 0)?;
        inst.send("WAITIDLE")?;
        let after = pdf_cards(&inst.export_state("print-onload-after")?);
        check(
            &format!("asks {v} print: its timer's three more calls make no card (cards {before} -> {after})"),
            after == before + 1,
        );
        Ok(())
    }

    /// `PRINT` makes a PDF card for the page: the tab is its parent, the page's title its name, its file holds the
    /// word.
    pub(super) fn print(&self) -> io::Result<()> {
        let v = self.view;
        let hits = Arc::new(AtomicUsize::new(0));
        let (seen, done_seen) = (hits.clone(), Arc::new(AtomicUsize::new(0)));
        let done = done_seen.clone();
        let page = format!("<!doctype html><title>{TITLE}</title><h1>{WORD}</h1><p>and some more text</p>");
        let server = http::Server::start(Arc::new(move |line: &str| {
            if line.contains(" /done ") {
                done_seen.fetch_add(1, Ordering::SeqCst);
                return response("200 OK", &[], "text/plain", b"");
            }
            seen.fetch_add(1, Ordering::SeqCst);
            let body = if line.contains(" /onload ") { ON_LOAD } else { page.as_str() };
            response("200 OK", &[], "text/html", body.as_bytes())
        }))?;
        let tabs = [(format!("{}/", server.base()), None)];
        let (mut inst, profile) = launch_seeded(self.exe, self.work, v, "asks-print", &tabs, &[], &[])?;
        let inst = &mut inst;
        bring_up(inst, || hits.load(Ordering::SeqCst) > 0)?;
        let tab = inst.export_state("print-before")?.focused_id().to_owned();
        inst.send("PRINT")?;
        let s = inst.export_until("print-card", |s| s.cards().iter().any(|c| c["type"] == PDF))?;
        let card = s.cards().into_iter().find(|c| c["type"] == PDF).cloned();
        check(&format!("asks {v} print: a PDF card appears"), card.is_some());
        if let Some(card) = card {
            let id = card["id"].as_str().unwrap_or_default();
            check(
                &format!("asks {v} print: its parent is the printed tab ({tab}, got {})", card["parent"]),
                card["parent"] == tab.as_str(),
            );
            check(
                &format!("asks {v} print: it is named for the page's title (got {})", card["name"]),
                card["name"] == TITLE,
            );
            let file = profile.join("content").join(format!("{id}.pdf"));
            let text = pdf_text(&file);
            let why = text.as_ref().err().map_or(String::new(), |e| format!(": {e}"));
            check(
                &format!("asks {v} print: its file {} holds {WORD:?}{why}", file.display()),
                text.is_ok_and(|t| t.contains(WORD)),
            );
        }
        self.print_on_load(inst, &server.base(), &done)?;
        quit(inst, &format!("asks {v} print"));
        self.print_edges()
    }

    /// One of `kinds`' print-edge pages in a fresh instance (typed into the address bar, so the load has its turn): the
    /// instance's state once `until` holds (or the wait ends), the windows that appeared, and how many PDF cards
    /// there were before. Quits the instance.
    fn print_edge(
        &self,
        path: &str,
        until: impl FnMut(&State) -> bool,
    ) -> io::Result<(Kinds, State, Vec<String>, usize)> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("print-edges", &kinds, "/plain", false)?;
        let inst = &mut inst;
        inst.send("WAITIDLE")?;
        let windows = || native_win::visible_top_levels().into_iter().map(native_win::class_name).collect::<Vec<_>>();
        let before = windows();
        let cards = pdf_cards(&inst.export_state("print-edge-before")?);
        navigate(inst, &kinds.url(path))?;
        check(
            &format!("asks {v} print-edges {path}: the page's timers keep running"),
            kinds.wait_count("beats", 1, 12),
        );
        let s = inst.export_until("print-edge", until)?;
        let new = windows().into_iter().filter(|c| !before.contains(c)).collect::<Vec<_>>();
        quit(inst, &format!("asks {v} print-edges {path}"));
        Ok((kinds, s, new, cards))
    }

    /// The paths to the engine's own print that `window.print()`'s replacement does not cover: `execCommand("print")`,
    /// in any case, in the page and in a frame, and a frame made and printed in one turn. Each is ours (the app's
    /// print or its toast), never the engine's: no `beforeprint`, no window of its dialog, the page's timers keep
    /// running. Probed 2026-12-25 on both engines before the script caught `execCommand` (devlog,
    /// "execCommand('print')").
    fn print_edges(&self) -> io::Result<()> {
        let v = self.view;
        const TOAST: &str = "Press Ctrl+P to print the whole page";
        // `beforeprint` also fires when the app's own print (`PrintToPdf`) runs, so only a page that makes no card
        // can say the engine's started by it; a window of the engine's dialog says it for every page.
        let engine = |k: &Kinds, new: &[String], what: &str, card: bool| {
            let lines = k.lines();
            check(
                &format!("asks {v} print-edges {what}: the engine's own print never started (lines {lines:?}, windows {new:?})"),
                (card || !lines.iter().any(|l| l.starts_with("ev beforeprint"))) && new.is_empty(),
            );
        };
        let (k, s, new, cards) =
            self.print_edge("/print-ec", |s| s.cards().iter().filter(|c| c["type"] == PDF).count() > 0)?;
        let line = k.lines().into_iter().find(|l| l.starts_with("ec top")).unwrap_or_default();
        check(
            &format!("asks {v} print-edges execCommand: true in either case, print ours (got {line:?})"),
            line.starts_with("ec top true true print=ours"),
        );
        engine(&k, &new, "execCommand", true);
        check(
            &format!(
                "asks {v} print-edges execCommand: asks the app, which makes a card (cards {cards} -> {})",
                pdf_cards(&s)
            ),
            pdf_cards(&s) == cards + 1,
        );

        let (k, s, new, _) = self.print_edge("/print-ecframe", |s| s.toast().is_some())?;
        let line = k.lines().into_iter().find(|l| l.starts_with("ec frame")).unwrap_or_default();
        check(
            &format!("asks {v} print-edges execCommand in a frame: true, print ours (got {line:?})"),
            line.starts_with("ec frame true print=ours"),
        );
        engine(&k, &new, "execCommand in a frame", false);
        check(
            &format!(
                "asks {v} print-edges execCommand in a frame: the app says Ctrl+P prints the page (got {:?})",
                s.toast()
            ),
            s.toast() == Some(TOAST),
        );

        let (k, s, new, _) = self.print_edge("/print-fresh", |s| s.toast().is_some())?;
        let lines = k.lines();
        let ours = |what: &str| lines.iter().any(|l| l.starts_with(&format!("fresh {what} ours")));
        check(
            &format!(
                "asks {v} print-edges a fresh frame: print is ours at once, about:blank and srcdoc (lines {lines:?})"
            ),
            ours("about:blank") && ours("srcdoc"),
        );
        engine(&k, &new, "a fresh frame", false);
        check(
            &format!("asks {v} print-edges a fresh frame: its call reaches the app (got {:?})", s.toast()),
            s.toast() == Some(TOAST),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_no_pdf_reads_as_an_error_not_text() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x.pdf");
        std::fs::write(&file, b"not a pdf").unwrap();
        // With PDFium cached it fails to parse; without, it says so. Either way it is an error.
        assert!(pdf_text(&file).is_err());
    }
}
