//! The engine's open asks (`ViewToHost::Ask`) on the `App` side: which tab shows its front ask, the dialogs and lists
//! drawn for them, and the per-frame sweep that ends the `Select`s that cannot be shown. The queue itself is
//! `ViewTab::asks` (`process_manager::asks`).

use super::*;
use crate::process_manager::{AskOrigin, AskUi, PendingAsk};
use crate::store::model::NodeId;
use crate::url_parts::UrlParts;
use manifold_view_protocol::{Answer, Ask, DialogKind, PasskeyOp};

pub(crate) mod file;
pub(crate) mod guard;
pub(crate) mod launch;
pub(crate) mod menu;
pub(crate) mod passkey;
pub(crate) mod permission;
pub(crate) mod signin;

/// Whether `a` and `b` are addresses on one origin (scheme, host and port, `UrlParts`). With no origin on either side
/// (`about:blank`, a `file:` url) the addresses themselves must be equal.
pub(crate) fn same_origin(a: &str, b: &str) -> bool {
    match (UrlParts::parse(a).origin(), UrlParts::parse(b).origin()) {
        (None, None) => a == b,
        (a, b) => a == b,
    }
}

/// The host a dialog or permission ask names for its asker, and whether it is an embedded page: the host of `origin`
/// (as the engine gave it) when that is an origin other than `page`'s, else `page`'s own host. A missing or malformed
/// `origin` names the page. The host is empty when the page has none.
pub(crate) fn asker_host(origin: Option<&str>, page: &str) -> (String, bool) {
    let tab = UrlParts::parse(page);
    let frame = origin.map(UrlParts::parse).filter(|f| f.origin().is_some());
    match frame {
        Some(frame) if frame.origin() != tab.origin() => (frame.host(), true),
        _ => (tab.host(), false),
    }
}

/// What names the egui area of the ask from `origin` on tab `tab`: one per ask, so the next starts afresh.
pub(crate) fn ask_area_id(tab: NodeId, origin: AskOrigin) -> String {
    format!("page_ask_{tab}_{origin:?}")
}

impl App {
    /// Whether tab `id` is where a dialog may show: a pane on screen, its view shown, with no transition running. A
    /// page's ask raised anywhere else is refused (as Chromium refuses an unfocused frame).
    pub(crate) fn tab_in_front(&self, id: NodeId) -> bool {
        let shown = self.nodes.get(&id).and_then(|n| n.as_tab()).is_some_and(|t| t.tab.shown());
        shown && self.transition.is_none() && self.shown_panes().contains(&id)
    }

    /// Whether `id`'s front ask is shown: the tab has one and is in front (a minimized window hides every tab).
    /// Elsewhere (graph view, a hidden tab, mid-transition) a dialog waits and the page stays blocked.
    pub(crate) fn tab_shows_ask(&self, id: NodeId) -> bool {
        let has_ask = self.nodes.get(&id).and_then(|n| n.as_tab()).is_some_and(|t| !t.tab.asks.is_empty());
        has_ask && self.tab_in_front(id)
    }

    /// The tabs whose front ask is shown: the one rule for what draws a dialog and holds its page's input.
    pub(crate) fn shown_asks(&self) -> Vec<NodeId> {
        let mut ids = self.shown_panes();
        ids.retain(|&id| self.tab_shows_ask(id));
        ids
    }

    /// The egui layer of the ask tab `id` shows, when it shows one.
    pub(crate) fn shown_ask_layer(&self, id: NodeId) -> Option<egui::LayerId> {
        let front = self.nodes.get(&id)?.as_tab()?.tab.asks.front().filter(|_| self.tab_shows_ask(id))?;
        Some(egui::LayerId::new(egui::Order::Foreground, egui::Id::new(ask_area_id(id, front.origin))))
    }

    /// Tab `tab`'s host raised ask `id`: the one funnel every kind arrives through. A `front_only` kind is refused
    /// unseen (answered its default) when the tab is not in front; then the kind's own checks (`pre_answer`) may
    /// end it too; otherwise it queues. `now` is when the host's message arrived.
    pub(crate) fn ask_arrived(&mut self, tab: NodeId, id: u32, ask: Ask, now: std::time::Instant) {
        let unseen = ask.policy().front_only && !self.tab_in_front(tab);
        // The one program lookup the ask makes: the verdict reads it now, the box or menu later.
        let program = if unseen { None } else { self.ask_program(&ask) };
        let answer = match unseen {
            true => Some(ask.default_answer()),
            false => self.pre_answer(tab, &ask, program.is_some(), now),
        };
        let page = self.committed_url(tab);
        let Some(t) = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()) else { return };
        match answer {
            Some(answer) => {
                t.tab.answer_host(id, answer);
            }
            None => {
                t.tab.receive_ask(id, ask, &page);
                if let Some(PendingAsk { ui, .. }) = t.tab.asks.iter_mut().find(|a| a.origin == AskOrigin::Host(id)) {
                    ui.keep_program(program);
                }
            }
        }
    }

    /// The url of the page tab `tab`'s engine has committed: the trail's cursor, which a typed load moves only when
    /// the engine reports the arrival. The tab's own `url` is the address bar's and runs ahead of it (`load_url`),
    /// while the old document still runs and can raise asks. Before the engine's first report the tab has no trail,
    /// and the address bar's url stands in. The one page every ask is judged, keyed and bound by.
    pub(crate) fn committed_url(&self, tab: NodeId) -> String {
        let cursor = self.scoped.nav_history.get(&tab).and_then(|h| h.cursor_url());
        let shown = || self.nodes.get(&tab).and_then(|n| n.as_tab()).map(|t| t.url.as_str());
        cursor.or_else(shown).unwrap_or_default().to_owned()
    }

    /// The answer that ends `ask` before it queues, per kind, `None` when it queues. A passkey ask is refused when the
    /// tab has no loaded jar, when the tab has moved on to another origin since the page posted, and for a create in
    /// an ephemeral jar (with a toast). A permission ask is answered from the jar's grants (`granted`) and cancelled
    /// when it asks for nothing. A launch ask is judged by `judge_launch`; `has_program` is whether a program opens its
    /// scheme (`ask_program`) and `now` the clock its turn is spent on (the drawing files read none).
    pub(crate) fn pre_answer(
        &mut self,
        tab: NodeId,
        ask: &Ask,
        has_program: bool,
        now: std::time::Instant,
    ) -> Option<Answer> {
        match ask {
            Ask::Passkey(p) => {
                let Some(jar) = self.tab_jar_id(tab).filter(|j| self.cookies.jars.contains_key(j)) else {
                    return Some(Answer::Cancel);
                };
                let url = self.committed_url(tab);
                if !same_origin(&url, &p.origin) {
                    return Some(Answer::Cancel);
                }
                if matches!(p.op, PasskeyOp::Create { .. }) && self.is_ephemeral(jar) {
                    self.queue_toast_once(passkey::EPHEMERAL_NOTICE.to_owned());
                    return Some(Answer::Cancel);
                }
                None
            }
            Ask::Permission { kinds, .. } => {
                // The key is the committed page, which `ask_arrived` records as the ask's page.
                let url = self.committed_url(tab);
                match (kinds.is_empty(), self.granted(tab, &url, kinds)) {
                    (true, _) | (_, Some(false)) => Some(Answer::Cancel),
                    (_, Some(true)) => Some(Answer::Ok),
                    (_, None) => None,
                }
            }
            Ask::Launch { url, origin } => self.judge_launch(tab, url, origin, has_program, now),
            Ask::Dialog { .. } | Ask::Select { .. } | Ask::File { .. } | Ask::SignIn { .. } | Ask::Menu { .. } => None,
        }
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

    /// Draws each shown dialog over its tab's pane and answers it. Only the focused pane's takes the keyboard. Ends by
    /// dropping the text state of a sign-in field no ask drew this frame.
    pub(crate) fn build_page_dialogs(&mut self, ui: &mut egui::Ui) {
        let shown = self.shown_asks();
        let panes = self.content_panes_points(self.ppp() as f32);
        let mut drawn_fields = Vec::new();
        for id in shown {
            let keys = self.focused == Some(id);
            let Some(pane) = panes.iter().find(|p| p.2 == id).map(|p| p.0) else { continue };
            let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { continue };
            match tab.tab.asks.front().map(|a| &a.ui) {
                Some(AskUi::Passkey(_)) => {
                    self.build_passkey_ask(ui, id, pane, keys);
                    continue;
                }
                Some(AskUi::Permission(_)) => {
                    self.build_permission_ask(ui, id, pane, keys);
                    continue;
                }
                Some(AskUi::File(_)) => {
                    self.build_file_ask(ui, id, pane, keys);
                    continue;
                }
                Some(AskUi::SignIn(_)) => {
                    drawn_fields.extend(self.build_signin_ask(ui, id, pane, keys).into_iter().flatten());
                    continue;
                }
                Some(AskUi::List(_)) => {
                    self.build_page_list(ui, id, pane, keys);
                    continue;
                }
                Some(AskUi::Menu(_)) => {
                    self.build_page_menu(ui, id, pane, keys);
                    continue;
                }
                Some(AskUi::Launch(_)) => {
                    self.build_launch_ask(ui, id, pane, keys);
                    continue;
                }
                _ => {}
            }
            let Some(labels) = tab.tab.asks.front().and_then(|a| page_dialog_labels(&a.ask, &a.page)) else { continue };
            let front = tab.tab.asks.front_mut().expect("page_dialog_labels found it");
            let area_id = ask_area_id(id, front.origin);
            let mut text = match &mut front.ui {
                AskUi::Prompt(text) => Some(std::mem::take(text)),
                _ => None,
            };
            let opts = DialogOptions {
                area_id: &area_id,
                title: labels.title,
                detail: &labels.detail,
                ok: labels.ok,
                cancel: labels.cancel,
                destructive: false,
                text: text.as_mut(),
                centre: Some(pane),
                keys,
            };
            let result = confirm_dialog(ui, opts);
            let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { continue };
            if let (Some(front), Some(text)) = (tab.tab.asks.front_mut(), &text) {
                front.ui = AskUi::Prompt(text.clone());
            }
            match result {
                Some(true) => self.answer_page_ask(id, text.map_or(Answer::Ok, Answer::Text)),
                Some(false) => self.answer_page_ask(id, Answer::Cancel),
                None => {}
            }
        }
        signin::forget_undrawn_fields(ui.ctx(), drawn_fields);
    }

    /// Draws tab `id`'s front `Select` under its element (`pane` is where the page is drawn) and answers it. Does
    /// nothing when the front ask is not a list. `keys` is whether it owns the keyboard.
    fn build_page_list(&mut self, ui: &mut egui::Ui, id: NodeId, pane: egui::Rect, keys: bool) {
        let ppp = self.ppp() as f32;
        let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { return };
        let Some(front) = tab.tab.asks.front_mut() else { return };
        let (Ask::Select { rect, items, .. }, AskUi::List(row)) = (&front.ask, &mut front.ui) else { return };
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
        let area_id = ask_area_id(id, front.origin);
        let result = page_list(ui, &area_id, anchor, pane, items, row, keys);
        match result {
            Some(Some(pick)) => self.answer_page_ask(id, Answer::Pick(pick)),
            Some(None) => self.answer_page_ask(id, Answer::Cancel),
            None => {}
        }
    }

    /// Ends with `Answer::Cancel` every `transient` ask (a `Select` or a menu) that cannot be shown: one anywhere but
    /// the front of a shown tab (it never waits: its rect would be stale), one with another ask queued behind it
    /// (the page has moved on), and one whose tab stopped being shown; and every `bound` ask (a passkey, a file, a
    /// permission, a sign-in or a launch) whose tab has moved to another origin than its page's. Runs each frame
    /// after the engines' messages are applied.
    pub(crate) fn sweep_page_asks(&mut self) {
        let asking: Vec<NodeId> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.as_tab().is_some_and(|t| !t.tab.asks.is_empty()))
            .map(|(id, _)| *id)
            .collect();
        for id in asking {
            let (shown, url) = (self.tab_shows_ask(id), self.committed_url(id));
            let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { continue };
            let mut i = 0;
            while i < tab.tab.asks.len() {
                let (policy, page) = (tab.tab.asks[i].ask.policy(), &tab.tab.asks[i].page);
                let alone_in_front = i == 0 && tab.tab.asks.len() == 1 && shown;
                // A bound ask belongs to the origin of the page that raised it: once the tab's page is of another, it
                // is gone.
                let moved = policy.bound && !same_origin(page, &url);
                if (policy.transient && !alone_in_front) || moved {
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
    let (host, embedded) = asker_host(origin.as_deref(), url);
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
