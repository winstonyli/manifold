//! A permission ask on the app side: what it says (`permission_labels`), the grants a jar keeps (`App::granted`,
//! `App::remember_grant`) and how its dialog is drawn on the shared guard (`build_permission_ask`,
//! `page_asks::guard`). A grant is keyed by the origin of the page the tab showed when the ask arrived, never by the
//! asker's: an embedded page cannot make a grant for a site it is not.

use super::guard::{guarded_dialog, Guard, GuardLabels};
use super::passkey::host_label;
use super::*;
use crate::frame_time;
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

/// The words of a permission ask from `ask_origin` for `kinds`, raised while the tab showed `page`. Block comes first,
/// so the first Tab lands on it. A frame of another origin than the page is named "An embedded page at <host>", by the
/// rule of `page_dialog_labels`.
pub(crate) fn permission_labels(ask_origin: &str, page: &str, kinds: &[PermissionKind]) -> GuardLabels {
    let (host, embedded) = asker_host(Some(ask_origin), page);
    let asker = match (host.is_empty(), embedded) {
        (true, _) => "This page".to_owned(),
        (false, true) => format!("An embedded page at {}", host_label(&host)),
        (false, false) => host_label(&host),
    };
    let what: Vec<&str> = kinds.iter().map(|&k| permission_phrase(k)).collect();
    GuardLabels {
        title: format!("{asker} wants to {}", what.join(" and ")),
        detail: String::new(),
        buttons: vec![(Choice::Block, "Block".to_owned()), (Choice::Allow, "Allow".to_owned())],
    }
}

impl App {
    /// What tab `tab`'s jar remembers for `kinds` on the origin of `page`: `Some(false)` when any is blocked,
    /// `Some(true)` when every one is allowed, else `None`. A page with no origin, a jarless tab, a jar not loaded and
    /// an empty `kinds` have nothing remembered.
    pub(crate) fn granted(&self, tab: NodeId, page: &str, kinds: &[PermissionKind]) -> Option<bool> {
        let origin = UrlParts::parse(page).origin()?;
        let jar = self.tab_jar(tab)?;
        let mut all = !kinds.is_empty();
        for &kind in kinds {
            match jar.grant_for(&origin, kind) {
                Some(false) => return Some(false),
                Some(true) => {}
                None => all = false,
            }
        }
        all.then_some(true)
    }

    /// Remembers `allow` for `kinds` on the origin of `page` in tab `tab`'s jar and saves it (an ephemeral jar keeps it
    /// in memory only); a Block also revokes the kinds in the jar's hosts (`revoke_in_hosts`). Does nothing once the
    /// tab shows another origin than `page`, or without an origin, a jar or a loaded jar.
    pub(crate) fn remember_grant(&mut self, tab: NodeId, page: &str, kinds: &[PermissionKind], allow: bool) {
        let url = self.committed_url(tab);
        if !same_origin(page, &url) {
            return;
        }
        let Some(origin) = UrlParts::parse(page).origin() else { return };
        let Some(id) = self.tab_jar_id(tab).filter(|j| self.cookies.jars.contains_key(j)) else { return };
        if let Some(jar) = self.cookies.jars.get_mut(&id) {
            kinds.iter().for_each(|&kind| jar.put_grant(&origin, kind, allow));
        }
        self.save_jar(id);
        if !allow {
            self.revoke_in_hosts(id, &origin, kinds);
        }
    }

    /// Drops jar `jar`'s grant for `kind` on `origin` (Site Permissions' Forget), saves the jar and revokes the kind in
    /// its hosts. A jar not loaded has nothing to drop.
    pub(crate) fn forget_grant(&mut self, jar: NodeId, origin: &str, kind: PermissionKind) {
        let Some(j) = self.cookies.jars.get_mut(&jar) else { return };
        j.forget_grant(origin, kind);
        self.save_jar(jar);
        self.revoke_in_hosts(jar, origin, &[kind]);
    }

    /// Tells every live tab whose host runs on jar `jar` that it no longer allows `kinds` on `origin`
    /// (`HostToView::Revoke`), so a host that keeps an engine copy of a grant (CEF) drops it. A tab whose jar edge
    /// moved but has not switched yet still runs on `jar`'s host and is told; a Clear Site Data needs no revoke,
    /// since its hosts switch to a new profile folder.
    fn revoke_in_hosts(&mut self, jar: NodeId, origin: &str, kinds: &[PermissionKind]) {
        let msg = HostToView::Revoke { origin: origin.to_owned(), kinds: kinds.to_vec() };
        for node in self.nodes.values_mut() {
            if let Some(tab) = node.as_tab_mut().filter(|t| t.tab.jar.as_ref().is_some_and(|j| j.key.jar == jar)) {
                tab.tab.send(&msg);
            }
        }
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
        let ephemeral = self.tab_jar_id(tab).is_some_and(|j| self.is_ephemeral(j));
        let box_label = if ephemeral { "Remember until Manifold quits" } else { "Remember for this jar" };
        let area_id = format!("page_ask_{tab}_Host({id})");
        let PermissionUi { guard, labels, remember } = &mut state;
        let choice = guarded_dialog(ui, &area_id, pane, guard, labels, keys, |ui| {
            if let Some(remember) = remember {
                ui.checkbox(remember, box_label);
            }
            None
        });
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
            self.remember_grant(tab, &page, &kinds, choice == Choice::Allow);
        }
        self.answer_page_ask(tab, answer);
    }
}

#[cfg(test)]
pub(crate) mod tests;
