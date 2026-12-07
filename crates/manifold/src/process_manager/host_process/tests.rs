use super::*;
use crate::process_manager::tests::{fake_host, process_alive};
use crate::store::testutil::temp_dir;
use std::sync::atomic::Ordering;
use std::sync::Barrier;

/// A child that outlives every test and ignores a `Shutdown`.
fn lingering(dir: &Path) -> Child {
    fake_host("ping -n 30 127.0.0.1 >nul", "sleep 30", &dir.join("host.log"))
}

/// A process around `child` whose control link is a fake tab's writer, with a short exit wait.
fn process_of(child: Child, dir: &Path, wait: Duration) -> (HostProcess, ViewTab, FakePeer) {
    let (tab, peer) = ViewTab::fake(ViewKind::Cef);
    let mut process = HostProcess::new(child, dir.join("host.log"), None, None);
    process.control = Some(tab.writer.clone());
    process.exit_wait = Some(wait);
    (process, tab, peer)
}

fn shutdowns(peer: &mut FakePeer) -> usize {
    peer.sent().iter().filter(|m| matches!(m, HostToView::Shutdown)).count()
}

#[test]
fn the_last_arc_ends_the_process_once() {
    let dir = temp_dir("host_process_once");
    for released_by_drop in [false, true] {
        let cache = dir.join(if released_by_drop { "cache-drop" } else { "cache-release" });
        std::fs::create_dir_all(&cache).unwrap();
        let slot = claim_webview2_slot(&dir);
        let child = lingering(&dir);
        let pid = child.id();
        let (mut process, _tab, mut peer) = process_of(child, &dir, Duration::from_millis(300));
        process.cache_dir = Some(cache.clone());
        process.profile_slot = Some(slot);
        let ends = Arc::clone(&process.ends);
        let first = HostRef::new(process);
        let second = first.another();
        let barrier = Arc::new(Barrier::new(2));
        let releases: Vec<_> = [first, second]
            .into_iter()
            .map(|hold| {
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    if released_by_drop {
                        drop(hold);
                    } else {
                        hold.release();
                    }
                })
            })
            .collect();
        for release in releases {
            release.join().unwrap();
        }
        assert_eq!(ends.load(Ordering::SeqCst), 1, "one end_process (drop: {released_by_drop})");
        assert_eq!(shutdowns(&mut peer), 1, "one control Shutdown (drop: {released_by_drop})");
        assert!(!process_alive(pid), "the child was ended (drop: {released_by_drop})");
        finish_cache_removals();
        assert!(!cache.exists(), "the cache folder was removed (drop: {released_by_drop})");
        assert!(!profiles::webview2_slot_busy(slot), "the profile slot was freed (drop: {released_by_drop})");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn end_process_waits_its_exit_wait_then_kills() {
    let dir = temp_dir("host_process_wait");
    let wait = Duration::from_millis(600);
    // With a control link: the Shutdown is sent, and a child that ignores it lives until the wait is over.
    let child = lingering(&dir);
    let pid = child.id();
    let (process, _tab, mut peer) = process_of(child, &dir, wait);
    let started = Instant::now();
    end_process(process);
    assert!(started.elapsed() >= wait, "waited {:?} for a child that ignores Shutdown", started.elapsed());
    assert_eq!(shutdowns(&mut peer), 1);
    assert!(!process_alive(pid));
    // Without one nothing is sent, and the same wait applies.
    let child = lingering(&dir);
    let pid = child.id();
    let mut process = HostProcess::new(child, dir.join("host.log"), None, None);
    process.exit_wait = Some(wait);
    let started = Instant::now();
    end_process(process);
    assert!(started.elapsed() >= wait, "waited {:?} with no control link", started.elapsed());
    assert!(!process_alive(pid));
    // A child that exits on its own ends the wait at once.
    let child = fake_host("exit /b 0", "exit 0", &dir.join("host.log"));
    let mut process = HostProcess::new(child, dir.join("host.log"), None, None);
    process.exit_wait = Some(Duration::from_secs(60));
    let started = Instant::now();
    end_process(process);
    assert!(started.elapsed() < Duration::from_secs(20), "an exited child is not waited for");
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(windows)]
#[test]
fn kill_now_returns_once_every_tree_member_exited() {
    use manifold_view_protocol::job::kill_on_close;
    let dir = temp_dir("host_process_tree");
    let marker = dir.join("grandchild-started");
    // `cmd` starts a grandchild after a pause, so it is created after the child was put in its jobs.
    let script = format!("ping -n 2 127.0.0.1 >nul & echo x > \"{}\" & ping -n 30 127.0.0.1 >nul", marker.display());
    let members_by_deadline = |tree: &manifold_view_protocol::job::Job, want: u32| {
        let deadline = Instant::now() + Duration::from_secs(20);
        while tree.active_processes() < want || !marker.exists() {
            assert!(Instant::now() < deadline, "the grandchild never started");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    for in_another_job_first in [false, true] {
        let _ = std::fs::remove_file(&marker);
        let child = fake_host(&script, "sleep 30", &dir.join("host.log"));
        let pid = child.id();
        let mut process = HostProcess::new(child, dir.join("host.log"), None, None);
        // The CEF host's own `assign_self` may win the race: its job is then the innermost one `tree` nests under.
        let other = in_another_job_first.then(|| kill_on_close("test host job").unwrap());
        if let Some(other) = &other {
            other.assign_child(process.child().as_ref().unwrap()).unwrap();
        }
        process.make_tree().unwrap();
        let tree = process.tree.as_ref().unwrap();
        members_by_deadline(tree, 2);
        let started = Instant::now();
        assert!(process.kill_now(), "the tree emptied (another job first: {in_another_job_first})");
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(process.tree.as_ref().unwrap().active_processes(), 0, "every member exited");
        assert!(process.exit_status().is_some(), "and the child reads as exited");
        assert!(!process_alive(pid));
        let started = Instant::now();
        assert!(process.kill_now(), "a second call");
        assert!(started.elapsed() < Duration::from_secs(1));
        end_process(process);
    }
    // A tree no process joined.
    let child = fake_host("exit /b 0", "exit 0", &dir.join("host.log"));
    let mut process = HostProcess::new(child, dir.join("host.log"), None, None);
    process.tree = kill_on_close("empty test tree");
    let started = Instant::now();
    assert!(process.kill_now());
    assert!(started.elapsed() < Duration::from_secs(1));
    let _ = std::fs::remove_dir_all(dir);
}
