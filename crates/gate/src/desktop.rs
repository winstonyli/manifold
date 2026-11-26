//! Stages run on their own desktop, `manifold-gate`, so the user's keyboard can't reach them. Chromium ORs the real
//! keyboard's modifiers (`GetKeyState`) into every mouse event, so a Shift the user held in another app turned a
//! WebView2 page click in `two` into a Shift+click that opened a tab (gate at a4ff0e17, `docs/runs.md`). A thread on a
//! desktop that is not the active one reads every key as up: a probe holding Shift on the active desktop read it 50 of
//! 50 times there and 0 of 50 on another desktop (2026-11-14). The instances' windows live there too, so none can take
//! the user's focus.
//!
//! `relaunch` runs this gate command again on a gate desktop and returns its exit code; every process it starts
//! (instances, view hosts, scripts) inherits the desktop. A command already on it runs in place.
//!
//! A stage marked `on_input_desktop` (`main.rs`) needs a foreground window or injected input, which a desktop that is
//! not the input desktop refuses (native hosting spike 5, `2026-11-24-s5-desk-probe`). It runs on a desktop switched to
//! the screen instead (`switched`): the user's own windows keep their focus and order, but the screen and the real
//! keyboard and mouse are the test's while it runs, so it runs on request, hands-off.

pub(crate) mod switched;

use std::io;
use std::process::ExitCode;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::Environment::GetCommandLineW;
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, CreateDesktopW, GetThreadDesktop, GetUserObjectInformationW, HDESK, UOI_NAME,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetCurrentThreadId, GetExitCodeProcess, WaitForSingleObject, INFINITE, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOW,
};

/// The desktop stages run on.
pub(crate) const GATE_DESKTOP: &str = "manifold-gate";

/// Which gate desktop `relaunch` runs a command on.
#[derive(Clone, Copy)]
pub(crate) enum On {
    /// `GATE_DESKTOP`, out of the user's sight and reach.
    Private,
    /// `switched::DESKTOP`, made the input desktop for the run.
    Switched,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// The name of a desktop, e.g. "Default".
fn name_of(desk: HDESK) -> io::Result<String> {
    let mut buf = [0u16; 256];
    let mut needed = 0;
    // SAFETY: the buffer is as long as the length passed.
    let ok = unsafe {
        GetUserObjectInformationW(desk, UOI_NAME, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32, &mut needed)
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Ok(String::from_utf16_lossy(&buf[..len]))
}

/// The name of the calling thread's desktop.
pub(crate) fn current() -> io::Result<String> {
    // SAFETY: the handle from GetThreadDesktop needs no closing.
    let desk = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    if desk.is_null() {
        return Err(io::Error::last_os_error());
    }
    name_of(desk)
}

/// Runs this process's own command line again on the desktop `on` names and returns the child's exit code, or `None`
/// when this process is already on it. A failure to relaunch is printed and fails the command rather than running it
/// where the user's keys reach it.
pub(crate) fn relaunch(on: On) -> Option<ExitCode> {
    let name = match on {
        On::Private => GATE_DESKTOP,
        On::Switched => switched::DESKTOP,
    };
    match current() {
        Ok(n) if n == name => return None,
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
    let code = match on {
        On::Private => run_on(name, cmdline),
        On::Switched => switched::run(cmdline),
    };
    match code {
        Ok(code) => Some(ExitCode::from(u8::try_from(code).unwrap_or(1))),
        Err(e) => {
            eprintln!("gate: on the {name} desktop: {e}");
            Some(ExitCode::from(1))
        }
    }
}

/// A desktop of this window station, opened (created if missing) with every right, closed on drop.
pub(crate) struct Desktop(pub(crate) HDESK);

impl Desktop {
    pub(crate) fn create(name: &str) -> io::Result<Self> {
        let name = wide(name);
        // SAFETY: a NUL-terminated name and null optional arguments. GENERIC_ALL: the child creates windows and hooks
        // on it, and `switched` switches to it.
        let desk = unsafe {
            CreateDesktopW(name.as_ptr(), std::ptr::null(), std::ptr::null(), 0, 0x1000_0000, std::ptr::null())
        };
        if desk.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(desk))
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        // SAFETY: a handle this value owns.
        unsafe { CloseDesktop(self.0) };
    }
}

/// A process started on a desktop by `spawn_on`; its handles close on drop.
pub(crate) struct Spawned {
    pub(crate) process: HANDLE,
    thread: HANDLE,
    _desk: Desktop,
}

impl Spawned {
    /// Waits for the process to exit and returns its exit code.
    pub(crate) fn wait(self) -> io::Result<u32> {
        let mut code = 1;
        // SAFETY: a live process handle this value owns.
        let got = unsafe {
            WaitForSingleObject(self.process, INFINITE);
            GetExitCodeProcess(self.process, &mut code)
        };
        if got == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(code)
    }
}

impl Drop for Spawned {
    fn drop(&mut self) {
        // SAFETY: handles this value owns.
        unsafe {
            CloseHandle(self.thread);
            CloseHandle(self.process);
        }
    }
}

/// Starts `cmdline` (UTF-16, no NUL) on desktop `name` of this window station, created if missing, with this
/// process's standard handles.
pub(crate) fn spawn_on(name: &str, mut cmdline: Vec<u16>) -> io::Result<Spawned> {
    let desk = Desktop::create(name)?;
    cmdline.push(0);
    let station_desk = wide(&format!("WinSta0\\{name}"));
    // SAFETY: every pointer passed points at a live, NUL-terminated buffer or a zeroed struct of the right size.
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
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
            return Err(io::Error::from_raw_os_error(GetLastError() as i32));
        }
        Ok(Spawned { process: pi.hProcess, thread: pi.hThread, _desk: desk })
    }
}

/// Runs `cmdline` on desktop `name` (`spawn_on`), waits for it and returns its exit code.
pub(crate) fn run_on(name: &str, cmdline: Vec<u16>) -> io::Result<u32> {
    spawn_on(name, cmdline)?.wait()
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
