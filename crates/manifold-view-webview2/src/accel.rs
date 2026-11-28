//! App chords through WebView2's `AcceleratorKeyPressed`: while the host window holds the foreground the page gets the
//! keys, so a chord the app owns (`APP_CHORDS`) is taken here before the page sees it, sent to the app as
//! `ViewToHost::AppKey`; the app's frame takes the foreground if the chord opened a field or modal (`ForegroundToApp`). A
//! Windows key (`Shell`) hands the foreground back here, before the shell applies Win+arrow. A key
//! is read as the app's egui reads it (`chord_key`): by the text it types on the current layout (`typed_text`), else
//! by its scan code (`key_from_scan`). The handler only decides and queues; `main.rs` sends, and hands back for a Windows
//! key, after its wait (as `popup.rs` queues).

use std::cell::RefCell;
use std::rc::Rc;

use webview2_com::AcceleratorKeyPressedEventHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Controller, COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
    COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN, COREWEBVIEW2_PHYSICAL_KEY_STATUS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, GetKeyboardState, ToUnicodeEx, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_LWIN,
    VK_MENU, VK_RCONTROL, VK_RWIN, VK_SHIFT,
};

use manifold_view_protocol::chords::{app_claims_chord, chord_key};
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

/// Set-1 scan codes (with the extended bit) of every key the app can be told about: the physical key, which
/// `chord_key` falls back to for a key whose typed text names none (an F-key, a Cyrillic letter).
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

/// The text virtual key `vk` (scan code `scan`) types on this thread's keyboard layout with the held modifiers but
/// Ctrl, from the input-synchronized key state: winit's `logical_key`, which the app's egui reads (winit keeps Ctrl
/// when Alt is held, so AltGr text differs here; no chord has Ctrl and Alt, so no claim can see it). `None` for a key
/// that types nothing or a control character (Enter, Tab), and for a dead key. Flag 4 leaves the layout's dead-key
/// state alone, so the page's own typing is unchanged.
pub fn typed_text(vk: u32, scan: u32) -> Option<String> {
    let mut state = [0u8; 256];
    unsafe { GetKeyboardState(&mut state) }.ok()?;
    for ctrl in [VK_CONTROL, VK_LCONTROL, VK_RCONTROL] {
        state[ctrl.0 as usize] = 0;
    }
    let mut buf = [0u16; 8];
    let n = unsafe { ToUnicodeEx(vk, scan, &state, &mut buf, 4, Some(GetKeyboardLayout(0))) };
    let text = String::from_utf16(buf.get(..usize::try_from(n).ok()?)?).ok()?;
    (!text.is_empty() && !text.chars().any(char::is_control)).then_some(text)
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

/// The verdict for virtual key `vk` (`key` is its `chord_key`) with `modifiers` held. The Windows keys are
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

/// What the handler does with one key event, once the downs it took are accounted for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Untouched: the page gets it.
    Page,
    /// The app also sees it (Escape); the page keeps it.
    Escape,
    /// Handled here. `key` is sent to the app when there is one; `return_foreground` on a taken Windows-key down.
    Taken { key: Option<KeyCode>, return_foreground: bool },
}

/// The virtual keys whose down this handler took, each with the key it was sent to the app as. An up is routed by
/// membership, not by reclassifying under the modifiers held at up time: a chord whose Ctrl came up first must not
/// leak its up to the page, and a key the page saw go down must not have its up swallowed because Ctrl is held now.
/// The up carries the down's key, not its own reading: Shift let go first turns a "+" down into an "=" up. A key the
/// shell takes (no `AppKey`) is stored as `None`.
#[derive(Debug, Default)]
pub struct Taken(std::collections::HashMap<u32, Option<KeyCode>>);

impl Taken {
    pub fn route(&mut self, down: bool, vk: u32, key: Option<KeyCode>, modifiers: u8) -> Route {
        if !down {
            return match classify(vk, key, 0) {
                Verdict::Escape => Route::Escape,
                _ => match self.0.remove(&vk) {
                    Some(key) => Route::Taken { key, return_foreground: false },
                    None => Route::Page,
                },
            };
        }
        match classify(vk, key, modifiers) {
            Verdict::Chord | Verdict::Shell => {
                // A chord only tells the app, whose frame asks for the foreground if it opened a field or modal
                // (`ForegroundToApp`); a Windows key hands it back here, before the shell applies Win+arrow.
                let chord = classify(vk, key, modifiers) == Verdict::Chord;
                let key = key.filter(|_| chord);
                self.0.insert(vk, key);
                Route::Taken { key, return_foreground: !chord }
            }
            // A down the page gets proves an earlier taken down's up was missed (it went to the app natively).
            Verdict::Escape => {
                self.0.remove(&vk);
                Route::Escape
            }
            Verdict::Page => {
                self.0.remove(&vk);
                Route::Page
            }
        }
    }
}

/// Registers the `AcceleratorKeyPressed` handler. A chord (or a shell key) is `SetHandled` here, synchronously, so
/// the page never sees it; the sends and the foreground hand-back are queued for `main.rs` to run after its wait.
pub fn register(controller: &ICoreWebView2Controller) -> PendingAccel {
    let pending: PendingAccel = Rc::new(RefCell::new(Vec::new()));
    let queue = pending.clone();
    let mut taken = Taken::default();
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
        let physical = key_from_scan(status.ScanCode, status.IsExtendedKey.as_bool());
        let key = chord_key(typed_text(vk, status.ScanCode).as_deref(), physical);
        let modifiers = host_modifiers();
        let repeat = down && status.WasKeyDown.as_bool();
        let app_key = |key: KeyCode| Action::Send(ViewToHost::AppKey { key, modifiers, pressed: down, repeat });
        let mut queue = queue.borrow_mut();
        match taken.route(down, vk, key, modifiers) {
            Route::Taken { key, return_foreground } => {
                let _ = unsafe { args.SetHandled(true) };
                queue.extend(key.map(app_key));
                if return_foreground {
                    queue.push(Action::ReturnForeground);
                }
            }
            Route::Escape => queue.push(app_key(KeyCode::Escape)),
            Route::Page => {}
        }
        Ok(())
    }));
    let mut token = Default::default();
    // Browser accelerators are already off, so a failure here leaves every chord dead: say so.
    if let Err(e) = unsafe { controller.add_AcceleratorKeyPressed(&handler, &mut token) } {
        eprintln!("accel: add_AcceleratorKeyPressed failed, app chords will not work: {e}");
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
    fn scan_table_is_the_us_set1_table() {
        let mut expected: Vec<(u32, bool, KeyCode)> = Vec::new();
        let by_code = |code: &str| KeyCode::ALL.iter().copied().find(|k| k.dom_code() == code).unwrap();
        for (first, row) in [(0x10, "QWERTYUIOP"), (0x1E, "ASDFGHJKL"), (0x2C, "ZXCVBNM")] {
            for (i, c) in row.chars().enumerate() {
                expected.push((first + i as u32, false, by_code(&format!("Key{c}"))));
            }
        }
        for (i, c) in "1234567890".chars().enumerate() {
            expected.push((0x02 + i as u32, false, by_code(&format!("Digit{c}"))));
        }
        for (scan, name) in [(0x01, "Escape"), (0x0C, "Minus"), (0x0D, "Equal"), (0x0E, "Backspace"), (0x0F, "Tab")] {
            expected.push((scan, false, by_code(name)));
        }
        for (scan, name) in [(0x1C, "Enter"), (0x39, "Space"), (0x3B, "F1"), (0x3C, "F2"), (0x3F, "F5"), (0x58, "F12")]
        {
            expected.push((scan, false, by_code(name)));
        }
        for (scan, name) in [(0x4A, "NumpadSubtract"), (0x4E, "NumpadAdd"), (0x52, "Numpad0")] {
            expected.push((scan, false, by_code(name)));
        }
        for (scan, name) in [
            (0x47, "Home"),
            (0x48, "ArrowUp"),
            (0x49, "PageUp"),
            (0x4B, "ArrowLeft"),
            (0x4D, "ArrowRight"),
            (0x4F, "End"),
            (0x50, "ArrowDown"),
            (0x51, "PageDown"),
            (0x53, "Delete"),
        ] {
            expected.push((scan, true, by_code(name)));
        }
        for scan in 0..0x100 {
            for extended in [false, true] {
                let want = expected.iter().find(|&&(s, e, _)| s == scan && e == extended).map(|&(_, _, k)| k);
                assert_eq!(key_from_scan(scan, extended), want, "scan {scan:#x} extended {extended}");
            }
        }
    }

    #[test]
    fn an_up_follows_its_down_whatever_modifiers_are_held() {
        // A chord taken, Ctrl released first: its up is still the app's, not the page's.
        let mut t = Taken::default();
        let k = Some(KeyCode::KeyK);
        let down = t.route(true, 0x4B, k, CONTROL);
        assert_eq!(down, Route::Taken { key: k, return_foreground: false });
        assert_eq!(t.route(false, 0x4B, k, 0), Route::Taken { key: k, return_foreground: false });
        // The up is consumed: a second one goes to the page.
        assert_eq!(t.route(false, 0x4B, k, 0), Route::Page);

        // The page saw L go down, Ctrl came after: the up must reach the page.
        let mut t = Taken::default();
        let l = Some(KeyCode::KeyL);
        assert_eq!(t.route(true, 0x4C, l, 0), Route::Page);
        assert_eq!(t.route(false, 0x4C, l, CONTROL), Route::Page);

        // A chord down taken whose up the app got natively: typing that key in the page later is not swallowed.
        let mut t = Taken::default();
        assert_eq!(t.route(true, 0x4C, l, CONTROL), Route::Taken { key: l, return_foreground: false });
        assert_eq!(t.route(true, 0x4C, l, 0), Route::Page);
        assert_eq!(t.route(false, 0x4C, l, 0), Route::Page);

        // A shell key: down taken, up swallowed; Escape both ways reaches the app.
        let mut t = Taken::default();
        assert_eq!(t.route(true, 0x5B, None, 0), Route::Taken { key: None, return_foreground: true });
        assert_eq!(t.route(false, 0x5B, None, 0), Route::Taken { key: None, return_foreground: false });
        assert_eq!(t.route(true, 0x1B, Some(KeyCode::Escape), 0), Route::Escape);
        assert_eq!(t.route(false, 0x1B, Some(KeyCode::Escape), 0), Route::Escape);
    }

    #[test]
    fn a_taken_up_carries_its_downs_key() {
        // US Ctrl+Shift+= types "+" (NumpadAdd); Shift let go first, the up types "=" (Equal). egui must see the
        // release of the key it saw pressed.
        let mut t = Taken::default();
        let plus = Some(KeyCode::NumpadAdd);
        assert_eq!(t.route(true, 0xBB, plus, CONTROL | SHIFT), Route::Taken { key: plus, return_foreground: false });
        let up = t.route(false, 0xBB, Some(KeyCode::Equal), CONTROL);
        assert_eq!(up, Route::Taken { key: plus, return_foreground: false });
        // An up whose own reading names no key still releases the down's.
        let mut t = Taken::default();
        let k = Some(KeyCode::KeyK);
        t.route(true, 0x4B, k, CONTROL);
        assert_eq!(t.route(false, 0x4B, None, 0), Route::Taken { key: k, return_foreground: false });
    }

    #[test]
    fn typed_text_is_the_character_and_never_a_control_character() {
        // Layout-independent: every layout types a space on the space bar and nothing on F5 or Enter.
        assert_eq!(typed_text(0x20, 0x39).as_deref(), Some(" "));
        assert_eq!(typed_text(0x74, 0x3F), None, "F5 types nothing");
        assert_eq!(typed_text(0x0D, 0x1C), None, "Enter types a control character");
        assert_eq!(typed_text(0x09, 0x0F), None, "Tab types a control character");
        assert_eq!(chord_key(typed_text(0x74, 0x3F).as_deref(), key_from_scan(0x3F, false)), Some(KeyCode::F5));
    }

    #[test]
    fn system_kinds_count_as_presses() {
        assert!(pressed(COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN));
        assert!(pressed(COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN));
        assert!(!pressed(COREWEBVIEW2_KEY_EVENT_KIND_KEY_UP));
        assert!(!pressed(COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_UP));
    }
}
