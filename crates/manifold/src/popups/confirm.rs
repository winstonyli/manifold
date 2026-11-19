//! The confirm dialogs: what each asks, the dialog itself, and the one slot that holds the open confirm
//! (`App::confirm`).

use super::*;

/// What `confirm_dialog` draws and how it behaves.
pub(crate) struct DialogOptions<'a> {
    /// Names the area and, with it, the dialog's own state (focus on open): a second dialog under another id opens
    /// afresh.
    pub(crate) area_id: &'a str,
    pub(crate) title: String,
    /// The first line is the explanation, any later line a warning, as `download_detail` writes.
    pub(crate) detail: &'a str,
    /// The main button: filled rust when `destructive`, else gold.
    pub(crate) ok: &'a str,
    /// The second button; `None` for a dialog with one answer, where Escape is OK.
    pub(crate) cancel: Option<&'a str>,
    pub(crate) destructive: bool,
    /// A text field under the detail, pre-filled, opening focused with its text selected; the caller owns the value.
    pub(crate) text: Option<&'a mut String>,
    /// The rect to centre in and stay inside (a page dialog's pane); `None` is the window.
    pub(crate) centre: Option<egui::Rect>,
    /// Whether it owns the keyboard: consumes Enter (the focused button, else the main one unless destructive) and
    /// Escape (Cancel, or OK without a Cancel) and takes focus on open.
    /// A second dialog on screen leaves it to the first.
    pub(crate) keys: bool,
}

/// The widest a dialog is (a pane narrower than this, less `DIALOG_MARGIN`, makes it narrower).
const DIALOG_WIDTH: f32 = 420.0;
/// Room left between a dialog and its bounds' edges.
const DIALOG_MARGIN: f32 = 16.0;
/// What a dialog needs besides its detail, at most: the frame, title, a text field, the buttons and the gaps.
const DIALOG_CHROME: f32 = 190.0;

/// A confirm dialog, centred in `centre` or the window. `Some(true)` on the main button (or Enter), `Some(false)`
/// on Cancel (or Escape), `None` while it waits. A safe action opens with its button focused; a destructive one with
/// nothing focused, so Enter does nothing and Tab reaches the buttons. Whatever the detail's size, the dialog stays
/// inside `centre` (the window without one): it is no wider than `DIALOG_WIDTH` and its detail scrolls.
pub(crate) fn confirm_dialog(ui: &mut egui::Ui, opts: DialogOptions) -> Option<bool> {
    let DialogOptions { area_id, title, detail, ok, cancel, destructive, text, centre, keys } = opts;
    let (mut yes, mut no, mut button_focused) = (false, false, false);
    let bounds = centre.unwrap_or_else(|| ui.ctx().content_rect());
    let area = egui::Area::new(egui::Id::new(area_id)).order(egui::Order::Foreground).constrain_to(bounds);
    let area = match centre {
        Some(rect) => area.fixed_pos(rect.center()).pivot(egui::Align2::CENTER_CENTER),
        None => area.anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO),
    };
    let width = (bounds.width() - DIALOG_MARGIN).clamp(0.0, DIALOG_WIDTH);
    let detail_height = (bounds.height() - DIALOG_MARGIN - DIALOG_CHROME).max(40.0);
    area.show(ui.ctx(), |ui| {
        dialog_frame(ui).show(ui, |ui| {
            // The frame's margins and stroke come out of the width.
            let inner = (width - 30.0).max(40.0);
            ui.set_max_width(inner);
            ui.set_min_width(240.0_f32.min(inner));
            ui.label(heading_text(ui.visuals(), title));
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(detail_height).auto_shrink(true).show(ui, |ui| {
                for (i, line) in detail.lines().enumerate() {
                    let text = egui::RichText::new(line).small();
                    let text = if i == 0 { text.weak() } else { text.color(crate::theme::accent(ui.visuals())) };
                    ui.add(egui::Label::new(text).wrap());
                }
            });
            // Fires on the first frame the dialog has the keyboard, so a waiting prompt focuses when its turn comes.
            let just_opened = popup_just_opened(ui.ctx(), egui::Id::new((area_id, "just_opened")), keys);
            let has_field = text.is_some();
            if let Some(value) = text {
                ui.add_space(6.0);
                let id = egui::Id::new((area_id, "field"));
                let mut edit = egui::TextEdit::singleline(value).id(id).desired_width(f32::INFINITY).show(ui);
                if just_opened {
                    edit.response.request_focus();
                    let end = egui::text::CCursor::new(edit.galley.text().chars().count());
                    edit.state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
                    edit.state.store(ui.ctx(), id);
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let main = if destructive { danger_button(ui, ok) } else { primary_button(ui, ok) };
                if just_opened && !destructive && !has_field {
                    main.request_focus();
                }
                yes = main.clicked();
                button_focused = main.has_focus();
                if let Some(label) = cancel {
                    let other = ui.button(label);
                    no = other.clicked();
                    button_focused |= other.has_focus();
                }
            });
        });
    });
    if keys {
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            // Without a Cancel button Escape is the one answer there is.
            yes |= cancel.is_none();
            no |= cancel.is_some();
        }
        // Enter is the focused button (which clicked itself above); with none focused, the main one.
        if !destructive && !button_focused && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
            yes = true;
        }
    }
    if yes {
        Some(true)
    } else if no {
        Some(false)
    } else {
        None
    }
}

/// The one confirm dialog that may be up (`App::confirm`). `confirm_dialog` is non-modal and centred, so a second
/// would replace the first unanswered or draw over it: `App::offer_confirm` ignores a click while one is up.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Confirm {
    /// An engine download or removal.
    View(ViewConfirm),
    /// A Settings jar action that signs tabs out or loses a jar or its logins.
    Jar(crate::jar::defs::JarConfirm),
    /// A named session's delete from Settings.
    SessionDelete(String),
    /// A picked session file staged for "Import Session..." (or headless `IMPORTSESSION`): shows its tab count
    /// against the running session's before replacing it, so a wrong file is a deliberate second click.
    Import(Box<crate::store::json::JsonDoc>),
}

/// The download dialog's detail text, with a warning line when system libraries the host needs are missing.
fn download_detail(kind: ViewKind, missing: &[&str]) -> String {
    let mut detail = "Downloaded once, checked against a pinned hash, then kept in your profile.".to_string();
    detail.push_str(kind.desc().download_note);
    if !missing.is_empty() {
        let fix = if cfg!(windows) {
            "Install the Microsoft Visual C++ Redistributable (x64)"
        } else {
            "Install them with your package manager"
        };
        detail.push_str(&format!(
            "
Missing system libraries: {}. {fix}, or {} will not start.",
            missing.join(", "),
            view_label(kind)
        ));
    }
    detail
}

/// "Download Servo, 93 MB?" (`size` from `view_info::megabytes`).
fn download_confirm_title(verb: &str, kind: ViewKind, size: &str) -> String {
    format!("{verb} {}, {size}?", view_label(kind))
}

impl App {
    /// Opens `confirm` unless a confirm is already up. Returns whether it opened.
    pub(crate) fn offer_confirm(&mut self, confirm: Confirm) -> bool {
        let free = self.confirm.is_none();
        if free {
            self.confirm = Some(confirm);
        }
        free
    }

    /// Whether a confirm dialog is up (or the import confirm): it owns Escape and the keyboard.
    pub(crate) fn confirm_open(&self) -> bool {
        self.confirm.is_some()
    }

    /// The up confirm's dialog: title, detail, button and whether it is destructive, or `None` when it no longer
    /// applies (a jar deleted on another device meanwhile just drops the question).
    fn confirm_text(&self, confirm: &Confirm) -> Option<(String, String, &'static str, bool)> {
        Some(match confirm {
            Confirm::SessionDelete(name) => {
                let shown = crate::names::to_plain(&crate::names::display_name(name, crate::names::UNTITLED));
                (
                    format!("Delete session {shown}?"),
                    "Deletes the saved session and its copies from disk.".to_string(),
                    "Delete",
                    true,
                )
            }
            Confirm::View(ViewConfirm::Download(kind)) => {
                let kind = *kind;
                let size = crate::view_info::megabytes(self.view_download_size(kind));
                let verb = if matches!(self.view_status(kind), crate::view_install::ViewStatus::UpdateNeeded { .. }) {
                    "Update"
                } else {
                    "Download"
                };
                let detail = download_detail(kind, &crate::view_install::state::missing_system_libs(kind));
                (download_confirm_title(verb, kind, &size), detail, verb, false)
            }
            Confirm::View(ViewConfirm::Remove(kind))
                if crate::view_install::remove::installed_paths(*kind).is_empty() =>
            {
                (
                    format!("Clear {} leftovers?", view_label(*kind)),
                    "Deletes the partial download and install leftovers.".to_string(),
                    "Clear",
                    true,
                )
            }
            Confirm::View(ViewConfirm::Remove(kind)) => (
                format!("Remove {}?", view_label(*kind)),
                "Deletes the downloaded files. You can download them again later.".to_string(),
                "Remove",
                true,
            ),
            Confirm::Import(json) => {
                let tabs = |n: usize| format!("{n} tab{}", if n == 1 { "" } else { "s" });
                let incoming = json.nodes.iter().filter(|n| n.kind() == Some(Kind::Tab)).count();
                (
                    "Import Session?".to_string(),
                    format!(
                        "Current session: {}. Importing: {}.
Importing replaces every currently open tab.",
                        tabs(self.nodes.len()),
                        tabs(incoming)
                    ),
                    "Import",
                    true,
                )
            }
            Confirm::Jar(jar) => {
                let (title, detail, button) = self.jar_confirm_text(*jar)?;
                (title, detail, button, true)
            }
        })
    }

    /// The confirm before a large or destructive action ("Download CEF, 172 MB?", "Delete session Work?", "Clear
    /// cookies in Work?"): asks, then runs it on Yes.
    pub(crate) fn build_confirm_popup(&mut self, ui: &mut egui::Ui) {
        let Some(confirm) = self.confirm.clone() else { return };
        let Some((title, detail, button, destructive)) = self.confirm_text(&confirm) else {
            self.confirm = None;
            return;
        };
        let opts = DialogOptions {
            area_id: "confirm_popup",
            title,
            detail: &detail,
            ok: button,
            cancel: Some("Cancel"),
            destructive,
            text: None,
            centre: None,
            keys: true,
        };
        match confirm_dialog(ui, opts) {
            Some(true) => {
                self.confirm = None;
                match confirm {
                    Confirm::View(ViewConfirm::Download(kind)) => {
                        self.start_view_install(kind);
                    }
                    Confirm::View(ViewConfirm::Remove(kind)) => self.remove_view(kind),
                    Confirm::Jar(crate::jar::defs::JarConfirm::Clear(key)) => self.clear_jar_cookies(key),
                    Confirm::Jar(crate::jar::defs::JarConfirm::Ephemeral(id)) => {
                        self.set_jar_ephemeral(id, true);
                        self.save_session();
                    }
                    Confirm::Import(json) => {
                        self.replace_running_session(&json, crate::store::json::Trust::Foreign);
                    }
                    Confirm::SessionDelete(name) => {
                        session::delete_named(&name);
                        crate::settings::page::forget_disk_cache(ui.ctx());
                    }
                }
            }
            Some(false) => self.confirm = None,
            None => {}
        }
    }
}

#[cfg(test)]
mod tests;
