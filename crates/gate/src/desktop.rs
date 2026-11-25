//! Stages run on their own desktop, `manifold-gate`, so the user's keyboard can't reach them. Chromium ORs the real
//! keyboard's modifiers (`GetKeyState`) into every mouse event, so a Shift the user held in another app turned a
//! WebView2 page click in `two` into a Shift+click that opened a tab (gate at a4ff0e17, `docs/runs.md`). A thread on a
//! desktop that is not the active one reads every key as up: a probe holding Shift on the active desktop read it 50 of
//! 50 times there and 0 of 50 on another desktop (2026-11-14). The instances' windows live there too, so none can take
//! the user's focus.
//!
//! `relaunch` runs this gate command again on that desktop and returns its exit code; every process it starts
//! (instances, view hosts, scripts) inherits the desktop. A command already on it runs in place.
//!
//! The exception is a stage marked `on_input_desktop` (`main.rs`): a desktop that is not the input desktop has no
//! foreground window and refuses `SendInput` (native hosting spike 5, `2026-11-24-s5-desk-probe`), so a stage that
//! needs either runs where it was started. Such a stage takes the foreground: run it on request, hands-off.

use std::io;
use std::process::ExitCode;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, SetHandleInformation, HANDLE_FLAG_INHERIT};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::Environment::GetCommandLineW;
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, CreateDesktopW, GetThreadDesktop, GetUserObjectInformationW, UOI_NAME,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetCurrentThreadId, GetExitCodeProcess, WaitForSingleObject, INFINITE, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOW,
};

/// The desktop stages run on.
pub(crate) const GATE_DESKTOP: &str = "manifold-gate";

/// The name of the calling thread's desktop, e.g. "Default".
pub(crate) fn current() -> io::Result<String> {
    // SAFETY: the handle from GetThreadDesktop needs no closing; the buffer is as long as the length passed.
    unsafe {
        let desk = GetThreadDesktop(GetCurrentThreadId());
        if desk.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut buf = [0u16; 256];
        let mut needed = 0;
        if GetUserObjectInformationW(desk, UOI_NAME, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32, &mut needed)
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Ok(String::from_utf16_lossy(&buf[..len]))
    }
}

/// Runs this process's own command line again on `GATE_DESKTOP` and returns the child's exit code, or `None` when
/// this process is already on it. A failure to relaunch is printed and fails the command rather than running it where
/// the user's keys reach it.
pub(crate) fn relaunch() -> Option<ExitCode> {
    match current() {
        Ok(name) if name == GATE_DESKTOP => return None,
        Ok(_) => {}
        Err(e) => {
            eprintln!("gate: desktop name: {e}");
            return Some(ExitCode::from(1));
        }
    }
    // SAFETY: GetCommandLineW returns this process's NUL-terminated command line, valid for its lifetime.
    let cmdline = unsafe {
        let p = GetCommandLineW();
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        std::slice::from_raw_parts(p, len).to_vec()
    };
    match run_on(GATE_DESKTOP, cmdline) {
        Ok(code) => Some(ExitCode::from(u8::try_from(code).unwrap_or(1))),
        Err(e) => {
            eprintln!("gate: relaunching on the {GATE_DESKTOP} desktop: {e}");
            Some(ExitCode::from(1))
        }
    }
}

/// Runs `cmdline` (UTF-16, no NUL) on desktop `name` of this window station, created if missing, with this process's
/// standard handles, waits for it and returns its exit code.
pub(crate) fn run_on(name: &str, mut cmdline: Vec<u16>) -> io::Result<u32> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let desk_name = wide(name);
    cmdline.push(0);
    // SAFETY: every pointer passed points at a live, NUL-terminated buffer or a zeroed struct of the right size; the
    // desktop, process and thread handles are closed once the child has exited.
    unsafe {
        // Opens the desktop if it exists. GENERIC_ALL: the child needs to create windows and hook on it.
        let desk =
            CreateDesktopW(desk_name.as_ptr(), std::ptr::null(), std::ptr::null(), 0, 0x1000_0000, std::ptr::null());
        if desk.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let station_desk = wide(&format!("WinSta0\\{name}"));
        si.lpDesktop = station_desk.as_ptr().cast_mut();
        si.dwFlags = STARTF_USESTDHANDLES;
        si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
        si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
        si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
        for h in [si.hStdInput, si.hStdOutput, si.hStdError] {
            // A handle Rust's Command passed in is inheritable already; a console's may not be. A null one stays null.
            if !h.is_null() {
                SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
            }
        }
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessW(
            std::ptr::null(),
            cmdline.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            0,
            std::ptr::null(),
            std::ptr::null(),
            &si,
            &mut pi,
        );
        if ok == 0 {
            let e = io::Error::from_raw_os_error(GetLastError() as i32);
            CloseDesktop(desk);
            return Err(e);
        }
        WaitForSingleObject(pi.hProcess, INFINITE);
        let mut code = 1;
        let got = GetExitCodeProcess(pi.hProcess, &mut code);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        CloseDesktop(desk);
        if got == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_DESKTOP: &str = "manifold-gate-test";

    /// What the parent test passes its child, so a plain test run never takes the child's branch.
    const CHILD_FLAG: &str = "desktop-child-run";

    /// The child half of `a_command_runs_on_the_named_desktop_with_its_exit_code`: run with `CHILD_FLAG`, it exits 3
    /// when its desktop is the test's.
    #[test]
    fn desktop_child() {
        if std::env::args().any(|a| a == CHILD_FLAG) {
            std::process::exit(if current().unwrap() == TEST_DESKTOP { 3 } else { 4 });
        }
    }

    /// The child lands on the desktop named and its exit code comes back; a desktop that exists already is reused.
    #[test]
    fn a_command_runs_on_the_named_desktop_with_its_exit_code() {
        assert_ne!(current().unwrap(), TEST_DESKTOP);
        let exe = std::env::current_exe().unwrap();
        // libtest takes the word as a second filter, which matches nothing more.
        let cmd = format!("\"{}\" --exact desktop::tests::desktop_child {CHILD_FLAG}", exe.display());
        let codes = [0, 1].map(|_| run_on(TEST_DESKTOP, cmd.encode_utf16().collect()).unwrap());
        assert_eq!(codes, [3, 3]);
    }
}
