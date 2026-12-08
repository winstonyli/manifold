//! The process behind a view host, owned by the tabs it serves: `HostProcess` (its child, its tree job, its control
//! link and its folders), `HostRef` (a tab's hold on it) and `end_process`, the one way a process ends (plan
//! `docs/superpowers/plans/2026-12-06-page-asks-phase2.md` D2). A tab holds one `HostRef`; the last release of a
//! process ends it.

use super::cef_hosts::{self, KeySlot};
use super::*;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::Instant;

/// How long a process gets to exit after its `Shutdown` before it is killed, for every engine: the CEF host's
/// `SHUTDOWN_GRACE` (3 s, `manifold-view-cef/src/browser.rs`) plus a second, so a persistent CEF root has its whole
/// grace to flush and `cef::shutdown()` to finish (D8). The reaper's last pull has the same bound.
pub(super) const HOST_EXIT_WAIT: Duration = Duration::from_secs(4);

/// How long `kill_now` waits for a terminated tree to empty: a terminated process exits within milliseconds, so this
/// only caps a wedged one.
#[cfg(windows)]
const KILL_BOUND: Duration = Duration::from_secs(1);

/// A view-host process and what goes with it. Every tab holds it through a `HostRef`; `end_process` ends it, and
/// `Drop` only backstops a path that missed that.
pub(crate) struct HostProcess {
    /// `None` once `end_process` (or `Drop`) has taken it: a second end does nothing.
    child: Mutex<Option<Child>>,
    /// A job of the app's own holding the host and every subprocess it starts (a CEF process only, Windows only),
    /// so `kill_now` ends the whole tree and knows it is gone: Chromium's utility processes hold the profile root's
    /// locks and today die only when the host's own job closes, after the host has exited.
    #[cfg(windows)]
    pub(super) tree: Option<manifold_view_protocol::job::Job>,
    /// The process's control link (`OpenBrowser`, `Seed`, `Shutdown`): `Some` only for a CEF process.
    pub(super) control: Option<view_io::Writer>,
    /// Set by the app's reader of the control link when it ends, for any reason: a crashing host closes its pipes
    /// before its process object is signalled, so the child alone would read as alive.
    pub(super) control_closed: Arc<AtomicBool>,
    /// A folder only this process uses, deleted once it is gone: CEF's `root_cache_path`, or WebView2's named profile.
    cache_dir: Option<PathBuf>,
    /// A WebView2 host's profile slot (`claim_webview2_slot`), freed once `cache_dir` is gone.
    profile_slot: Option<usize>,
    /// The log of the tab that started the process, read for a failed connect's error text.
    pub(super) log: PathBuf,
    /// The persistent root's slot (`cef_hosts::KeySlot`): `Some` only for a CEF process on a jar's root, whose last
    /// release and whose end are serialized with that root's starts and joins.
    pub(super) slot: Option<Arc<KeySlot>>,
    /// How many times `end_process` ran on this process (a test counts one).
    #[cfg(test)]
    pub(super) ends: Arc<std::sync::atomic::AtomicUsize>,
    /// Replaces `HOST_EXIT_WAIT` in a test.
    #[cfg(test)]
    pub(super) exit_wait: Option<Duration>,
}

impl HostProcess {
    pub(super) fn new(child: Child, log: PathBuf, cache_dir: Option<PathBuf>, profile_slot: Option<usize>) -> Self {
        HostProcess {
            child: Mutex::new(Some(child)),
            #[cfg(windows)]
            tree: None,
            control: None,
            control_closed: Arc::default(),
            cache_dir,
            profile_slot,
            log,
            slot: None,
            #[cfg(test)]
            ends: Arc::default(),
            #[cfg(test)]
            exit_wait: None,
        }
    }

    /// Gives the process its `tree`: a kill-on-close job of the app's own with the child in it. The child is already in
    /// the view job (`assign_to_view_job`); the CEF host may also put itself in a job of its own (`assign_self`).
    /// Nesting makes either order work: a job not yet in a hierarchy nests under the process's innermost job, and
    /// every subprocess the host starts afterwards joins `tree` too.
    #[cfg(windows)]
    pub(super) fn make_tree(&mut self) -> std::io::Result<()> {
        let tree = manifold_view_protocol::job::kill_on_close("host tree")
            .ok_or_else(|| std::io::Error::other("could not make the host's job"))?;
        match self.child().as_ref() {
            Some(child) => tree.assign_child(child)?,
            None => return Err(std::io::Error::other("the host has already ended")),
        }
        self.tree = Some(tree);
        Ok(())
    }

    fn child(&self) -> std::sync::MutexGuard<'_, Option<Child>> {
        self.child.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// How the child ended, if it has (`try_wait`); `None` while it runs, and once it has been taken.
    pub(super) fn exit_status(&self) -> Option<std::process::ExitStatus> {
        self.child().as_mut().and_then(|child| child.try_wait().ok().flatten())
    }

    /// Whether the control link has ended (never set for a process without one).
    pub(super) fn control_is_closed(&self) -> bool {
        self.control_closed.load(Ordering::SeqCst)
    }

    /// Ends the whole process now, subprocesses included, and returns once they are gone: `false` when a member of
    /// the tree outlived `KILL_BOUND`. With a tree it is `Job::terminate` and a poll of `Job::active_processes`
    /// (neither waits, so the poll is here, in the app); without one (another engine, or Linux) it is the child's
    /// kill and wait. The child stays in place, so `exit_status` reads it afterwards. A second call, and a call on a
    /// tree no process joined, return at once.
    pub(crate) fn kill_now(&self) -> bool {
        #[cfg(windows)]
        let emptied = match &self.tree {
            Some(tree) => {
                tree.terminate();
                let deadline = Instant::now() + KILL_BOUND;
                loop {
                    if tree.active_processes() == 0 {
                        break true;
                    }
                    if Instant::now() >= deadline {
                        eprintln!("view host: a process of its tree is still running {KILL_BOUND:?} after terminate");
                        break false;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            None => true,
        };
        #[cfg(not(windows))]
        let emptied = true;
        if let Some(child) = self.child().as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        emptied
    }

    /// Whether the child exits by `deadline`. `std` has no timed wait, so it looks every 20 ms.
    fn exited_by(&self, deadline: Instant) -> bool {
        loop {
            let running = match self.child().as_mut() {
                Some(child) => matches!(child.try_wait(), Ok(None)),
                None => false,
            };
            if !running {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn exit_wait(&self) -> Duration {
        #[cfg(test)]
        if let Some(wait) = self.exit_wait {
            return wait;
        }
        HOST_EXIT_WAIT
    }
}

/// Ends a process, for every engine (D2): `Shutdown` on its control link if it has one (an engine without one has had
/// its tab's `Shutdown`, from the reaper), a wait of up to `HOST_EXIT_WAIT` from then for the child to exit on its own,
/// then `kill_now`, then the cache folder's removal. A child that already exited returns at once. The child is taken
/// out, which disarms `Drop`.
pub(crate) fn end_process(mut p: HostProcess) {
    #[cfg(test)]
    p.ends.fetch_add(1, Ordering::SeqCst);
    let sent = Instant::now();
    if let Some(control) = &p.control {
        control.shutdown();
        control.wait_finished(view_io::SHUTDOWN_FLUSH);
    }
    // A TCP host behind `wsl.exe` must exit on its own: killing the relay orphans the whole Linux-side tree (fish,
    // xvfb-run, Xvfb, the host), which `Shutdown` ends cleanly. Local hosts exit as fast.
    p.exited_by(sent + p.exit_wait());
    // Also for a host that exited: its tree can still hold subprocesses.
    p.kill_now();
    p.child().take();
    if let Some(dir) = p.cache_dir.take() {
        remove_cache_dir(dir, p.profile_slot.take());
    }
}

impl Drop for HostProcess {
    fn drop(&mut self) {
        if self.child.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).is_none() {
            return;
        }
        eprintln!("view host: process dropped without `end_process`; killing it");
        self.kill_now();
        self.child().take();
        if let Some(dir) = self.cache_dir.take() {
            remove_cache_dir(dir, self.profile_slot.take());
        }
    }
}

/// A holder's hold on a `HostProcess`. The release of the last one ends the process (`end_process`); `Drop` releases,
/// so an early `?` or a panic still ends it. A release can wait for the exit, so it is never made on the UI thread
/// (the reaper, or `spawn_tab` on its spawn thread).
pub(crate) struct HostRef(Option<Arc<HostProcess>>);

impl HostRef {
    pub(super) fn new(process: HostProcess) -> HostRef {
        HostRef(Some(Arc::new(process)))
    }

    /// A hold on a process `join_or_start` returned.
    pub(super) fn from_arc(process: Arc<HostProcess>) -> HostRef {
        HostRef(Some(process))
    }

    pub(super) fn process(&self) -> &HostProcess {
        self.0.as_deref().expect("a live HostRef holds its process")
    }

    /// Kills the process now, under its slot's lock, whatever the other holds (a stuck tab's reaper: the host has
    /// stopped reading, so every tab on it is lost).
    pub(super) fn kill_stuck(&self) {
        cef_hosts::kill_stuck(self.process());
    }

    /// Gives up this hold: the last one on a process ends it. The one release function.
    pub(crate) fn release(mut self) {
        self.release_hold();
    }

    fn release_hold(&mut self) {
        let Some(held) = self.0.take() else { return };
        match held.slot.clone() {
            Some(slot) => cef_hosts::release_slotted(held, &slot),
            // Exactly one of any number of simultaneous releases gets the process back.
            None => {
                if let Some(process) = Arc::into_inner(held) {
                    end_process(process);
                }
            }
        }
    }

    /// A second hold on the same process.
    #[cfg(test)]
    pub(super) fn another(&self) -> HostRef {
        HostRef(self.0.clone())
    }
}

impl Drop for HostRef {
    fn drop(&mut self) {
        self.release_hold();
    }
}

#[cfg(test)]
mod tests;
