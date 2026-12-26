//! Ctrl+P: the page written by its engine as a PDF into the content folder, then inserted as a card. The app
//! allots the card's id first and asks for `<id>.pdf` (`HostToView::Print`); the host answers once
//! (`ViewToHost::Printed`). The pending print lives on the tab's host connection (`ViewTab::printing`), so a sleep,
//! swap or close ends it, and it lapses after a minute.

use super::*;
use crate::content::{self, ContentKind};
use crate::store::model::NodeId;
use manifold_view_protocol::{HostToView, Paper};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long a print may take before the app gives up on it.
const PRINT_LAPSE: Duration = Duration::from_secs(60);

/// A page print in flight on one host (`ViewTab::printing`).
pub(crate) struct Printing {
    /// The card it becomes, allotted when the print started.
    id: NodeId,
    /// The file the host was asked to write: `<content folder>/<id>.pdf`.
    path: PathBuf,
    /// The page's title then (its host when it has none), which names the card.
    title: String,
    since: Instant,
}

impl App {
    /// `Ctrl+P`, the Tab actions row and headless `PRINT`: prints the focused tab.
    pub(crate) fn print_focused(&mut self) {
        match self.focused {
            Some(tab) => self.print_tab(tab),
            None => self.queue_toast("Nothing to print here".to_owned()),
        }
    }

    /// Saves tab `tab`'s page as a PDF card in the content folder.
    pub(crate) fn print_tab(&mut self, tab: NodeId) {
        let dir = crate::profile::content_dir();
        self.print_into(tab, dir.as_deref(), Instant::now());
    }

    /// The page of tab `tab` called `window.print()` (`ViewToHost::PrintRequested`). Only the tab in front acts: a
    /// hidden page neither prints nor uses its turn. A frame only gets a toast, since the engines' PDF calls take no
    /// frame; the top page prints if it has its turn, which the request uses.
    pub(crate) fn print_requested(&mut self, tab: NodeId, frame: bool) {
        let dir = crate::profile::content_dir();
        self.print_requested_into(tab, frame, dir.as_deref(), Instant::now());
    }

    /// `print_requested` with the folder and the clock given.
    fn print_requested_into(&mut self, tab: NodeId, frame: bool, dir: Option<&Path>, now: Instant) {
        if !self.tab_in_front(tab) {
            return;
        }
        if frame {
            return self.queue_toast_once("Press Ctrl+P to print the whole page".to_owned());
        }
        if self.spend_turn(tab, now).is_some() {
            self.print_into(tab, dir, now);
        }
    }

    /// `print_tab` with the folder and the clock given. A note, a sleeping tab or no folder gets "Nothing to print
    /// here", an engine without `Tag::Print` a toast naming it, and a tab already printing nothing at all.
    fn print_into(&mut self, tab: NodeId, dir: Option<&Path>, now: Instant) {
        let Some(live) = self.nodes.get(&tab).and_then(|n| n.as_tab()) else {
            return self.queue_toast("Nothing to print here".to_owned());
        };
        if !live.tab.kind.has(crate::caps::Tag::Print) {
            return self.queue_toast(format!("{} can't print", live.tab.kind.desc().label));
        }
        let Some(dir) = dir else { return self.queue_toast("Nothing to print here".to_owned()) };
        if live.tab.printing.is_some() {
            return;
        }
        let title = live.title.clone();
        // A page with no title is named for its host.
        let title = if title.is_empty() { UrlParts::parse(&self.committed_url(tab)).host() } else { title };
        let id = self.alloc_node_id();
        let path = dir.join(format!("{id}.pdf"));
        let request =
            HostToView::Print { path: path.to_string_lossy().into_owned(), paper: paper_for_region(&region()) };
        let sent = std::fs::create_dir_all(dir).is_ok()
            && self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).is_some_and(|t| {
                let sent = t.tab.send(&request);
                if sent {
                    t.tab.printing = Some(Printing { id, path, title, since: now });
                }
                sent
            });
        if !sent {
            self.queue_toast("Couldn't print this page".to_owned());
        }
    }

    /// The host's one answer for tab `tab`. The pending print's file becomes a PDF card, the tab's child named
    /// after its page; a bad file or an error makes a toast and no card. A reply for any other path is dropped, and
    /// its file removed if it is an orphan of ours (`remove_orphan_print`).
    pub(crate) fn printed(&mut self, tab: NodeId, path: &str, error: Option<String>, dir: Option<&Path>) {
        let Some(live) = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()) else {
            return self.remove_orphan_print(dir, path);
        };
        if !live.tab.printing.as_ref().is_some_and(|p| p.path == Path::new(path)) {
            return self.remove_orphan_print(dir, path);
        }
        let Some(Printing { id, path: file, title, .. }) = live.tab.printing.take() else { return };
        let is_pdf = content::read_head(&file).is_ok_and(|head| content::passes(ContentKind::Pdf, &head));
        if error.is_some() || !is_pdf {
            if let Some(error) = error {
                eprintln!("print: {error}");
            }
            self.remove_orphan_print(dir, path);
            return self.queue_toast("Couldn't print this page".to_owned());
        }
        let group = self.doc.mirror.group(tab);
        let pos = self.layout_pos(tab) + graph_ui::layout::spawn_jitter(id);
        self.insert_pdf_node_with_id(id, path.to_owned(), pos, group);
        self.edit_parent(id, Some(tab));
        if !title.is_empty() {
            self.edit_name(id, &title);
        }
        self.queue_toast("Saved as a PDF card".to_owned());
    }

    /// Removes `path` if it is a print's leftover and nothing else: `<id>.pdf` directly in the content folder `dir`,
    /// `id` a node id no node has. The host chose `path`, so it is checked, not trusted.
    fn remove_orphan_print(&self, dir: Option<&Path>, path: &str) {
        let Some(dir) = dir else { return };
        let path = Path::new(path);
        let id = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<NodeId>().ok());
        let orphan = id.is_some_and(|id| {
            content::owned_content_file(dir, id, path)
                && path.extension().is_some_and(|e| e == "pdf")
                && !self.nodes.contains_key(&id)
                && !self.doc.mirror.has(id)
        });
        if orphan {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Ends each print that has run past its minute, with a toast; its host's late reply is dropped as stray. Each
    /// frame, beside `sweep_page_asks`.
    pub(crate) fn lapse_prints(&mut self, now: Instant) {
        let mut lapsed = false;
        for node in self.nodes.values_mut() {
            if let Some(tab) = node.as_tab_mut() {
                let late =
                    tab.tab.printing.as_ref().is_some_and(|p| now.saturating_duration_since(p.since) > PRINT_LAPSE);
                if late {
                    tab.tab.printing = None;
                    lapsed = true;
                }
            }
        }
        if lapsed {
            self.queue_toast("Printing took too long".to_owned());
        }
    }
}

/// US Letter where the region uses it, else A4.
fn paper_for_region(region: &str) -> Paper {
    match region {
        "US" | "CA" | "MX" => Paper::Letter,
        _ => Paper::A4,
    }
}

/// The two-letter country of the user's locale, or empty.
#[cfg(windows)]
fn region() -> String {
    use windows::core::PCWSTR;
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SISO3166CTRYNAME};
    let mut buf = [0u16; 16];
    // `LOCALE_NAME_USER_DEFAULT` is a null name. SAFETY: `buf` is a live slice the call writes into.
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SISO3166CTRYNAME, Some(&mut buf)) };
    let len = usize::try_from(n).unwrap_or(0).saturating_sub(1); // the count includes the terminator
    String::from_utf16_lossy(&buf[..len.min(buf.len())])
}

/// The two-letter country of the user's locale (`en_US.UTF-8` is `US`), or empty.
#[cfg(not(windows))]
fn region() -> String {
    ["LC_ALL", "LC_PAPER", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|v| !v.is_empty())
        .and_then(|v| v.split_once('_').map(|(_, rest)| rest.chars().take_while(|c| c.is_ascii_alphabetic()).collect()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
