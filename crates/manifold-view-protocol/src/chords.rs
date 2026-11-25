//! The chords the app owns, in one table shared by the app (which acts on them) and the view hosts (which hand them
//! to the app instead of the page). Order is the order the app tries them: egui matches an extra Shift, so each
//! `Ctrl+Shift+X` comes before its plain `Ctrl+X`.

use crate::messages::{
    modifiers::{ALT, CONTROL, SHIFT, SUPER},
    KeyCode,
};

/// One chord: the keys it arrives as (one chord, several physical keys) and the modifiers it needs
/// (`CONTROL`, `ALT`, `SHIFT` bits of `modifiers`).
#[derive(Debug, PartialEq, Eq)]
pub struct AppChord {
    pub keys: &'static [KeyCode],
    pub modifiers: u8,
}

#[rustfmt::skip] // One chord per line reads as the shortcut list it is.
pub const APP_CHORDS: &[AppChord] = {
    use KeyCode as K;
    &[
        AppChord { keys: &[K::KeyT], modifiers: CONTROL | SHIFT },
        AppChord { keys: &[K::KeyT], modifiers: CONTROL },
        AppChord { keys: &[K::KeyW], modifiers: CONTROL | SHIFT },
        AppChord { keys: &[K::KeyW], modifiers: CONTROL },
        AppChord { keys: &[K::KeyL], modifiers: CONTROL },
        AppChord { keys: &[K::KeyF], modifiers: CONTROL },
        AppChord { keys: &[K::Equal], modifiers: CONTROL },
        AppChord { keys: &[K::NumpadAdd], modifiers: CONTROL },
        AppChord { keys: &[K::Minus, K::NumpadSubtract], modifiers: CONTROL },
        AppChord { keys: &[K::Digit0, K::Numpad0], modifiers: CONTROL },
        AppChord { keys: &[K::F12], modifiers: 0 },
        AppChord { keys: &[K::Tab], modifiers: CONTROL | SHIFT },
        AppChord { keys: &[K::Tab], modifiers: CONTROL },
        AppChord { keys: &[K::KeyK], modifiers: CONTROL },
        AppChord { keys: &[K::KeyG], modifiers: CONTROL | SHIFT },
        AppChord { keys: &[K::KeyG], modifiers: CONTROL },
        AppChord { keys: &[K::KeyP], modifiers: CONTROL },
        AppChord { keys: &[K::KeyR], modifiers: CONTROL },
        AppChord { keys: &[K::F5], modifiers: 0 },
        AppChord { keys: &[K::F2], modifiers: 0 },
        AppChord { keys: &[K::KeyD], modifiers: CONTROL },
        AppChord { keys: &[K::F1], modifiers: 0 },
        AppChord { keys: &[K::ArrowLeft], modifiers: ALT },
        AppChord { keys: &[K::ArrowRight], modifiers: ALT },
    ]
};

/// Whether `key` pressed with `modifiers` (the `modifiers` bits) is one of `APP_CHORDS`, so the page must not get it
/// as well. The held Ctrl, Alt and Super must be exactly the chord's; an extra Shift is ignored when the chord needs
/// Ctrl or Alt (as egui's matching ignores it), and is a different chord otherwise.
pub fn app_claims_chord(key: KeyCode, modifiers: u8) -> bool {
    APP_CHORDS.iter().any(|c| {
        let wanted = c.modifiers & (CONTROL | ALT);
        let mask = if wanted != 0 { CONTROL | ALT | SUPER } else { CONTROL | ALT | SUPER | SHIFT };
        c.keys.contains(&key) && modifiers & mask == wanted
    })
}

/// The key a press counts as for `app_claims_chord`, read the way egui reads the app's own shortcuts (egui-winit's
/// "logical, else physical"): by `typed` when that text names a key, else by `physical`. `typed` is the text the
/// key types on the current layout with Ctrl removed, as winit's `logical_key` gives it (Ctrl under Alt stays).
/// So Ctrl+Z is undo wherever the layout puts Z, and a layout without Latin letters keeps the QWERTY positions.
/// Text naming a key no chord uses (a comma) is `None`, never its physical key. Keys that type no text (arrows,
/// F-keys, a dead key) go by `physical`.
pub fn chord_key(typed: Option<&str>, physical: Option<KeyCode>) -> Option<KeyCode> {
    use KeyCode as K;
    let mut chars = typed.unwrap_or_default().chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return physical };
    let c = c.to_ascii_lowercase();
    match c {
        // The letter's or digit's own key; `Digit0` precedes `Numpad0` in `KeyCode::ALL`, as egui reads both as Num0.
        'a'..='z' | '0'..='9' => KeyCode::ALL.iter().copied().find(|k| k.dom_key() == c.encode_utf8(&mut [0; 4])),
        ' ' => Some(K::Space),
        '=' => Some(K::Equal),
        '-' | '−' => Some(K::Minus),
        '+' => Some(K::NumpadAdd),
        // The other characters egui names a key by (`egui::Key::from_name`); none is a chord's.
        ':' | ',' | '.' | ';' | '\\' | '/' | '|' | '?' | '!' | '[' | ']' | '{' | '}' | '`' | '\'' => None,
        // egui's arrow glyphs (no layout types them); Alt+Left and Alt+Right are chords.
        '⏴' => Some(K::ArrowLeft),
        '⏵' => Some(K::ArrowRight),
        '⏶' => Some(K::ArrowUp),
        '⏷' => Some(K::ArrowDown),
        _ => physical,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_has_24_chords_and_claims_by_exact_ctrl_alt_super() {
        assert_eq!(APP_CHORDS.len(), 24);
        assert!(app_claims_chord(KeyCode::KeyW, CONTROL));
        assert!(app_claims_chord(KeyCode::KeyT, CONTROL | SHIFT));
        assert!(app_claims_chord(KeyCode::F5, 0));
        assert!(app_claims_chord(KeyCode::Numpad0, CONTROL));
        assert!(!app_claims_chord(KeyCode::KeyC, CONTROL));
        assert!(!app_claims_chord(KeyCode::KeyW, 0));
        assert!(!app_claims_chord(KeyCode::F5, SHIFT));
        assert!(!app_claims_chord(KeyCode::F5, SUPER));
        assert!(app_claims_chord(KeyCode::ArrowLeft, ALT | SHIFT));
        assert!(!app_claims_chord(KeyCode::ArrowLeft, CONTROL | ALT));
    }

    #[test]
    fn a_chord_is_read_by_the_layouts_character_then_the_physical_key() {
        use KeyCode as K;
        // AZERTY: the key at QWERTY's W types "z", so Ctrl+it is Ctrl+Z (undo, the page's), not Ctrl+W.
        assert_eq!(chord_key(Some("z"), Some(K::KeyW)), Some(K::KeyZ));
        assert_eq!(chord_key(Some("W"), Some(K::KeyZ)), Some(K::KeyW), "Shift's capital is the same key");
        // A character that names no key falls back to the physical key: AZERTY's "&" is Digit1, Cyrillic "я" is Z.
        assert_eq!(chord_key(Some("&"), Some(K::Digit1)), Some(K::Digit1));
        assert_eq!(chord_key(Some("я"), Some(K::KeyZ)), Some(K::KeyZ));
        assert_eq!(chord_key(Some("é"), None), None);
        // A character naming a key no chord uses is that key, never the physical one: AZERTY's "," sits on M.
        assert_eq!(chord_key(Some(","), Some(K::KeyM)), None);
        assert_eq!(chord_key(Some(";"), Some(K::Minus)), None);
        // The characters of the zoom chords, wherever the layout puts them.
        assert_eq!(chord_key(Some("="), Some(K::Minus)), Some(K::Equal));
        assert_eq!(chord_key(Some("+"), Some(K::Equal)), Some(K::NumpadAdd), "Shift+= types +, egui's Plus");
        assert_eq!(chord_key(Some("-"), Some(K::Digit6)), Some(K::Minus));
        assert_eq!(chord_key(Some("−"), None), Some(K::Minus));
        assert_eq!(chord_key(Some("0"), Some(K::Numpad0)), Some(K::Digit0));
        // No character (a named key, a dead key): the physical key.
        assert_eq!(chord_key(None, Some(K::F5)), Some(K::F5));
        assert_eq!(chord_key(None, Some(K::ArrowLeft)), Some(K::ArrowLeft));
        assert_eq!(chord_key(Some(" "), Some(K::Space)), Some(K::Space));
        assert_eq!(chord_key(Some("zz"), Some(K::KeyW)), Some(K::KeyW), "two characters name no key");
    }
}
