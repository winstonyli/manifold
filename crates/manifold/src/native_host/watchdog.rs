//! The watchdog (spec §1): a host window whose thread stops pumping messages freezes the app's minimize (Windows hides
//! owned windows synchronously, parked hosts included), and the writer's unresponsive signal cannot see it. So a
//! thread of its own probes every host window the app owns with `WM_NULL` and kills the process of one that stays
//! silent for `UNRESPONSIVE_AFTER`; the crash path then restarts the tab. A host that gets no CPU, because threads of
//! a higher priority fill every core, is as silent as a hung one, so the first missed probe raises its priority
//! (`Raised`) until it answers: a hung one still does not. It reads no app state: it finds the windows by owner, class
//! and process.

use crate::process_manager::view_io::UNRESPONSIVE_AFTER;
use manifold_view_protocol::host_env::HOST_WINDOW_CLASS;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Whether a top-level window is a host to probe: owned by the app window `app` (`owner` is its `GW_OWNER`), of the
/// host class, and run by another process (`pid` against `own_pid`; the watchdog never probes the thread it could
/// not outlast).
pub(crate) fn probed(owner: u64, app: u64, class: &str, pid: u32, own_pid: u32) -> bool {
    owner == app && class == HOST_WINDOW_CLASS && pid != own_pid
}

/// How often the host windows are probed, and how long one probe waits for an answer.
pub(crate) const TICK: Duration = Duration::from_millis(250);

/// The windows whose last probe went unanswered.
pub(crate) struct Silence<R> {
    missed: HashMap<u64, Missed<R>>,
}

struct Missed<R> {
    /// How long the window has been probed in vain. One step adds at most a sleep and a probe (`2 * TICK`): the
    /// watchdog may get no CPU itself, or the machine sleeps, and a host is not silent while nobody asks. Several
    /// silent hosts share a pass, so each is then killed later.
    silent: Duration,
    last: Instant,
    /// What `raise` returned on the first miss (`Raised`), held until the window answers, is killed or goes.
    _raised: R,
}

impl<R> Default for Silence<R> {
    fn default() -> Self {
        Self { missed: HashMap::new() }
    }
}

impl<R> Silence<R> {
    /// Records one probe of `hwnd` at `now`: true once, when it has been silent for `UNRESPONSIVE_AFTER` (the entry
    /// is then dropped, so a window that outlives its kill is counted afresh). An answer clears it. The first miss
    /// calls `raise`.
    pub(crate) fn observe(&mut self, hwnd: u64, answered: bool, now: Instant, raise: impl FnOnce() -> R) -> bool {
        if answered {
            self.missed.remove(&hwnd);
            return false;
        }
        let missed =
            self.missed.entry(hwnd).or_insert_with(|| Missed { silent: Duration::ZERO, last: now, _raised: raise() });
        missed.silent += now.saturating_duration_since(missed.last).min(2 * TICK);
        missed.last = now;
        let dead = missed.silent >= UNRESPONSIVE_AFTER;
        if dead {
            self.missed.remove(&hwnd);
        }
        dead
    }

    /// Forgets windows not in `live`, so a recycled handle never inherits a stale time.
    pub(crate) fn retain(&mut self, live: &[u64]) {
        self.missed.retain(|hwnd, _| live.contains(hwnd));
    }
}

/// Starts the watchdog for the app window `app`, once per process.
#[cfg(windows)]
pub(crate) fn start(app: u64) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        if let Err(err) = std::thread::Builder::new().name("native-watchdog".into()).spawn(move || watch(app)) {
            eprintln!("native host: the watchdog did not start: {err}");
        }
    });
}

#[cfg(not(windows))]
pub(crate) fn start(_app: u64) {}

#[cfg(windows)]
fn watch(app: u64) {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    // SAFETY: no arguments, no state.
    let own_pid = unsafe { GetCurrentProcessId() };
    let mut silence = Silence::default();
    loop {
        std::thread::sleep(TICK);
        let hosts = host_windows(app, own_pid);
        let live: Vec<u64> = hosts.iter().map(|&(hwnd, _)| hwnd).collect();
        silence.retain(&live);
        for (hwnd, pid) in hosts {
            if silence.observe(hwnd, answers(hwnd), Instant::now(), || Raised::new(pid)) {
                eprintln!("native host: host window {hwnd:#x} (pid {pid}) did not answer for {UNRESPONSIVE_AFTER:?}; killing it");
                kill(pid);
            }
        }
    }
}

/// The host windows of the app window `app` run by other processes, as `(hwnd, pid)`.
#[cfg(windows)]
fn host_windows(app: u64, own_pid: u32) -> Vec<(u64, u32)> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindow, GetWindowThreadProcessId, GW_OWNER,
    };
    unsafe extern "system" fn collect(hwnd: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the `Vec` `host_windows` passed and keeps alive for the call.
        unsafe { (*(found as *mut Vec<u64>)).push(hwnd as usize as u64) };
        1
    }
    let mut all: Vec<u64> = Vec::new();
    // SAFETY: `collect` only pushes onto `all`, which outlives the call.
    unsafe { EnumWindows(Some(collect), &mut all as *mut Vec<u64> as LPARAM) };
    all.into_iter()
        .filter_map(|hwnd| {
            let mut name = [0u16; 64];
            let mut pid = 0u32;
            // SAFETY: plain Win32 calls on a window that may have gone (they then fail and the window is skipped)
            // and on buffers that outlive them.
            let (owner, len) = unsafe {
                GetWindowThreadProcessId(hwnd as _, &mut pid);
                (GetWindow(hwnd as _, GW_OWNER) as usize as u64, GetClassNameW(hwnd as _, name.as_mut_ptr(), 64))
            };
            let class = String::from_utf16_lossy(&name[..len.max(0) as usize]);
            probed(owner, app, &class, pid, own_pid).then_some((hwnd, pid))
        })
        .collect()
}

/// Whether `hwnd`'s thread answered a `WM_NULL` within `TICK`; a hung one is not waited for (`SMTO_ABORTIFHUNG`).
#[cfg(windows)]
fn answers(hwnd: u64) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_NULL};
    let mut result = 0usize;
    // SAFETY: a plain Win32 call on a window handle that may have gone (it then fails: not answered, and the next
    // enumeration drops it) and a local that outlives it.
    let sent = unsafe {
        SendMessageTimeoutW(hwnd as _, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, TICK.as_millis() as u32, &mut result)
    };
    sent != 0
}

/// A process at high priority; dropping this gives it its own back.
#[cfg(windows)]
pub(crate) struct Raised {
    process: windows_sys::Win32::Foundation::HANDLE,
    was: u32,
}

#[cfg(windows)]
impl Raised {
    /// `None` when the process has gone or may not be changed.
    pub(crate) fn new(pid: u32) -> Option<Self> {
        use windows_sys::Win32::System::Threading::{
            GetPriorityClass, OpenProcess, SetPriorityClass, HIGH_PRIORITY_CLASS, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SET_INFORMATION,
        };
        // SAFETY: plain Win32 calls; the drop closes the handle.
        unsafe {
            let process = OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process as usize == 0 {
                return None;
            }
            let raised = Self { process, was: GetPriorityClass(process) };
            (raised.was != 0 && SetPriorityClass(process, HIGH_PRIORITY_CLASS) != 0).then_some(raised)
        }
    }
}

#[cfg(windows)]
impl Drop for Raised {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::SetPriorityClass;
        // SAFETY: `process` is the live handle `new` opened, closed here alone. A `was` of 0 is no class: the call
        // then fails and changes nothing.
        unsafe {
            SetPriorityClass(self.process, self.was);
            CloseHandle(self.process);
        }
    }
}

/// Ends the process `pid`.
#[cfg(windows)]
fn kill(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    // SAFETY: plain Win32 calls; the handle is closed here.
    unsafe {
        let process = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if process as usize != 0 {
            TerminateProcess(process, 1);
            CloseHandle(process);
        }
    }
}
