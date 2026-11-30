//! A run on a desktop switched to the screen. A stage that needs the foreground or injected input (`on_input_desktop`
//! in `main.rs`) runs on `DESKTOP`, which `run` makes the input desktop with `SwitchDesktop` for the run and hands back
//! after: the user's own windows keep their focus and z-order, and none of the test's windows can land among them.
//! Spike `2026-11-25-a1-switch-spike`: there a `native` case had a foreground window and its `SendInput` landed, both
//! of which the private desktop refuses. `gate switched -- CMD` runs any command (keylat, lift) the same way.
//!
//! Three things hand the screen back. `run` switches back when its child exits, on an error and on a panic (`Back`).
//! A watchdog process (`gate desktop-watchdog`, started on the user's desktop before the switch) switches back when
//! the runner exits, killed or not, or after `DEADLINE_SECS`; it is in the runner's job, so killing the job that holds
//! both strands the screen (PARKED "Switched desktop: a killed job strands the screen"). And real input ends the run:
//! the user's keyboard and mouse reach the switched desktop, so a key or move that Windows did not mark injected
//! (`InputGuard`) switches back at once and voids the run, both as an escape and because such a key could fake a
//! verdict (a held Ctrl reaches the page).

use std::io::{self, BufRead, BufReader};
use std::iter::repeat_n;
use std::os::windows::process::CommandExt;
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Instant;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LPARAM, LRESULT, WAIT_FAILED, WAIT_OBJECT_0, WPARAM};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, OpenInputDesktop, SetThreadDesktop, SwitchDesktop, DESKTOP_READOBJECTS, DESKTOP_SWITCHDESKTOP, HDESK,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentThreadId, OpenProcess, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
    CREATE_NO_WINDOW, INFINITE, PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, KBDLLHOOKSTRUCT,
    LLKHF_INJECTED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_QUIT,
};

use super::{name_of, spawn_on, Desktop};

/// The desktop a switched run takes the screen with.
pub(crate) const DESKTOP: &str = "manifold-gate-input";

/// The longest a run holds the screen before the watchdog takes it back.
const DEADLINE_SECS: u32 = 30 * 60;

/// The input desktop as it was when opened, closed on drop.
struct Input(HDESK);

impl Input {
    fn open(access: u32) -> io::Result<Self> {
        // SAFETY: plain call; a null handle is an error.
        let desk = unsafe { OpenInputDesktop(0, 0, access) };
        if desk.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(desk))
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        // SAFETY: a handle this value owns.
        unsafe { CloseDesktop(self.0) };
    }
}

/// The name of the desktop the screen shows now, or the error that hid it (no input desktop while the machine is
/// locked or on the secure desktop).
pub(crate) fn input_name() -> String {
    Input::open(DESKTOP_READOBJECTS).and_then(|desk| super::name_of(desk.0)).unwrap_or_else(|e| format!("({e})"))
}

/// Switches the screen back to the desktop it holds when dropped.
struct Back(Input);

impl Drop for Back {
    fn drop(&mut self) {
        // SAFETY: a desktop handle opened with DESKTOP_SWITCHDESKTOP.
        if unsafe { SwitchDesktop(self.0 .0) } == 0 {
            eprintln!("gate: switching the screen back: {}", io::Error::last_os_error());
        }
    }
}

/// Runs `cmdline` (UTF-16, no NUL) on `DESKTOP` with the screen switched to it, and returns its exit code. Real input
/// during the run hands the screen back at once and fails the run as void once the child has ended.
pub(crate) fn run(cmdline: Vec<u16>) -> io::Result<u32> {
    let desk = Desktop::create(DESKTOP)?;
    let home = Input::open(DESKTOP_SWITCHDESKTOP | DESKTOP_READOBJECTS)?;
    // A second run would take the first one's test desktop for home and switch the screen back to it.
    if name_of(home.0)? == DESKTOP {
        return Err(io::Error::other("another switched run holds the screen; rerun once it has ended"));
    }
    let back = Back(home);
    arm_watchdog()?;
    let guard = InputGuard::start(desk.0)?;
    // SAFETY: a desktop handle opened with every right.
    if unsafe { SwitchDesktop(desk.0) } == 0 {
        // Dropping `back` would switch to where the screen already is; forget it instead of logging a second error.
        std::mem::forget(back);
        return Err(io::Error::last_os_error());
    }
    let started = Instant::now();
    let child = spawn_on(DESKTOP, cmdline)?;
    let handles = [child.process, guard.event];
    // SAFETY: two live handles.
    if unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) } == WAIT_FAILED {
        return Err(io::Error::last_os_error());
    }
    // Whichever handle woke the wait, the event decides: input and the child's exit can land together.
    // SAFETY: a live event handle.
    if unsafe { WaitForSingleObject(guard.event, 0) } == WAIT_OBJECT_0 {
        let at = started.elapsed().as_secs_f64();
        let what = describe(FIRST_INPUT.load(Ordering::SeqCst));
        drop(back);
        eprintln!(
            "gate: real input ({what}) {at:.1} s into the run: the screen is back; the run's cases fail from here"
        );
        child.wait()?;
        return Err(io::Error::other(format!("void: real input ({what}) by {at:.1} s into the run; rerun hands-off")));
    }
    child.wait()
}

/// Starts `gate desktop-watchdog` for this process and waits until it has opened the user's desktop.
fn arm_watchdog() -> io::Result<()> {
    let mut dog = Command::new(std::env::current_exe()?)
        .args(["desktop-watchdog", &std::process::id().to_string(), &DEADLINE_SECS.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    let mut line = String::new();
    BufReader::new(dog.stdout.take().expect("stdout is piped")).read_line(&mut line)?;
    if line.trim() != "ready" {
        return Err(io::Error::other(format!("the desktop watchdog did not arm (it printed {line:?})")));
    }
    Ok(())
}

/// `gate desktop-watchdog PID SECONDS`: once process PID exits, or after SECONDS, switch the screen back to the desktop
/// it shows now if it is then on `DESKTOP`. Prints `ready` once that desktop is open.
pub(crate) fn watchdog(args: &[String]) -> ExitCode {
    let num = |i: usize| args.get(i).and_then(|a| a.parse::<u32>().ok());
    let (Some(pid), Some(secs)) = (num(0), num(1)) else {
        eprintln!("usage: gate desktop-watchdog PID SECONDS");
        return ExitCode::from(2);
    };
    match watch(pid, secs, || println!("ready")) {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gate desktop-watchdog: {e}");
            ExitCode::from(1)
        }
    }
}

/// The watchdog's body: returns whether it switched the screen back.
fn watch(pid: u32, secs: u32, ready: impl FnOnce()) -> io::Result<bool> {
    let home = Input::open(DESKTOP_SWITCHDESKTOP)?;
    // SAFETY: plain call; a null handle (the process is gone already) skips the wait.
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    ready();
    if !process.is_null() {
        // SAFETY: a live process handle, closed after.
        unsafe {
            WaitForSingleObject(process, secs.saturating_mul(1000));
            CloseHandle(process);
        }
    }
    if name_of(Input::open(DESKTOP_READOBJECTS)?.0)? != DESKTOP {
        return Ok(false);
    }
    drop(Back(home));
    Ok(true)
}

/// `gate switched -- CMD [ARGS...]`: runs a command with the screen switched to `DESKTOP` (`run`).
pub(crate) fn switched(args: &[String]) -> ExitCode {
    let args = match args.first() {
        Some(a) if a == "--" => &args[1..],
        _ => args,
    };
    if args.is_empty() {
        eprintln!("usage: gate switched -- CMD [ARGS...]");
        return ExitCode::from(2);
    }
    let line = args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
    match run(line.encode_utf16().collect()) {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(e) => {
            eprintln!("gate switched: {e}");
            ExitCode::from(1)
        }
    }
}

/// One argument quoted for a Windows command line, so the child's `CommandLineToArgvW` reads it back unchanged.
fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_owned();
    }
    let mut out = String::from('"');
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.extend(repeat_n('\\', slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.extend(repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

/// The event the hooks set on real input; 0 while no guard runs. A static because a hook procedure takes no context.
static REAL_INPUT: AtomicUsize = AtomicUsize::new(0);

/// The window message (`WM_KEYDOWN`, `WM_MOUSEMOVE`, ...) of the first real input event since the guard started; 0
/// for none.
static FIRST_INPUT: AtomicUsize = AtomicUsize::new(0);

/// A message `FIRST_INPUT` holds, in words.
fn describe(msg: usize) -> String {
    match msg {
        0x100 | 0x104 => "key down".into(),
        0x101 | 0x105 => "key up".into(),
        0x200 => "mouse move".into(),
        0x201..=0x20e => format!("mouse button or wheel, message 0x{msg:x}"),
        _ => format!("message 0x{msg:x}"),
    }
}

/// Low-level keyboard and mouse hooks on a thread on the switched desktop: `event` is set by the first event Windows
/// did not mark injected. Only one runs at a time (`run` is the only caller, once per process).
struct InputGuard {
    event: HANDLE,
    thread: u32,
    join: Option<JoinHandle<()>>,
}

impl InputGuard {
    fn start(desk: HDESK) -> io::Result<Self> {
        // SAFETY: plain call: a manual-reset event, initially unset.
        let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        FIRST_INPUT.store(0, Ordering::SeqCst);
        REAL_INPUT.store(event as usize, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        let desk = desk as usize;
        // SAFETY: the desktop outlives the thread: `run` drops the guard, which joins it, before the desktop.
        let join = std::thread::spawn(move || unsafe { hook_thread(desk as HDESK, &tx) });
        let started = rx.recv().unwrap_or_else(|_| Err(io::Error::other("the input hook thread died")));
        let mut guard = Self { event, thread: 0, join: Some(join) };
        guard.thread = started?;
        Ok(guard)
    }
}

impl Drop for InputGuard {
    fn drop(&mut self) {
        if self.thread != 0 {
            // SAFETY: plain call to a thread with a message queue (it called into user32 before reporting its id).
            unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        REAL_INPUT.store(0, Ordering::SeqCst);
        // SAFETY: an event this value owns; the hooks that set it are gone.
        unsafe { CloseHandle(self.event) };
    }
}

/// Moves this thread to `desk`, hooks the keyboard and mouse, reports its thread id and pumps messages until WM_QUIT.
///
/// # Safety
/// `desk` must be a live desktop handle for as long as the thread runs.
unsafe fn hook_thread(desk: HDESK, tx: &mpsc::Sender<io::Result<u32>>) {
    // SAFETY: the caller keeps `desk` live; this fresh thread has no windows or hooks yet, as SetThreadDesktop needs.
    unsafe {
        if SetThreadDesktop(desk) == 0 {
            let _ = tx.send(Err(io::Error::last_os_error()));
            return;
        }
        let kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), std::ptr::null_mut(), 0);
        let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), std::ptr::null_mut(), 0);
        if kb.is_null() || mouse.is_null() {
            let _ = tx.send(Err(io::Error::last_os_error()));
        } else {
            let _ = tx.send(Ok(GetCurrentThreadId()));
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {}
        }
        for h in [kb, mouse] {
            if !h.is_null() {
                UnhookWindowsHookEx(h);
            }
        }
    }
}

fn real_input(msg: WPARAM) {
    let _ = FIRST_INPUT.compare_exchange(0, msg, Ordering::SeqCst, Ordering::SeqCst);
    let event = REAL_INPUT.load(Ordering::SeqCst);
    if event != 0 {
        // SAFETY: the guard closes the event only after its hooks are gone and the slot is cleared.
        unsafe { SetEvent(event as HANDLE) };
    }
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: for a WH_KEYBOARD_LL hook with code >= 0, `l` points at a KBDLLHOOKSTRUCT.
    unsafe {
        if code >= 0 && (*(l as *const KBDLLHOOKSTRUCT)).flags & LLKHF_INJECTED == 0 {
            real_input(w);
        }
        CallNextHookEx(std::ptr::null_mut(), code, w, l)
    }
}

unsafe extern "system" fn on_mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: for a WH_MOUSE_LL hook with code >= 0, `l` points at an MSLLHOOKSTRUCT.
    unsafe {
        if code >= 0 && (*(l as *const MSLLHOOKSTRUCT)).flags & LLMHF_INJECTED == 0 {
            real_input(w);
        }
        CallNextHookEx(std::ptr::null_mut(), code, w, l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_round_trips_spaces_quotes_and_trailing_backslashes() {
        assert_eq!(quote("plain"), "plain");
        assert_eq!(quote(""), r#""""#);
        assert_eq!(quote("a b"), r#""a b""#);
        assert_eq!(quote(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote(r"C:\x y\"), r#""C:\x y\\""#);
        assert_eq!(quote(r#"x\"y z"#), r#""x\\\"y z""#);
    }

    /// The watchdog of a process that has exited reports ready, returns at once and leaves the screen alone, since the
    /// screen is not on `DESKTOP`. It never switches anything in a test.
    #[test]
    fn a_watchdog_whose_process_is_gone_leaves_the_screen_alone() {
        let mut child = Command::new("cmd").args(["/C", "exit"]).spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        let mut armed = false;
        let started = Instant::now();
        assert!(!watch(pid, 60, || armed = true).unwrap());
        assert!(armed);
        assert!(started.elapsed().as_secs() < 30);
    }

    /// The screen's desktop is named, or the reason it can't be is (a locked machine has no readable input desktop).
    #[test]
    fn input_name_names_the_screens_desktop_or_why_not() {
        let name = input_name();
        assert!(name == "Default" || name.starts_with('('), "{name}");
    }
}
