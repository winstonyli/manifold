//! The `print` row of `gate asks` (spec 2026-12-24-menu-print-design, section 2): headless `PRINT` on a page holding a
//! known word makes a PDF card, the tab's child, whose file (in the instance's own profile folder, never the real one)
//! holds the word. The file is read with the workspace's PDFium, from its cache only: a machine without it fails the
//! row naming that, and nothing is downloaded.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use crate::check::check;
use crate::http::{self, response};
use crate::probes::quit;
use crate::state::PDF;

use super::{bring_up, launch_seeded, Run};

/// A word no page or toolbar holds by chance.
const WORD: &str = "manifoldprintword";
const TITLE: &str = "A page to print";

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

impl Run<'_> {
    /// `PRINT` makes a PDF card for the page: the tab is its parent, the page's title its name, its file holds the
    /// word.
    pub(super) fn print(&self) -> io::Result<()> {
        let v = self.view;
        let hits = Arc::new(AtomicUsize::new(0));
        let seen = hits.clone();
        let page = format!("<!doctype html><title>{TITLE}</title><h1>{WORD}</h1><p>and some more text</p>");
        let server = http::Server::start(Arc::new(move |_line: &str| {
            seen.fetch_add(1, Ordering::SeqCst);
            response("200 OK", &[], "text/html", page.as_bytes())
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
        quit(inst, &format!("asks {v} print"));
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
