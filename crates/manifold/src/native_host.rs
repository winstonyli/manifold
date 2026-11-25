//! What the app knows of its own window for the hosts it owns: the handle a WebView2 host window is created owned by
//! (`process_manager::spawn_tab`'s `owner_hwnd`), the one `cursor_point` reads the pointer against, and the keys a
//! foreground host sends back (`ViewToHost::AppKey`) until the next frame replays them.

use crate::shortcuts::{egui_key, egui_modifiers};
use crate::store::model::NodeId;
use crate::App;
use manifold_view_protocol::KeyCode;
use std::time::Instant;

/// Held by `PageInput`: input-forwarding state, not a field of `App` (at its field cap). Plain data on every
/// platform; the Win32 bodies that use it are `cfg(windows)`.
pub(crate) struct NativeHost {
    /// The app window's `HWND` (`resumed` sets it beside `App::window`, headless included; tests set it). `None` with
    /// no window.
    pub(crate) app_hwnd: Option<u64>,
    /// Chords a host sent that the app claims (`ViewToHost::AppKey`), as egui events for the next frame
    /// (`drain_app_keys`).
    pub(crate) app_keys: Vec<egui::Event>,
    /// When `drain_app_keys` last replayed a key (replay, not receipt).
    pub(crate) last_replayed: Option<Instant>,
    /// The window that was in the foreground at the last `note_foreground`.
    #[allow(dead_code, reason = "read by the foreground watch (plan Task 8)")]
    pub(crate) last_foreground: u64,
    /// Whether the app window is the active one; true until a foreground change says otherwise.
    #[allow(dead_code, reason = "read by the foreground watch (plan Task 8)")]
    pub(crate) app_active: bool,
}

impl Default for NativeHost {
    fn default() -> Self {
        Self { app_hwnd: None, app_keys: Vec::new(), last_replayed: None, last_foreground: 0, app_active: true }
    }
}

impl NativeHost {
    /// The handle a host window is owned by: `None` headless, where the window is off-screen and unlifted.
    pub(crate) fn owner_hwnd(&self, headless: bool) -> Option<u64> {
        self.app_hwnd.filter(|_| !headless)
    }

    /// Moves the keys hosts sent into this frame's input. Only the foreground host sends chords, and the event loop
    /// runs no arm mid-frame, so by the next arm the frame that took these has run.
    pub(crate) fn drain_app_keys(&mut self, raw: &mut egui::RawInput) {
        if self.app_keys.is_empty() {
            return;
        }
        raw.events.append(&mut self.app_keys);
        self.last_replayed = Some(Instant::now());
    }
}

/// The egui event for a key a host sent (`ViewToHost::AppKey`); `None` for a modifier key, which no host sends.
pub(crate) fn app_key_event(key: KeyCode, modifiers: u8, pressed: bool, repeat: bool) -> Option<egui::Event> {
    let physical = egui_key(key)?;
    Some(egui::Event::Key {
        key: physical,
        physical_key: Some(physical),
        pressed,
        repeat,
        modifiers: egui_modifiers(modifiers),
    })
}

impl App {
    /// The tab whose host window is `hwnd` (`ViewToHost::Window`).
    #[allow(dead_code, reason = "read by the foreground watch (plan Task 8)")]
    pub(crate) fn tab_of_hwnd(&self, hwnd: u64) -> Option<NodeId> {
        self.nodes.iter().find(|(_, n)| n.as_tab().is_some_and(|t| t.tab.hwnd == Some(hwnd))).map(|(id, _)| *id)
    }
}

/// `window`'s `HWND` as a number; `None` off Windows or when it has none.
pub(crate) fn hwnd_of(window: &winit::window::Window) -> Option<u64> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as u64),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_owns_nothing_but_keeps_the_handle() {
        let host = NativeHost { app_hwnd: Some(0x1234), ..Default::default() };
        assert_eq!(host.owner_hwnd(false), Some(0x1234));
        assert_eq!(host.owner_hwnd(true), None);
        assert_eq!(host.app_hwnd, Some(0x1234));
        assert_eq!(NativeHost::default().owner_hwnd(false), None);
    }

    #[test]
    fn app_key_replays_into_the_next_frame() {
        use manifold_view_protocol::{modifiers::CONTROL, KeyCode};
        let mut app = App::default();
        let ctx = app.egui_ctx.clone();
        let event = app_key_event(KeyCode::KeyK, CONTROL, true, false).expect("K is a key");
        app.page_input.native.app_keys.push(event);
        let mut raw = egui::RawInput::default();
        assert!(app.page_input.native.last_replayed.is_none());
        app.page_input.native.drain_app_keys(&mut raw);
        assert!(app.page_input.native.app_keys.is_empty());
        assert!(app.page_input.native.last_replayed.is_some(), "replay, not receipt, stamps the time");
        assert!(app.menus.omni_popup.open.is_none());
        let mut output = ctx.run_ui(raw, |ui| app.handle_global_shortcuts(ui));
        output.textures_delta.clear();
        assert!(app.menus.omni_popup.open.is_some(), "Ctrl+K opened the quick switcher");
        // An empty drain stamps nothing and adds nothing.
        let before = app.page_input.native.last_replayed;
        let mut raw = egui::RawInput::default();
        app.page_input.native.drain_app_keys(&mut raw);
        assert!(raw.events.is_empty() && app.page_input.native.last_replayed == before);
    }

    #[test]
    fn a_modifier_key_is_no_app_key() {
        use manifold_view_protocol::KeyCode;
        assert!(app_key_event(KeyCode::ControlLeft, 0, true, false).is_none());
        let released = app_key_event(KeyCode::KeyK, 0, false, true).expect("key");
        assert!(matches!(released, egui::Event::Key { pressed: false, repeat: true, .. }));
    }
}
