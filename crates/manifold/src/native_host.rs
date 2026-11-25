//! What the app knows of its own window for the hosts it owns: the handle a WebView2 host window is created owned by
//! (`process_manager::spawn_tab`'s `owner_hwnd`), and the one `cursor_point` reads the pointer against.

/// Held by `PageInput`: input-forwarding state, not a field of `App` (at its field cap).
#[derive(Default)]
pub(crate) struct NativeHost {
    /// The app window's `HWND` (`resumed` sets it beside `App::window`, headless included; tests set it). `None` with
    /// no window.
    pub(crate) app_hwnd: Option<u64>,
}

impl NativeHost {
    /// The handle a host window is owned by: `None` headless, where the window is off-screen and unlifted.
    pub(crate) fn owner_hwnd(&self, headless: bool) -> Option<u64> {
        self.app_hwnd.filter(|_| !headless)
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
        let host = NativeHost { app_hwnd: Some(0x1234) };
        assert_eq!(host.owner_hwnd(false), Some(0x1234));
        assert_eq!(host.owner_hwnd(true), None);
        assert_eq!(host.app_hwnd, Some(0x1234));
        assert_eq!(NativeHost::default().owner_hwnd(false), None);
    }
}
