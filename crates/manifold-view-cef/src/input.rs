use crate::scale::to_view;
use cef::*;
use manifold_view_protocol::wheel::WheelUnits;
use manifold_view_protocol::{buttons, modifiers, InputEvent, KeyCode, MouseButton};

/// CEF's `EventFlags`/`modifiers` fields are plain `u32`s combining
/// `EVENTFLAG_SHIFT_DOWN` (2) / `EVENTFLAG_CONTROL_DOWN` (4) /
/// `EVENTFLAG_ALT_DOWN` (8) / `EVENTFLAG_COMMAND_DOWN` (128) — read
/// straight from `cef-dll-sys`'s raw enum values, since the ergonomic
/// `EventFlags` wrapper type doesn't expose named bit constants itself.
fn modifiers_to_event_flags(bits: u8) -> u32 {
    let mut flags = 0u32;
    if bits & modifiers::SHIFT != 0 {
        flags |= 2;
    }
    if bits & modifiers::CONTROL != 0 {
        flags |= 4;
    }
    if bits & modifiers::ALT != 0 {
        flags |= 8;
    }
    if bits & modifiers::SUPER != 0 {
        flags |= 128;
    }
    flags
}

/// A held `buttons` set as CEF's `EVENTFLAG_LEFT_MOUSE_BUTTON` (16) / `EVENTFLAG_MIDDLE_MOUSE_BUTTON` (32) /
/// `EVENTFLAG_RIGHT_MOUSE_BUTTON` (64), which a move needs for Chromium to see a drag.
fn buttons_to_event_flags(bits: u8) -> u32 {
    [(buttons::LEFT, 16), (buttons::MIDDLE, 32), (buttons::RIGHT, 64)]
        .into_iter()
        .filter(|&(bit, _)| bits & bit != 0)
        .fold(0, |flags, (_, flag)| flags | flag)
}

fn mouse_button_to_cef(button: MouseButton) -> MouseButtonType {
    match button {
        MouseButton::Left => MouseButtonType::LEFT,
        MouseButton::Right => MouseButtonType::RIGHT,
        MouseButton::Middle => MouseButtonType::MIDDLE,
    }
}

fn key_event(type_: KeyEventType, key: KeyCode, modifiers: u8, character: u16) -> KeyEvent {
    KeyEvent {
        size: std::mem::size_of::<KeyEvent>(),
        type_,
        modifiers: modifiers_to_event_flags(modifiers),
        windows_key_code: key.windows_vk() as i32,
        native_key_code: 0,
        is_system_key: 0,
        character,
        unmodified_character: character,
        focus_on_editable_field: 0,
    }
}

/// `codepoint` as UTF-16 code units: Windows delivers a character outside
/// the BMP as two WM_CHARs (a surrogate pair), and CEF's KEYEVENT_CHAR takes
/// one unit each. Empty for a value that isn't a character.
fn utf16_units(codepoint: u32) -> Vec<u16> {
    char::from_u32(codepoint).map(|c| c.encode_utf16(&mut [0; 2]).to_vec()).unwrap_or_default()
}

/// Translates and dispatches one `manifold_view_protocol::InputEvent` onto a live CEF
/// `Browser` — mirrors `manifold-view-servo`'s `translate_input_event`, just
/// dispatching directly instead of returning a value, since CEF's
/// `BrowserHost` methods are fire-and-forget (`send_*_event`) rather than a
/// single `notify_input_event` call.
/// Positions arrive in surface pixels and go to CEF in its view space, `scale` times smaller (`scale::to_view`).
pub fn send_input(browser: &Browser, event: InputEvent, wheel: &mut WheelUnits, scale: f64) {
    let Some(host) = browser.host() else {
        return;
    };
    match event {
        InputEvent::MouseMove { x, y, buttons, modifiers } => {
            let flags = modifiers_to_event_flags(modifiers) | buttons_to_event_flags(buttons);
            let mouse_event = MouseEvent { x: to_view(x, scale), y: to_view(y, scale), modifiers: flags };
            host.send_mouse_move_event(Some(&mouse_event), 0);
        }
        InputEvent::MouseDown { x, y, button, modifiers, click_count } => {
            let mouse_event = MouseEvent {
                x: to_view(x, scale),
                y: to_view(y, scale),
                modifiers: modifiers_to_event_flags(modifiers),
            };
            host.send_mouse_click_event(Some(&mouse_event), mouse_button_to_cef(button), 0, click_count as i32);
        }
        InputEvent::MouseUp { x, y, button, modifiers, click_count } => {
            let mouse_event = MouseEvent {
                x: to_view(x, scale),
                y: to_view(y, scale),
                modifiers: modifiers_to_event_flags(modifiers),
            };
            host.send_mouse_click_event(Some(&mouse_event), mouse_button_to_cef(button), 1, click_count as i32);
        }
        // CEF reads its wheel deltas as wheel units, as WebView2 does (120 moved the page 100 CSS px), and its
        // CSS px are `scale` surface pixels (`device_scale_factor`). Its signs are `ScrollDelta`'s.
        InputEvent::Scroll { x, y, delta, modifiers } => {
            let mouse_event = MouseEvent {
                x: to_view(x, scale),
                y: to_view(y, scale),
                modifiers: modifiers_to_event_flags(modifiers),
            };
            let (units_x, units_y) = wheel.convert(delta, scale);
            if (units_x, units_y) != (0, 0) {
                host.send_mouse_wheel_event(Some(&mouse_event), units_x, units_y);
            }
        }
        // The page's press ends with no click: CEF drops its mouse capture. It sends the page no closing event
        // (`InputEvent::PointerCancel`'s doc).
        InputEvent::PointerCancel { .. } => host.send_capture_lost_event(),
        // CEF delivers a move at the same point, so a re-entry is a plain move.
        InputEvent::ReenterMove { x, y, modifiers } => {
            send_input(browser, InputEvent::MouseMove { x, y, buttons: 0, modifiers }, wheel, scale);
        }
        InputEvent::KeyDown { key, modifiers } => {
            // CEF distinguishes RAWKEYDOWN (what the OS message loop would
            // deliver first) from KEYDOWN; KEYDOWN is what actually drives
            // most page-visible behavior (keydown DOM events, focus
            // handling) and is the one every other embedding sends for a
            // physical key press.
            let e = key_event(KeyEventType::KEYDOWN, key, modifiers, 0);
            host.send_key_event(Some(&e));
        }
        InputEvent::KeyUp { key, modifiers } => {
            let e = key_event(KeyEventType::KEYUP, key, modifiers, 0);
            host.send_key_event(Some(&e));
        }
        InputEvent::Char { codepoint } => {
            // CEF's KEYEVENT_CHAR takes the produced character directly in
            // `character` - the physical key is irrelevant here (matches
            // KeyDown/KeyUp's own key field being unused for CHAR events in
            // CEF's own model). One event per UTF-16 unit, so an emoji
            // arrives as its surrogate pair (`utf16_units`).
            for unit in utf16_units(codepoint) {
                let e = KeyEvent {
                    size: std::mem::size_of::<KeyEvent>(),
                    type_: KeyEventType::CHAR,
                    modifiers: 0,
                    windows_key_code: unit as i32,
                    native_key_code: 0,
                    is_system_key: 0,
                    character: unit,
                    unmodified_character: unit,
                    focus_on_editable_field: 0,
                };
                host.send_key_event(Some(&e));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn astral_characters_become_surrogate_pairs() {
        assert_eq!(utf16_units(0x1F600), vec![0xD83D, 0xDE00]);
        assert_eq!(utf16_units('a' as u32), vec![0x61]);
        assert!(utf16_units(0xD800).is_empty(), "a lone surrogate isn't a character");
    }

    #[test]
    fn held_buttons_become_cef_mouse_button_flags() {
        assert_eq!(buttons_to_event_flags(buttons::LEFT), 16);
        assert_eq!(buttons_to_event_flags(buttons::MIDDLE), 32);
        assert_eq!(buttons_to_event_flags(buttons::RIGHT), 64);
        assert_eq!(buttons_to_event_flags(buttons::LEFT | buttons::RIGHT), 16 | 64);
        assert_eq!(buttons_to_event_flags(0), 0);
    }
}
