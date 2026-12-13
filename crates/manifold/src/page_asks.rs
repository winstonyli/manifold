//! The engine's open asks (`ViewToHost::Ask`) on the `App` side: which tab shows its front ask, the dialogs and lists
//! drawn for them, and the per-frame sweep that ends the `Select`s that cannot be shown. The queue itself is
//! `ViewTab::asks` (`process_manager::asks`).

use super::*;
use crate::process_manager::AskOrigin;
use crate::store::model::NodeId;
use manifold_view_protocol::{Answer, Ask, DialogKind};

pub(crate) mod passkey;

impl App {
    /// Whether `id`'s front ask is shown: the tab has one and is the focused view tab, or the split pane's tab in Tab
    /// view with no transition running (either one also needs its view shown: a minimized window hides every tab).
    /// Elsewhere (graph view, a hidden tab, mid-transition) a dialog waits and the page stays blocked.
    pub(crate) fn tab_shows_ask(&self, id: NodeId) -> bool {
        let has_ask = self.nodes.get(&id).and_then(|n| n.as_tab()).is_some_and(|t| !t.tab.asks.is_empty());
        has_ask && self.tab_in_front(id)
    }

    /// The tabs whose front ask is shown, the focused tab first, then the split pane's: the one rule for what draws
    /// a dialog, holds the page's input and counts as modal.
    pub(crate) fn shown_asks(&self) -> Vec<NodeId> {
        let mut ids: Vec<NodeId> = [self.focused_view_tab(), self.split_tab].into_iter().flatten().collect();
        ids.dedup();
        ids.retain(|&id| self.tab_shows_ask(id));
        ids
    }

    /// Sends the user's `answer` for tab `id`'s front ask and pops it. A close's own `Leave` goes to its pending close
    /// instead (`close_answered`), not to the host.
    pub(crate) fn answer_page_ask(&mut self, id: NodeId, answer: Answer) {
        let leave = answer == Answer::Ok;
        // Every answer to a host's ask passes here. A Stay on a `Leave` leaves no report from the engine, so the move
        // our navigation began ends now (`NavHistory::abandon`); a close's `Leave` has no move.
        let stays = !leave
            && self.nodes.get(&id).and_then(|n| n.as_tab()).and_then(|t| t.tab.asks.front()).is_some_and(|a| {
                matches!(a.ask, Ask::Dialog { kind: DialogKind::Leave, .. }) && matches!(a.origin, AskOrigin::Host(_))
            });
        let origin = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).and_then(|t| t.tab.answer_at(0, answer));
        if origin == Some(AskOrigin::Close) {
            self.close_answered(id, leave);
        }
        if stays {
            self.abandon_trail_move(id);
        }
    }

    /// Draws each shown dialog over its tab's pane and answers it. With two shown, only the focused tab's takes the
    /// keyboard.
    pub(crate) fn build_page_dialogs(&mut self, ui: &mut egui::Ui) {
        let shown = self.shown_asks();
        let panes = self.content_panes_points(self.ppp() as f32);
        for (i, &id) in shown.iter().enumerate() {
            let Some(pane) = panes.iter().find(|p| p.2 == id).map(|p| p.0) else { continue };
            let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { continue };
            if tab.tab.asks.front().is_some_and(|a| matches!(a.ask, Ask::Passkey(_))) {
                self.build_passkey_ask(ui, id, pane, i == 0);
                continue;
            }
            let Some(labels) = tab.tab.asks.front().and_then(|a| page_dialog_labels(&a.ask, &a.page)) else {
                self.build_page_list(ui, id, pane, i == 0);
                continue;
            };
            let front = tab.tab.asks.front_mut().expect("page_dialog_labels found it");
            let area_id = format!("page_ask_{id}_{:?}", front.origin);
            let mut text = std::mem::take(&mut front.text);
            let is_prompt = matches!(front.ask, Ask::Dialog { kind: DialogKind::Prompt { .. }, .. });
            let opts = DialogOptions {
                area_id: &area_id,
                title: labels.title,
                detail: &labels.detail,
                ok: labels.ok,
                cancel: labels.cancel,
                destructive: false,
                text: is_prompt.then_some(&mut text),
                centre: Some(pane),
                keys: i == 0,
            };
            let result = confirm_dialog(ui, opts);
            let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { continue };
            if let Some(front) = tab.tab.asks.front_mut() {
                front.text = text.clone();
            }
            match result {
                Some(true) => self.answer_page_ask(id, if is_prompt { Answer::Text(text) } else { Answer::Ok }),
                Some(false) => self.answer_page_ask(id, Answer::Cancel),
                None => {}
            }
        }
    }

    /// Draws tab `id`'s front `Select` under its element (`pane` is where the page is drawn) and answers it. Does
    /// nothing when the front ask is not a list. `keys` is whether it owns the keyboard.
    fn build_page_list(&mut self, ui: &mut egui::Ui, id: NodeId, pane: egui::Rect, keys: bool) {
        let ppp = self.ppp() as f32;
        let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { return };
        let Some(front) = tab.tab.asks.front_mut() else { return };
        let Ask::Select { rect, items, .. } = &front.ask else { return };
        // The element's rect is in the page's physical pixels: points, from the pane's corner.
        let origin = pane.min + egui::vec2(rect.x as f32, rect.y as f32) / ppp;
        let anchor = egui::Rect::from_min_size(origin, egui::vec2(rect.w as f32, rect.h as f32) / ppp);
        // Every list stays in its tab's pane, whatever the page posted (on WebView2 a page can post its own open). An
        // element wholly outside the pane has no list to show: it is cancelled.
        let anchor = anchor.intersect(pane);
        if anchor.width() <= 0.0 || anchor.height() <= 0.0 {
            self.answer_page_ask(id, Answer::Cancel);
            return;
        }
        let area_id = format!("page_ask_{id}_{:?}", front.origin);
        let result = page_list(ui, &area_id, anchor, pane, items, &mut front.row, keys);
        match result {
            Some(Some(pick)) => self.answer_page_ask(id, Answer::Pick(pick)),
            Some(None) => self.answer_page_ask(id, Answer::Cancel),
            None => {}
        }
    }

    /// Ends every `Select` that cannot be shown, and every passkey ask whose tab has moved to another origin, with
    /// `Answer::Cancel`: one anywhere but the front of a shown tab
    /// (it never waits: its rect would be stale), one with another ask queued behind it (the page has moved on), and
    /// one whose tab stopped being shown. Runs each frame after the engines' messages are applied.
    pub(crate) fn sweep_page_asks(&mut self) {
        let asking: Vec<NodeId> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.as_tab().is_some_and(|t| !t.tab.asks.is_empty()))
            .map(|(id, _)| *id)
            .collect();
        for id in asking {
            let shown = self.tab_shows_ask(id);
            let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { continue };
            let url = &tab.url;
            let mut i = 0;
            while i < tab.tab.asks.len() {
                let is_select = matches!(tab.tab.asks[i].ask, Ask::Select { .. });
                let alone_in_front = i == 0 && tab.tab.asks.len() == 1 && shown;
                // A passkey ask belongs to the origin that raised it: once the tab's page is of another, it is gone.
                let moved =
                    matches!(&tab.tab.asks[i].ask, Ask::Passkey(a) if !passkey::passkey_origin_current(url, &a.origin));
                if (is_select && !alone_in_front) || moved {
                    tab.tab.answer_at(i, Answer::Cancel);
                } else {
                    i += 1;
                }
            }
        }
    }
}

/// What a page dialog says, from the ask and the url of the page that raised it (`PendingAsk::page`).
#[derive(Debug, PartialEq)]
pub(crate) struct DialogLabels {
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) ok: &'static str,
    /// `None` for an alert, which has one answer.
    pub(crate) cancel: Option<&'static str>,
}

/// The words of `ask` as a dialog, `None` for a `Select`, which is a list. The title names the page's host ("This
/// page" when it has none) so the dialog cannot pass for the app's or another site's, except that a dialog from a
/// frame of another origin (scheme, host or port; `Ask::Dialog::origin`, as Chrome does) says "An embedded page at
/// <its host>". A missing or malformed origin names the page. A `Leave` is the app's own question and says so.
pub(crate) fn page_dialog_labels(ask: &Ask, url: &str) -> Option<DialogLabels> {
    let Ask::Dialog { message, kind, origin } = ask else { return None };
    let tab = crate::url_parts::UrlParts::parse(url);
    let frame = origin.as_deref().map(crate::url_parts::UrlParts::parse).filter(|f| f.origin().is_some());
    let (host, embedded) = match frame {
        Some(frame) if frame.origin() != tab.origin() => (frame.host(), true),
        _ => (tab.host(), false),
    };
    let says = match (host.is_empty(), embedded) {
        (true, _) => "This page says".to_string(),
        (false, true) => format!("An embedded page at {host} says"),
        (false, false) => format!("{host} says"),
    };
    let (title, detail, ok, cancel) = match kind {
        DialogKind::Alert => (says, message.clone(), "OK", None),
        DialogKind::Confirm => (says, message.clone(), "OK", Some("Cancel")),
        DialogKind::Prompt { .. } => (says, message.clone(), "OK", Some("Cancel")),
        DialogKind::Leave => ("Leave site?".into(), "Changes you made may not be saved.".into(), "Leave", Some("Stay")),
    };
    Some(DialogLabels { title, detail, ok, cancel })
}

#[cfg(test)]
pub(crate) mod tests;
