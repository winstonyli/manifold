//! Whether the app holds the foreground (spec §3): `app_active`, true while the foreground window is one the app
//! owns (`app_owns`: the app, its hosts, registered or not, and its dialogs). A foreground hook (`install`) posts each
//! change as `UserEvent::Foreground` to `note_foreground`, and `frame_native` re-reads it each frame so a missed event
//! heals; both read it through `observe_foreground`, the one place that reacts. Only `frame_native`'s placing moves the
//! foreground to a host. Headless and off Windows, `app_active` is winit's `Focused` (`on_focused`).

use crate::App;
use std::sync::atomic::{AtomicBool, Ordering};

/// `app_active` as the app window's subclass proc reads it (it has no `&App`). Written by `set_active` only.
static APP_ACTIVE: AtomicBool = AtomicBool::new(true);

/// A foreground window as the hook or a read saw it: its handle and its root owner (`GA_ROOTOWNER`), read when the hook
/// runs, which is after the change: a window already gone by then reads a root owner of 0. Both 0 when there is none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Foreground {
    pub(crate) hwnd: u64,
    pub(crate) root_owner: u64,
}

/// Whether the app window `app` owns a window whose root owner is `root_owner`: the app itself and every window it
/// owns, a host before its `Window` message registers it included. The one test of "ours", for `app_active` and the
/// window-call thread's hand-over guard.
pub(crate) fn app_owns(root_owner: u64, app: u64) -> bool {
    root_owner == app
}

/// The new `app_active` when `foreground` changes it, else `None`: the foreground is ours when the app owns it
/// (`app_owns`); a null foreground (mid hand-over), or one gone before its owner was read, is no change.
pub(crate) fn foreground_edge(app: u64, was_active: bool, foreground: Foreground) -> Option<bool> {
    if foreground.hwnd == 0 || foreground.root_owner == 0 {
        return None;
    }
    let ours = app_owns(foreground.root_owner, app);
    (ours != was_active).then_some(ours)
}

/// The `wParam` the caption's `WM_NCACTIVATE` is answered with: active while a host holds the foreground, inactive
/// once another application does.
#[cfg_attr(not(windows), allow(dead_code, reason = "only the Windows caption subclass calls it"))]
pub(crate) fn nc_active(asked_active: bool, app_active: bool) -> bool {
    asked_active || app_active
}

impl App {
    fn set_active(&mut self, active: bool) {
        self.page_input.native.app_active = active;
        APP_ACTIVE.store(active, Ordering::Relaxed);
    }

    /// Reacts to the foreground window being `foreground`, from the hook's event or the per-frame read: the only writer of
    /// `last_foreground` and the only place a foreground change acts. On the edge to another application it runs
    /// `on_window_focus(false)`; on a host-to-app edge it settles the hand-over (`host_to_app_edge`); it always
    /// places the hosts (`place_native_on_edge`, which moves nothing to a host), so a background app, which draws no
    /// frames, parks its host. Headless it does nothing (`on_focused`).
    pub(crate) fn note_foreground(&mut self, foreground: Foreground) {
        if self.headless {
            return;
        }
        self.observe_foreground(foreground);
        self.place_native_on_edge();
    }

    /// `note_foreground`'s reading of the foreground, without the placing: `frame_native` places after it itself.
    fn observe_foreground(&mut self, foreground: Foreground) {
        let hwnd = foreground.hwnd;
        let before = self.page_input.native.last_foreground;
        if hwnd != 0 {
            self.page_input.native.last_foreground = hwnd;
        }
        if let Some(app) = self.page_input.native.app_hwnd {
            // `app_active` still says whether `before` was ours: every non-null foreground sets both.
            if hwnd == app && before != 0 && before != app && self.page_input.native.app_active {
                self.host_to_app_edge();
            }
            if let Some(active) = foreground_edge(app, self.page_input.native.app_active, foreground) {
                tracing::trace!(target: "foreground", label = format!("app_active {active} (foreground {hwnd:#x})").as_str());
                self.set_active(active);
                if active {
                    // winit's `Focused(true)` usually follows, but a hand-over from a host may not raise it.
                    self.wake_for_input();
                }
                if !active {
                    self.on_window_focus(false);
                    refresh_caption(app);
                }
            }
        }
    }

    /// The per-frame step: re-read the foreground and place, or just place headless.
    pub(crate) fn frame_native(&mut self) {
        if !self.headless {
            self.observe_foreground(foreground_window());
        }
        self.place_native();
    }

    /// winit's `Focused`: `app_active` itself headless and off Windows (the gate's private desktop has no
    /// foreground window); on Windows the foreground hook owns it.
    pub(crate) fn on_focused(&mut self, focused: bool) {
        if self.headless || !cfg!(windows) {
            self.set_active(focused);
            self.on_window_focus(focused);
        }
    }
}

/// The foreground window now, with its root owner; both 0 when there is none (or off Windows).
pub(crate) fn foreground_window() -> Foreground {
    #[cfg(windows)]
    {
        // SAFETY: a plain Win32 call with no arguments.
        foreground_of(unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as u64)
    }
    #[cfg(not(windows))]
    {
        Foreground::default()
    }
}

/// `hwnd` with its root owner (`GA_ROOTOWNER`); a window that has gone reads 0 for it.
#[cfg(windows)]
fn foreground_of(hwnd: u64) -> Foreground {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOTOWNER};
    // SAFETY: a plain Win32 call on a handle that may have gone (it then returns null, and `foreground_edge` reads that as
    // no change).
    let root_owner = if hwnd == 0 { 0 } else { unsafe { GetAncestor(hwnd as _, GA_ROOTOWNER) as u64 } };
    Foreground { hwnd, root_owner }
}

/// Redraws the app's caption after `app_active` fell: the system's `WM_NCACTIVATE(FALSE)` was answered active while it
/// still held (`nc_active`), and no other message comes.
fn refresh_caption(app: u64) {
    #[cfg(windows)]
    // SAFETY: a plain Win32 call to the app's own window from its UI thread.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(
            app as _,
            windows_sys::Win32::UI::WindowsAndMessaging::WM_NCACTIVATE,
            0,
            0,
        );
    }
    #[cfg(not(windows))]
    let _ = app;
}

#[cfg(windows)]
pub(crate) use hook::install;

/// Windows only: the foreground hook, the caption subclass and the DWM attribute, all on the UI thread.
#[cfg(windows)]
mod hook {
    use super::{app_owns, foreground_of, nc_active, Foreground, APP_ACTIVE};
    use crate::event_loop::UserEvent;
    use std::sync::{Mutex, OnceLock};
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Dwm::DwmSetWindowAttribute,
        UI::{
            Accessibility::SetWinEventHook,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::{
                GetClassNameW, GetWindowThreadProcessId, EVENT_SYSTEM_FOREGROUND, WINDOWPOS, WINEVENT_OUTOFCONTEXT,
                WM_NCACTIVATE, WM_WINDOWPOSCHANGED,
            },
        },
    };
    use winit::event_loop::EventLoopProxy;

    /// winit's proxy is `Send` but not `Sync` (as at `pacing.rs`'s wake), so the hook callback locks it.
    static PROXY: OnceLock<Mutex<EventLoopProxy<UserEvent>>> = OnceLock::new();

    /// `DWMWA_TRANSITIONS_FORCEDISABLED`: no minimize/restore animation, which would play over a lifted host.
    const TRANSITIONS_FORCEDISABLED: u32 = 3;
    const SUBCLASS_ID: usize = 1;

    /// The app window, for `describe` (set once by `install`).
    static APP: OnceLock<u64> = OnceLock::new();

    /// A foreground window for the `foreground` trace: handle, class, process and whether the app owns it.
    fn describe(foreground: Foreground) -> String {
        if foreground.hwnd == 0 {
            return "none".to_string();
        }
        let hwnd = foreground.hwnd as HWND;
        let mut name = [0u16; 64];
        let mut pid = 0u32;
        // SAFETY: plain Win32 calls on a window that may have gone (they then fail) and buffers that outlive them.
        let len = unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            GetClassNameW(hwnd, name.as_mut_ptr(), 64)
        };
        let class = String::from_utf16_lossy(&name[..len.max(0) as usize]);
        let owned = APP.get().is_some_and(|&app| app_owns(foreground.root_owner, app));
        format!("{:#x} class={class} pid={pid} app_owned={owned}", foreground.hwnd)
    }

    unsafe extern "system" fn on_foreground(
        _hook: *mut core::ffi::c_void,
        _event: u32,
        hwnd: HWND,
        _id_object: i32,
        _id_child: i32,
        _thread: u32,
        _time: u32,
    ) {
        // The root owner is read here, while the window exists: a host can be gone by the time the event loop runs.
        let foreground = foreground_of(hwnd as u64);
        if tracing::enabled!(target: "foreground", tracing::Level::TRACE) {
            tracing::trace!(target: "foreground", label = format!("hook {}", describe(foreground)).as_str());
        }
        if let Some(proxy) = PROXY.get().and_then(|p| p.lock().ok()) {
            let _ = proxy.send_event(UserEvent::Foreground(foreground));
        }
    }

    unsafe extern "system" fn caption_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        let wparam = if msg == WM_NCACTIVATE {
            let answer = nc_active(wparam != 0, APP_ACTIVE.load(std::sync::atomic::Ordering::Relaxed));
            let label = format!("WM_NCACTIVATE asked {} answered {answer}", wparam != 0);
            tracing::trace!(target: "caption", label = label.as_str());
            answer as WPARAM
        } else {
            wparam
        };
        if msg == WM_WINDOWPOSCHANGED && tracing::enabled!(target: "caption", tracing::Level::TRACE) {
            // SAFETY: the system's `WM_WINDOWPOSCHANGED` carries a `WINDOWPOS` that lives for the call.
            let pos = unsafe { &*(lparam as *const WINDOWPOS) };
            let label = format!("window at {},{} size {}x{} flags {:#x}", pos.x, pos.y, pos.cx, pos.cy, pos.flags);
            tracing::trace!(target: "caption", label = label.as_str());
        }
        // SAFETY: forwards the subclass proc's own arguments.
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    /// Installs the foreground hook (it lives as long as the process), the caption subclass and the DWM attribute on
    /// the app window `app`. Called once from `resumed` on the UI thread, when not headless.
    pub(crate) fn install(app: u64, proxy: EventLoopProxy<UserEvent>) {
        if PROXY.set(Mutex::new(proxy)).is_err() {
            return;
        }
        let _ = APP.set(app);
        let on = 1i32;
        // SAFETY: plain Win32 calls on the app's own window and a local that outlives the call; the hook and the
        // subclass procs are `extern "system"` fns that live for the whole process.
        unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                std::ptr::null_mut(),
                Some(on_foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            SetWindowSubclass(app as _, Some(caption_proc), SUBCLASS_ID, 0);
            DwmSetWindowAttribute(app as _, TRANSITIONS_FORCEDISABLED, (&raw const on).cast(), 4);
        }
    }
}
