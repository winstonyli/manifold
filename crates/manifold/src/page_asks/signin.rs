//! A sign-in ask on the app side: what it says (`signin_labels`) and how its dialog and two fields are drawn on the
//! shared guard (`build_signin_ask`, `page_asks::guard`). The app keeps no credential: what is typed lives in
//! `process_manager::SignInUi` until the answer, and the fields' egui text state goes the frame after the ask ends.

use super::guard::{guarded_dialog, Guard, GuardLabels};
use super::passkey::{ask_name, host_label};
use super::*;
use crate::frame_time;
use crate::process_manager::{AskUi, Choice, SignInUi};
use manifold_view_protocol::Secret;

/// The words of a sign-in challenge from `origin` with `realm` (page-controlled, so cleaned like any name).
pub(crate) fn signin_labels(origin: &str, realm: &str) -> GuardLabels {
    let parts = UrlParts::parse(origin);
    let title = match parts.host().as_str() {
        "" => "Sign in to this site".to_owned(),
        host => format!("Sign in to {}", host_label(host)),
    };
    let realm = ask_name(realm);
    let says = (!realm.is_empty()).then(|| format!("The site says: \"{realm}\""));
    let warns = parts
        .origin()
        .is_some_and(|o| o.starts_with("http:"))
        .then(|| "Your password will be sent unencrypted.".to_owned());
    let detail = [says, warns].into_iter().flatten().collect::<Vec<_>>().join(" ");
    GuardLabels {
        title,
        detail,
        buttons: vec![(Choice::Cancel, "Cancel".to_owned()), (Choice::SignIn, "Sign in".to_owned())],
    }
}

/// The egui id of field `name` ("user" or "password") of the ask drawn in `area_id`.
pub(crate) fn field_id(area_id: &str, name: &str) -> egui::Id {
    egui::Id::new((area_id, name))
}

/// Both fields' ids for the ask drawn in `area_id`.
pub(crate) fn field_ids(area_id: &str) -> [egui::Id; 2] {
    ["user", "password"].map(|name| field_id(area_id, name))
}

/// Where a sign-in ask notes that its user field has taken the keyboard.
fn opened_id(user_id: egui::Id) -> egui::Id {
    egui::Id::new((user_id, "opened"))
}

/// Drops the text state (cursor and undo history, which keep earlier copies of the text) of every sign-in field that
/// was drawn last frame and is not in `drawn`: its ask has ended by an answer, a withdrawal or a sweep.
pub(crate) fn forget_undrawn_fields(ctx: &egui::Context, drawn: Vec<egui::Id>) {
    let key = egui::Id::new("signin_drawn_fields");
    let before: Vec<egui::Id> = ctx.data_mut(|d| d.get_temp(key)).unwrap_or_default();
    for id in before.into_iter().filter(|id| !drawn.contains(id)) {
        ctx.data_mut(|d| {
            d.remove::<egui::text_edit::TextEditState>(id);
            d.remove::<bool>(opened_id(id));
        });
    }
    ctx.data_mut(|d| d.insert_temp(key, drawn));
}

/// A one-line field of the dialog, named by its hint. A one-line field gives up focus when it takes Enter, which the
/// guard may refuse (too soon): the field keeps it, so a second Enter after the rest still reaches the guard.
fn add_field(ui: &mut egui::Ui, text: &mut String, id: egui::Id, hint: &str, password: bool) -> egui::Response {
    let edit = egui::TextEdit::singleline(text).id(id).hint_text(hint).desired_width(f32::INFINITY).password(password);
    let response = ui.add(edit);
    if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        response.request_focus();
    }
    response
}

impl App {
    /// Draws tab `tab`'s front sign-in ask in `pane` and answers what the user chose, returning the ids of the fields
    /// it drew, `None` when the front ask is no sign-in (`forget_undrawn_fields`). `keys`: whether it owns the
    /// keyboard.
    pub(crate) fn build_signin_ask(
        &mut self,
        ui: &mut egui::Ui,
        tab: NodeId,
        pane: egui::Rect,
        keys: bool,
    ) -> Option<[egui::Id; 2]> {
        let now = frame_time::now(ui.ctx());
        let front = self.nodes.get(&tab).and_then(|n| n.as_tab()).and_then(|t| t.tab.asks.front())?;
        let (AskOrigin::Host(id), Ask::SignIn { origin, realm }) = (front.origin, &front.ask) else { return None };
        let mut state = match &front.ui {
            AskUi::SignIn(Some(state)) => state.clone(),
            _ => SignInUi {
                guard: Guard::new(now),
                labels: signin_labels(origin, realm),
                user: String::new(),
                password: Secret(String::new()),
            },
        };
        let area_id = format!("page_ask_{tab}_Host({id})");
        let [user_id, password_id] = field_ids(&area_id);
        // The user field takes the keyboard once, on the first frame that is kept (the sizing pass is discarded).
        let ctx = ui.ctx().clone();
        let opened = opened_id(user_id);
        let opening = ctx.data(|d| d.get_temp::<bool>(opened)).is_none();
        let SignInUi { guard, labels, user, password } = &mut state;
        let choice = guarded_dialog(ui, &area_id, pane, guard, labels, keys, |ui| {
            let first = add_field(ui, user, user_id, "user", false);
            if opening {
                first.request_focus();
            }
            add_field(ui, &mut password.0, password_id, "password", true);
        });
        if opening && !ctx.will_discard() {
            ctx.data_mut(|d| d.insert_temp(opened, true));
        }
        let answer = match choice {
            Some(Choice::SignIn) => Some(Answer::SignIn {
                user: std::mem::take(&mut state.user),
                password: Secret(std::mem::take(&mut state.password.0)),
            }),
            Some(_) => Some(Answer::Cancel),
            None => None,
        };
        if let Some(front) = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).and_then(|t| t.tab.asks.front_mut())
        {
            front.ui = AskUi::SignIn(Some(state));
        }
        if let Some(answer) = answer {
            self.answer_page_ask(tab, answer);
        }
        Some([user_id, password_id])
    }
}

#[cfg(test)]
pub(crate) mod tests;
