//! A passkey ask on the app side: what it says (`passkey_labels`) and how its dialog is drawn on the shared guard
//! (`build_passkey_ask`, `page_asks::guard`). What a press starts is `tabs::jar_passkeys`; the ask's state between
//! frames is `process_manager::PasskeyUi`.

use super::guard::{guarded_dialog, GuardLabels};
use super::*;
use crate::frame_time;
use crate::jar::Jar;
use crate::names::{display_name, to_plain};
use crate::process_manager::{AskUi, Choice, PasskeyUi};
use crate::url_parts::UrlParts;
use manifold_view_protocol::{PasskeyAsk, PasskeyOp, Uv};

/// The toast for a create in an ephemeral jar, which keeps no passkeys.
pub(crate) const EPHEMERAL_NOTICE: &str = "Passkeys aren't saved in an ephemeral jar";
/// The most characters of a host a label shows; a longer one is cut from the left so its registrable end stays.
const HOST_CAP: usize = 40;

/// A page-chosen name as an ask shows it between quotes: cleaned and shortened by the name rule, a hidden character
/// shown as `<U+XXXX>`, and no quote of its own, so it cannot end its quotes early or pass for a button.
pub(crate) fn ask_name(s: &str) -> String {
    to_plain(&display_name(s, "")).replace('"', "")
}

/// A host or origin host as a label shows it: cut from the left with a leading `…` past `HOST_CAP` characters, so
/// the registrable end always shows.
pub(crate) fn host_label(host: &str) -> String {
    let count = host.chars().count();
    if count <= HOST_CAP {
        return host.to_owned();
    }
    let tail: String = host.chars().skip(count - (HOST_CAP - 1)).collect();
    format!("…{tail}")
}

/// The words of `ask` against `jar`, the jar of the tab that raised it.
pub(crate) fn passkey_labels(ask: &PasskeyAsk, jar: &Jar) -> GuardLabels {
    let asker = UrlParts::parse(&ask.origin).origin().and_then(|o| o.split_once("://").map(|(_, h)| h.to_owned()));
    let asker = asker.unwrap_or_else(|| ask.origin.clone());
    let named = asker != ask.rp;
    let (asker_shown, rp) = (host_label(&asker), host_label(&ask.rp));
    let (title, mut detail, mut buttons) = match &ask.op {
        PasskeyOp::Create { user_id, name, exclude, .. } => {
            let title = match named {
                true => format!("{asker_shown} wants to save a passkey for {rp}"),
                false => format!("Save a passkey for {rp}?"),
            };
            // An excluded create shows the plain labels: the ask never says what the jar holds.
            let replaced = if jar.holds_any(&ask.rp, exclude) { None } else { jar.replaced_by(&ask.rp, user_id) };
            match replaced {
                Some(old) => {
                    let old_name = ask_name(&old.name);
                    let detail = match old_name.is_empty() {
                        true => "This replaces a passkey in this tab's jar.".to_owned(),
                        false => format!("This replaces the passkey \"{old_name}\" in this tab's jar."),
                    };
                    (title, detail, vec![(Choice::Save { replaces: Some(old.id.clone()) }, "Replace".to_owned())])
                }
                None => {
                    let name = ask_name(name);
                    let detail = match name.is_empty() {
                        true => "Saved in this tab's jar.".to_owned(),
                        false => format!("Saved in this tab's jar as \"{name}\"."),
                    };
                    (title, detail, vec![(Choice::Save { replaces: None }, "Save".to_owned())])
                }
            }
        }
        PasskeyOp::Get { allow } => {
            let title = match named {
                true => format!("{asker_shown} wants to sign in to {rp} with a passkey"),
                false => format!("Sign in to {rp} with a passkey"),
            };
            let buttons: Vec<(Choice, String)> = jar
                .passkeys_for(&ask.rp, allow)
                .map(|p| {
                    let name = ask_name(&p.name);
                    let label = match name.is_empty() {
                        true => format!("Use passkey {}", p.id.chars().take(8).collect::<String>()),
                        false => format!("Use \"{name}\""),
                    };
                    (Choice::Pick(p.id.clone()), label)
                })
                .collect();
            let detail = match buttons.is_empty() {
                true => format!("This jar has no passkey for {rp}."),
                false => String::new(),
            };
            (title, detail, buttons)
        }
    };
    if ask.uv != Uv::Discouraged && !buttons.is_empty() {
        detail.push_str(" Windows Hello will confirm it's you.");
        detail = detail.trim_start().to_owned();
    }
    buttons.insert(0, (Choice::Cancel, "Cancel".to_owned()));
    GuardLabels { title, detail, buttons }
}

impl App {
    /// Draws tab `tab`'s front passkey ask in `pane` and starts what the user chose. `keys`: whether it owns the
    /// keyboard.
    pub(crate) fn build_passkey_ask(&mut self, ui: &mut egui::Ui, tab: NodeId, pane: egui::Rect, keys: bool) {
        let now = frame_time::now(ui.ctx());
        let Some(front) = self.nodes.get(&tab).and_then(|n| n.as_tab()).and_then(|t| t.tab.asks.front()) else {
            return;
        };
        let (crate::process_manager::AskOrigin::Host(id), Ask::Passkey(ask)) = (front.origin, &front.ask) else {
            return;
        };
        let ask = ask.clone();
        let mut pk = match &front.ui {
            AskUi::Passkey(Some(pk)) => pk.clone(),
            _ => {
                let labels = match self.tab_jar(tab) {
                    Some(jar) => passkey_labels(&ask, jar),
                    None => passkey_labels(&ask, &Jar::default()),
                };
                PasskeyUi::new(labels, now)
            }
        };
        let area_id = ask_area_id(tab, AskOrigin::Host(id));
        // While Windows Hello waits, the dialog says so and keeps only Cancel.
        let waiting = GuardLabels {
            title: "Waiting for Windows Hello".to_owned(),
            detail: String::new(),
            buttons: vec![(Choice::Cancel, "Cancel".to_owned())],
        };
        let labels = if pk.verifying.is_some() { &waiting } else { &pk.labels };
        let choice = guarded_dialog(ui, &area_id, pane, &mut pk.guard, labels, keys, |_| None);
        if let Some(front) = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).and_then(|t| t.tab.asks.front_mut())
        {
            front.ui = AskUi::Passkey(Some(pk));
        }
        if let Some(choice) = choice {
            self.passkey_chosen(tab, id, choice);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
