//! A permission ask on the app side: what it says (`permission_labels`), the grants a jar keeps (`App::granted`,
//! `App::remember_grant`) and how its dialog is drawn on the shared guard (`build_permission_ask`,
//! `page_asks::guard`). A grant is keyed by the origin of the page the tab showed when the ask arrived, never by the
//! asker's: an embedded page cannot make a grant for a site it is not.

use super::guard::{guarded_dialog, Guard, GuardLabels};
use super::passkey::host_label;
use super::*;
use crate::frame_time;
use crate::jar::GrantKind;
use crate::process_manager::{AskUi, Choice, PermissionUi};
use manifold_view_protocol::{HostToView, PermissionKind};

/// What `kind` lets the page do, as the dialog's title says it after "<host> wants to".
pub(crate) fn permission_phrase(kind: PermissionKind) -> &'static str {
    match kind {
        PermissionKind::Camera => "use your camera",
        PermissionKind::Microphone => "use your microphone",
        PermissionKind::Geolocation => "know your location",
        PermissionKind::Notifications => "show notifications",
        PermissionKind::ClipboardRead => "see what you copied",
    }
}

/// Who a box says is asking, from the origin of the asking frame and the page the tab showed: the page's host, or "An
/// embedded page at <host>" for a frame of another origin (the rule of `page_dialog_labels`), "This page" with no
/// host.
pub(crate) fn asker_label(ask_origin: &str, page: &str) -> String {
    let (host, embedded) = asker_host(Some(ask_origin), page);
    match (host.is_empty(), embedded) {
        (true, _) => "This page".to_owned(),
        (false, true) => format!("An embedded page at {}", host_label(&host)),
        (false, false) => host_label(&host),
    }
}

/// A guarded box saying `title`, with the buttons Block then Allow, so the first Tab lands on Block.
pub(crate) fn block_allow_labels(title: String) -> GuardLabels {
    GuardLabels {
        title,
        detail: String::new(),
        buttons: vec![(Choice::Block, "Block".to_owned()), (Choice::Allow, "Allow".to_owned())],
    }
}

/// The words of a permission ask from `ask_origin` for `kinds`, raised while the tab showed `page`.
pub(crate) fn permission_labels(ask_origin: &str, page: &str, kinds: &[PermissionKind]) -> GuardLabels {
    let what: Vec<&str> = kinds.iter().map(|&k| permission_phrase(k)).collect();
    block_allow_labels(format!("{} wants to {}", asker_label(ask_origin, page), what.join(" and ")))
}

/// What a remembered grant lets a page do, as a Site Permissions row says it. A scheme is cut at 32 characters, as the
/// toasts do.
pub(crate) fn grant_phrase(kind: &GrantKind) -> String {
    match kind {
        GrantKind::Permission(kind) => permission_phrase(*kind).to_owned(),
        GrantKind::Launch(scheme) => format!("open {}: links", scheme.chars().take(32).collect::<String>()),
    }
}

impl App {
    /// What tab `tab`'s jar remembers for `kind` on the origin of `page`: `Some(true)` allowed, `Some(false)` blocked.
    /// A page with no origin, a jarless tab and a jar not loaded have nothing remembered.
    pub(crate) fn grant_of(&self, tab: NodeId, page: &str, kind: impl Into<GrantKind>) -> Option<bool> {
        let origin = UrlParts::parse(page).origin()?;
        self.tab_jar(tab)?.grant_for(&origin, kind)
    }

    /// What tab `tab`'s jar remembers for `kinds` on the origin of `page`: `Some(false)` when any is blocked,
    /// `Some(true)` when every one is allowed, else `None`. An empty `kinds` has nothing remembered.
    pub(crate) fn granted(&self, tab: NodeId, page: &str, kinds: &[PermissionKind]) -> Option<bool> {
        let mut all = !kinds.is_empty();
        for &kind in kinds {
            match self.grant_of(tab, page, kind) {
                Some(false) => return Some(false),
                Some(true) => {}
                None => all = false,
            }
        }
        all.then_some(true)
    }

    /// Remembers `allow` for `kinds` on the origin of `page` in tab `tab`'s jar and saves it (an ephemeral jar keeps it
    /// in memory only); a Block also revokes the permissions among them in the jar's hosts (`revoke_in_hosts`). Does
    /// nothing once the tab shows another origin than `page`, or without an origin, a jar or a loaded jar.
    pub(crate) fn remember_grant(&mut self, tab: NodeId, page: &str, kinds: &[GrantKind], allow: bool) {
        let url = self.committed_url(tab);
        if !same_origin(page, &url) {
            return;
        }
        let Some(origin) = UrlParts::parse(page).origin() else { return };
        let Some(id) = self.tab_jar_id(tab).filter(|j| self.cookies.jars.contains_key(j)) else { return };
        if let Some(jar) = self.cookies.jars.get_mut(&id) {
            kinds.iter().for_each(|kind| jar.put_grant(&origin, kind.clone(), allow));
        }
        self.save_jar(id);
        if !allow {
            self.revoke_in_hosts(id, &origin, kinds);
        }
    }

    /// Drops jar `jar`'s grant for `kind` on `origin` (Site Permissions' Forget), saves the jar and revokes a
    /// permission in its hosts (a launch grant is judged by the app alone). A jar not loaded has nothing to drop.
    pub(crate) fn forget_grant(&mut self, jar: NodeId, origin: &str, kind: impl Into<GrantKind>) {
        let kind = kind.into();
        let Some(j) = self.cookies.jars.get_mut(&jar) else { return };
        j.forget_grant(origin, kind.clone());
        self.save_jar(jar);
        self.revoke_in_hosts(jar, origin, &[kind]);
    }

    /// Tells every live tab whose host runs on jar `jar` that it no longer allows the permissions among `kinds` on
    /// `origin` (`HostToView::Revoke`), so a host that keeps an engine copy of a grant (CEF) drops it; a launch grant
    /// is no engine's, and nothing is sent for it. A tab whose jar edge moved but has not switched yet still runs on
    /// `jar`'s host and is told; a Clear Site Data needs no revoke, since its hosts switch to a new profile folder.
    fn revoke_in_hosts(&mut self, jar: NodeId, origin: &str, kinds: &[GrantKind]) {
        let kinds: Vec<PermissionKind> = kinds
            .iter()
            .filter_map(|k| match k {
                GrantKind::Permission(kind) => Some(*kind),
                GrantKind::Launch(_) => None,
            })
            .collect();
        if kinds.is_empty() {
            return;
        }
        let msg = HostToView::Revoke { origin: origin.to_owned(), kinds };
        for node in self.nodes.values_mut() {
            if let Some(tab) = node.as_tab_mut().filter(|t| t.tab.jar.as_ref().is_some_and(|j| j.key.jar == jar)) {
                tab.tab.send(&msg);
            }
        }
    }

    /// Draws the Block/Allow box `state` of host ask `id` over tab `tab`'s `pane`, with the remember tick when `state`
    /// has one, and returns what the user chose: the one box a permission ask and an outside link share.
    pub(super) fn block_allow_box(
        &self,
        ui: &mut egui::Ui,
        tab: NodeId,
        id: u32,
        pane: egui::Rect,
        keys: bool,
        state: &mut PermissionUi,
    ) -> Option<Choice> {
        let ephemeral = self.tab_jar_id(tab).is_some_and(|j| self.is_ephemeral(j));
        let box_label = if ephemeral { "Remember until Manifold quits" } else { "Remember for this jar" };
        let area_id = ask_area_id(tab, AskOrigin::Host(id));
        let PermissionUi { guard, labels, remember } = state;
        guarded_dialog(ui, &area_id, pane, guard, labels, keys, |ui| {
            if let Some(remember) = remember {
                ui.checkbox(remember, box_label);
            }
            None
        })
    }

    /// Draws tab `tab`'s front permission ask in `pane` and answers what the user chose. `keys`: whether it owns the
    /// keyboard.
    pub(crate) fn build_permission_ask(&mut self, ui: &mut egui::Ui, tab: NodeId, pane: egui::Rect, keys: bool) {
        let now = frame_time::now(ui.ctx());
        let Some(front) = self.nodes.get(&tab).and_then(|n| n.as_tab()).and_then(|t| t.tab.asks.front()) else {
            return;
        };
        let (AskOrigin::Host(id), Ask::Permission { origin, kinds }) = (front.origin, &front.ask) else { return };
        let (origin, kinds, page) = (origin.clone(), kinds.clone(), front.page.clone());
        let mut state = match &front.ui {
            AskUi::Permission(Some(state)) => state.clone(),
            _ => {
                // The box shows only where a grant can be kept: a page with an origin and a loaded jar.
                let keeps = UrlParts::parse(&page).origin().is_some() && self.tab_jar(tab).is_some();
                PermissionUi {
                    guard: Guard::new(now),
                    labels: permission_labels(&origin, &page, &kinds),
                    remember: keeps.then_some(true),
                }
            }
        };
        let choice = self.block_allow_box(ui, tab, id, pane, keys, &mut state);
        let remembering = state.remember == Some(true);
        if let Some(front) = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).and_then(|t| t.tab.asks.front_mut())
        {
            front.ui = AskUi::Permission(Some(state));
        }
        let Some(choice) = choice else { return };
        let answer = match choice {
            Choice::Allow => Answer::Ok,
            _ => Answer::Cancel,
        };
        if remembering && matches!(choice, Choice::Allow | Choice::Block) {
            let kinds: Vec<GrantKind> = kinds.into_iter().map(GrantKind::Permission).collect();
            self.remember_grant(tab, &page, &kinds, choice == Choice::Allow);
        }
        self.answer_page_ask(tab, answer);
    }
}

#[cfg(test)]
pub(crate) mod tests;
