//! The window and input calls of `gate native` (`native.rs`): real input by `SendInput`, the foreground, a window's
//! rect and clip region. Every coordinate is physical px (the stage makes the process per-monitor aware first,
//! `per_monitor_aware`). Handles travel as `u64`, the form `EXPORTSTATE`'s `native` key carries them in.

use std::mem::{size_of, zeroed};
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, CreateRectRgn, DeleteObject, GetWindowRgn, RectInRegion};
use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
    MAPVK_VK_TO_VSC, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, VK_F24, VK_LCONTROL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
    SetCursorPos, SetForegroundWindow, ShowWindowAsync, SW_MINIMIZE, SW_RESTORE,
};

/// Left of a parked host window (`native_host::calls::PARK`); anything at or left of this is waiting, not placed.
pub(crate) const PARKED_BELOW: i32 = -30000;

fn hwnd(h: u64) -> HWND {
    h as usize as HWND
}

/// Makes this process per-monitor DPI aware, so every window rect and input coordinate is physical px. Once, before
/// any window or input call.
pub(crate) fn per_monitor_aware() {
    // SAFETY: plain call with a constant.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// The key event of virtual key `vk`, with its scan code (a page reads `e.code` from it).
fn send_key(vk: u16, up: bool) {
    // SAFETY: a plain call; `input` is a local that outlives it.
    unsafe {
        let scan = MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) as u16;
        let ki =
            KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 };
        let input = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } };
        SendInput(1, &input, size_of::<INPUT>() as i32);
    }
}

fn send_mouse(flags: u32) {
    // SAFETY: a plain call; `input` is a local that outlives it.
    unsafe {
        let mi = MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 };
        let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } };
        SendInput(1, &input, size_of::<INPUT>() as i32);
    }
}

/// The virtual key of a typed character: a lower-case letter or a digit, the keys the stage types.
fn vk_of(c: char) -> u16 {
    assert!(c.is_ascii_lowercase() || c.is_ascii_digit(), "the stage types letters and digits only: {c:?}");
    u16::from(c.to_ascii_uppercase() as u8)
}

pub(crate) fn key_down(vk: u16) {
    send_key(vk, false);
}

pub(crate) fn key_up(vk: u16) {
    send_key(vk, true);
}

/// The left Ctrl key, held with `key_down` and let go with `key_up`.
pub(crate) const CTRL: u16 = VK_LCONTROL;

pub(crate) fn tap_char(c: char) {
    key_down(vk_of(c));
    key_up(vk_of(c));
}

/// Types `text` (letters and digits) into the foreground window, one key after another.
pub(crate) fn type_text(text: &str) {
    text.chars().for_each(tap_char);
}

/// Ctrl+`c`, released again.
pub(crate) fn ctrl_chord(c: char) {
    key_down(CTRL);
    tap_char(c);
    key_up(CTRL);
}

/// A left click with the pointer at screen `(x, y)`.
pub(crate) fn click(x: i32, y: i32) {
    // SAFETY: a plain call.
    unsafe { SetCursorPos(x, y) };
    send_mouse(MOUSEEVENTF_LEFTDOWN);
    send_mouse(MOUSEEVENTF_LEFTUP);
}

/// A left click on the middle of window `h`; `None` when it has no rect.
pub(crate) fn click_window_centre(h: u64) -> Option<()> {
    let [l, t, r, b] = window_rect(h)?;
    click((l + r) / 2, (t + b) / 2);
    Some(())
}

pub(crate) fn foreground() -> u64 {
    // SAFETY: a plain call.
    unsafe { GetForegroundWindow() as usize as u64 }
}

/// Gives `h` the foreground. Windows lets the process that sent the last input do it, so an F24 tap (no key anyone
/// binds) comes first. False when it still is not the foreground a moment later.
pub(crate) fn take_foreground(h: u64) -> bool {
    key_down(VK_F24);
    key_up(VK_F24);
    // SAFETY: a plain call.
    unsafe { SetForegroundWindow(hwnd(h)) };
    within(Duration::from_secs(2), || foreground() == h)
}

/// Polls `cond` until it holds or `limit` passes; whether it held. For the stage's negative and short positive
/// windows (`Instance::poll`'s 250 ms step is too coarse for a 2 s bound).
pub(crate) fn within(limit: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        sleep(Duration::from_millis(20));
    }
}

/// `[left, top, right, bottom]` of the window, screen px.
pub(crate) fn window_rect(h: u64) -> Option<[i32; 4]> {
    // SAFETY: a plain call into a local.
    unsafe {
        let mut r: RECT = zeroed();
        (GetWindowRect(hwnd(h), &mut r) != 0).then_some([r.left, r.top, r.right, r.bottom])
    }
}

/// The window's client area on screen, `[left, top, right, bottom]` px.
pub(crate) fn client_rect_on_screen(h: u64) -> Option<[i32; 4]> {
    // SAFETY: plain calls into locals.
    unsafe {
        let mut r: RECT = zeroed();
        let mut origin = POINT { x: 0, y: 0 };
        if GetClientRect(hwnd(h), &mut r) == 0 || ClientToScreen(hwnd(h), &mut origin) == 0 {
            return None;
        }
        Some([origin.x, origin.y, origin.x + r.right, origin.y + r.bottom])
    }
}

pub(crate) fn is_window(h: u64) -> bool {
    // SAFETY: a plain call.
    unsafe { IsWindow(hwnd(h)) != 0 }
}

pub(crate) fn is_visible(h: u64) -> bool {
    // SAFETY: a plain call.
    unsafe { IsWindowVisible(hwnd(h)) != 0 }
}

pub(crate) fn is_iconic(h: u64) -> bool {
    // SAFETY: a plain call.
    unsafe { IsIconic(hwnd(h)) != 0 }
}

/// Minimizes `h`. Posted to its thread, so a window that cannot answer does not block the stage.
pub(crate) fn minimize(h: u64) {
    // SAFETY: a plain call.
    unsafe { ShowWindowAsync(hwnd(h), SW_MINIMIZE) };
}

pub(crate) fn restore(h: u64) {
    // SAFETY: a plain call.
    unsafe { ShowWindowAsync(hwnd(h), SW_RESTORE) };
}

/// The id of the process that owns `h`.
pub(crate) fn pid_of(h: u64) -> Option<u32> {
    let mut pid = 0u32;
    // SAFETY: a plain call into a local.
    unsafe { GetWindowThreadProcessId(hwnd(h), &mut pid) };
    (pid != 0).then_some(pid)
}

/// Force-kills process `pid`.
pub(crate) fn kill(pid: u32) {
    // SAFETY: plain calls; the handle is closed before returning.
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !handle.is_null() {
            TerminateProcess(handle, 1);
            CloseHandle(handle);
        }
    }
}

/// Whether any part of `rect` (`[left, top, right, bottom]`, relative to the window's top-left) is in the window's
/// real region (`GetWindowRgn`; a window with none is one rectangle). `None` when the window has gone.
pub(crate) fn rect_in_window_region(h: u64, rect: [i32; 4]) -> Option<bool> {
    let [width, height] = window_rect(h).map(|[l, t, r, b]| [r - l, b - t])?;
    // SAFETY: plain calls; the region is deleted before returning.
    unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        if GetWindowRgn(hwnd(h), region) == 0 {
            // No region set: the whole window shows.
            DeleteObject(region as _);
            let whole = CreateRectRgn(0, 0, width, height);
            let hit = RectInRegion(whole, &RECT { left: rect[0], top: rect[1], right: rect[2], bottom: rect[3] });
            DeleteObject(whole as _);
            return Some(hit != 0);
        }
        let hit = RectInRegion(region, &RECT { left: rect[0], top: rect[1], right: rect[2], bottom: rect[3] });
        DeleteObject(region as _);
        Some(hit != 0)
    }
}

/// A popup's rect (points, in the app's client area) as the host window sees it: times the page scale, minus the
/// pane origin (px), the left and top rounded down and the right and bottom up so the whole popup is covered.
pub(crate) fn popup_in_host_px(rect_points: [f64; 4], ppp: f64, origin_px: [i32; 2]) -> [i32; 4] {
    let [l, t, r, b] = rect_points.map(|v| v * ppp);
    [
        l.floor() as i32 - origin_px[0],
        t.floor() as i32 - origin_px[1],
        r.ceil() as i32 - origin_px[0],
        b.ceil() as i32 - origin_px[1],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_popup_maps_into_the_hosts_pixels() {
        assert_eq!(popup_in_host_px([10.0, 20.5, 30.2, 40.0], 1.5, [5, 6]), [10, 24, 41, 54]);
    }

    #[test]
    fn typed_characters_map_to_virtual_keys() {
        assert_eq!((vk_of('a'), vk_of('z'), vk_of('7')), (0x41, 0x5A, 0x37));
    }

    #[test]
    fn within_returns_at_once_when_the_condition_holds_and_gives_up_otherwise() {
        assert!(within(Duration::ZERO, || true));
        assert!(!within(Duration::from_millis(30), || false));
    }
}
