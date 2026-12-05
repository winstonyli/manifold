//! Ending a view host: `ViewTab::end` (what its drop does) and the reaper thread that, off the UI thread, takes the
//! host's last cookie pull, sends `Shutdown`, waits for the host to exit and removes its frame file and cache folder.

use super::*;
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::Instant;

/// One budget per host, from its reaper's start: the last pull, the `Shutdown` flush and the exit wait all end by
/// then (spec "Ending a host"; plan D6). A healthy host answers and exits at once, so it costs nothing.
pub(super) const HOST_EXIT_WAIT: Duration = Duration::from_secs(2);

/// What a reaper hands back once joined (`join_reapers`): the host's last pull, with the binding it merges through.
pub(crate) struct Ended {
    pub last: Option<(crate::jar::HostJar, String)>,
    /// The host's persistent profile lease, `ending` until `App::apply_done` has merged `last` and drops it.
    pub lease: Option<site_data::ProfileLease>,
}

/// Every host-ending thread, Tcp hosts included. Folder removals and sweeps are on `CACHE_REMOVALS`.
pub(super) static REAPERS: Mutex<Vec<JoinHandle<Ended>>> = Mutex::new(Vec::new());

/// The parts of a `ViewTab` its reaper needs, taken out of fields that stay in place.
pub(super) struct Ending {
    kind: ViewKind,
    child: Option<Child>,
    writer: view_io::Writer,
    events_rx: mpsc::Receiver<ViewToHost>,
    frame_map: view_io::FrameMap,
    socket_id: String,
    cache_dir: Option<PathBuf>,
    profile_slot: Option<usize>,
    jar: Option<crate::jar::HostJar>,
    lease: Option<site_data::ProfileLease>,
    /// Read before anything is sent: a stuck host is neither pulled nor waited for.
    stuck: bool,
}

impl Ending {
    fn take(tab: &mut ViewTab, stuck: bool) -> Ending {
        Ending {
            kind: tab.kind,
            child: tab.child.take(),
            writer: tab.writer.clone(),
            events_rx: std::mem::replace(&mut tab.events_rx, mpsc::channel().1),
            frame_map: std::mem::take(&mut tab.frame_map),
            socket_id: tab.socket_id.clone(),
            cache_dir: tab.cache_dir.take(),
            profile_slot: tab.profile_slot.take(),
            jar: tab.jar.take(),
            lease: tab.lease.take(),
            stuck,
        }
    }

    /// A `fake_fed` tab's parts (it has no child), for the reaper tests.
    #[cfg(test)]
    pub(super) fn from_fake(tab: &mut ViewTab) -> Ending {
        tab.ended = true;
        Ending::take(tab, false)
    }

    /// The thread body (module doc).
    fn run(mut self) -> Ended {
        let deadline = Instant::now() + HOST_EXIT_WAIT;
        let last = match self.jar.take() {
            Some(host) if self.kind.desc().tags.has(Tag::Jars) && !self.stuck => {
                self.writer.send(&HostToView::Pull { last: true });
                self.last_pull(deadline).map(|json| (host, json))
            }
            _ => None,
        };
        self.writer.shutdown();
        // A stuck host is not waited for: the kill below breaks its pipe, which ends the blocked write too (measured:
        // about 0.2 ms after the engine's end closes).
        if !self.stuck {
            self.writer.wait_finished(view_io::SHUTDOWN_FLUSH);
        }
        if let Some(mut child) = self.child.take() {
            // A TCP host behind `wsl.exe` must exit on its own: killing the relay orphans the whole Linux-side tree
            // (fish, xvfb-run, Xvfb, the host), which `Shutdown` ends cleanly. Local hosts exit as fast.
            if self.stuck || !exited_by(&mut child, deadline) {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
        // The host has exited, so its frame file is no longer mapped by it; ours is dropped first. Each spawn names
        // its frame files by a fresh `socket_id`, so this never takes a successor's file.
        self.frame_map.clear();
        manifold_view_protocol::remove_frame_file(&self.socket_id);
        if let Some(dir) = self.cache_dir.take() {
            remove_cache_dir(dir, self.profile_slot.take());
        }
        Ended { last, lease: self.lease.take() }
    }

    /// The answer to `Pull { last: true }`, until `deadline` or the host's end closes. A `Pulled { last: false }` (a
    /// periodic pull's, queued or in flight) is dropped: the final reply supersedes it; so is everything else.
    fn last_pull(&self, deadline: Instant) -> Option<String> {
        loop {
            match self.events_rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(ViewToHost::Pulled { last: true, json }) => return Some(json),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
    }
}

/// A reaper that never ran (its thread could not start) still kills its host rather than leaving it running.
impl Drop for Ending {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Whether `child` exits by `deadline`. `std` has no timed wait, so it looks every 20 ms.
fn exited_by(child: &mut Child, deadline: Instant) -> bool {
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Err(_) => return false,
            Ok(None) if Instant::now() >= deadline => return false,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// Starts `e`'s reaper (`Ending::run`).
pub(super) fn spawn(e: Ending) -> std::io::Result<JoinHandle<Ended>> {
    std::thread::Builder::new().name("host reaper".into()).spawn(move || e.run())
}

impl ViewTab {
    /// Ends the host: a reaper thread pulls, shuts it down and waits for it (module doc), so the UI thread never
    /// waits. Drop calls it; a second call (or the drop after a quit's `end`) does nothing. A tab with no child (a
    /// `fake_fed` fake) only gets `Shutdown`.
    pub(crate) fn end(&mut self) {
        if std::mem::replace(&mut self.ended, true) {
            return;
        }
        // Read before `shutdown`, after which a writer never reads as unresponsive.
        let stuck = self.writer.is_unresponsive(Instant::now());
        if let Some(lease) = &mut self.lease {
            lease.end();
        }
        if self.child.is_none() {
            self.writer.shutdown();
            return;
        }
        let label = self.kind.desc().label;
        match spawn(Ending::take(self, stuck)) {
            Ok(reaper) => REAPERS.lock().unwrap_or_else(|e| e.into_inner()).push(reaper),
            // Out of threads: the unstarted reaper's drop killed the host (`Drop for Ending`).
            Err(e) => eprintln!("couldn't start the {label} host reaper ({e}); killed the host"),
        }
    }

    /// `end` on a childless tab, with what its reaper would have handed back.
    #[cfg(test)]
    pub(crate) fn end_for_test(&mut self) -> Ended {
        self.end();
        Ended { last: None, lease: self.lease.take() }
    }
}

impl Drop for ViewTab {
    fn drop(&mut self) {
        self.end();
    }
}

/// Joins the reapers: with `all` false only those already finished (`about_to_wait`), with `all` true every one
/// (quit; they run in parallel, so this is one shared `HOST_EXIT_WAIT` at most). A reaper that panicked is logged.
pub(crate) fn join_reapers(all: bool) -> Vec<Ended> {
    let joining: Vec<JoinHandle<Ended>> = {
        let mut list = REAPERS.lock().unwrap_or_else(|e| e.into_inner());
        let (done, running) = std::mem::take(&mut *list).into_iter().partition(|r| all || r.is_finished());
        *list = running;
        done
    };
    joining.into_iter().filter_map(|r| r.join().map_err(|_| eprintln!("a host reaper panicked")).ok()).collect()
}

#[cfg(test)]
mod tests;
