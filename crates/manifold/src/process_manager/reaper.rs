//! Ending a view host: `ViewTab::end` (what its drop does) and the reaper thread that, off the UI thread, takes the
//! tab's last cookie pull, sends its `Shutdown`, releases its hold on the host process (`HostRef::release`, which ends
//! the process once no tab holds it: `end_process`) and removes the tab's frame files.

use super::host_process::HOST_EXIT_WAIT;
use super::*;
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::Instant;

/// How long the reaper waits for the tab's frame files to be unmapped, from the tab's `Shutdown`: the host unmaps them
/// as its browser closes, which is quick. A file still mapped after it is left to the startup sweep
/// (`sweep_frame_files`).
const FRAME_FILE_WAIT: Duration = Duration::from_secs(1);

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
    host: Option<HostRef>,
    writer: view_io::Writer,
    events_rx: mpsc::Receiver<ViewToHost>,
    frame_map: view_io::FrameMap,
    socket_id: String,
    jar: Option<crate::jar::HostJar>,
    lease: Option<site_data::ProfileLease>,
    /// Read before anything is sent: a stuck host is neither pulled nor waited for.
    stuck: bool,
}

impl Ending {
    fn take(tab: &mut ViewTab, stuck: bool) -> Ending {
        Ending {
            kind: tab.kind,
            host: tab.host.take(),
            writer: tab.writer.clone(),
            events_rx: std::mem::replace(&mut tab.events_rx, mpsc::channel().1),
            frame_map: std::mem::take(&mut tab.frame_map),
            socket_id: tab.socket_id.clone(),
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

    /// The thread body (module doc): the tab's last pull, its `Shutdown`, a kill of the process when the tab was stuck,
    /// the release of its hold, then its frame files, and only then the lease comes back, so a successor sees a root
    /// that its predecessor's process has let go of.
    fn run(mut self) -> Ended {
        let started = Instant::now();
        let last = match self.jar.take() {
            Some(host) if self.kind.desc().tags.has(Tag::Jars) && !self.stuck => {
                self.writer.send(&HostToView::Pull { last: true, deep: false });
                self.last_pull(started + HOST_EXIT_WAIT).map(|json| (host, json))
            }
            _ => None,
        };
        let shutdown = Instant::now();
        self.writer.shutdown();
        // A stuck host is not waited for: the kill below breaks its pipe, which ends the blocked write too (measured:
        // about 0.2 ms after the engine's end closes).
        if !self.stuck {
            self.writer.wait_finished(view_io::SHUTDOWN_FLUSH);
        }
        if let Some(host) = self.host.take() {
            if self.stuck {
                host.kill_stuck();
            }
            host.release();
        }
        // Ours is unmapped first; the host's mapping goes with its browser or process. Each tab names its files by its
        // own `socket_id`, so this never takes a sibling's. A file still mapped after `FRAME_FILE_WAIT` is the
        // startup sweep's.
        self.frame_map.clear();
        while manifold_view_protocol::remove_unused_frame_files(&self.socket_id) > 0
            && shutdown.elapsed() < FRAME_FILE_WAIT
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        Ended { last, lease: self.lease.take() }
    }

    /// The answer to `Pull { last: true, .. }`, until `deadline` or the host's end closes. A `Pulled { last: false }`
    /// (a periodic pull's, queued or in flight) is dropped: the final reply supersedes it; so is everything else.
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

/// Starts `e`'s reaper (`Ending::run`).
pub(super) fn spawn(e: Ending) -> std::io::Result<JoinHandle<Ended>> {
    std::thread::Builder::new().name("host reaper".into()).spawn(move || e.run())
}

impl ViewTab {
    /// Ends the host: a reaper thread pulls, shuts it down and waits for it (module doc), so the UI thread never
    /// waits. Drop calls it; a second call (or the drop after a quit's `end`) does nothing. A tab with no process (a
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
        if self.host.is_none() {
            self.writer.shutdown();
            return;
        }
        let label = self.kind.desc().label;
        match spawn(Ending::take(self, stuck)) {
            Ok(reaper) => REAPERS.lock().unwrap_or_else(|e| e.into_inner()).push(reaper),
            // Out of threads: the unstarted reaper's drop released the host (`HostRef`'s `Drop`), here on the UI
            // thread.
            Err(e) => eprintln!("couldn't start the {label} host reaper ({e}); released the host"),
        }
    }

    /// `end` on a tab with no process, with what its reaper would have handed back.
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
/// (quit; they run in parallel, so this is one reaper's worst case at most). A reaper that panicked is logged.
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
