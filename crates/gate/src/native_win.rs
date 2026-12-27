//! The gate's window calls (`gate native`, `gate frame`): real input by `SendInput`, the foreground, a window's
//! rect and clip region, and the frame's messages (`nc_hit_test`, `post_nc_button`). Every coordinate is physical px
//! (the stage makes the process per-monitor aware first, `per_monitor_aware`). Handles travel as `u64`, the form
//! `EXPORTSTATE`'s `native` key carries them in. An input call that Windows does not take returns an error, so a case
//! stops instead of typing into the user's desktop.

use std::io;
use std::mem::{size_of, zeroed};
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, CreateRectRgn, DeleteDC, DeleteObject, GetDC,
    GetDIBits, GetMonitorInfoW, GetRegionData, GetRgnBox, GetWindowRgn, MonitorFromWindow, PtInRegion, RectInRegion,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT, DIB_RGB_COLORS, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, RGNDATAHEADER, SRCCOPY,
};
use windows_sys::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::Ime::ImmGetDefaultIMEWnd;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, VK_ESCAPE, VK_F24,
    VK_LCONTROL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetAncestor, GetClassNameW, GetClientRect, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo,
    GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
    PostMessageW, SendMessageTimeoutW, SetCursorPos, SetForegroundWindow, ShowWindowAsync, WindowFromPoint, GA_ROOT,
    GUITHREADINFO, SMTO_ABORTIFHUNG, SW_MINIMIZE, SW_RESTORE, WM_IME_CONTROL, WM_NCHITTEST,
};

/// Left of a parked host window (`native_host::calls::PARK`); anything at or left of this is waiting, not placed.
pub(crate) const PARKED_BELOW: i32 = -30000;

fn hwnd(h: u64) -> HWND {
    h as usize as HWND
}

/// Makes this process per-monitor (v2) DPI aware, so every window rect and input coordinate is physical px. Once,
/// before any window or input call. A refused call is fine only when the process already is.
pub(crate) fn per_monitor_aware() -> io::Result<()> {
    // SAFETY: plain calls with constants.
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) != 0 {
            return Ok(());
        }
        let already =
            AreDpiAwarenessContextsEqual(GetThreadDpiAwarenessContext(), DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
                != 0;
        if already {
            Ok(())
        } else {
            Err(io::Error::other("the process is not per-monitor DPI aware (v2): window and input px would differ"))
        }
    }
}

/// Sends one input and fails when Windows took none of it (another desktop, an elevated foreground window).
fn send(input: &INPUT) -> io::Result<()> {
    // SAFETY: a plain call; `input` outlives it.
    let sent = unsafe { SendInput(1, input, size_of::<INPUT>() as i32) };
    if sent == 1 {
        Ok(())
    } else {
        Err(io::Error::other(format!("SendInput took {sent} of 1 events (blocked input)")))
    }
}

/// The key event of virtual key `vk`, with its scan code (a page reads `e.code` from it).
fn send_key(vk: u16, up: bool) -> io::Result<()> {
    // SAFETY: a plain call.
    let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16;
    let flags = if up { KEYEVENTF_KEYUP } else { 0 };
    let ki = KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    send(&INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } })
}

fn send_mouse(flags: u32) -> io::Result<()> {
    let mi = MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    send(&INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } })
}

/// The virtual key of a typed character: a lower-case letter or a digit, the keys the stage types.
fn vk_of(c: char) -> u16 {
    assert!(c.is_ascii_lowercase() || c.is_ascii_digit(), "the stage types letters and digits only: {c:?}");
    u16::from(c.to_ascii_uppercase() as u8)
}

/// A key held down: its key-up is sent by `release` or, on any other way out of the case, by the drop.
pub(crate) struct Held {
    vk: u16,
    down: bool,
}

impl Held {
    pub(crate) fn press(vk: u16) -> io::Result<Held> {
        send_key(vk, false)?;
        Ok(Held { vk, down: true })
    }

    pub(crate) fn release(&mut self) -> io::Result<()> {
        if self.down {
            self.down = false;
            send_key(self.vk, true)?;
        }
        Ok(())
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

/// The left Ctrl key.
pub(crate) const CTRL: u16 = VK_LCONTROL;
pub(crate) const ESCAPE: u16 = VK_ESCAPE;

/// A tap of virtual key `vk`.
pub(crate) fn tap(vk: u16) -> io::Result<()> {
    send_key(vk, false)?;
    send_key(vk, true)
}

pub(crate) fn tap_char(c: char) -> io::Result<()> {
    tap(vk_of(c))
}

/// Types `text` (letters and digits) into the foreground window, one key after another.
pub(crate) fn type_text(text: &str) -> io::Result<()> {
    text.chars().try_for_each(tap_char)
}

/// Ctrl+`c`; the Ctrl is let go again on every way out.
pub(crate) fn ctrl_chord(c: char) -> io::Result<()> {
    let mut ctrl = Held::press(CTRL)?;
    tap_char(c)?;
    ctrl.release()
}

/// The top-level window under screen `(x, y)` (0 for none).
pub(crate) fn root_at(x: i32, y: i32) -> u64 {
    // SAFETY: plain calls.
    unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) as usize as u64 }
}

/// The work area `[left, top, right, bottom]` of the monitor nearest window `h`, screen px.
pub(crate) fn work_area_of(h: u64) -> Option<[i32; 4]> {
    // SAFETY: plain calls into a local whose `cbSize` is set as the API needs.
    unsafe {
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        let monitor = MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST);
        (GetMonitorInfoW(monitor, &mut info) != 0).then(|| {
            let r = info.rcWork;
            [r.left, r.top, r.right, r.bottom]
        })
    }
}

/// An error unless the top-level window under screen `(x, y)` is `expect_root`: pointer input goes only to our own
/// windows, never the user's.
fn root_is(x: i32, y: i32, expect_root: u64) -> io::Result<()> {
    let under = root_at(x, y);
    if expect_root == 0 || under != expect_root {
        return Err(io::Error::other(format!("window {under:#x} is at ({x}, {y}), not {expect_root:#x}: no input")));
    }
    Ok(())
}

/// The pointer's place when saved, put back on drop (a case that moves the pointer leaves it where the user had it).
pub(crate) struct PointerBack(Option<POINT>);

impl PointerBack {
    pub(crate) fn save() -> PointerBack {
        let mut at = POINT { x: 0, y: 0 };
        // SAFETY: a plain call into a local.
        PointerBack((unsafe { GetCursorPos(&mut at) } != 0).then_some(at))
    }
}

impl Drop for PointerBack {
    fn drop(&mut self) {
        if let Some(at) = self.0 {
            // SAFETY: a plain call.
            unsafe { SetCursorPos(at.x, at.y) };
        }
    }
}

/// Moves the pointer to screen `(x, y)` (no click); an error when Windows refuses.
pub(crate) fn pointer_to(x: i32, y: i32) -> io::Result<()> {
    // SAFETY: a plain call.
    if unsafe { SetCursorPos(x, y) } == 0 {
        return Err(io::Error::other("SetCursorPos refused"));
    }
    Ok(())
}

/// `pointer_to`, only when the top-level window under `(x, y)` is `expect_root`.
pub(crate) fn pointer_onto(x: i32, y: i32, expect_root: u64) -> io::Result<()> {
    root_is(x, y, expect_root)?;
    pointer_to(x, y)
}

/// The left button held down: its release is sent by `release` or, on any other way out, by the drop.
pub(crate) struct LeftDown(bool);

impl LeftDown {
    pub(crate) fn release(&mut self) -> io::Result<()> {
        if self.0 {
            self.0 = false;
            send_mouse(MOUSEEVENTF_LEFTUP)?;
        }
        Ok(())
    }
}

impl Drop for LeftDown {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

/// Moves the pointer to `(x, y)` and presses the left button, only when the top-level window under that point is
/// `expect_root`. The release is owed from the moment the press is tried (a refused press sends a harmless release).
pub(crate) fn left_down(x: i32, y: i32, expect_root: u64) -> io::Result<LeftDown> {
    pointer_onto(x, y, expect_root)?;
    let down = LeftDown(true);
    send_mouse(MOUSEEVENTF_LEFTDOWN)?;
    Ok(down)
}

/// A left click with the pointer at screen `(x, y)`, sent only when the top-level window under that point is
/// `expect_root` (else an error and no click); the pointer goes back where the user had it. The left-up is sent even
/// when the left-down was refused, so the button is never left held.
pub(crate) fn click(x: i32, y: i32, expect_root: u64) -> io::Result<()> {
    root_is(x, y, expect_root)?;
    let mut before = POINT { x: 0, y: 0 };
    // SAFETY: plain calls into a local.
    let (had, moved) = unsafe { (GetCursorPos(&mut before) != 0, SetCursorPos(x, y) != 0) };
    let result = if moved {
        let down = send_mouse(MOUSEEVENTF_LEFTDOWN);
        let up = send_mouse(MOUSEEVENTF_LEFTUP);
        down.and(up)
    } else {
        Err(io::Error::other("SetCursorPos refused"))
    };
    if had {
        // SAFETY: a plain call.
        unsafe { SetCursorPos(before.x, before.y) };
    }
    result
}

/// A left click on the middle of window `h`, which must be shown (not hidden, not parked), with `root` the top-level
/// window under that point. A lifted host is click-through (`WS_EX_TRANSPARENT`, the spec's "Pointer (b1)"), so for
/// a click on the page `root` is the app, which forwards the press.
pub(crate) fn click_window_centre(h: u64, root: u64) -> io::Result<()> {
    let [l, t, r, b] = window_rect(h).ok_or_else(|| io::Error::other("the window has no rect"))?;
    if !is_visible(h) || l <= PARKED_BELOW {
        return Err(io::Error::other(format!("window {h:#x} is hidden or parked at ({l}, {t}): no click")));
    }
    click((l + r) / 2, (t + b) / 2, root)
}

pub(crate) fn foreground() -> u64 {
    // SAFETY: a plain call.
    unsafe { GetForegroundWindow() as usize as u64 }
}

/// Whether `h` is the foreground window; no window (0, as when the foreground is in transit) is never a match.
pub(crate) fn is_foreground(h: u64) -> bool {
    h != 0 && foreground() == h
}

/// Gives `h` the foreground. Windows lets the process that sent the last input do it, so an F24 tap (no key anyone
/// binds) comes first. False when it still is not the foreground a moment later.
pub(crate) fn take_foreground(h: u64) -> io::Result<bool> {
    tap(VK_F24)?;
    // SAFETY: a plain call.
    unsafe { SetForegroundWindow(hwnd(h)) };
    Ok(within(Duration::from_secs(2), || is_foreground(h)))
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

/// Whether `h` is maximized (`IsZoomed`).
pub(crate) fn is_zoomed(h: u64) -> bool {
    // SAFETY: a plain call.
    unsafe { IsZoomed(hwnd(h)) != 0 }
}

/// The visible top-level windows, in z-order.
pub(crate) fn visible_top_levels() -> Vec<u64> {
    unsafe extern "system" fn each(h: HWND, found: isize) -> i32 {
        // SAFETY: `found` is the address of the `Vec` below, alive for the whole `EnumWindows` call.
        let found = unsafe { &mut *(found as *mut Vec<u64>) };
        if unsafe { IsWindowVisible(h) } != 0 {
            found.push(h as usize as u64);
        }
        1
    }
    let mut found: Vec<u64> = Vec::new();
    // SAFETY: the callback only pushes into `found`, which outlives the call.
    unsafe { EnumWindows(Some(each), &mut found as *mut Vec<u64> as isize) };
    found
}

/// The window's class name (empty when the window has gone).
pub(crate) fn class_name(h: u64) -> String {
    let mut name = [0u16; 256];
    // SAFETY: a plain call into a local buffer of the length given.
    let len = unsafe { GetClassNameW(hwnd(h), name.as_mut_ptr(), name.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&name[..len])
}

/// A screen point as a mouse message's `lParam`: 16-bit signed halves.
pub(crate) fn point_lparam(x: i32, y: i32) -> isize {
    ((y as i16 as u16 as isize) << 16) | (x as i16 as u16 as isize)
}

/// What `WM_NCHITTEST` at screen `(x, y)` answers (an `HT*` code), sent with a 2 s timeout so a hung window is an
/// error. Works across desktops of one window station, so the gate's own desktop needs no input.
pub(crate) fn nc_hit_test(h: u64, x: i32, y: i32) -> io::Result<u32> {
    let mut result = 0usize;
    // SAFETY: a plain call into a local.
    let ok = unsafe {
        SendMessageTimeoutW(hwnd(h), WM_NCHITTEST, 0, point_lparam(x, y), SMTO_ABORTIFHUNG, 2000, &mut result)
    };
    if ok == 0 {
        return Err(io::Error::other(format!("WM_NCHITTEST at ({x}, {y}) to {h:#x} timed out or failed")));
    }
    Ok(result as u32)
}

/// Posts a non-client mouse message `msg` (`WM_NCLBUTTON*`) with hit code `ht` at screen `(x, y)`.
pub(crate) fn post_nc_button(h: u64, msg: u32, ht: u32, x: i32, y: i32) -> io::Result<()> {
    // SAFETY: a plain call.
    if unsafe { PostMessageW(hwnd(h), msg, ht as usize, point_lparam(x, y)) } == 0 {
        return Err(io::Error::other(format!("PostMessageW({msg:#x}) to {h:#x} failed")));
    }
    Ok(())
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

/// Restores `h` and gives it the foreground, as a click on its taskbar button does (a bare restore leaves the
/// foreground with whatever window Windows activated on the minimize, so the app would stay inactive). False when the
/// window does not come up or Windows refuses it the foreground.
pub(crate) fn restore_and_activate(h: u64) -> io::Result<bool> {
    // SAFETY: a plain call.
    unsafe { ShowWindowAsync(hwnd(h), SW_RESTORE) };
    if !within(Duration::from_secs(4), || !is_iconic(h)) {
        return Ok(false);
    }
    take_foreground(h)
}

/// Window `h` as `{handle} "{title}" class {class} pid {pid} {image}`, for the record: enough to name a window that
/// is gone by the time anyone looks.
pub(crate) fn describe(h: u64) -> String {
    let mut title = [0u16; 256];
    // SAFETY: a plain call into a local buffer of the length given.
    let len = unsafe { GetWindowTextW(hwnd(h), title.as_mut_ptr(), title.len() as i32) }.max(0) as usize;
    let pid = pid_of(h).unwrap_or(0);
    let image = crate::procs::snapshot().into_iter().find(|p| p.pid == pid).map_or_else(|| "?".into(), |p| p.name);
    format!("{h:#x} {:?} class {:?} pid {pid} {image}", String::from_utf16_lossy(&title[..len]), class_name(h))
}

/// Where the foreground thread's keyboard input goes (`GetGUIThreadInfo`): its active and focus windows, which the
/// foreground window alone does not tell (a thread can be foreground with focus on another of its windows, or none).
pub(crate) fn keyboard_report() -> String {
    // SAFETY: a zeroed `GUITHREADINFO` with its size set is what the call fills in.
    let info = unsafe {
        let mut info: GUITHREADINFO = zeroed();
        info.cbSize = size_of::<GUITHREADINFO>() as u32;
        (GetGUIThreadInfo(0, &mut info) != 0).then_some(info)
    };
    match info {
        Some(i) => format!(
            "foreground thread: active {}, focus {}, flags {:#x}, {}",
            describe(i.hwndActive as u64),
            describe(i.hwndFocus as u64),
            i.flags,
            input_method_report(foreground())
        ),
        None => format!("GetGUIThreadInfo failed: {}", io::Error::last_os_error()),
    }
}

/// The input method of `h`'s thread: its keyboard layout (`0x08040804` is Chinese, whose IME takes virtual keys
/// before the app sees them) and, through the default IME window, whether the IME is open and its conversion mode
/// (`IME_CMODE_NATIVE`, bit 0, set means it composes rather than passing letters through).
fn input_method_report(h: u64) -> String {
    // `imm.h`; windows-sys has no constants for `WM_IME_CONTROL`'s commands.
    const IMC_GETCONVERSIONMODE: usize = 1;
    const IMC_GETOPENSTATUS: usize = 5;
    // SAFETY: plain calls; the queries go to the IME window by a bounded `SendMessageTimeoutW` into a local.
    unsafe {
        let layout = GetKeyboardLayout(GetWindowThreadProcessId(hwnd(h), std::ptr::null_mut()));
        let ime = ImmGetDefaultIMEWnd(hwnd(h));
        let ask = |command: usize| {
            let mut out = 0usize;
            let sent = SendMessageTimeoutW(ime, WM_IME_CONTROL, command, 0, SMTO_ABORTIFHUNG, 200, &mut out);
            if sent != 0 {
                format!("{out:#x}")
            } else {
                "?".to_owned()
            }
        };
        if ime.is_null() {
            format!("layout {:#x}, no IME window", layout as usize)
        } else {
            format!(
                "layout {:#x}, IME open {}, conversion {}",
                layout as usize,
                ask(IMC_GETOPENSTATUS),
                ask(IMC_GETCONVERSIONMODE)
            )
        }
    }
}

/// The id of the process that owns `h`.
pub(crate) fn pid_of(h: u64) -> Option<u32> {
    let mut pid = 0u32;
    // SAFETY: a plain call into a local.
    unsafe { GetWindowThreadProcessId(hwnd(h), &mut pid) };
    (pid != 0).then_some(pid)
}

/// Whether any part of `rect` (`[left, top, right, bottom]`, relative to the window's top-left) is in the window's
/// real region (`GetWindowRgn`; a window with none is one rectangle). `None` when the window has gone.
pub(crate) fn rect_in_window_region(h: u64, rect: [i32; 4]) -> Option<bool> {
    let [width, height] = window_rect(h).map(|[l, t, r, b]| [r - l, b - t])?;
    let r = RECT { left: rect[0], top: rect[1], right: rect[2], bottom: rect[3] };
    // SAFETY: plain calls; the regions are deleted before returning.
    unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        let hit = if GetWindowRgn(hwnd(h), region) == 0 {
            // No region set: the whole window shows.
            let whole = CreateRectRgn(0, 0, width, height);
            let hit = RectInRegion(whole, &r);
            DeleteObject(whole as _);
            hit
        } else {
            RectInRegion(region, &r)
        };
        DeleteObject(region as _);
        Some(hit != 0)
    }
}

/// The `width` x `height` pixels of the screen from `(x, y)`, as shown now, row by row (`[blue, green, red, _]`).
pub(crate) fn screen_pixels(x: i32, y: i32, width: i32, height: i32) -> io::Result<Vec<[u8; 4]>> {
    let mut pixels = vec![[0u8; 4]; (width * height) as usize];
    // SAFETY: plain calls; `pixels` holds the 32-bit top-down rows the header asks for, and each object is released.
    unsafe {
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (width, -height);
        (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
        let none = std::ptr::null_mut();
        let screen = GetDC(none);
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let was = SelectObject(memory, bitmap as _);
        let copied = BitBlt(memory, 0, 0, width, height, screen, x, y, SRCCOPY | CAPTUREBLT) != 0;
        SelectObject(memory, was);
        let out = pixels.as_mut_ptr().cast();
        let read = GetDIBits(memory, bitmap, 0, height as u32, out, &mut info, DIB_RGB_COLORS) == height;
        DeleteObject(bitmap as _);
        DeleteDC(memory);
        ReleaseDC(none, screen);
        if !(copied && read) {
            return Err(io::Error::other("the screen's pixels could not be read"));
        }
    }
    Ok(pixels)
}

/// What `GetWindowRgn` says of the window, for a failed hole check: the return code (0 ERROR or no region, 1
/// NULLREGION, 2 SIMPLEREGION, 3 COMPLEXREGION), its bounding box, and whether the centre of `rect` is in it.
pub(crate) fn region_report(h: u64, rect: [i32; 4]) -> String {
    // SAFETY: plain calls; the region is deleted before returning.
    unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        let code = GetWindowRgn(hwnd(h), region);
        let mut b: RECT = zeroed();
        let box_code = GetRgnBox(region, &mut b);
        let centre = PtInRegion(region, (rect[0] + rect[2]) / 2, (rect[1] + rect[3]) / 2) != 0;
        let rects = region_rects(region);
        DeleteObject(region as _);
        format!(
            "GetWindowRgn={code} box({box_code})=[{}, {}, {}, {}] rect centre in region: {centre}; region rects {rects:?}",
            b.left, b.top, b.right, b.bottom
        )
    }
}

/// The rectangles a GDI region is made of (`GetRegionData`: a header, then `nCount` RECTs; u32 storage keeps them
/// aligned), empty when the call fails.
fn region_rects(region: windows_sys::Win32::Graphics::Gdi::HRGN) -> Vec<[i32; 4]> {
    // SAFETY: the buffer is the size the first call asks for, and the second call fills it with a header and
    // `nCount` RECTs starting `dwSize` bytes in.
    unsafe {
        let size = GetRegionData(region, 0, std::ptr::null_mut());
        let mut data = vec![0u32; (size as usize).div_ceil(4)];
        if size == 0 || GetRegionData(region, size, data.as_mut_ptr().cast()) != size {
            return Vec::new();
        }
        let header = &*data.as_ptr().cast::<RGNDATAHEADER>();
        let first = data.as_ptr().cast::<u8>().add(header.dwSize as usize).cast::<RECT>();
        (0..header.nCount as usize).map(|i| *first.add(i)).map(|r| [r.left, r.top, r.right, r.bottom]).collect()
    }
}

/// A popup's rect (points, in the app's client area) as the host window sees it: times the page scale, minus the
/// pane origin (px), the left and top rounded down and the right and bottom up so the whole popup is covered.
pub(crate) fn popup_in_host_px(rect_points: [f64; 4], ppp: f64, origin_px: [i32; 2]) -> [i32; 4] {
    let [l, t, r, b] = rect_points.map(|v| v * ppp);
    let [ox, oy] = origin_px;
    [l.floor() as i32 - ox, t.floor() as i32 - oy, r.ceil() as i32 - ox, b.ceil() as i32 - oy]
}

/// Whether two `[left, top, right, bottom]` rects share an area.
pub(crate) fn rects_meet(a: [i32; 4], b: [i32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_rects_lists_a_pane_minus_a_hole() {
        use windows_sys::Win32::Graphics::Gdi::{CombineRgn, RGN_DIFF};
        // SAFETY: plain GDI calls on regions created and deleted here.
        let rects = unsafe {
            let pane = CreateRectRgn(0, 0, 10, 10);
            let hole = CreateRectRgn(2, 2, 8, 8);
            CombineRgn(pane, pane, hole, RGN_DIFF);
            let rects = region_rects(pane);
            DeleteObject(hole as _);
            DeleteObject(pane as _);
            rects
        };
        assert_eq!(rects, [[0, 0, 10, 2], [0, 2, 2, 8], [8, 2, 10, 8], [0, 8, 10, 10]]);
    }

    #[test]
    fn a_popup_maps_into_the_hosts_pixels() {
        assert_eq!(popup_in_host_px([10.0, 20.5, 30.2, 40.0], 1.5, [5, 6]), [10, 24, 41, 54]);
    }

    #[test]
    fn a_point_packs_into_an_lparam_and_back() {
        let l = point_lparam(100, 200);
        assert_eq!((l & 0xffff, (l >> 16) & 0xffff), (100, 200));
        let l = point_lparam(-5, -7);
        assert_eq!((l & 0xffff) as i16, -5);
        assert_eq!(((l >> 16) & 0xffff) as i16, -7);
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

    #[test]
    fn no_foreground_window_matches_nothing_and_rects_meet_only_with_area() {
        assert!(!is_foreground(0));
        assert!(rects_meet([0, 0, 10, 10], [9, 9, 20, 20]));
        assert!(!rects_meet([0, 0, 10, 10], [10, 0, 20, 10]));
    }

    #[test]
    fn describe_names_a_gone_window_without_failing() {
        assert_eq!(describe(0), r#"0x0 "" class "" pid 0 ?"#);
    }
}
