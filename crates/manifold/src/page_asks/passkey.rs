//! A passkey ask on the app side: what it says (`passkey_labels`), the input guard that keeps a keystroke or click
//! meant for the page from approving it (`guard_open`), and the dialog that draws both (`passkey_dialog`). What a press
//! starts is `tabs::jar_passkeys`; the ask's state between frames is `process_manager::PasskeyUi`.

use super::*;
use crate::frame_time;
use crate::jar::Jar;
use crate::names::{display_name, to_plain};
use crate::process_manager::{guard_escape, guard_press, Choice, PasskeyUi};
use crate::url_parts::UrlParts;
use manifold_view_protocol::{top_origin, PasskeyAsk, PasskeyOp, Uv};
use std::time::Duration;

/// How long the ask must have shown, and a button been under the pointer or held keyboard focus, before a press counts.
const HOLD: Duration = Duration::from_millis(500);
/// A draw this much frame time after the ask's previous one restarts its guard: a stall, a hidden tab or a `Leave` in
/// front. While an ask shows, the draw asks for a repaint every 50 ms, so ordinary frames stay well under it.
const FRAME_GAP_MAX: f64 = 3.0 * crate::event_loop::IDLE_FRAME.as_secs_f64();
/// The most characters of a host a label shows; a longer one is cut from the left so its registrable end stays.
const HOST_CAP: usize = 40;

/// Whether a press at frame time `now` counts: the ask has shown for 500 ms (`shown`) and, for a button, the pointer
/// or keyboard focus has been on it for 500 ms (`entered`, the rest of the input that pressed; Escape passes
/// `Some(shown)`).
pub(crate) fn guard_open(shown: f64, entered: Option<f64>, now: f64) -> bool {
    let rested = |since: f64| frame_time::since(since, now) >= HOLD;
    rested(shown) && entered.is_some_and(rested)
}

/// Whether `origin` is the origin of the document the tab shows at `tab_url`: the one rule that says an ask still
/// belongs to its tab's page (both engines; free so the sweep can call it while it holds the tab mutably).
pub(crate) fn passkey_origin_current(tab_url: &str, origin: &str) -> bool {
    top_origin(tab_url).as_deref() == Some(origin)
}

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

/// What a passkey ask says, frozen when it is first drawn.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PasskeyLabels {
    pub(crate) title: String,
    pub(crate) detail: String,
    /// The choices with their labels, `Cancel` last.
    pub(crate) buttons: Vec<(Choice, String)>,
}

/// The words of `ask` against `jar`, the jar of the tab that raised it.
pub(crate) fn passkey_labels(ask: &PasskeyAsk, jar: &Jar) -> PasskeyLabels {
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
    buttons.push((Choice::Cancel, "Cancel".to_owned()));
    PasskeyLabels { title, detail, buttons }
}

/// The input of one frame the guard reads.
#[derive(Default)]
struct FrameKeys {
    /// A pointer press or a key press other than Escape (which `guard_escape` weighs itself).
    pressed: bool,
    /// Enter or Space, which presses the focused button.
    activate: bool,
    /// A pointer button came up (a click completes).
    released: bool,
    /// An arrow key: `1` for the next button (down, right), `-1` for the one before.
    arrow: Option<i32>,
    tab: bool,
}

fn frame_keys(ctx: &egui::Context, keys: bool) -> FrameKeys {
    let mut out = FrameKeys::default();
    ctx.input(|i| {
        for event in &i.events {
            match event {
                egui::Event::PointerButton { pressed: true, .. } => out.pressed = true,
                egui::Event::PointerButton { pressed: false, .. } => out.released = true,
                egui::Event::Key { key, pressed: true, modifiers, .. } if keys && *key != egui::Key::Escape => {
                    out.pressed = true;
                    out.activate |= matches!(key, egui::Key::Enter | egui::Key::Space);
                    match key {
                        egui::Key::ArrowDown | egui::Key::ArrowRight if !modifiers.any() => out.arrow = Some(1),
                        egui::Key::ArrowUp | egui::Key::ArrowLeft if !modifiers.any() => out.arrow = Some(-1),
                        egui::Key::Tab if !modifiers.any() || modifiers.shift_only() => out.tab = true,
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    });
    out
}

/// A button of the dialog. Without the keyboard (a second ask on screen) it senses clicks but takes no focus.
fn passkey_button(ui: &mut egui::Ui, label: &str, approving: bool, keys: bool) -> egui::Response {
    let sense = if keys { egui::Sense::click() } else { egui::Sense::CLICK };
    let button = if approving {
        let ink = crate::theme::palette(ui.visuals()).on_accent;
        egui::Button::new(egui::RichText::new(label).color(ink)).fill(crate::theme::accent(ui.visuals()))
    } else {
        egui::Button::new(label)
    };
    ui.add(button.sense(sense))
}

/// Draws the passkey ask `pk` as a modal centred in `pane` and returns the choice the user made, if a press passed the
/// guard this frame. `keys` is whether it owns the keyboard (the first of the shown asks).
///
/// The guard (Decisions, "The input guard"): a press counts only once the ask has shown for 500 ms and its button has
/// been under the pointer, or held keyboard focus, for 500 ms. The pointer counts only after it has been seen off every
/// approving button; focus counts only for a button an arrow key moved it to. A press or key that arrives while the
/// guard is closed restarts it.
pub(crate) fn passkey_dialog(
    ui: &mut egui::Ui,
    area_id: &str,
    pane: egui::Rect,
    pk: &mut PasskeyUi,
    keys: bool,
) -> Option<Choice> {
    let ctx = ui.ctx().clone();
    let now = frame_time::now(&ctx);
    if frame_time::since(pk.last_frame, now).as_secs_f64() > FRAME_GAP_MAX {
        (pk.shown, pk.off_seen, pk.pointed, pk.focused, pk.arrowed) = (now, false, None, None, None);
    }
    pk.last_frame = now;
    // An ask's first frame (or its first after a gap) is laid out where its area will not stay, so where the pointer
    // is on it says nothing: the guard reads the pointer from the next frame on.
    let fresh = pk.shown == now;
    ctx.request_repaint_after(Duration::from_millis(50));

    // Cancel first: it is the first widget, so the first Tab lands on it, and the first of the arrow order.
    let (title, detail, mut buttons) = match pk.verifying {
        Some(_) => ("Waiting for Windows Hello".to_owned(), String::new(), vec![(Choice::Cancel, "Cancel".to_owned())]),
        None => (pk.labels.title.clone(), pk.labels.detail.clone(), pk.labels.buttons.clone()),
    };
    buttons.rotate_right(1);

    let area = egui::Area::new(egui::Id::new(area_id))
        .order(egui::Order::Foreground)
        .constrain_to(pane)
        .fixed_pos(pane.center())
        .pivot(egui::Align2::CENTER_CENTER);
    let width = (pane.width() - crate::popups::DIALOG_MARGIN).clamp(0.0, crate::popups::DIALOG_WIDTH);
    let mut responses: Vec<egui::Response> = Vec::new();
    area.show(&ctx, |ui| {
        crate::theme::dialog_frame(ui).show(ui, |ui| {
            let inner = (width - 30.0).max(40.0);
            ui.set_max_width(inner);
            ui.set_min_width(240.0_f32.min(inner));
            ui.label(crate::theme::heading_text(ui.visuals(), title));
            if !detail.is_empty() {
                ui.add_space(4.0);
                ui.add(egui::Label::new(egui::RichText::new(&detail).small().weak()).wrap());
            }
            ui.add_space(8.0);
            let mut put = |ui: &mut egui::Ui, (choice, label): &(Choice, String)| {
                responses.push(passkey_button(ui, label, !matches!(choice, Choice::Cancel), keys));
            };
            if buttons.len() <= 2 {
                ui.horizontal(|ui| buttons.iter().for_each(|b| put(ui, b)));
            } else {
                put(ui, &buttons[0]);
                ui.add_space(4.0);
                buttons[1..].iter().for_each(|b| put(ui, b));
            }
        });
    });
    // A first frame is laid out in a sizing pass that egui discards: its rects mean nothing, so it decides nothing.
    if ctx.will_discard() {
        return None;
    }
    let choice_at = |i: usize| buttons[i].0.clone();

    // The pointer: off every approving button (Cancel is index 0) counts as off, as does no pointer at all.
    let pointer = ctx.input(|i| i.pointer.hover_pos()).filter(|_| !fresh);
    let over = pointer.and_then(|p| responses.iter().position(|r| r.rect.contains(p)));
    if !fresh && over.is_none_or(|i| i == 0) {
        pk.off_seen = true;
    }

    // A press or key while the guard is closed restarts it.
    let input = frame_keys(&ctx, keys);
    let rested_open = |slot: &Option<(Choice, f64)>| guard_open(pk.shown, slot.as_ref().map(|(_, since)| *since), now);
    if input.pressed && !rested_open(&pk.pointed) && !rested_open(&pk.focused) {
        (pk.shown, pk.pointed, pk.focused) = (now, None, None);
    }

    // The keyboard. Focus moves only by this code (the focused button holds Tab and the arrows), in the order Cancel,
    // then the choices; a widget outside the ask that holds focus keeps its keys.
    pk.arrowed = if keys { keyboard(&ctx, &responses, &buttons, pk, &input) } else { None };

    // What the guard times, each by its own input: the choice under the pointer once it was seen off, and the one an
    // arrow key focused.
    let pointer_choice = over.filter(|_| pk.off_seen).map(choice_at);
    pk.pointed = rest(pk.pointed.take(), pointer_choice, now);
    pk.focused = rest(pk.focused.take(), pk.arrowed.clone(), now);

    // A click on the button the focus holds, in a frame with Enter or Space and no pointer release on it, is the key's.
    let clicked = responses.iter().position(egui::Response::clicked);
    let by_key = |i: usize| {
        input.activate && !(input.released && over == Some(i)) && ctx.memory(|m| m.focused()) == Some(responses[i].id)
    };
    if let Some((choice, key)) = clicked.map(|i| (choice_at(i), by_key(i))) {
        if guard_press(pk, &choice, key, now) {
            return Some(choice);
        }
    }
    if keys && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) && guard_escape(pk, now) {
        return Some(Choice::Cancel);
    }
    None
}

/// `slot` after a frame at `now` in which `candidate` is what its input is on: kept while it stays on one choice.
fn rest(slot: Option<(Choice, f64)>, candidate: Option<Choice>, now: f64) -> Option<(Choice, f64)> {
    match (slot, candidate) {
        (Some((held, since)), Some(on)) if held == on => Some((held, since)),
        (_, Some(on)) => Some((on, now)),
        (_, None) => None,
    }
}

/// Moves keyboard focus among `responses` for this frame's Tab and arrow keys and returns the choice an arrow key put
/// it on, which `PasskeyUi::arrowed` keeps while focus stays. Nothing moves while a widget outside the ask holds focus.
fn keyboard(
    ctx: &egui::Context,
    responses: &[egui::Response],
    buttons: &[(Choice, String)],
    pk: &PasskeyUi,
    input: &FrameKeys,
) -> Option<Choice> {
    let focus_of = |id: egui::Id| ctx.memory(|m| m.focused()) == Some(id);
    let held_before = responses.iter().position(|r| ctx.memory(|m| m.had_focus_last_frame(r.id)));
    let foreign = ctx
        .memory(|m| m.focused())
        .is_some_and(|f| !responses.iter().any(|r| r.id == f) && ctx.memory(|m| m.had_focus_last_frame(f)));
    if !foreign && (input.tab || input.arrow.is_some()) {
        // The first Tab or arrow focuses Cancel; Tab then stays put; an arrow steps along and stops at the ends.
        let target = match (held_before, input.arrow) {
            (Some(i), Some(step)) => i.saturating_add_signed(step as isize).min(responses.len() - 1),
            (Some(i), None) => i,
            (None, _) => 0,
        };
        responses[target].request_focus();
        // A key egui had already turned into a focus move this pass is spent: ours decided.
        ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        for key in
            [egui::Key::Tab, egui::Key::ArrowDown, egui::Key::ArrowUp, egui::Key::ArrowLeft, egui::Key::ArrowRight]
        {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
        }
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab));
    }
    let focused = responses.iter().position(|r| focus_of(r.id));
    if let Some(i) = focused {
        let lock = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false };
        ctx.memory_mut(|m| m.set_focus_lock_filter(responses[i].id, lock));
    }
    let landed = focused.map(|i| buttons[i].0.clone());
    match (input.arrow.is_some() && !foreign, &landed) {
        (true, Some(_)) => landed,
        (false, Some(held)) if pk.arrowed.as_ref() == Some(held) => landed,
        _ => None,
    }
}

impl App {
    /// `EXPORTSTATE`'s `page_ask` for a passkey ask: no key or credential id, only what the screen shows and the
    /// guard's two clocks.
    pub(crate) fn passkey_ask_state(&self, tab: NodeId, ask: &crate::process_manager::PendingAsk) -> serde_json::Value {
        let Ask::Passkey(passkey) = &ask.ask else { return serde_json::Value::Null };
        let op = if matches!(passkey.op, PasskeyOp::Create { .. }) { "create" } else { "get" };
        let now = frame_time::now(&self.egui_ctx);
        let rested = |since: f64| frame_time::since(since, now) >= HOLD;
        let Some(ui) = &ask.passkey else {
            return serde_json::json!({"tab": tab, "kind": "passkey", "op": op, "items": [], "armed": false, "rested": null});
        };
        let items: Vec<&str> =
            ui.labels.buttons.iter().filter(|(c, _)| *c != Choice::Cancel).map(|(_, l)| l.as_str()).collect();
        let rested_label =
            ui.pointed.as_ref().or(ui.focused.as_ref()).filter(|(_, since)| rested(*since)).and_then(|(held, _)| {
                ui.labels.buttons.iter().find(|(c, _)| c == held).map(|(_, label)| label.as_str())
            });
        serde_json::json!({
            "tab": tab, "kind": "passkey", "op": op, "items": items, "armed": rested(ui.shown), "rested": rested_label,
        })
    }

    /// Whether tab `id` is where a dialog may show: the focused view tab, or the split pane's tab in Tab view with no
    /// transition running. A page's ask raised anywhere else is refused (as Chromium refuses an unfocused frame).
    pub(crate) fn tab_in_front(&self, id: NodeId) -> bool {
        let Some(tab) = self.nodes.get(&id).and_then(|n| n.as_tab()) else { return false };
        let in_tab_view = self.showing_tab_view() && self.transition.is_none();
        let split = self.split_tab == Some(id) && in_tab_view && tab.tab.shown();
        self.focused_view_tab() == Some(id) || split
    }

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
        let mut pk = front.passkey.clone().unwrap_or_else(|| {
            let labels = match self.passkey_jar_of(tab) {
                Some(jar) => passkey_labels(&ask, jar),
                None => passkey_labels(&ask, &Jar::default()),
            };
            PasskeyUi::new(labels, now)
        });
        let area_id = format!("page_ask_{tab}_Host({id})");
        let choice = passkey_dialog(ui, &area_id, pane, &mut pk, keys);
        if let Some(front) = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).and_then(|t| t.tab.asks.front_mut())
        {
            front.passkey = Some(pk);
        }
        if let Some(choice) = choice {
            self.passkey_chosen(tab, id, choice);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
