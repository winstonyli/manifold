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
}
