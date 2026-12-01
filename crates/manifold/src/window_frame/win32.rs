//! Windows: the app window's frame subclass. It answers `WM_NCHITTEST` from the shared `hit`, so the system drags,
//! resizes, snaps and shows the snap-layouts flyout on the undecorated window, and it drives the maximize button's
//! non-client hover and click, which egui never sees. Also turns the minimize/restore animation off. See the custom
//! decorations spec, "The hit test", "The caption buttons" and "The border". It also keeps a click on a lifted page
//! from activating the app (`WM_MOUSEACTIVATE`, `native_host::click_stays_with_host`), and notes every non-client
//! press for egui as a click outside (`window_frame::note_frame_press`), so a press on the frame closes open menus.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use egui::{pos2, vec2};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::{
        Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE},
        Gdi::{InvalidateRect, ScreenToClient},
    },
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT},
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::{
            GetClientRect, IsZoomed, PostMessageW, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT,
            HTMAXBUTTON, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, MA_NOACTIVATE, SC_MAXIMIZE, SC_RESTORE,
            WM_MOUSEACTIVATE, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMBUTTONDBLCLK,
            WM_NCMBUTTONDOWN, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, WM_NCRBUTTONDBLCLK, WM_NCRBUTTONDOWN, WM_SYSCOMMAND,
        },
    },
};
use winit::window::ResizeDirection;

use super::{hit, interactive, note_frame_press, take_press, Hit};

/// `DWMWA_TRANSITIONS_FORCEDISABLED`: no minimize/restore animation, which would play over a lifted host.
const TRANSITIONS_FORCEDISABLED: u32 = 3;
const SUBCLASS_ID: usize = 1;

/// The pointer is over the maximize button (non-client), for `caption_buttons`' hover fill.
static MAX_HOVERED: AtomicBool = AtomicBool::new(false);
/// A press landed on the maximize button and has not been released or left yet.
static MAX_PRESSED: AtomicBool = AtomicBool::new(false);
/// The screen point of the last `WM_NCHITTEST`, packed (`x` high, `y` low), for `WM_MOUSEACTIVATE`: the system hit-tests
/// a click at its own point just before asking whether it activates, while the cursor may have moved on since (the
/// gate's injected click puts it back at once, so `GetCursorPos` reads the old place).
static LAST_HIT: AtomicU64 = AtomicU64::new(0);
/// Windows accepted `install`'s `DWMWA_BORDER_COLOR` = `DWMWA_COLOR_NONE` (false before `install`, and on Windows 10,
/// which lacks the attribute).
static BORDER_NONE: AtomicBool = AtomicBool::new(false);

/// Whether the app window's DWM border was removed, for `EXPORTSTATE`'s `native.border_none` (the attribute can't be
/// read back, so the set call's result stands in for it).
pub(crate) fn border_none() -> bool {
    BORDER_NONE.load(Ordering::Relaxed)
}

/// Whether the pointer is over the maximize button, as the frame subclass last saw it.
pub(crate) fn max_hovered() -> bool {
    MAX_HOVERED.load(Ordering::Relaxed)
}

/// The `WM_NCHITTEST` answer for `hit`.
pub(super) fn hit_code(hit: Hit) -> u32 {
    match hit {
        Hit::Client => HTCLIENT,
        Hit::Caption => HTCAPTION,
        Hit::Maximize => HTMAXBUTTON,
        Hit::Edge(ResizeDirection::North) => HTTOP,
        Hit::Edge(ResizeDirection::South) => HTBOTTOM,
        Hit::Edge(ResizeDirection::West) => HTLEFT,
        Hit::Edge(ResizeDirection::East) => HTRIGHT,
        Hit::Edge(ResizeDirection::NorthWest) => HTTOPLEFT,
        Hit::Edge(ResizeDirection::NorthEast) => HTTOPRIGHT,
        Hit::Edge(ResizeDirection::SouthWest) => HTBOTTOMLEFT,
        Hit::Edge(ResizeDirection::SouthEast) => HTBOTTOMRIGHT,
    }
}

/// The screen point of a mouse message's `lParam`: 16-bit signed halves, so monitors left of or above the primary work.
fn screen_point(lparam: LPARAM) -> POINT {
    POINT { x: (lparam & 0xffff) as i16 as i32, y: ((lparam >> 16) & 0xffff) as i16 as i32 }
}

fn set_hovered(hwnd: HWND, hovered: bool) {
    if MAX_HOVERED.swap(hovered, Ordering::Relaxed) == hovered {
        return;
    }
    if hovered {
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_NONCLIENT | TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        // SAFETY: a plain Win32 call on the subclassed window with a local that outlives the call.
        unsafe { TrackMouseEvent(&mut track) };
    }
    // SAFETY: a plain Win32 call on the subclassed window; winit raises `RedrawRequested` from the resulting
    // `WM_PAINT`.
    unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
}

unsafe extern "system" fn frame_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    // Every non-client press is one the frame took (egui never sees it): noted before the system's move or size loop
    // starts, and a repaint asked for, so the next frame dismisses open menus (`window_frame::outside_click`).
    let nc_press = matches!(
        msg,
        WM_NCLBUTTONDOWN
            | WM_NCLBUTTONDBLCLK
            | WM_NCRBUTTONDOWN
            | WM_NCRBUTTONDBLCLK
            | WM_NCMBUTTONDOWN
            | WM_NCMBUTTONDBLCLK
    );
    if nc_press {
        note_frame_press();
        // SAFETY: a plain Win32 call on the subclassed window; winit raises `RedrawRequested` from its `WM_PAINT`.
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
    }
    match msg {
        WM_NCHITTEST => {
            let mut point = screen_point(lparam);
            LAST_HIT.store(((point.x as u32 as u64) << 32) | point.y as u32 as u64, Ordering::Relaxed);
            let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            // SAFETY: plain Win32 calls on the subclassed window with locals that outlive them.
            let (scale, maximized) = unsafe {
                ScreenToClient(hwnd, &mut point);
                GetClientRect(hwnd, &mut client);
                (GetDpiForWindow(hwnd) as f32 / 96.0, IsZoomed(hwnd) != 0)
            };
            let size = vec2((client.right - client.left) as f32, (client.bottom - client.top) as f32);
            let point = pos2(point.x as f32, point.y as f32);
            hit_code(hit(size, scale, maximized, &interactive(), point)) as LRESULT
        }
        WM_NCMOUSEMOVE => {
            set_hovered(hwnd, wparam == HTMAXBUTTON as WPARAM);
            // SAFETY: forwards the subclass proc's own arguments.
            unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
        }
        WM_NCMOUSELEAVE => {
            MAX_PRESSED.store(false, Ordering::Relaxed);
            set_hovered(hwnd, false);
            // SAFETY: forwards the subclass proc's own arguments.
            unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wparam == HTMAXBUTTON as WPARAM => {
            // Swallowed, so the system draws no classic button; the release below is the click. A fast second click
            // arrives as a double click, which must press too.
            MAX_PRESSED.store(true, Ordering::Relaxed);
            0
        }
        WM_NCLBUTTONUP => {
            let over_max = wparam == HTMAXBUTTON as WPARAM;
            if take_press(&MAX_PRESSED, over_max) {
                // SAFETY: plain Win32 calls on the subclassed window; the command is posted, not sent, so the
                // maximize runs after this message returns.
                unsafe {
                    let command = if IsZoomed(hwnd) != 0 { SC_RESTORE } else { SC_MAXIMIZE };
                    PostMessageW(hwnd, WM_SYSCOMMAND, command as WPARAM, 0);
                }
            }
            if over_max {
                return 0;
            }
            // SAFETY: forwards the subclass proc's own arguments.
            unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEACTIVATE => {
            let hit = LAST_HIT.load(Ordering::Relaxed);
            let point = ((hit >> 32) as u32 as i32, hit as u32 as i32);
            let stays = crate::native_host::click_stays_with_host(hwnd as u64, point);
            tracing::trace!(target: "foreground", label = format!("mouse activate at {point:?} stays {stays}").as_str());
            if stays {
                return MA_NOACTIVATE as LRESULT;
            }
            // SAFETY: forwards the subclass proc's own arguments.
            unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
        }
        // SAFETY: forwards the subclass proc's own arguments.
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

/// Installs the frame subclass and the DWM attributes on the app window `app`: no minimize/restore animation, and no
/// DWM border (a 1 px accent line that follows the system's stale active state; the shadow alone outlines the
/// window). Called once from `resumed` on the UI thread, when not headless, before the window is first shown.
pub(crate) fn install(app: u64) {
    let on = 1i32;
    let none = DWMWA_COLOR_NONE;
    // SAFETY: plain Win32 calls on the app's own window and locals that outlive the calls; the subclass proc is an
    // `extern "system"` fn that lives for the whole process.
    unsafe {
        if SetWindowSubclass(app as _, Some(frame_proc), SUBCLASS_ID, 0) == 0 {
            eprintln!("the window frame subclass was not installed; the window keeps the system caption");
        }
        DwmSetWindowAttribute(app as _, TRANSITIONS_FORCEDISABLED, (&raw const on).cast(), 4);
        let border = DwmSetWindowAttribute(app as _, DWMWA_BORDER_COLOR as u32, (&raw const none).cast(), 4);
        BORDER_NONE.store(border >= 0, Ordering::Relaxed);
    }
}
