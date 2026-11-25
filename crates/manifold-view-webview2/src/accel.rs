//! App chords through WebView2's `AcceleratorKeyPressed`: while the host window holds the foreground the page gets the
//! keys, so a chord the app owns (`APP_CHORDS`) is taken here before the page sees it, sent to the app as
//! `ViewToHost::AppKey`, and the foreground goes back to the app's window so the next keys reach it natively. The
//! handler only decides and queues; `main.rs` sends and hands back after its wait (as `popup.rs` queues).

use std::cell::RefCell;
use std::rc::Rc;

use webview2_com::AcceleratorKeyPressedEventHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Controller, COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
    COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN, COREWEBVIEW2_PHYSICAL_KEY_STATUS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};

use manifold_view_protocol::chords::app_claims_chord;
use manifold_view_protocol::modifiers::{ALT, CONTROL, SHIFT, SUPER};
use manifold_view_protocol::{KeyCode, ViewToHost};

const VK_ESCAPE: u32 = 0x1B;

/// What the host does with a key: the app's chord, Escape (the app also sees it; the page keeps it), a shell key
/// (a Windows key: the page must not see a down whose up goes elsewhere) or the page's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Chord,
    Escape,
    Shell,
    Page,
}

/// Work the handler leaves for `main.rs`: send a message, or give the foreground back to the app's window.
#[derive(Debug)]
pub enum Action {
    Send(ViewToHost),
    ReturnForeground,
}

pub type PendingAccel = Rc<RefCell<Vec<Action>>>;

/// Set-1 scan codes (with the extended bit) of every key the app can be told about.
#[rustfmt::skip] // One row per key group reads as the scan table it is.
const SCANS: &[(u32, bool, KeyCode)] = {
    use KeyCode as K;
    &[
        (0x01, false, K::Escape), (0x02, false, K::Digit1), (0x03, false, K::Digit2), (0x04, false, K::Digit3),
        (0x05, false, K::Digit4), (0x06, false, K::Digit5), (0x07, false, K::Digit6), (0x08, false, K::Digit7),
        (0x09, false, K::Digit8), (0x0A, false, K::Digit9), (0x0B, false, K::Digit0), (0x0C, false, K::Minus),
        (0x0D, false, K::Equal), (0x0E, false, K::Backspace), (0x0F, false, K::Tab),
        (0x10, false, K::KeyQ), (0x11, false, K::KeyW), (0x12, false, K::KeyE), (0x13, false, K::KeyR),
        (0x14, false, K::KeyT), (0x15, false, K::KeyY), (0x16, false, K::KeyU), (0x17, false, K::KeyI),
        (0x18, false, K::KeyO), (0x19, false, K::KeyP), (0x1C, false, K::Enter),
        (0x1E, false, K::KeyA), (0x1F, false, K::KeyS), (0x20, false, K::KeyD), (0x21, false, K::KeyF),
        (0x22, false, K::KeyG), (0x23, false, K::KeyH), (0x24, false, K::KeyJ), (0x25, false, K::KeyK),
        (0x26, false, K::KeyL),
        (0x2C, false, K::KeyZ), (0x2D, false, K::KeyX), (0x2E, false, K::KeyC), (0x2F, false, K::KeyV),
        (0x30, false, K::KeyB), (0x31, false, K::KeyN), (0x32, false, K::KeyM), (0x39, false, K::Space),
        (0x3B, false, K::F1), (0x3C, false, K::F2), (0x3F, false, K::F5), (0x58, false, K::F12),
        (0x4A, false, K::NumpadSubtract), (0x4E, false, K::NumpadAdd), (0x52, false, K::Numpad0),
        (0x47, true, K::Home), (0x48, true, K::ArrowUp), (0x49, true, K::PageUp), (0x4B, true, K::ArrowLeft),
        (0x4D, true, K::ArrowRight), (0x4F, true, K::End), (0x50, true, K::ArrowDown), (0x51, true, K::PageDown),
        (0x53, true, K::Delete),
    ]
};

/// The key a physical key status names, by scan code and extended bit (the same scan is another key with the bit:
/// `0x52` is Numpad0, extended it is Insert, which is none of ours).
pub fn key_from_scan(scan: u32, extended: bool) -> Option<KeyCode> {
    SCANS.iter().find(|&&(s, e, _)| s == scan && e == extended).map(|&(_, _, key)| key)
}

/// The held modifiers as the protocol's bits, from the input-synchronized key state (`GetKeyState`, what the
/// handler's own key event saw), not the asynchronous hardware state.
pub fn host_modifiers() -> u8 {
    let held = |vk: VIRTUAL_KEY| unsafe { GetKeyState(vk.0 as i32) } < 0;
    let mut bits = 0;
    for (vk, bit) in [(VK_SHIFT, SHIFT), (VK_CONTROL, CONTROL), (VK_MENU, ALT)] {
        if held(vk) {
            bits |= bit;
        }
    }
    if held(VK_LWIN) || held(VK_RWIN) {
        bits |= SUPER;
    }
    bits
}

/// Whether the event is a key press (Alt chords arrive as the system kinds).
pub fn pressed(kind: COREWEBVIEW2_KEY_EVENT_KIND) -> bool {
    kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN || kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
}

/// The verdict for virtual key `vk` (`key` is its `key_from_scan`) with `modifiers` held. The Windows keys are
/// `Shell` before the key lookup, whether or not the scan names a key.
pub fn classify(vk: u32, key: Option<KeyCode>, modifiers: u8) -> Verdict {
    if vk == VK_LWIN.0 as u32 || vk == VK_RWIN.0 as u32 {
        return Verdict::Shell;
    }
    if vk == VK_ESCAPE {
        return Verdict::Escape;
    }
    match key {
        Some(key) if app_claims_chord(key, modifiers) => Verdict::Chord,
        _ => Verdict::Page,
    }
}

/// Registers the `AcceleratorKeyPressed` handler. A chord (or a shell key) is `SetHandled` here, synchronously, so
/// the page never sees it; the sends and the foreground hand-back are queued for `main.rs` to run after its wait.
pub fn register(controller: &ICoreWebView2Controller) -> PendingAccel {
    let pending: PendingAccel = Rc::new(RefCell::new(Vec::new()));
    let queue = pending.clone();
    let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
        let mut vk = 0u32;
        let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
        let read = unsafe {
            args.KeyEventKind(&mut kind).and(args.VirtualKey(&mut vk)).and(args.PhysicalKeyStatus(&mut status))
        };
        if read.is_err() {
            return Ok(());
        }
        let down = pressed(kind);
        let key = key_from_scan(status.ScanCode, status.IsExtendedKey.as_bool());
        let modifiers = host_modifiers();
        let repeat = down && status.WasKeyDown.as_bool();
        let app_key = |key: KeyCode| Action::Send(ViewToHost::AppKey { key, modifiers, pressed: down, repeat });
        let mut queue = queue.borrow_mut();
        match (classify(vk, key, modifiers), key) {
            (Verdict::Chord, Some(key)) => {
                let _ = unsafe { args.SetHandled(true) };
                queue.push(app_key(key));
                if down {
                    queue.push(Action::ReturnForeground);
                }
            }
            (Verdict::Escape, _) => queue.push(app_key(KeyCode::Escape)),
            (Verdict::Shell, _) if down => {
                let _ = unsafe { args.SetHandled(true) };
                queue.push(Action::ReturnForeground);
            }
            _ => {}
        }
        Ok(())
    }));
    let mut token = Default::default();
    unsafe {
        let _ = controller.add_AcceleratorKeyPressed(&handler, &mut token);
    }
    pending
}

#[cfg(test)]
mod tests {
    use super::*;
    use manifold_view_protocol::chords::APP_CHORDS;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_KEY_EVENT_KIND_KEY_UP, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_UP,
    };

    #[test]
    fn every_app_chord_key_has_a_scan_code() {
        for chord in APP_CHORDS {
            for key in chord.keys {
                assert!(SCANS.iter().any(|&(_, _, k)| k == *key), "{key:?} has no scan code");
            }
        }
    }

    #[test]
    fn numpad0_and_insert_differ_by_the_extended_bit() {
        assert_eq!(key_from_scan(0x52, false), Some(KeyCode::Numpad0));
        assert_eq!(key_from_scan(0x52, true), None);
        assert_eq!(key_from_scan(0x4B, true), Some(KeyCode::ArrowLeft));
        assert_eq!(key_from_scan(0x4B, false), None);
        assert_eq!(key_from_scan(0x3B, false), Some(KeyCode::F1));
        assert_eq!(key_from_scan(0x58, false), Some(KeyCode::F12));
        assert_eq!(key_from_scan(0x0D, false), Some(KeyCode::Equal));
        assert_eq!(key_from_scan(0x4E, false), Some(KeyCode::NumpadAdd));
    }

    #[test]
    fn classify_chords_escape_and_page_keys() {
        let k = |c: KeyCode| Some(c);
        assert_eq!(classify(0x4B, k(KeyCode::KeyK), CONTROL), Verdict::Chord);
        assert_eq!(classify(0x74, k(KeyCode::F5), 0), Verdict::Chord);
        assert_eq!(classify(0x25, k(KeyCode::ArrowLeft), ALT), Verdict::Chord);
        assert_eq!(classify(0x27, k(KeyCode::ArrowRight), ALT), Verdict::Chord);
        assert_eq!(classify(0x1B, k(KeyCode::Escape), 0), Verdict::Escape);
        assert_eq!(classify(0x43, k(KeyCode::KeyC), CONTROL), Verdict::Page);
        assert_eq!(classify(0x56, k(KeyCode::KeyV), CONTROL), Verdict::Page);
        assert_eq!(classify(0x41, k(KeyCode::KeyA), 0), Verdict::Page);
        assert_eq!(classify(0x25, k(KeyCode::ArrowLeft), CONTROL), Verdict::Page);
        assert_eq!(classify(0x5B, None, 0), Verdict::Shell);
        assert_eq!(classify(0x5C, None, CONTROL), Verdict::Shell);
    }

    #[test]
    fn system_kinds_count_as_presses() {
        assert!(pressed(COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN));
        assert!(pressed(COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN));
        assert!(!pressed(COREWEBVIEW2_KEY_EVENT_KIND_KEY_UP));
        assert!(!pressed(COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_UP));
    }
}
