//! The host window: the `HWND` WebView2's Composition visual tree is anchored to, in its final form.
//!
//! Nothing renders into this window's own client area: WebView2 is hosted via
//! `ICoreWebView2CompositionController` against a `Windows.UI.Composition` visual (`composition.rs`), and frames are
//! captured from that visual (`capture.rs`). Composition hosting still needs a real top-level `HWND`
//! (`CreateDesktopWindowTarget` takes one, and `CreateCoreWebView2CompositionController` takes one as its parent).
//!
//! A truly invisible window (`WS_VISIBLE` never set) is a trap for GPU-composited content: DWM permanently treats its
//! swapchain as occluded and never renders a frame (see `manifold`'s `resumed()` doc comment). So the window is shown
//! (`SW_SHOWNOACTIVATE`), `WS_EX_LAYERED | WS_EX_TRANSPARENT` (click-through, alpha 255), `WS_EX_NOACTIVATE` and
//! `WS_EX_NOREDIRECTIONBITMAP` (what the page has not painted yet is see-through, so the app's own copy of the page
//! shows there; without it Windows shows black), created at (-32000, -32000), and owned by the app's window when there
//! is one: an owned popup has no taskbar button (spike 1) and is lifted and hidden with its owner. The window procedure
//! gives it its behaviour: the control takes logical focus when the window gets the OS focus, each move is passed on to
//! the control (`NotifyParentWindowPositionChanged`, which places IME candidates and dialogs against the window's real
//! screen position, not where it was created), DPI changes are not applied (the app sizes the host), and close requests
//! go to the owner, so no key or menu closes only the host.

use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Controller, COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC,
};
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetAncestor, GetForegroundWindow, GetWindowLongPtrW, PostMessageW, RegisterClassW,
    SetForegroundWindow, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, CS_HREDRAW,
    CS_VREDRAW, GA_ROOTOWNER, GWLP_USERDATA, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_SHOWNOACTIVATE,
    WM_CLOSE, WM_DPICHANGED, WM_MOVE, WM_MOVING, WM_SETFOCUS, WM_SYSCOMMAND, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TRANSPARENT, WS_POPUP,
};

/// The window class, registered from `HOST_WINDOW_CLASS` (which the app's watchdog matches) as a runtime wide string
/// (`w!` needs a literal).
fn class_name() -> windows::core::HSTRING {
    windows::core::HSTRING::from(manifold_view_protocol::host_env::HOST_WINDOW_CLASS)
}

/// What the window procedure does with a message (`wndproc_action`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WndAction {
    /// Give the control logical focus (`WM_SETFOCUS`).
    MoveFocus,
    /// Tell the control the window moved, then `DefWindowProc` (`WM_MOVE`, `WM_MOVING`).
    NotifyMoved,
    /// Handled, result 0, nothing else happens.
    Swallow,
    /// Hand the message to the owner, after making it the foreground when this window is.
    PostToOwner,
    /// `DefWindowProc`.
    Default,
}

/// The routing table, apart from the Win32 calls so a test can read it.
pub(crate) fn wndproc_action(msg: u32, has_owner: bool) -> WndAction {
    match msg {
        WM_SETFOCUS => WndAction::MoveFocus,
        WM_MOVE | WM_MOVING => WndAction::NotifyMoved,
        WM_DPICHANGED => WndAction::Swallow,
        WM_CLOSE | WM_SYSCOMMAND if has_owner => WndAction::PostToOwner,
        WM_CLOSE | WM_SYSCOMMAND => WndAction::Swallow,
        _ => WndAction::Default,
    }
}

/// What the window procedure needs, kept in `GWLP_USERDATA` for the process's life (`install`).
pub(crate) struct WindowState {
    pub controller: ICoreWebView2Controller,
    pub owner: Option<HWND>,
}

/// Stores `state` in the window; until then (null) every message takes `DefWindowProc`.
pub(crate) fn install(hwnd: HWND, state: Box<WindowState>) {
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        // SAFETY: only `install` writes it, with a leaked `Box<WindowState>`; this window never outlives the process.
        let Some(state) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowState).as_ref() else {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        };
        match wndproc_action(msg, state.owner.is_some()) {
            WndAction::MoveFocus => {
                let _ = state.controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                LRESULT(0)
            }
            WndAction::NotifyMoved => {
                let _ = state.controller.NotifyParentWindowPositionChanged();
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WndAction::Swallow => LRESULT(0),
            WndAction::PostToOwner => {
                if let Some(owner) = state.owner {
                    // Else Alt+Space opens no window menu on a background owner (spike S2, a1).
                    if GetForegroundWindow() == hwnd {
                        let _ = SetForegroundWindow(owner);
                    }
                    let _ = PostMessageW(Some(owner), msg, wparam, lparam);
                }
                LRESULT(0)
            }
            WndAction::Default => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// Whether a `ForegroundToApp` that arrives now may take the foreground back for the app: only while the foreground
/// window's root owner (`root_owner`) is the app window (`owner`, spec §3), the app's own `app_owns` rule. That covers
/// this host window, any popup, dialog or menu it owns, and the app window itself (a no-op hand-back), so a late
/// message never steals from another application. With no foreground window the root owner is 0: the user may be
/// switching to another application, so it is left alone. Both are `HWND`s as numbers.
pub(crate) fn may_return_foreground(root_owner: isize, owner: isize) -> bool {
    root_owner != 0 && root_owner == owner
}

/// Hands the foreground to `owner` (the app window) when the foreground window's root owner is `owner`: the one path
/// for `ForegroundToApp` and for the Windows key taken in the host.
pub(crate) fn return_foreground(owner: HWND) {
    let root_owner = unsafe {
        let foreground = GetForegroundWindow();
        if foreground.0.is_null() {
            0
        } else {
            GetAncestor(foreground, GA_ROOTOWNER).0 as isize
        }
    };
    if may_return_foreground(root_owner, owner.0 as isize) {
        let _ = unsafe { SetForegroundWindow(owner) };
    }
}

/// Creates the host window (see the module doc), owned by `owner` when given.
pub fn create_host_window(owner: Option<HWND>) -> Result<HWND> {
    unsafe {
        let instance = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)?;
        let class_name = class_name();
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hbrBackground: HBRUSH::default(),
            ..Default::default()
        };
        // A stale registration from a prior process is fine to ignore: RegisterClassW can race with itself across
        // rapid respawns of the same binary if the OS hasn't fully unregistered the class yet.
        let _ = RegisterClassW(&class);

        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP,
            PCWSTR(class_name.as_ptr()),
            w!("manifold-webview2-host"),
            WS_POPUP,
            -32000,
            -32000,
            1024,
            768,
            owner,
            None,
            Some(instance.into()),
            None,
        )?;
        // A layered window paints nothing until it has its attributes.
        SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Ok(hwnd)
    }
}

/// Resizes the host window to match the requested content size.
///
/// Capture no longer depends on this (it reads the Composition visual, which `composition::resize_root_visual` sizes
/// directly), but WebView2 still lays out against its parent window: leaving the window at its original fixed size
/// while `SetBounds` grew past it is a mismatch with no upside, so the window tracks `HostToView::Resize` too.
pub fn resize(hwnd: HWND, width: u32, height: u32) {
    unsafe {
        let _ = SetWindowPos(hwnd, None, 0, 0, width as i32, height as i32, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_window_is_see_through_where_nothing_is_painted() {
        use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, GWL_EXSTYLE};
        let hwnd = create_host_window(None).unwrap();
        // SAFETY: plain calls on the window this test has just made.
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        unsafe { DestroyWindow(hwnd) }.unwrap();
        assert_ne!(style & WS_EX_NOREDIRECTIONBITMAP.0 as isize, 0, "{style:#x}");
    }

    #[test]
    fn wndproc_routes_focus_moves_dpi_and_close() {
        for has_owner in [false, true] {
            assert_eq!(wndproc_action(WM_SETFOCUS, has_owner), WndAction::MoveFocus);
            assert_eq!(wndproc_action(WM_DPICHANGED, has_owner), WndAction::Swallow);
            assert_eq!(wndproc_action(WM_MOVE, has_owner), WndAction::NotifyMoved);
            assert_eq!(wndproc_action(WM_MOVING, has_owner), WndAction::NotifyMoved);
            let close = if has_owner { WndAction::PostToOwner } else { WndAction::Swallow };
            assert_eq!(wndproc_action(WM_CLOSE, has_owner), close);
            assert_eq!(wndproc_action(WM_SYSCOMMAND, has_owner), close);
            assert_eq!(
                wndproc_action(windows::Win32::UI::WindowsAndMessaging::WM_PAINT, has_owner),
                WndAction::Default
            );
        }
    }

    #[test]
    fn late_foreground_to_app_does_nothing_when_another_app_is_in_front() {
        let (app, other) = (0x10, 0x20);
        // The host window and a popup it owns both have the app as their root owner.
        assert!(may_return_foreground(app, app), "the host or a window it owns is in front: hand the keyboard back");
        assert!(
            !may_return_foreground(0, app),
            "nothing is in front: the user may be switching to another application"
        );
        assert!(!may_return_foreground(other, app), "another application is in front: leave it be");
        assert!(!may_return_foreground(0, 0), "no app window and no foreground never matches");
    }
}
