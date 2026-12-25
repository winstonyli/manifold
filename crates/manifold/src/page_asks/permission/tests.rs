//! The permission ask's words, grants and dialog.

use super::*;
use crate::jar::{Grant, Jar};
use crate::page_asks::passkey::tests::{centre, click, key, moved, press_after_rest, settle};
use crate::page_asks::tests::{answers, draw_at, queued, raise, set_url, steady};
use crate::process_manager::{AskUi, FakePeer, ViewKind};
use crate::session_sync::tests::{add_jar, bind_jar, live_tab, passkey_app};
use crate::store::testutil::temp_dir;
use manifold_view_protocol::PermissionKind::{Camera, ClipboardRead, Geolocation, Microphone, Notifications};

fn ask(origin: &str, kinds: &[PermissionKind]) -> Ask {
    Ask::Permission { origin: origin.into(), kinds: kinds.to_vec() }
}

fn set_up(name: &str) -> (App, NodeId, NodeId, FakePeer) {
    passkey_app(&temp_dir(name))
}

fn front_ui(app: &App, tab: NodeId) -> Option<PermissionUi> {
    match &app.nodes.get(&tab)?.as_tab()?.tab.asks.front()?.ui {
        AskUi::Permission(ui) => ui.clone(),
        _ => None,
    }
}

fn grants(app: &App, jar: NodeId) -> Vec<Grant> {
    app.cookies.jars[&jar].grants.clone()
}

fn has_control(app: &App, label: &str) -> bool {
    app.debug.controls.iter().any(|c| c.label == label)
}

/// Moves the pointer to the control `label`, rests on it and clicks it, in steady frames from `*t` on; `*t` ends at the
/// click.
pub(crate) fn click_on(app: &mut App, label: &str, t: &mut f64) {
    let pos = centre(app, label);
    let mut frames = vec![(*t + 0.1, vec![moved(pos)])];
    frames.extend(steady(*t + 0.2, *t + 0.7));
    frames.push((*t + 0.8, click(pos)));
    draw_at(app, &frames);
    *t += 0.8;
}

#[test]
fn grants_answer_without_queuing() {
    let (mut app, jar, tab, mut peer) = set_up("perm-grants");
    app.cookies.jars.get_mut(&jar).unwrap().put_grant("https://a.test", Camera, true);
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    assert_eq!(answers(&mut peer), [(1, Answer::Ok)]);
    assert_eq!(queued(&app, tab), 0);

    raise(&mut app, tab, 2, ask("https://a.test", &[Camera, Microphone]));
    assert_eq!(queued(&app, tab), 1, "the microphone is unknown");
    assert!(answers(&mut peer).is_empty());

    app.cookies.jars.get_mut(&jar).unwrap().put_grant("https://a.test", Microphone, false);
    raise(&mut app, tab, 3, ask("https://a.test", &[Camera, Microphone]));
    assert_eq!(answers(&mut peer), [(3, Answer::Cancel)], "a blocked kind cancels");
    assert_eq!(queued(&app, tab), 1);

    raise(&mut app, tab, 4, ask("https://a.test", &[]));
    assert_eq!(answers(&mut peer), [(4, Answer::Cancel)], "nothing asked for");
}

#[test]
fn frame_ask_keys_grant_by_top_origin() {
    let (mut app, jar, tab, mut peer) = set_up("perm-frame");
    set_url(&mut app, tab, "https://top.test/x");
    raise(&mut app, tab, 1, ask("https://frame.test", &[Camera]));
    settle(&mut app, 0.0);
    let ui = front_ui(&app, tab).expect("drawn");
    assert_eq!(ui.labels.title, "An embedded page at frame.test wants to use your camera");
    press_after_rest(&mut app, "Allow", 0.0);
    assert_eq!(grants(&app, jar), [Grant { origin: "https://top.test".into(), kind: Camera.into(), allow: true }]);
    assert_eq!(answers(&mut peer), [(1, Answer::Ok)]);
}

#[test]
fn grant_does_not_cross_jars() {
    let (mut app, jar_a, tab, mut peer) = set_up("perm-jars");
    app.cookies.jars.get_mut(&jar_a).unwrap().put_grant("https://a.test", Camera, true);
    let jar_b = add_jar(&mut app, "Other");
    app.ensure_jar_loaded(jar_b);
    let (other, mut other_peer) = live_tab(&mut app, ViewKind::Webview2, "https://a.test/");
    bind_jar(&mut app, other, jar_b);
    raise(&mut app, other, 1, ask("https://a.test", &[Camera]));
    assert_eq!(queued(&app, other), 1, "jar B holds no grant");
    assert!(answers(&mut other_peer).is_empty());
    raise(&mut app, tab, 2, ask("https://a.test", &[Camera]));
    assert_eq!(answers(&mut peer), [(2, Answer::Ok)], "jar A's tab is answered");
}

#[test]
fn answer_after_move_stores_no_grant() {
    let (mut app, jar, tab, mut peer) = set_up("perm-moved");
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    settle(&mut app, 0.0);
    set_url(&mut app, tab, "https://b.test/");
    press_after_rest(&mut app, "Allow", 0.0);
    assert_eq!(answers(&mut peer), [(1, Answer::Ok)], "the press went through before the sweep");
    assert!(grants(&app, jar).is_empty(), "no grant for either origin");
}

/// The old document runs until the new one commits: an ask raised after a typed load began is the committed page's,
/// judged by its grants and remembered under its origin, never the typed site's.
#[test]
fn an_ask_during_a_typed_navigation_belongs_to_the_committed_page() {
    let (mut app, jar, tab, mut peer) = set_up("perm-typed-nav");
    set_url(&mut app, tab, "https://a.test/");
    app.cookies.jars.get_mut(&jar).unwrap().put_grant("https://b.test", Camera, true);
    app.load_url(tab, "https://b.test/".into());
    peer.sent();
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    assert!(answers(&mut peer).is_empty(), "b.test's grant does not answer the old page");
    assert_eq!(queued(&app, tab), 1);
    settle(&mut app, 0.0);
    press_after_rest(&mut app, "Allow", 0.0);
    assert_eq!(answers(&mut peer), [(1, Answer::Ok)]);
    let old = Grant { origin: "https://a.test".into(), kind: Camera.into(), allow: true };
    assert_eq!(grants(&app, jar).len(), 2, "b.test's own grant, and the old page's");
    assert!(grants(&app, jar).contains(&old), "remembered under the page that asked");
    // The commit lands before the answer: nothing is remembered for either page.
    let (mut app, jar, tab, _peer) = set_up("perm-typed-nav-commit");
    set_url(&mut app, tab, "https://a.test/");
    app.load_url(tab, "https://b.test/".into());
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    settle(&mut app, 0.0);
    set_url(&mut app, tab, "https://b.test/");
    press_after_rest(&mut app, "Allow", 0.0);
    assert!(grants(&app, jar).is_empty(), "no grant under b.test");
}

#[test]
fn allow_needs_the_guard() {
    let (mut app, jar, tab, mut peer) = set_up("perm-guard");
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    settle(&mut app, 0.0);
    let pos = centre(&app, "Allow");
    draw_at(&mut app, &[(0.2, vec![moved(pos)]), (0.3, click(pos))]);
    assert_eq!(queued(&app, tab), 1);
    assert!(answers(&mut peer).is_empty());
    assert!(grants(&app, jar).is_empty());
}

#[test]
fn block_and_escape() {
    let (mut app, jar, tab, mut peer) = set_up("perm-block");
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    press_after_rest(&mut app, "Block", 0.0);
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
    assert_eq!(grants(&app, jar), [Grant { origin: "https://a.test".into(), kind: Camera.into(), allow: false }]);

    let (mut app, jar, tab, mut peer) = set_up("perm-escape");
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    let mut frames = steady(0.0, 0.9);
    frames.push((1.0, key(egui::Key::Escape)));
    draw_at(&mut app, &frames);
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
    assert!(grants(&app, jar).is_empty(), "Escape remembers nothing, whatever the box says");
}

#[test]
fn remember_box_by_jar() {
    // A jarless tab keeps nothing, so it shows no box.
    let mut app = App::default();
    let (tab, mut peer) = live_tab(&mut app, ViewKind::Webview2, "https://a.test/");
    app.focused = Some(tab);
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    settle(&mut app, 0.0);
    assert_eq!(front_ui(&app, tab).unwrap().remember, None);
    assert!(!app.debug.controls.iter().any(|c| c.label.starts_with("Remember")));
    press_after_rest(&mut app, "Allow", 0.0);
    assert_eq!(answers(&mut peer), [(1, Answer::Ok)]);

    // A persistent jar: the box starts checked and the grant is on disk.
    let (mut app, jar, tab, mut peer) = set_up("perm-box-disk");
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    settle(&mut app, 0.0);
    assert_eq!(front_ui(&app, tab).unwrap().remember, Some(true));
    assert!(has_control(&app, "Remember for this jar"));
    press_after_rest(&mut app, "Allow", 0.0);
    let dir = app.jars_dir().unwrap();
    assert_eq!(Jar::load(&dir, jar).grant_for("https://a.test", Camera), Some(true), "saved");
    answers(&mut peer);

    // Unchecked: answered, nothing kept.
    let (mut app, jar, tab, mut peer) = set_up("perm-box-off");
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    settle(&mut app, 0.0);
    let mut t = 0.15;
    click_on(&mut app, "Remember for this jar", &mut t);
    assert_eq!(front_ui(&app, tab).unwrap().remember, Some(false));
    click_on(&mut app, "Allow", &mut t);
    assert_eq!(answers(&mut peer), [(1, Answer::Ok)]);
    assert!(grants(&app, jar).is_empty());

    // An ephemeral jar: the box says so, the grant lives in memory only and answers the next ask.
    let (mut app, jar, tab, mut peer) = set_up("perm-box-eph");
    app.set_jar_ephemeral(jar, true);
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    settle(&mut app, 0.0);
    assert!(has_control(&app, "Remember until Manifold quits"));
    press_after_rest(&mut app, "Allow", 0.0);
    assert_eq!(answers(&mut peer), [(1, Answer::Ok)]);
    raise(&mut app, tab, 2, ask("https://a.test", &[Camera]));
    assert_eq!(answers(&mut peer), [(2, Answer::Ok)], "answered from memory");
    let dir = app.jars_dir().unwrap();
    assert!(Jar::load(&dir, jar).grants.is_empty(), "nothing on disk");
}

#[test]
fn permission_labels_join_phrases() {
    let l = permission_labels("https://a.test", "https://a.test/p", &[Camera, Microphone]);
    assert_eq!(l.title, "a.test wants to use your camera and use your microphone");
    assert_eq!(l.detail, "");
    assert_eq!(l.buttons, [(Choice::Block, "Block".to_owned()), (Choice::Allow, "Allow".to_owned())]);
    let all = [Camera, Microphone, Geolocation, Notifications, ClipboardRead].map(permission_phrase);
    assert_eq!(
        all,
        ["use your camera", "use your microphone", "know your location", "show notifications", "see what you copied"]
    );
    assert_eq!(permission_labels("", "about:blank", &[Camera]).title, "This page wants to use your camera");
    assert_eq!(
        permission_labels("https://f.test:8443", "https://a.test/", &[Geolocation]).title,
        "An embedded page at f.test wants to know your location"
    );
    assert_eq!(
        permission_labels("garbage", "https://a.test/", &[Geolocation]).title,
        "a.test wants to know your location"
    );
}

#[test]
fn safe_button_comes_first() {
    let (mut app, _jar, tab, _peer) = set_up("perm-first");
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    let mut frames = steady(0.0, 0.3);
    frames.push((0.4, key(egui::Key::Tab)));
    frames.extend(steady(0.5, 0.6));
    draw_at(&mut app, &frames);
    let selected = |label: &str| app.debug.controls.iter().find(|c| c.label == label).is_some_and(|c| c.selected);
    assert!(selected("Block") && !selected("Allow"), "the first Tab lands on Block");

    let (mut app, _jar, tab, _peer) = set_up("perm-off-seen");
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    settle(&mut app, 0.0);
    let pos = centre(&app, "Allow");
    // The same ask again, with the pointer on Allow from its very first frame.
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().tab.take_ask_at(0);
    raise(&mut app, tab, 2, ask("https://a.test", &[Camera]));
    let mut frames = vec![(1.0, vec![moved(pos)])];
    frames.extend(steady(1.1, 1.5));
    draw_at(&mut app, &frames);
    assert!(!front_ui(&app, tab).unwrap().guard.off_seen, "resting on Allow is not being off it");
}

#[test]
fn export_permission_state() {
    let (mut app, _jar, tab, _peer) = set_up("perm-export");
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    settle(&mut app, 0.0);
    let state = app.export_state();
    let ask = &state["page_ask"];
    assert_eq!(ask["kind"], "permission");
    assert_eq!(ask["tab"], serde_json::json!(tab));
    assert_eq!(ask["title"], "a.test wants to use your camera");
    assert_eq!(ask["items"], serde_json::json!(["Block", "Allow"]));
    assert_eq!(ask["remember"], true);
    assert_eq!(ask["armed"], false);
}

/// Enter approves from a text field only: on the focused remember box it toggles the box and sends nothing.
#[test]
fn enter_on_the_remember_box_does_not_allow() {
    let (mut app, jar, tab, mut peer) = set_up("perm-enter-box");
    raise(&mut app, tab, 1, ask("https://a.test", &[Camera]));
    settle(&mut app, 0.0);
    let mut t = 0.15;
    click_on(&mut app, "Remember for this jar", &mut t);
    let mut frames = steady(t + 0.1, t + 0.9);
    frames.push((t + 1.0, key(egui::Key::Enter)));
    frames.extend(steady(t + 1.1, t + 1.3));
    draw_at(&mut app, &frames);
    assert_eq!(queued(&app, tab), 1, "still asking");
    assert!(answers(&mut peer).is_empty());
    assert!(grants(&app, jar).is_empty());
}

/// What the fake host was told the jar no longer allows (`HostToView::Revoke`).
fn revokes(peer: &mut FakePeer) -> Vec<(String, Vec<PermissionKind>)> {
    peer.sent()
        .into_iter()
        .filter_map(|m| match m {
            HostToView::Revoke { origin, kinds } => Some((origin, kinds)),
            _ => None,
        })
        .collect()
}

/// Forgetting a grant drops it and tells the jar's live hosts, which may keep an engine copy (CEF); a tab on another
/// jar hears nothing.
#[test]
fn forgetting_a_grant_tells_the_jars_hosts() {
    let (mut app, jar, _tab, mut peer) = set_up("perm-forget-revokes");
    let other = add_jar(&mut app, "Home");
    let (elsewhere, mut other_peer) = live_tab(&mut app, ViewKind::Webview2, "https://a.test/");
    bind_jar(&mut app, elsewhere, other);
    app.cookies.jars.get_mut(&jar).unwrap().put_grant("https://a.test", Camera, true);

    app.forget_grant(jar, "https://a.test", Camera);
    assert!(grants(&app, jar).is_empty());
    assert_eq!(revokes(&mut peer), [("https://a.test".to_owned(), vec![Camera])]);
    assert!(revokes(&mut other_peer).is_empty(), "another jar's host keeps its own");
}

/// A remembered Block revokes what an earlier Allow left in the hosts; a remembered Allow revokes nothing.
#[test]
fn a_remembered_block_tells_the_jars_hosts() {
    let (mut app, _jar, tab, mut peer) = set_up("perm-block-revokes");
    app.remember_grant(tab, "https://a.test/", &[Camera.into(), Microphone.into()], true);
    assert!(revokes(&mut peer).is_empty());
    app.remember_grant(tab, "https://a.test/", &[Camera.into(), Microphone.into()], false);
    assert_eq!(revokes(&mut peer), [("https://a.test".to_owned(), vec![Camera, Microphone])]);
}
