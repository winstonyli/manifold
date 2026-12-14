use super::*;
use crate::card_id::testutil::node;
use crate::jar::{HostJar, ProfileKey, TabCookies};
use crate::process_manager::site_data::ProfileId;
use std::time::Instant;

const WAIT: Duration = Duration::from_secs(10);

/// A fake host of `kind` bound to a jar, its engine end, its event feed and the parts a reaper takes.
fn ending(kind: ViewKind) -> (Ending, FakePeer, mpsc::Sender<ViewToHost>, ViewTab) {
    let (mut tab, peer, feed) = ViewTab::fake_fed(kind);
    tab.jar = Some(HostJar { key: ProfileKey { jar: node(7), gen: 0 }, cookies: TabCookies::default(), tab: node(1) });
    (Ending::from_fake(&mut tab), peer, feed, tab)
}

/// Reads the engine end until `want` arrives, within `WAIT`; panics with what came instead.
fn await_msg(peer: &mut FakePeer, want: impl Fn(&HostToView) -> bool) {
    let deadline = Instant::now() + WAIT;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        if let Ok(msg) = peer.recv() {
            if want(&msg) {
                return;
            }
            seen.push(msg);
        }
    }
    panic!("never arrived; saw {seen:?}");
}

fn is_last_pull(msg: &HostToView) -> bool {
    matches!(msg, HostToView::Pull { last: true, .. })
}

fn shutdowns(sent: &[HostToView]) -> usize {
    sent.iter().filter(|m| matches!(m, HostToView::Shutdown)).count()
}

#[test]
fn reaper_pulls_then_shuts_down_and_returns_the_last_pull() {
    let (e, mut peer, feed, _tab) = ending(ViewKind::Webview2);
    let reaper = spawn(e).unwrap();
    await_msg(&mut peer, is_last_pull);
    feed.send(ViewToHost::Pulled { last: true, json: "[]".into() }).unwrap();
    let ended = reaper.join().unwrap();
    let after = peer.sent();
    assert!(matches!(after.last(), Some(HostToView::Shutdown)), "Shutdown after the pull: {after:?}");
    let (host, json) = ended.last.expect("the last pull");
    assert_eq!((host.key.jar, json.as_str()), (node(7), "[]"));
}

#[test]
fn stale_periodic_pulled_is_not_the_final_reply() {
    let (e, mut peer, feed, _tab) = ending(ViewKind::Webview2);
    feed.send(ViewToHost::Pulled { last: false, json: "[stale]".into() }).unwrap();
    let reaper = spawn(e).unwrap();
    await_msg(&mut peer, is_last_pull);
    feed.send(ViewToHost::Pulled { last: false, json: "[stale]".into() }).unwrap();
    feed.send(ViewToHost::Pulled { last: true, json: "[]".into() }).unwrap();
    let (_, json) = reaper.join().unwrap().last.expect("the last pull");
    assert_eq!(json, "[]");
}

#[test]
fn silent_host_is_shut_down_once_its_budget_ends() {
    let (e, mut peer, _feed, _tab) = ending(ViewKind::Webview2);
    let reaper = spawn(e).unwrap();
    await_msg(&mut peer, is_last_pull);
    let ended = reaper.join().unwrap();
    assert_only_shutdown(&peer.sent());
    assert!(ended.last.is_none());
}

#[test]
fn crashed_host_ends_the_pull_wait_early() {
    let (e, mut peer, feed, _tab) = ending(ViewKind::Webview2);
    let reaper = spawn(e).unwrap();
    await_msg(&mut peer, is_last_pull);
    drop(feed);
    assert!(reaper.join().unwrap().last.is_none());
}

#[test]
fn stuck_host_ends_without_a_pull() {
    let (mut e, mut peer, _feed, _tab) = ending(ViewKind::Webview2);
    e.stuck = true;
    let ended = spawn(e).unwrap().join().unwrap();
    assert_only_shutdown(&peer.sent());
    assert!(ended.last.is_none());
}

#[test]
fn host_without_tag_jars_is_never_pulled() {
    let (e, mut peer, _feed, _tab) = ending(ViewKind::Servo);
    let ended = spawn(e).unwrap().join().unwrap();
    assert_only_shutdown(&peer.sent());
    assert!(ended.last.is_none());
}

#[test]
fn end_on_a_childless_tab_sends_shutdown_once() {
    let (mut tab, mut peer) = ViewTab::fake(ViewKind::Webview2);
    assert!(tab.end_for_test().last.is_none());
    tab.end();
    drop(tab);
    assert_eq!(shutdowns(&peer.sent()), 1);
}

#[test]
fn reaper_removes_the_frame_file_after_exit() {
    let (mut e, _peer, _feed, _tab) = ending(ViewKind::Servo);
    e.socket_id = fresh_socket_id(node(9));
    let file = manifold_view_protocol::frame_path(&e.socket_id, 3);
    std::fs::write(&file, b"frame").unwrap();
    spawn(e).unwrap().join().unwrap();
    assert!(!file.exists());
}

fn assert_only_shutdown(sent: &[HostToView]) {
    assert!(matches!(sent, [HostToView::Shutdown]), "only Shutdown: {sent:?}");
}

/// An ended host's lease stays `ending` until `apply_done` has merged its last pull, so no spawn seeds from a jar
/// that lacks it; then it is released.
#[test]
fn ended_applies_the_last_pull_then_releases_the_lease() {
    use crate::process_manager::site_data::{Claim, SiteData};
    let mut app = crate::App::default();
    let jar = crate::session_sync::tests::default_jar_id(&mut app);
    app.ensure_jar_loaded(jar);
    app.cookies.site = SiteData::for_test(crate::store::testutil::temp_dir("ended-lease"));
    let key = ProfileKey { jar, gen: 0 };
    let Claim::Seat(profile) = app.cookies.site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a seat") };
    let (mut tab, _peer) = ViewTab::fake(ViewKind::Webview2);
    tab.lease = Some(profile.lease);
    let mut ended = tab.end_for_test();
    assert_eq!(app.cookies.site.live(ProfileId::webview2(key)), (0, 1), "ended: the lease is ending");
    ended.last = Some((HostJar { key, cookies: TabCookies::default(), tab: node(1) }, crate::jar::test_pulled(SID)));
    assert_eq!(app.cookies.site.live(ProfileId::webview2(key)), (0, 1), "still ending before apply_done");
    app.apply_done(vec![ended]);
    assert_eq!(app.cookies.jars[&jar].cookies.len(), 1, "the last pull is in the jar");
    assert!(app.cookies.site.leases.lock().unwrap().live.is_empty(), "then the lease is gone");
}

const SID: &str = r#"[{"name":"sid","value":"1","domain":"a.com","path":"/","expires":null,"secure":false,"http_only":true,"same_site":"Lax"}]"#;

/// The sweep after a batch of ended hosts sees their leases gone, so the profile that just ended is no longer live;
/// with no site-data root there is no sweep.
#[test]
fn sweep_input_after_the_lease_drops_omits_the_ended_profile() {
    use crate::process_manager::site_data::{Claim, SiteData};
    let dir = crate::store::testutil::temp_dir("sweep-after-ended");
    let mut app = crate::session_sync::tests::app_on(&dir.join("session.mnf"), 1);
    let jar = crate::session_sync::tests::default_jar_id(&mut app);
    app.cookies.site = SiteData::for_test(dir.join("site-data"));
    let key = ProfileKey { jar, gen: 0 };
    let Claim::Seat(profile) = app.cookies.site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a seat") };
    let (mut tab, _peer) = ViewTab::fake(ViewKind::Webview2);
    tab.lease = Some(profile.lease);
    let ended = tab.end_for_test();
    app.apply_done(vec![ended]);
    let input = app.build_sweep().expect("a journal and a root: a sweep");
    assert!(
        !input.live.lock().unwrap().live.contains_key(&ProfileId::webview2(key)),
        "the ended profile is no longer live"
    );
    app.cookies.site = SiteData::default();
    assert!(app.build_sweep().is_none(), "no root, no sweep");
}

/// The process ends only after the tab's last pull and both `Shutdown`s, and the frame file and the lease outlive it.
/// The exit wait is a minute, so nothing here races it: the test ends the child itself once it has checked the order,
/// as a host that obeys `Shutdown` would, and the release follows (the wait-then-kill path is `host_process::tests`).
#[test]
fn a_tab_reaper_sends_last_pull_then_shutdown_then_ends_its_process() {
    use crate::process_manager::tests::{fake_host, process_alive};
    let dir = crate::store::testutil::temp_dir("reaper_ends_process");
    let child = fake_host("ping -n 30 127.0.0.1 >nul", "sleep 30", &dir.join("host.log"));
    let pid = child.id();
    let (control_tab, mut control_peer) = ViewTab::fake(ViewKind::Cef);
    let mut process = HostProcess::new(child, dir.join("host.log"), None, None);
    process.control = Some(control_tab.writer.clone());
    process.exit_wait = Some(Duration::from_secs(60));
    let (mut tab, mut peer, feed) = ViewTab::fake_fed(ViewKind::Cef);
    tab.jar = Some(HostJar { key: ProfileKey { jar: node(7), gen: 0 }, cookies: TabCookies::default(), tab: node(1) });
    tab.socket_id = fresh_socket_id(node(9));
    let file = manifold_view_protocol::frame_path(&tab.socket_id, 3);
    std::fs::write(&file, b"frame").unwrap();
    tab.host = Some(HostRef::new(process));
    let reaper = spawn(Ending::from_fake(&mut tab)).unwrap();
    await_msg(&mut peer, is_last_pull);
    assert_eq!(shutdowns(&control_peer.sent()), 0, "the process hears nothing while the tab's last pull is out");
    feed.send(ViewToHost::Pulled { last: true, json: "[]".into() }).unwrap();
    await_msg(&mut peer, |m| matches!(m, HostToView::Shutdown));
    await_msg(&mut control_peer, |m| matches!(m, HostToView::Shutdown));
    assert!(file.exists() && process_alive(pid), "the frame file stays and the child lives until the release is done");
    assert!(!reaper.is_finished(), "the release waits for the child to exit");
    end_child(pid);
    let ended = reaper.join().unwrap();
    assert!(!process_alive(pid) && !file.exists());
    assert!(ended.last.is_some());
    let _ = std::fs::remove_dir_all(dir);
}

/// Ends the process `pid` and its children, as a host that exits on `Shutdown` would.
fn end_child(pid: u32) {
    #[cfg(windows)]
    let status = std::process::Command::new("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).output();
    #[cfg(not(windows))]
    let status = std::process::Command::new("kill").args(["-9", &pid.to_string()]).output();
    assert!(status.unwrap().status.success(), "ended child {pid}");
}
