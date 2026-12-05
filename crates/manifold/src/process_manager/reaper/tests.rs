use super::*;
use crate::card_id::testutil::node;
use crate::jar::{HostJar, ProfileKey, TabCookies};
use std::time::Instant;

const WAIT: Duration = Duration::from_secs(10);

/// A fake host of `kind` bound to a jar, its engine end, its event feed and the parts a reaper takes.
fn ending(kind: ViewKind) -> (Ending, FakePeer, mpsc::Sender<ViewToHost>, ViewTab) {
    let (mut tab, peer, feed) = ViewTab::fake_fed(kind);
    tab.jar = Some(HostJar { key: ProfileKey { jar: node(7), gen: 0 }, cookies: TabCookies::default() });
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
    matches!(msg, HostToView::Pull { last: true })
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
