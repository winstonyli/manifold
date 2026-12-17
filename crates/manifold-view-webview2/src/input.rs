//! Input dispatch for WebView2: **mouse via native
//! `ICoreWebView2CompositionController::SendMouseInput`, keyboard/text via
//! `ICoreWebView2`'s CDP** (WebView2 has no native
//! keyboard-injection API on any hosting mode).
//!
//! **Mouse:** `MouseDown`/`MouseMove`/`MouseUp`/`Scroll` go through the composition controller's
//! `SendMouseInput` (the controller it is meant for), so real button and wheel events drive Chromium's own
//! click, drag (including drag-selection) and scroll handling. Raw `WM_*` messages to the render widget window
//! are ignored by Chromium's input pipeline, so don't try them.
//!
//! **Keys:** `KeyDown`/`KeyUp` use `ICoreWebView2::CallDevToolsProtocolMethod` with CDP
//! `Input.dispatchKeyEvent`. Chromium treats that as a trusted key event, so (unlike a hand-dispatched DOM
//! `KeyboardEvent`) it triggers default actions: Enter submits a form, Backspace deletes a character, arrow keys
//! move a text cursor. They cover the physical-key side, as `manifold_view_protocol::InputEvent`'s doc describes.
//!
//! **Text:** `Char` is a CDP `Input.dispatchKeyEvent` of type `char`, not a script, as a real `WM_CHAR` becomes a
//! Chromium char event: the page sees its `keypress` (`Input.insertText` sent none, so a select had no type-ahead).
//! It types into whichever frame has focus (a script runs in the top document only) and shares the key events'
//! channel, so a character and a following Backspace arrive in order.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2CompositionController, ICoreWebView2Controller3, COREWEBVIEW2_MOUSE_EVENT_KIND,
    COREWEBVIEW2_MOUSE_EVENT_KIND_HORIZONTAL_WHEEL, COREWEBVIEW2_MOUSE_EVENT_KIND_LEAVE,
    COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOUBLE_CLICK, COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOWN,
    COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_UP, COREWEBVIEW2_MOUSE_EVENT_KIND_MIDDLE_BUTTON_DOUBLE_CLICK,
    COREWEBVIEW2_MOUSE_EVENT_KIND_MIDDLE_BUTTON_DOWN, COREWEBVIEW2_MOUSE_EVENT_KIND_MIDDLE_BUTTON_UP,
    COREWEBVIEW2_MOUSE_EVENT_KIND_MOVE, COREWEBVIEW2_MOUSE_EVENT_KIND_RIGHT_BUTTON_DOUBLE_CLICK,
    COREWEBVIEW2_MOUSE_EVENT_KIND_RIGHT_BUTTON_DOWN, COREWEBVIEW2_MOUSE_EVENT_KIND_RIGHT_BUTTON_UP,
    COREWEBVIEW2_MOUSE_EVENT_KIND_WHEEL, COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS,
    COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_CONTROL, COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_LEFT_BUTTON,
    COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_MIDDLE_BUTTON, COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE,
    COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_RIGHT_BUTTON, COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_SHIFT,
};
use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, ExecuteScriptCompletedHandler};
use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::POINT;

use crate::flush::{Flush, Point};

use manifold_view_protocol::wheel::WheelUnits;
use manifold_view_protocol::{buttons, modifiers, InputEvent, KeyCode, MouseButton};

/// `(x, y, href)` for a right-click that landed on a link — see
/// `manifold_view_protocol::ViewToHost::ContextMenuLink`'s doc comment.
pub type PendingContextMenu = Rc<RefCell<Option<(f64, f64, String)>>>;

/// What the mouse path remembers between events.
#[derive(Default)]
pub struct Pointer {
    /// The fraction of a wheel unit each scroll left over.
    wheel: RefCell<WheelUnits>,
    /// The same-point moves that bring out a held cursor (`flush`).
    flush: RefCell<Flush>,
}

impl Pointer {
    /// Sends the same-point move due by `now`, if any, and says when the next is due.
    pub fn send_due(&self, comp_controller: &ICoreWebView2CompositionController, now: Instant) -> Option<Instant> {
        let mut flush = self.flush.borrow_mut();
        if let Some(Point { x, y, buttons, modifiers }) = flush.take_due(now) {
            unsafe {
                let keys = mouse_keys(buttons, modifiers);
                let _ = comp_controller.SendMouseInput(COREWEBVIEW2_MOUSE_EVENT_KIND_MOVE, keys, 0, POINT { x, y });
            }
        }
        flush.next()
    }

    /// The view was hidden: no moves until the pointer is back.
    pub fn forget(&self) {
        self.flush.borrow_mut().forget();
    }
}

/// Every input restarts the same-point moves: a mouse event at its own point, a key or a character at the last point.
/// The moves carry every button still held (a move carries the set; a press adds its button, a release takes its own
/// away, a scroll keeps them) and the modifiers of the latest event that has them. A cancel's leave takes the pointer
/// out of the view; a re-entry is armed by the move it sends.
fn arm_flush(flush: &mut Flush, event: &InputEvent, now: Instant) {
    let at = |x: f64, y: f64, buttons: u8, modifiers: u8| Point { x: x as i32, y: y as i32, buttons, modifiers };
    let held = flush.buttons();
    match *event {
        InputEvent::MouseMove { x, y, buttons, modifiers } => flush.note(at(x, y, buttons, modifiers), now),
        InputEvent::MouseDown { x, y, button, modifiers, .. } => {
            flush.note(at(x, y, held | button.bit(), modifiers), now)
        }
        InputEvent::MouseUp { x, y, button, modifiers, .. } => {
            flush.note(at(x, y, held & !button.bit(), modifiers), now)
        }
        InputEvent::Scroll { x, y, modifiers, .. } => flush.note(at(x, y, held, modifiers), now),
        InputEvent::KeyDown { modifiers, .. } | InputEvent::KeyUp { modifiers, .. } => flush.keyed(modifiers, now),
        InputEvent::Char { .. } => flush.rearm(now),
        InputEvent::PointerCancel { .. } => flush.forget(),
        InputEvent::ReenterMove { .. } => {}
    }
}

fn call_cdp(webview: &ICoreWebView2, method: &str, params: serde_json::Value) {
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_error, _result| Ok(())));
    unsafe {
        let _ =
            webview.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(params.to_string()), &handler);
    }
}

/// The VIRTUAL_KEYS for a mouse event: the held modifiers, plus a flag per button in `held` (a `buttons` set).
fn mouse_keys(held: u8, mods: u8) -> COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS {
    let mut bits = COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE.0;
    if mods & modifiers::CONTROL != 0 {
        bits |= COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_CONTROL.0;
    }
    if mods & modifiers::SHIFT != 0 {
        bits |= COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_SHIFT.0;
    }
    for (bit, key) in [
        (buttons::LEFT, COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_LEFT_BUTTON),
        (buttons::RIGHT, COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_RIGHT_BUTTON),
        (buttons::MIDDLE, COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_MIDDLE_BUTTON),
    ] {
        if held & bit != 0 {
            bits |= key.0;
        }
    }
    COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS(bits)
}

/// The modifier keys the user holds on the real keyboard right now, e.g. "Ctrl+Shift", or "" for none. Chromium ORs
/// the real keyboard's modifiers (`GetKeyState`) into a mouse event's flags on top of the keys `SendMouseInput` passes,
/// so a key held in another app can turn a click into a Ctrl+click; this is logged at each press to tell when.
pub(crate) fn real_modifiers() -> String {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_SHIFT};
    let held =
        |vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY| unsafe { GetAsyncKeyState(vk.0 as i32) } < 0;
    let names = [(VK_CONTROL, "Ctrl"), (VK_SHIFT, "Shift"), (VK_MENU, "Alt"), (VK_LWIN, "Win")];
    names.into_iter().filter(|&(vk, _)| held(vk)).map(|(_, name)| name).collect::<Vec<_>>().join("+")
}

/// The press kind: Windows sends the second press of a double click as
/// `*_DOUBLE_CLICK` instead of `*_DOWN`, which is what makes the page see a
/// `dblclick` and select a word.
fn down_kind(button: MouseButton, click_count: u8) -> COREWEBVIEW2_MOUSE_EVENT_KIND {
    match (button, click_count >= 2) {
        (MouseButton::Left, false) => COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOWN,
        (MouseButton::Left, true) => COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOUBLE_CLICK,
        (MouseButton::Right, false) => COREWEBVIEW2_MOUSE_EVENT_KIND_RIGHT_BUTTON_DOWN,
        (MouseButton::Right, true) => COREWEBVIEW2_MOUSE_EVENT_KIND_RIGHT_BUTTON_DOUBLE_CLICK,
        (MouseButton::Middle, false) => COREWEBVIEW2_MOUSE_EVENT_KIND_MIDDLE_BUTTON_DOWN,
        (MouseButton::Middle, true) => COREWEBVIEW2_MOUSE_EVENT_KIND_MIDDLE_BUTTON_DOUBLE_CLICK,
    }
}

/// `ExecuteScript`'s completion handler hands back the script's return
/// value JSON-encoded, not as a plain string — this project's own script
/// only ever returns a URL string or `null`, so a full JSON parser is
/// unwarranted; stripping one matched pair of outer quotes (real hrefs
/// don't contain literal `"` — browsers percent-encode those) is enough.
fn parse_json_string_or_null(json: &str) -> Option<String> {
    let trimmed = json.trim();
    if trimmed == "null" {
        return None;
    }
    trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')).map(str::to_string)
}

/// One LEAVE: the page forgets the pointer, and a press it holds ends with no click.
fn send_leave(comp_controller: &ICoreWebView2CompositionController) {
    unsafe {
        let _ = comp_controller.SendMouseInput(
            COREWEBVIEW2_MOUSE_EVENT_KIND_LEAVE,
            COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE,
            0,
            POINT { x: 0, y: 0 },
        );
    }
}

/// Translates and dispatches one `manifold_view_protocol::InputEvent` -- mouse events
/// via `ICoreWebView2CompositionController::SendMouseInput`, keyboard/text
/// events via CDP on `webview` (see this module's doc
/// comment for why each picked its own mechanism).
pub fn send_input(
    webview: &ICoreWebView2,
    comp_controller: &ICoreWebView2CompositionController,
    event: InputEvent,
    pending_context_menu: &PendingContextMenu,
    pointer: &Pointer,
) {
    arm_flush(&mut pointer.flush.borrow_mut(), &event, Instant::now());
    match event {
        InputEvent::MouseDown { x, y, button, modifiers: mods, click_count } => unsafe {
            let real = real_modifiers();
            if !real.is_empty() {
                eprintln!("input: {real} held on the real keyboard at a {button:?} press (sent modifiers {mods:#04b})");
            }
            let _ = comp_controller.SendMouseInput(
                down_kind(button, click_count),
                mouse_keys(button.bit(), mods),
                0,
                POINT { x: x as i32, y: y as i32 },
            );
        },
        InputEvent::MouseMove { x, y, buttons, modifiers: mods } => {
            let keys = mouse_keys(buttons, mods);
            unsafe {
                let _ = comp_controller.SendMouseInput(
                    COREWEBVIEW2_MOUSE_EVENT_KIND_MOVE,
                    keys,
                    0,
                    POINT { x: x as i32, y: y as i32 },
                );
            }
        }
        // Right-click's href-detection JS is kept (it doesn't depend on how
        // the click was delivered) but a real button-up is sent first.
        InputEvent::MouseUp { x, y, button: MouseButton::Right, modifiers: mods, .. } => {
            unsafe {
                let _ = comp_controller.SendMouseInput(
                    COREWEBVIEW2_MOUSE_EVENT_KIND_RIGHT_BUTTON_UP,
                    mouse_keys(0, mods),
                    0,
                    POINT { x: x as i32, y: y as i32 },
                );
            }
            // `elementFromPoint` is the one consumer left here that works in
            // CSS pixels, not the physical-surface pixels `InputEvent`
            // carries (see its doc comment) -- WebView2 sizes the page's CSS
            // viewport as bounds/`RasterizationScale`, and exposes exactly
            // that divisor as `devicePixelRatio`, so the page converts its
            // own coordinate rather than this process plumbing the scale
            // through from `Resize`.
            let script = format!(
                "(function(){{var r=window.devicePixelRatio||1;var e=document.elementFromPoint({x}/r,{y}/r);var a=e&&e.closest('a[href]');return a?a.href:null;}})();"
            );
            let pending = pending_context_menu.clone();
            let handler = ExecuteScriptCompletedHandler::create(Box::new(move |_error, result| {
                let json = result.to_string();
                if let Some(href) = parse_json_string_or_null(&json) {
                    *pending.borrow_mut() = Some((x, y, href));
                }
                Ok(())
            }));
            unsafe {
                let _ = webview.ExecuteScript(&HSTRING::from(script), &handler);
            }
        }
        InputEvent::MouseUp { x, y, button, modifiers: mods, .. } => {
            let kind = match button {
                MouseButton::Left => COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_UP,
                MouseButton::Middle => COREWEBVIEW2_MOUSE_EVENT_KIND_MIDDLE_BUTTON_UP,
                MouseButton::Right => unreachable!("handled above"),
            };
            unsafe {
                let _ =
                    comp_controller.SendMouseInput(kind, mouse_keys(0, mods), 0, POINT { x: x as i32, y: y as i32 });
            }
        }
        // One wheel event per axis (the composition API takes a single delta), in wheel units (`WheelUnits`):
        // pixels go through the page's CSS scale, which the app sets (`Resize.dpi_scale` to `RasterizationScale`). The
        // deltas already follow Windows' wheel convention (winit passes `WM_MOUSEWHEEL`/`WM_MOUSEHWHEEL` through), so
        // neither is negated; a zero axis sends nothing.
        InputEvent::Scroll { x, y, delta, modifiers: mods } => unsafe {
            let css_scale = comp_controller
                .cast::<ICoreWebView2Controller3>()
                .and_then(|c| {
                    let mut scale = 1.0;
                    c.RasterizationScale(&mut scale).map(|()| scale)
                })
                .unwrap_or(1.0);
            let (units_x, units_y) = pointer.wheel.borrow_mut().convert(delta, css_scale);
            let at = POINT { x: x as i32, y: y as i32 };
            // Windows' horizontal wheel scrolls right on positive, the opposite of `ScrollDelta`'s x.
            for (kind, units) in [
                (COREWEBVIEW2_MOUSE_EVENT_KIND_WHEEL, units_y),
                (COREWEBVIEW2_MOUSE_EVENT_KIND_HORIZONTAL_WHEEL, -units_x),
            ] {
                if units != 0 {
                    let _ = comp_controller.SendMouseInput(kind, mouse_keys(0, mods), units as u32, at);
                }
            }
        },
        // The press is cancelled: one LEAVE ends it with no click and no context menu, and the page gets no closing
        // event (the spike; spec "Cancel").
        InputEvent::PointerCancel { .. } => send_leave(comp_controller),
        // WebView2 drops a move at the point the page last saw: the leave makes the move an enter. Chromium still
        // drops it when it can't read the real cursor (`GetCursorPos` fails on a desktop that isn't the active one,
        // as the gate's is), so the enter lands 1 px off and the move to the point follows as a real move.
        InputEvent::ReenterMove { x, y, modifiers } => {
            send_leave(comp_controller);
            let beside = if x >= 1.0 { x - 1.0 } else { x + 1.0 };
            for x in [beside, x] {
                let event = InputEvent::MouseMove { x, y, buttons: 0, modifiers };
                send_input(webview, comp_controller, event, pending_context_menu, pointer);
            }
        }
        // See this module's own doc comment for why a CDP-injected key
        // event, unlike a hand-dispatched DOM `KeyboardEvent`, actually
        // triggers a key's default action.
        InputEvent::KeyDown { key, modifiers } => dispatch_key_event(webview, "keyDown", key, modifiers),
        InputEvent::KeyUp { key, modifiers } => dispatch_key_event(webview, "keyUp", key, modifiers),
        // A CDP `char` key event, as a real WM_CHAR becomes: the page sees a `keypress`, which a select's type-ahead
        // and a page's own listeners need, and `insertText` never sent. It goes to the focused frame (an iframe's
        // field too) on the key events' channel, so the order is kept.
        InputEvent::Char { codepoint } => {
            if let Some(c) = char::from_u32(codepoint) {
                call_cdp(
                    webview,
                    "Input.dispatchKeyEvent",
                    serde_json::json!({ "type": "char", "text": c.to_string() }),
                );
            }
        }
    }
}

/// `manifold_view_protocol::modifiers`' bit positions (`SHIFT`/`CONTROL`/`ALT`/`SUPER`)
/// don't match CDP's own `Input.dispatchKeyEvent`/`dispatchMouseEvent`
/// `modifiers` bitmask (`Alt=1, Ctrl=2, Meta=4, Shift=8`) -- translated
/// explicitly rather than assumed to line up.
fn cdp_modifiers(mods: u8) -> u32 {
    let mut out = 0;
    if mods & modifiers::ALT != 0 {
        out |= 1;
    }
    if mods & modifiers::CONTROL != 0 {
        out |= 2;
    }
    if mods & modifiers::SUPER != 0 {
        out |= 4;
    }
    if mods & modifiers::SHIFT != 0 {
        out |= 8;
    }
    out
}

fn dispatch_key_event(webview: &ICoreWebView2, cdp_type: &str, key: KeyCode, mods: u8) {
    // Left/right variants of a modifier share one generic virtual-key code, as real Windows key
    // messages do; `code` alone tells the page which side was pressed.
    let (vk, code, key_name) = (key.windows_vk_generic(), key.dom_code(), key.dom_key());
    let params = serde_json::json!({
        "type": cdp_type,
        "windowsVirtualKeyCode": vk,
        "nativeVirtualKeyCode": vk,
        "code": code,
        "key": key_name,
        "modifiers": cdp_modifiers(mods),
    });
    call_cdp(webview, "Input.dispatchKeyEvent", params);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys the flush's move carries after `events`, armed in order.
    fn flush_keys(events: &[InputEvent]) -> Option<COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS> {
        let (mut flush, now) = (Flush::default(), Instant::now());
        events.iter().for_each(|e| arm_flush(&mut flush, e, now));
        flush.take_due(now + crate::flush::DELAYS[1]).map(|p| mouse_keys(p.buttons, p.modifiers))
    }

    const fn down(button: MouseButton) -> InputEvent {
        InputEvent::MouseDown { x: 5.0, y: 5.0, button, modifiers: 0, click_count: 1 }
    }

    #[test]
    fn the_flush_keeps_a_button_held_through_a_scroll_and_another_release() {
        let scroll = InputEvent::Scroll {
            x: 5.0,
            y: 9.0,
            delta: manifold_view_protocol::ScrollDelta::Lines { x: 0.0, y: 1.0 },
            modifiers: 0,
        };
        assert_eq!(flush_keys(&[down(MouseButton::Left), scroll]), Some(mouse_keys(buttons::LEFT, 0)));
        let up_left = InputEvent::MouseUp { x: 5.0, y: 5.0, button: MouseButton::Left, modifiers: 0, click_count: 1 };
        let both = [down(MouseButton::Left), down(MouseButton::Right), up_left];
        assert_eq!(flush_keys(&both), Some(mouse_keys(buttons::RIGHT, 0)));
    }

    #[test]
    fn a_key_moves_the_flush_with_its_modifiers_and_a_cancel_stops_it() {
        let moved = InputEvent::MouseMove { x: 5.0, y: 5.0, buttons: 0, modifiers: modifiers::CONTROL };
        let ctrl_up = InputEvent::KeyUp { key: KeyCode::ControlLeft, modifiers: 0 };
        assert_eq!(flush_keys(&[moved, ctrl_up]), Some(mouse_keys(0, 0)));
        assert_eq!(flush_keys(&[moved, InputEvent::PointerCancel { buttons: 0 }]), None);
    }

    #[test]
    fn mouse_keys_carry_modifiers_and_every_held_button() {
        let keys = mouse_keys(buttons::LEFT | buttons::MIDDLE, modifiers::CONTROL | modifiers::SHIFT);
        assert!(keys.contains(COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_CONTROL));
        assert!(keys.contains(COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_SHIFT));
        assert!(keys.contains(COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_LEFT_BUTTON));
        assert!(keys.contains(COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_MIDDLE_BUTTON));
        assert!(!keys.contains(COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_RIGHT_BUTTON));
        assert!(mouse_keys(buttons::RIGHT, 0).contains(COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_RIGHT_BUTTON));
        assert_eq!(mouse_keys(0, 0), COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE);
    }

    #[test]
    fn a_second_left_press_is_a_double_click() {
        assert_eq!(down_kind(MouseButton::Left, 1), COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOWN);
        assert_eq!(down_kind(MouseButton::Left, 2), COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOUBLE_CLICK);
        assert_eq!(down_kind(MouseButton::Middle, 1), COREWEBVIEW2_MOUSE_EVENT_KIND_MIDDLE_BUTTON_DOWN);
    }
}
