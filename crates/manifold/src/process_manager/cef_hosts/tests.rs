use super::*;
use crate::process_manager::site_data::{Claim, SiteData};
use crate::process_manager::tests::{fake_host, process_alive};
use crate::process_manager::{FakePeer, ViewTab};
use crate::store::testutil::temp_dir;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Barrier;
use std::time::Instant;

/// A child that outlives every test and ignores a `Shutdown`.
fn lingering(dir: &Path) -> Child {
    fake_host("ping -n 30 127.0.0.1 >nul", "sleep 30", &dir.join("host.log"))
}

/// A child that has exited by the time this returns.
fn exited(dir: &Path) -> Child {
    let mut child = fake_host("exit /b 0", "exit 0", &dir.join("host.log"));
    child.wait().unwrap();
    child
}

/// A slotted process around `child`, with a short exit wait; its control link is a fake tab's writer.
fn process_on(slot: &Arc<KeySlot>, child: Child, dir: &Path) -> (HostProcess, ViewTab, FakePeer) {
    let (tab, peer) = ViewTab::fake(ViewKind::Cef);
    let mut process = HostProcess::new(child, dir.join("host.log"), None, None);
    process.control = Some(tab.writer.clone());
    process.exit_wait = Some(Duration::from_millis(300));
    process.slot = Some(Arc::clone(slot));
    (process, tab, peer)
}

/// A process `join_or_start` has made current, as a `start` would have.
fn made(slot: &Arc<KeySlot>, child: Child, dir: &Path) -> (Arc<HostProcess>, ViewTab, FakePeer) {
    let (process, tab, peer) = process_on(slot, child, dir);
    let process = Arc::new(process);
    *locked(&slot.live) = Arc::downgrade(&process);
    (process, tab, peer)
}

fn shutdowns(peer: &mut FakePeer) -> usize {
    peer.sent().iter().filter(|m| matches!(m, HostToView::Shutdown)).count()
}

/// Fails the test run instead of hanging it: aborts the test binary unless the returned guard drops within 60 s. A
/// deadlocked slot would otherwise hang `cargo test`, and a scoped thread can't be abandoned.
#[must_use]
fn watchdog(what: &'static str) -> std::sync::mpsc::Sender<()> {
    let (guard, dropped) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if dropped.recv_timeout(Duration::from_secs(60)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            eprintln!("{what}: still running after 60 s, a deadlock");
            std::process::abort();
        }
    });
    guard
}

/// Waits until `done`, up to 20 s.
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn two_restarts_after_a_crash_start_one_process() {
    let _watchdog = watchdog("two_restarts_after_a_crash_start_one_process");
    let dir = temp_dir("cef_hosts_two_restarts");
    let slot = Arc::new(KeySlot::default());

    // Two tabs restart at once onto a crashed process: one start, the other joins it.
    let (dead, _tab, _peer) = made(&slot, exited(&dir), &dir);
    let ends = Arc::clone(&dead.ends);
    let starts = AtomicUsize::new(0);
    let barrier = Barrier::new(2);
    let results: Vec<Arc<HostProcess>> = std::thread::scope(|scope| {
        let calls: Vec<_> = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    join_or_start(Some(&slot), |slot| {
                        starts.fetch_add(1, Ordering::SeqCst);
                        let (process, _tab, _peer) = process_on(slot.as_ref().unwrap(), lingering(&dir), &dir);
                        // The tab and peer stay alive with the process only through its control writer.
                        Ok(Arc::new(process))
                    })
                    .unwrap_or_else(|e| panic!("{e}"))
                })
            })
            .collect();
        calls.into_iter().map(|call| call.join().unwrap()).collect()
    });
    assert_eq!(starts.load(Ordering::SeqCst), 1, "one start for two restarts");
    assert!(Arc::ptr_eq(&results[0], &results[1]), "the other call joined it");
    for process in results {
        HostRef::from_arc(process).release();
    }
    HostRef::from_arc(dead).release();
    assert_eq!(ends.load(Ordering::SeqCst), 1, "the old process was ended once");

    // A second holder of the dead process lets go while `start` runs: the old process ends exactly once, by the last.
    let (dead, _tab, _peer) = made(&slot, exited(&dir), &dir);
    let ends = Arc::clone(&dead.ends);
    let other = HostRef::from_arc(Arc::clone(&dead));
    let (started, release) = (Barrier::new(2), Barrier::new(2));
    let renewed = std::thread::scope(|scope| {
        let letting_go = scope.spawn(|| {
            started.wait();
            other.release();
            release.wait();
        });
        let renewed = join_or_start(Some(&slot), |slot| {
            started.wait();
            release.wait();
            let (process, _tab, _peer) = process_on(slot.as_ref().unwrap(), lingering(&dir), &dir);
            Ok(Arc::new(process))
        })
        .unwrap_or_else(|e| panic!("{e}"));
        letting_go.join().unwrap();
        renewed
    });
    assert!(!Arc::ptr_eq(&renewed, &dead), "a new process");
    assert_eq!(ends.load(Ordering::SeqCst), 0, "the test's own hold is still on the old process");
    HostRef::from_arc(dead).release();
    assert_eq!(ends.load(Ordering::SeqCst), 1, "ended once, by the last release");
    HostRef::from_arc(renewed).release();

    // A running child whose control link dropped is not joined: its tree is gone before `start` runs.
    let child = lingering(&dir);
    let old_pid = child.id();
    let (old, _tab, _peer) = made(&slot, child, &dir);
    old.control_closed.store(true, Ordering::SeqCst);
    let renewed = join_or_start(Some(&slot), |slot| {
        assert!(!process_alive(old_pid), "the old process was killed before `start`");
        let (process, _tab, _peer) = process_on(slot.as_ref().unwrap(), lingering(&dir), &dir);
        Ok(Arc::new(process))
    })
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(!Arc::ptr_eq(&renewed, &old));
    HostRef::from_arc(old).release();
    HostRef::from_arc(renewed).release();
    let _ = std::fs::remove_dir_all(dir);
}

/// The child has exited but its tree still has a member (a Chromium subprocess holding the root): the tree is empty
/// before `start` runs.
#[cfg(windows)]
#[test]
fn a_dead_process_whose_tree_has_a_member_is_emptied_before_start() {
    use manifold_view_protocol::job::kill_on_close;
    let dir = temp_dir("cef_hosts_tree");
    let slot = Arc::new(KeySlot::default());
    let (process, _tab, _peer) = process_on(&slot, exited(&dir), &dir);
    let mut process = process;
    let tree = kill_on_close("test tree").expect("a job");
    let member = lingering(&dir);
    let member_pid = member.id();
    tree.assign_child(&member).unwrap();
    process.tree = Some(tree);
    let old = Arc::new(process);
    *locked(&slot.live) = Arc::downgrade(&old);
    let renewed = join_or_start(Some(&slot), |slot| {
        assert_eq!(old.tree.as_ref().unwrap().active_processes(), 0, "the tree is empty");
        assert!(!process_alive(member_pid));
        let (process, _tab, _peer) = process_on(slot.as_ref().unwrap(), lingering(&dir), &dir);
        Ok(Arc::new(process))
    })
    .unwrap_or_else(|e| panic!("{e}"));
    drop(member);
    HostRef::from_arc(old).release();
    HostRef::from_arc(renewed).release();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_failed_start_ends_its_child_and_returns() {
    let dir = temp_dir("cef_hosts_failed_start");
    let slot = Arc::new(KeySlot::default());
    let child = lingering(&dir);
    let child_pid = child.id();
    let begun = Instant::now();
    let failed = join_or_start(Some(&slot), |slot| {
        let (process, _tab, _peer) = process_on(slot.as_ref().unwrap(), child, &dir);
        // The control accept failed: the start ends its own process and returns.
        end_process(process);
        Err(std::io::Error::other("control accept failed").into())
    });
    assert!(failed.is_err());
    assert!(begun.elapsed() < Duration::from_secs(20));
    assert!(!process_alive(child_pid), "the child was ended");
    let starts = AtomicUsize::new(0);
    let next = join_or_start(Some(&slot), |slot| {
        starts.fetch_add(1, Ordering::SeqCst);
        let (process, _tab, _peer) = process_on(slot.as_ref().unwrap(), lingering(&dir), &dir);
        Ok(Arc::new(process))
    })
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(starts.load(Ordering::SeqCst), 1, "the next call on the root starts");
    HostRef::from_arc(next).release();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_failed_tab_accept_defers_claims_until_released() {
    let dir = temp_dir("cef_hosts_failed_accept");
    let site = SiteData::for_test(dir.join("site"));
    let key = crate::jar::ProfileKey { jar: crate::card_id::testutil::node(1), gen: 0 };
    let id = site_data::ProfileId::cef(key);
    let claim = || match site.claim(ViewKind::Cef, Some(key), false) {
        Claim::Seat(profile) => Some(profile.lease),
        Claim::Defer => None,
        Claim::Throwaway => panic!("a CEF root persists"),
    };
    let mut lease = claim().expect("a first seat");
    let slot = lease.slot.clone().expect("a CEF lease has the root's slot");
    let child = lingering(&dir);
    let child_pid = child.id();
    let process = join_or_start(Some(&slot), |slot| {
        let (process, _tab, _peer) = process_on(slot.as_ref().unwrap(), child, &dir);
        Ok(Arc::new(process))
    })
    .unwrap_or_else(|e| panic!("{e}"));
    // The tab's accept failed: the lease ends first, so a claim defers, then the hold is released.
    let host = HostRef::from_arc(process);
    lease.end();
    assert!(claim().is_none(), "a claim on the ending root defers");
    let releasing = std::thread::spawn(move || host.release());
    // While the release runs (the child ignores `Shutdown` for its exit wait), claims still defer, and no start ran.
    assert!(claim().is_none());
    releasing.join().unwrap();
    assert!(!process_alive(child_pid), "the old child exited before the root was free");
    assert!(claim().is_none(), "the lease is still held");
    drop(lease);
    assert_eq!(site.live(id), (0, 0));
    let again = claim().expect("free once the lease is dropped");
    drop(again);

    // A joiner that retries successfully keeps its lease running: (1, 0), and a later claim joins.
    let joiner = claim().expect("a seat");
    let slot = joiner.slot.clone().unwrap();
    let (old, _tab, _peer) = made(&slot, lingering(&dir), &dir);
    old.control_closed.store(true, Ordering::SeqCst);
    HostRef::from_arc(old).release();
    let renewed = join_or_start(Some(&slot), |slot| {
        let (process, _tab, _peer) = process_on(slot.as_ref().unwrap(), lingering(&dir), &dir);
        Ok(Arc::new(process))
    })
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(site.live(id), (1, 0));
    let next = claim().expect("a joiner seat");
    assert_eq!(next.seed, site_data::Seed::Join);
    drop(next);
    HostRef::from_arc(renewed).release();
    drop(joiner);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_join_racing_the_last_close_waits_for_the_exit() {
    let dir = temp_dir("cef_hosts_racing_close");
    let slot = Arc::new(KeySlot::default());

    // The last reaper holds the slot in `end_process`: a join returns only after the old child has exited.
    let child = lingering(&dir);
    let old_pid = child.id();
    let (old, _tab, _peer) = made(&slot, child, &dir);
    let ends = Arc::clone(&old.ends);
    let host = HostRef::from_arc(old);
    let reaper = std::thread::spawn(move || host.release());
    wait_until("the release never reached end_process", || ends.load(Ordering::SeqCst) == 1);
    let renewed = join_or_start(Some(&slot), |slot| {
        assert!(!process_alive(old_pid), "the old child had exited");
        let (process, _tab, _peer) = process_on(slot.as_ref().unwrap(), lingering(&dir), &dir);
        Ok(Arc::new(process))
    })
    .unwrap_or_else(|e| panic!("{e}"));
    reaper.join().unwrap();
    HostRef::from_arc(renewed).release();

    // The siblings released first (`into_inner` gave `None`), then the joiner's own release is the last: it sends
    // the control `Shutdown`, and a concurrent join waits for the exit.
    let child = lingering(&dir);
    let old_pid = child.id();
    let (old, _tab, mut peer) = made(&slot, child, &dir);
    let ends = Arc::clone(&old.ends);
    let (first, last) = (HostRef::from_arc(Arc::clone(&old)), HostRef::from_arc(old));
    first.release();
    assert_eq!(ends.load(Ordering::SeqCst), 0, "a sibling still holds it");
    let reaper = std::thread::spawn(move || last.release());
    wait_until("the last release never reached end_process", || ends.load(Ordering::SeqCst) == 1);
    let renewed = join_or_start(Some(&slot), |slot| {
        assert!(!process_alive(old_pid), "the old child had exited");
        let (process, _tab, _peer) = process_on(slot.as_ref().unwrap(), lingering(&dir), &dir);
        Ok(Arc::new(process))
    })
    .unwrap_or_else(|e| panic!("{e}"));
    reaper.join().unwrap();
    assert_eq!(shutdowns(&mut peer), 1, "the last release sent the control Shutdown");
    HostRef::from_arc(renewed).release();
    let _ = std::fs::remove_dir_all(dir);
}

/// The sequence `spawn_cef_tab`'s retry follows: the join check passed, the control link then ended, and the joiner's
/// accept fails at once instead of at `LOCAL_CONNECT_TIMEOUT`; it releases its hold and joins again, which starts.
#[test]
fn a_join_onto_a_dying_process_retries_once() {
    let dir = temp_dir("cef_hosts_dying");
    let slot = Arc::new(KeySlot::default());
    let (old, _tab, _peer) = made(&slot, lingering(&dir), &dir);
    let joined = join_or_start(Some(&slot), |_| panic!("a live process is joined, not started over")).unwrap();
    assert!(Arc::ptr_eq(&joined, &old));
    let host = HostRef::from_arc(joined);
    old.control_closed.store(true, Ordering::SeqCst);
    let listeners = transport::listen_local_pair(&format!("test-cef-dying-{}", std::process::id())).unwrap();
    let begun = Instant::now();
    let accepted = connect_host(&listeners, host.process(), LOCAL_CONNECT_TIMEOUT);
    assert!(accepted.is_err());
    assert!(begun.elapsed() < LOCAL_CONNECT_TIMEOUT / 2, "failed at once, not at the timeout: {:?}", begun.elapsed());
    assert!(is_dead(host.process()), "the process reads dead, so the joiner retries");
    host.release();
    let starts = AtomicUsize::new(0);
    let renewed = join_or_start(Some(&slot), |slot| {
        starts.fetch_add(1, Ordering::SeqCst);
        let (process, _tab, _peer) = process_on(slot.as_ref().unwrap(), lingering(&dir), &dir);
        Ok(Arc::new(process))
    })
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert!(!Arc::ptr_eq(&renewed, &old));
    HostRef::from_arc(old).release();
    HostRef::from_arc(renewed).release();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_stuck_tab_kills_its_shared_process() {
    let _watchdog = watchdog("a_stuck_tab_kills_its_shared_process");
    let dir = temp_dir("cef_hosts_stuck");
    let slot = Arc::new(KeySlot::default());
    let child = lingering(&dir);
    let child_pid = child.id();
    let (process, _tab, _peer) = made(&slot, child, &dir);
    let stuck = HostRef::from_arc(Arc::clone(&process));
    let sibling = HostRef::from_arc(process);

    // The kill waits for the slot's lock: a start in flight finishes first.
    let slot_lock = locked(&slot.lock);
    std::thread::scope(|scope| {
        let killing = scope.spawn(|| stuck.kill_stuck());
        std::thread::sleep(Duration::from_millis(300));
        assert!(process_alive(child_pid), "no kill while the slot's lock is held");
        drop(slot_lock);
        killing.join().unwrap();
    });
    assert!(!process_alive(child_pid), "the shared child was killed whatever the hold count");

    // Never joined afterwards: the next call starts a new process.
    let starts = AtomicUsize::new(0);
    let renewed = join_or_start(Some(&slot), |slot| {
        starts.fetch_add(1, Ordering::SeqCst);
        let (process, _tab, _peer) = process_on(slot.as_ref().unwrap(), lingering(&dir), &dir);
        Ok(Arc::new(process))
    })
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    stuck.release();
    sibling.release();
    HostRef::from_arc(renewed).release();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_join_start_seeds_the_process_before_its_first_browser() {
    let (tab, mut peer) = ViewTab::fake(ViewKind::Cef);
    open_browser(&tab.writer, Some(r#"{"replace":false,"cookies":[]}"#), "sock-1", "https://a/");
    let sent = peer.sent();
    assert_eq!(sent.len(), 2);
    assert!(matches!(&sent[0], HostToView::Seed(json) if json.contains(r#""replace":false"#)), "the seed comes first");
    assert!(matches!(&sent[1], HostToView::OpenBrowser { socket_id, initial_url }
        if socket_id == "sock-1" && initial_url == "https://a/"));

    // No process seed (any other start, and every joiner): only the browser.
    let (tab, mut peer) = ViewTab::fake(ViewKind::Cef);
    open_browser(&tab.writer, None, "sock-2", "https://b/");
    let sent = peer.sent();
    assert_eq!(sent.len(), 1);
    assert!(matches!(&sent[0], HostToView::OpenBrowser { socket_id, .. } if socket_id == "sock-2"));
}

#[test]
fn an_unslotted_spawn_always_starts_with_no_slot() {
    let dir = temp_dir("cef_hosts_unslotted");
    for _ in 0..2 {
        let (process, _tab, _peer) = process_on(&Arc::new(KeySlot::default()), lingering(&dir), &dir);
        let mut process = process;
        process.slot = None;
        let got = join_or_start(None, |slot| {
            assert!(slot.is_none());
            Ok(Arc::new(process))
        })
        .unwrap_or_else(|e| panic!("{e}"));
        HostRef::from_arc(got).release();
    }
    let _ = std::fs::remove_dir_all(dir);
}
