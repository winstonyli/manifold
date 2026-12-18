//! The input guard and the dialog that draws it: what keeps a keystroke or click meant for the page from approving a
//! `bound` ask (`Ask::policy`). A press counts only once the ask has shown for 500 ms and its button has been under the
//! pointer, or held keyboard focus, for 500 ms (`guard_open`); a kind supplies the words (`GuardLabels`) and, between
//! the detail and the buttons, a body (`guarded_dialog`).

use crate::frame_time;
use crate::process_manager::Choice;
use std::time::Duration;

/// How long the ask must have shown, and a button been under the pointer or held keyboard focus, before a press counts.
const HOLD: Duration = Duration::from_millis(500);
/// A draw this much frame time after the ask's previous one restarts its guard: a stall, a hidden tab or a `Leave` in
/// front. While an ask shows, the draw asks for a repaint every 50 ms, so ordinary frames stay well under it.
const FRAME_GAP_MAX: f64 = 3.0 * crate::event_loop::IDLE_FRAME.as_secs_f64();

/// Whether a press at frame time `now` counts: the ask has shown for 500 ms (`shown`) and, for a button, the pointer
/// or keyboard focus has been on it for 500 ms (`entered`, the rest of the input that pressed; Escape passes
/// `Some(shown)`).
pub(crate) fn guard_open(shown: f64, entered: Option<f64>, now: f64) -> bool {
    let rested = |since: f64| guard_rested(since, now);
    rested(shown) && entered.is_some_and(rested)
}

/// Whether the guard has rested for `since` (frame time) at `now`: the one 500 ms test the app's other clocks read.
pub(crate) fn guard_rested(since: f64, now: f64) -> bool {
    frame_time::since(since, now) >= HOLD
}

/// What a guarded ask says, frozen when it is first drawn so a signal cannot move a button under the pointer.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GuardLabels {
    pub(crate) title: String,
    pub(crate) detail: String,
    /// The choices with their labels, in drawing order: the non-approving choice first, so the first arrow (or Tab, in
    /// an ask with no body field) lands on it.
    pub(crate) buttons: Vec<(Choice, String)>,
}

/// A guarded ask's state between frames: when it was shown (`shown`, restarted by a refused press), when it was last
/// drawn and what the input guard has seen (Decisions, "The input guard").
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Guard {
    pub(crate) shown: f64,
    pub(crate) last_frame: f64,
    /// The pointer has been seen off every approving button since `shown`.
    pub(crate) off_seen: bool,
    /// The button that took keyboard focus in a frame with an arrow key, while it keeps it.
    pub(crate) arrowed: Option<Choice>,
    /// The choice under the pointer (once `off_seen`), and since when: what a click is weighed by.
    pub(crate) pointed: Option<(Choice, f64)>,
    /// The choice holding `arrowed` focus, and since when: what Enter or Space is weighed by.
    pub(crate) focused: Option<(Choice, f64)>,
    /// A body text field held the keyboard when the last frame began: one taking it restarts the guard.
    pub(crate) typing: bool,
}

impl Guard {
    /// The state of an ask drawn for the first time at frame time `now`.
    pub(crate) fn new(now: f64) -> Self {
        Self {
            shown: now,
            last_frame: now,
            off_seen: false,
            arrowed: None,
            pointed: None,
            focused: None,
            typing: false,
        }
    }
}

/// Whether a press of `choice` at `now` may count: a click (`key` false) by the pointer's rest on it, Enter or Space
/// (`key` true) by the keyboard focus's. When it may not, the guard restarts: `shown` moves to `now` and both rests
/// are forgotten, so a user clicking again and again at one spot never arms it.
pub(crate) fn guard_press(g: &mut Guard, choice: &Choice, key: bool, now: f64) -> bool {
    let slot = if key { &g.focused } else { &g.pointed };
    let entered = slot.as_ref().filter(|(c, _)| c == choice).map(|(_, since)| *since);
    settle_guard(g, guard_open(g.shown, entered, now), now)
}

/// `guard_press` for Escape, which has no button to rest on: it counts once the ask has shown for 500 ms.
pub(crate) fn guard_escape(g: &mut Guard, now: f64) -> bool {
    settle_guard(g, guard_open(g.shown, Some(g.shown), now), now)
}

/// `guard_escape` for Enter typed in a body field, which has no button to rest on either. Text typed into the field
/// is not weighed at all: it does not restart the guard.
pub(crate) fn guard_enter(g: &mut Guard, now: f64) -> bool {
    guard_escape(g, now)
}

fn settle_guard(g: &mut Guard, open: bool, now: f64) -> bool {
    if !open {
        g.shown = now;
        (g.pointed, g.focused) = (None, None);
    }
    open
}

/// The input of one frame the guard reads.
#[derive(Default)]
struct FrameKeys {
    /// A pointer press.
    pointer: bool,
    /// A key press other than Escape (which `guard_escape` weighs itself).
    keyed: bool,
    /// Enter or Space, which presses the focused button.
    activate: bool,
    /// Enter, which a body field takes as its own approval.
    enter: bool,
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
                egui::Event::PointerButton { pressed: true, .. } => out.pointer = true,
                egui::Event::PointerButton { pressed: false, .. } => out.released = true,
                egui::Event::Key { key, pressed: true, modifiers, .. } if keys && *key != egui::Key::Escape => {
                    out.keyed = true;
                    out.activate |= matches!(key, egui::Key::Enter | egui::Key::Space);
                    out.enter |= *key == egui::Key::Enter;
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
fn guard_button(ui: &mut egui::Ui, label: &str, approving: bool, keys: bool) -> egui::Response {
    let sense = if keys { egui::Sense::click() } else { egui::Sense::CLICK };
    let button = if approving {
        let ink = crate::theme::palette(ui.visuals()).on_accent;
        egui::Button::new(egui::RichText::new(label).color(ink)).fill(crate::theme::accent(ui.visuals()))
    } else {
        egui::Button::new(label)
    };
    ui.add(button.sense(sense))
}

/// Draws a guarded ask as a modal centred in `pane` and returns the choice the user made, if a press passed the guard
/// this frame. `body` is drawn between the detail and the buttons and returns the text field the first Tab lands in,
/// if it has one (no field takes the keyboard by itself). `keys` is whether it owns the keyboard (the first of the
/// shown asks). The buttons are drawn in `labels` order. Escape, once the ask has rested, is `Choice::Cancel`
/// whether or not a button says so.
///
/// The guard (Decisions, "The input guard"): a press counts only once the ask has shown for 500 ms and its button has
/// been under the pointer, or held keyboard focus, for 500 ms. The pointer counts only after it has been seen off every
/// approving button; focus counts only for a button an arrow key moved it to. A press or key that arrives while the
/// guard is closed restarts it, except a key typed into a body field (Enter there is `guard_enter`'s), and a body field
/// taking the keyboard restarts it too, so Enter there counts only 500 ms after the user chose the field.
pub(crate) fn guarded_dialog(
    ui: &mut egui::Ui,
    area_id: &str,
    pane: egui::Rect,
    g: &mut Guard,
    labels: &GuardLabels,
    keys: bool,
    body: impl FnOnce(&mut egui::Ui) -> Option<egui::Id>,
) -> Option<Choice> {
    let ctx = ui.ctx().clone();
    let now = frame_time::now(&ctx);
    if frame_time::since(g.last_frame, now).as_secs_f64() > FRAME_GAP_MAX {
        (g.shown, g.off_seen, g.pointed, g.focused, g.arrowed) = (now, false, None, None, None);
    }
    g.last_frame = now;
    // An ask's first frame (or its first after a gap) is laid out where its area will not stay, so where the pointer
    // is on it says nothing: the guard reads the pointer from the next frame on.
    let fresh = g.shown == now;
    ctx.request_repaint_after(Duration::from_millis(50));

    // Whether a body text field held the keyboard when the frame began: read before the body is drawn, since a
    // one-line field gives focus up when it takes Enter.
    let (typing_before, focused_before) = (ctx.text_edit_focused(), ctx.memory(|m| m.focused()));

    let buttons = &labels.buttons;
    let area = egui::Area::new(egui::Id::new(area_id))
        .order(egui::Order::Foreground)
        .constrain_to(pane)
        .fixed_pos(pane.center())
        .pivot(egui::Align2::CENTER_CENTER);
    let width = (pane.width() - crate::popups::DIALOG_MARGIN).clamp(0.0, crate::popups::DIALOG_WIDTH);
    let mut responses: Vec<egui::Response> = Vec::new();
    let mut body_rect = egui::Rect::NOTHING;
    let mut body_field = None;
    area.show(&ctx, |ui| {
        crate::theme::dialog_frame(ui).show(ui, |ui| {
            let inner = (width - 30.0).max(40.0);
            ui.set_max_width(inner);
            ui.set_min_width(240.0_f32.min(inner));
            ui.label(crate::theme::heading_text(ui.visuals(), labels.title.clone()));
            if !labels.detail.is_empty() {
                ui.add_space(4.0);
                ui.add(egui::Label::new(egui::RichText::new(&labels.detail).small().weak()).wrap());
            }
            ui.add_space(8.0);
            let scoped = ui.scope(body);
            (body_rect, body_field) = (scoped.response.rect, scoped.inner);
            let mut put = |ui: &mut egui::Ui, (choice, label): &(Choice, String)| {
                responses.push(guard_button(ui, label, choice.approves(), keys));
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
    let approving = |i: usize| buttons[i].0.approves();

    // The pointer: off every approving button counts as off, as does no pointer at all.
    let pointer = ctx.input(|i| i.pointer.hover_pos()).filter(|_| !fresh);
    let over = pointer.and_then(|p| responses.iter().position(|r| r.rect.contains(p)));
    if !fresh && over.is_none_or(|i| !approving(i)) {
        g.off_seen = true;
    }

    // A press or key while the guard is closed restarts it. A key typed into a body field is the user's text, not a
    // press on a button: it restarts nothing. Only a text field counts: a key on another body widget (a checkbox) is a
    // press like any.
    let input = frame_keys(&ctx, keys);
    let in_body = body_rect.is_positive()
        && typing_before
        && focused_before.and_then(|id| ctx.read_response(id)).is_some_and(|r| body_rect.contains_rect(r.rect));
    let pressed = input.pointer || (input.keyed && !in_body);
    let rested_open = |slot: &Option<(Choice, f64)>| guard_open(g.shown, slot.as_ref().map(|(_, since)| *since), now);
    if (pressed && !rested_open(&g.pointed) && !rested_open(&g.focused)) || (in_body && !g.typing) {
        (g.shown, g.pointed, g.focused) = (now, None, None);
    }
    g.typing = in_body;

    // The keyboard. Focus moves only by this code (the focused button holds Tab and the arrows), in the order of
    // `labels`, starting at the body's field (Tab) or the first choice that does not approve; a widget outside the ask
    // (a body field included) that holds focus keeps its keys.
    let first = buttons.iter().position(|(c, _)| !c.approves()).unwrap_or(0);
    let targets = Targets { responses: &responses, buttons, first, body_field };
    g.arrowed = if keys { keyboard(&ctx, &targets, g, &input, in_body) } else { None };

    // What the guard times, each by its own input: the choice under the pointer once it was seen off, and the one an
    // arrow key focused.
    let pointer_choice = over.filter(|_| g.off_seen).map(choice_at);
    g.pointed = rest(g.pointed.take(), pointer_choice, now);
    g.focused = rest(g.focused.take(), g.arrowed.clone(), now);

    // A click on the button the focus holds, in a frame with Enter or Space and no pointer release on it, is the key's.
    let clicked = responses.iter().position(egui::Response::clicked);
    let by_key = |i: usize| {
        input.activate && !(input.released && over == Some(i)) && ctx.memory(|m| m.focused()) == Some(responses[i].id)
    };
    if let Some((choice, key)) = clicked.map(|i| (choice_at(i), by_key(i))) {
        if guard_press(g, &choice, key, now) {
            return Some(choice);
        }
    }
    // Enter in a body text field approves with the first approving choice, once the ask has rested.
    if keys && in_body && input.enter {
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        if guard_enter(g, now) {
            return buttons.iter().map(|(c, _)| c).find(|c| c.approves()).cloned();
        }
    }
    if keys && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) && guard_escape(g, now) {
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

/// Where `keyboard` can put focus: the buttons (`responses`, drawn from `buttons`), the first that does not approve
/// (`first`) and the body's text field (`body_field`).
struct Targets<'a> {
    responses: &'a [egui::Response],
    buttons: &'a [(Choice, String)],
    first: usize,
    body_field: Option<egui::Id>,
}

/// Moves keyboard focus among the buttons for this frame's Tab and arrow keys and returns the choice an arrow key put
/// it on, which `Guard::arrowed` keeps while focus stays. The first Tab lands on the body's field if it has one, else
/// on `first`, as the first arrow does. Nothing moves while a widget outside the ask holds focus.
fn keyboard(ctx: &egui::Context, t: &Targets, g: &Guard, input: &FrameKeys, in_body: bool) -> Option<Choice> {
    let (responses, buttons) = (t.responses, t.buttons);
    let focus_of = |id: egui::Id| ctx.memory(|m| m.focused()) == Some(id);
    let held_before = responses.iter().position(|r| ctx.memory(|m| m.had_focus_last_frame(r.id)));
    // A body text field holds its keys, including in the frame Tab moves focus on from it.
    let foreign = in_body
        || ctx
            .memory(|m| m.focused())
            .is_some_and(|f| !responses.iter().any(|r| r.id == f) && ctx.memory(|m| m.had_focus_last_frame(f)));
    if !foreign && (input.tab || input.arrow.is_some()) {
        // The first Tab focuses the body's field, else the first button, as the first arrow does; Tab then stays put;
        // an arrow steps along and stops at the ends.
        let target = match (held_before, input.arrow) {
            (Some(i), Some(step)) => i.saturating_add_signed(step as isize).min(responses.len() - 1),
            (Some(i), None) => i,
            (None, _) => t.first,
        };
        match t.body_field.filter(|_| held_before.is_none() && input.arrow.is_none()) {
            Some(field) => ctx.memory_mut(|m| m.request_focus(field)),
            None => responses[target].request_focus(),
        }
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
        (false, Some(held)) if g.arrowed.as_ref() == Some(held) => landed,
        _ => None,
    }
}
