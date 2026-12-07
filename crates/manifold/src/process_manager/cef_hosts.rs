//! One CEF process per persistent jar root (plan `docs/superpowers/plans/2026-12-06-page-asks-phase2.md` D2). Every CEF
//! tab seated on a root shares the process that holds it; a `KeySlot` per root serializes the process's start, its
//! joins and its end, so two processes never open one root: not after a crash (two tabs restarting at once), and not
//! when a last close races a join.

use super::host_process::{end_process, HostProcess};
use super::*;
use std::sync::{Mutex, MutexGuard, PoisonError, Weak};

/// A persistent root's process slot, kept in the lease registry's entry for the root (`site_data::Live::slot`) and
/// cloned into each lease of it (`ProfileLease::slot`), so a tab reaches it from the lease it carries.
#[derive(Default, Debug)]
pub(crate) struct KeySlot {
    /// "The slot's lock": held across a start, a join's check and an end. Never held while the registry's is taken.
    lock: Mutex<()>,
    /// The root's current process; guards only the `Weak`, for one read or write at a time.
    live: Mutex<Weak<HostProcess>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl KeySlot {
    /// Whether `process` is the slot's current process.
    fn is_current(&self, process: &Arc<HostProcess>) -> bool {
        Weak::ptr_eq(&locked(&self.live), &Arc::downgrade(process))
    }
}

/// Whether a process can no longer serve a browser: its child exited, or its control link ended (a crashing host
/// closes its pipes before its process object is signalled, so the child alone would read as alive).
fn is_dead(process: &HostProcess) -> bool {
    process.exit_status().is_some() || process.control_is_closed()
}

/// The root's live process, or one `start` makes (D2). `slot: None` always starts, with no slot. A live process is
/// joined as it is; a dead one is killed whole (its tree, so the root's locks are let go) before `start` runs, and is
/// released after the slot's lock is. `start` receives the slot to store in the process it makes, runs under the lock
/// and ends its own failed process (`end_process`); it never releases a `HostRef`, as the lock is held.
pub(crate) fn join_or_start(
    slot: Option<&Arc<KeySlot>>,
    start: impl FnOnce(Option<Arc<KeySlot>>) -> Result<Arc<HostProcess>, SpawnError>,
) -> Result<Arc<HostProcess>, SpawnError> {
    let Some(slot) = slot else { return start(None) };
    let (outcome, dead) = {
        let _held = locked(&slot.lock);
        join_or_start_locked(slot, start)
    };
    // After the unlock: a release can wait for the exit, and takes the slot's lock itself.
    if let Some(dead) = dead {
        HostRef::from_arc(dead).release();
    }
    outcome
}

/// `join_or_start` with the slot's lock held: the outcome, and the dead process to release once unlocked.
fn join_or_start_locked(
    slot: &Arc<KeySlot>,
    start: impl FnOnce(Option<Arc<KeySlot>>) -> Result<Arc<HostProcess>, SpawnError>,
) -> (Result<Arc<HostProcess>, SpawnError>, Option<Arc<HostProcess>>) {
    let current = locked(&slot.live).upgrade();
    let mut dead = None;
    if let Some(process) = current {
        if !is_dead(&process) {
            return (Ok(process), None);
        }
        // No longer the slot's, so its release (below) ends it outside the lock.
        *locked(&slot.live) = Weak::new();
        if !process.kill_now() {
            eprintln!("cef host: the old process's tree outlived its kill; not starting on its root");
            let held = std::io::Error::other("the profile's previous browser process is still ending; try again");
            return (Err(held.into()), Some(process));
        }
        dead = Some(process);
    }
    let started = start(Some(Arc::clone(slot)));
    if let Ok(process) = &started {
        *locked(&slot.live) = Arc::downgrade(process);
    }
    (started, dead)
}

/// Gives up a hold on a slotted process (`HostRef::release`): the last hold ends it under the slot's lock, so a
/// concurrent `join_or_start` either upgraded first (and the process lives on) or waits until the old process has
/// exited and starts a new one. A process that is no longer the slot's was found dead by a restart: it is ended
/// outside every lock.
pub(super) fn release_slotted(held: Arc<HostProcess>, slot: &Arc<KeySlot>) {
    let guard = slot.is_current(&held).then(|| locked(&slot.lock));
    // Checked again under the lock: a restart may have emptied the slot between the two reads.
    let still_current = guard.is_some() && slot.is_current(&held);
    let guard = guard.filter(|_| still_current);
    // Exactly one of any number of simultaneous releases gets the process back.
    if let Some(process) = Arc::into_inner(held) {
        end_process(process);
    }
    drop(guard);
}

/// Kills a process whose tab is stuck, under its slot's lock (`ViewTab::end`'s reaper): the next `join_or_start` then
/// sees it dead, and a racing one never joins it.
pub(super) fn kill_stuck(process: &HostProcess) {
    let _held = process.slot.as_ref().map(|slot| locked(&slot.lock));
    process.kill_now();
}

/// What a tab says on its process's control link to get its browser opened. A starter of a `Join` lease has
/// `process_seed` (the jar as it is), sent first so every browser of the new process loads after it (D2); a joiner and
/// any other starter send only `OpenBrowser`.
pub(super) fn open_browser(control: &view_io::Writer, process_seed: Option<&str>, socket_id: &str, initial_url: &str) {
    if let Some(seed) = process_seed {
        control.send(&HostToView::Seed(seed.to_owned()));
    }
    control.send(&HostToView::OpenBrowser { socket_id: socket_id.to_owned(), initial_url: initial_url.to_owned() });
}

/// Spawns a tab on a CEF process (D2): the root's live process when the tab has a slot and one runs, else a new one;
/// then the tab's own pair of connections, opened by its own `OpenBrowser`. A tab that gives up after `join_or_start`
/// ended its lease first (so a `claim` on the root answers `Defer`), releases its hold, and drops the lease only once
/// the release has returned: dropped first, a last lease would remove the registry's entry, and the slot with it, while
/// the process is still ending, and a new claim would start a second process on the root.
pub(super) fn spawn_cef_tab(mut spawn: HostSpawn) -> Result<ViewTab, SpawnError> {
    // The persistent profile's folder and the lease this tab holds; a throwaway spawn has neither, and no slot.
    let (dir, mut lease) = match spawn.profile.take() {
        Some(site_data::PersistentProfile { dir, lease }) => (Some(dir), Some(lease)),
        None => (None, None),
    };
    let slot = lease.as_ref().and_then(|lease| lease.slot.clone());
    let process_seed = spawn.process_seed.take();
    let mut retried = false;
    loop {
        // Listening before the browser is opened, so the host's dial finds the pair.
        let tab_listeners = transport::listen_local_pair(&spawn.socket_id)?;
        let mut started = false;
        let joined = join_or_start(slot.as_ref(), |slot| {
            started = true;
            // `prepare_cef` takes the profile and hands its lease back with the process.
            spawn.profile =
                lease.take().zip(dir.clone()).map(|(lease, dir)| site_data::PersistentProfile { dir, lease });
            start_process_on_control(&mut spawn, slot, process_seed.as_deref(), &mut lease)
        });
        let host = HostRef::from_arc(joined?);
        if !started {
            if let Some(control) = &host.process().control {
                open_browser(control, None, &spawn.socket_id, &spawn.initial_url);
            }
        }
        match connect_host(&tab_listeners, host.process(), LOCAL_CONNECT_TIMEOUT) {
            Ok((to_view, from_view)) => {
                let settings = spawn.settings.clone();
                let tab = tab_on(spawn, host, lease, to_view, from_view);
                // Settings apply process-wide from the process's start, which may have had older ones that the tab's
                // own diff (`ViewTab::set_settings`) would never resend.
                if !started {
                    tab.writer.send(&HostToView::SetSettings(settings));
                }
                return Ok(tab);
            }
            Err(e) => {
                // One retry: a restart can reach `join_or_start` before the control reader noted the crash, and
                // join the dying process. This tab keeps its lease running and tries a new socket id.
                if !started && !retried && is_dead(host.process()) {
                    retried = true;
                    host.release();
                    spawn.socket_id = fresh_socket_id(spawn.tab_id);
                    continue;
                }
                if let Some(lease) = &mut lease {
                    lease.end();
                }
                host.release();
                drop(lease);
                return Err(e.into());
            }
        }
    }
}

/// `join_or_start`'s `start` for a CEF process: spawns it, accepts its control link, and sends `OpenBrowser` for this
/// tab (after the process seed, if any). The lease `prepare` took goes to `lease`. A failure ends the process
/// (`end_process`), never `release`: the slot's lock is held.
fn start_process_on_control(
    spawn: &mut HostSpawn,
    slot: Option<Arc<KeySlot>>,
    process_seed: Option<&str>,
    lease: &mut Option<site_data::ProfileLease>,
) -> Result<Arc<HostProcess>, SpawnError> {
    let control_id = fresh_socket_id(spawn.tab_id);
    let control_listeners = transport::listen_local_pair(&control_id)?;
    let (mut process, started) = start_process(spawn, &control_id)?;
    *lease = started;
    process.slot = slot;
    let (to_host, from_host) = match connect_host(&control_listeners, &process, LOCAL_CONNECT_TIMEOUT) {
        Ok(pair) => pair,
        Err(e) => {
            end_process(process);
            return Err(e.into());
        }
    };
    // Nothing comes back on the control link: its reader only notes when it ends.
    spawn_reader_thread(
        from_host,
        view_io::FrameSlot::default(),
        HostRuntime::Native,
        Arc::new(|| {}),
        Some(Arc::clone(&process.control_closed)),
    );
    let control = view_io::Writer::spawn(to_host, &format!("engine control writer {control_id}"));
    open_browser(&control, process_seed, &spawn.socket_id, &spawn.initial_url);
    process.control = Some(control);
    Ok(Arc::new(process))
}

#[cfg(test)]
mod tests;
