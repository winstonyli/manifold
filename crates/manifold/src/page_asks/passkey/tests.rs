//! The passkey ask's words, guard and dialog. The flow a press starts is tested in `tabs::jar_passkeys::tests`, which
//! shares this file's helpers.

use super::*;
use crate::jar::{test_passkey, Passkey};
use crate::page_asks::guard::{guard_enter, guard_escape, guard_open, guard_press, Guard};
use crate::page_asks::tests::{answers, draw_at, queued, raise};
use crate::process_manager::{AskUi, FakePeer};
use crate::session_sync::tests::passkey_app;
use crate::store::testutil::temp_dir;
use manifold_view_protocol::{b64u, Answer};

pub(crate) fn create_ask(user: &[u8], name: &str, exclude: &[&str], uv: Uv) -> PasskeyAsk {
    PasskeyAsk {
        origin: "https://a.test".into(),
        rp: "a.test".into(),
        challenge: b64u(&[7u8; 32]),
        uv,
        op: PasskeyOp::Create {
            user_id: b64u(user),
            name: name.into(),
            exclude: exclude.iter().map(|s| s.to_string()).collect(),
            cred_props: false,
        },
    }
}

pub(crate) fn get_ask(allow: &[&str], uv: Uv) -> PasskeyAsk {
    PasskeyAsk {
        op: PasskeyOp::Get { allow: allow.iter().map(|s| s.to_string()).collect() },
        ..create_ask(b"u", "", &[], uv)
    }
}

/// Puts a passkey with a real key for `user` named `name` in `jar`, returning its id.
pub(crate) fn real_passkey(app: &mut App, jar: NodeId, user: &[u8], name: &str) -> String {
    let (passkey, _) = crate::webauthn::create(&create_ask(user, name, &[], Uv::Discouraged), false).unwrap();
    let id = passkey.id.clone();
    app.cookies.jars.get_mut(&jar).unwrap().put_passkey(passkey);
    id
}

pub(crate) fn raise_passkey(app: &mut App, tab: NodeId, id: u32, ask: PasskeyAsk) {
    raise(app, tab, id, Ask::Passkey(ask));
}

pub(crate) fn front_ui(app: &App, tab: NodeId) -> Option<PasskeyUi> {
    match &app.nodes.get(&tab)?.as_tab()?.tab.asks.front()?.ui {
        AskUi::Passkey(ui) => ui.clone(),
        _ => None,
    }
}

/// The centre of the button called `label` as of the last drawn frame.
pub(crate) fn centre(app: &App, label: &str) -> egui::Pos2 {
    let found = app.debug.controls.iter().find(|c| c.label == label);
    found.unwrap_or_else(|| panic!("no control {label}: {:?}", app.debug.controls)).rect.center()
}

pub(crate) fn moved(pos: egui::Pos2) -> egui::Event {
    egui::Event::PointerMoved(pos)
}

pub(crate) fn click(pos: egui::Pos2) -> Vec<egui::Event> {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    vec![moved(pos), button(true), button(false)]
}

pub(crate) fn key(k: egui::Key) -> Vec<egui::Event> {
    vec![crate::theme::testutil::key_event(k)]
}

/// Draws the ask at `t0` and three more frames 0.05 s apart, enough for its area to settle where the pointer is placed.
pub(crate) fn settle(app: &mut App, t0: f64) {
    let frames: Vec<_> = (0..4).map(|k| (t0 + 0.05 * f64::from(k), vec![])).collect();
    draw_at(app, &frames);
}

/// A user pressing `label`: the ask is drawn at `t0`, the pointer arrives at `t0 + 0.2`, rests, and clicks at `t0 + 1`.
/// Returns that time.
pub(crate) fn press_after_rest(app: &mut App, label: &str, t0: f64) -> f64 {
    settle(app, t0);
    let pos = centre(app, label);
    let mut frames = vec![(t0 + 0.2, vec![moved(pos)])];
    frames.extend((3..10).map(|k| (t0 + 0.1 * f64::from(k), vec![])));
    frames.push((t0 + 1.0, click(pos)));
    draw_at(app, &frames);
    t0 + 1.0
}

fn is_selected(app: &App, label: &str) -> bool {
    app.debug.controls.iter().find(|c| c.label == label).is_some_and(|c| c.selected)
}

fn peer_answers(peer: &mut FakePeer) -> Vec<(u32, Answer)> {
    answers(peer)
}

fn set_up(name: &str) -> (App, NodeId, NodeId, FakePeer) {
    passkey_app(&temp_dir(name))
}

#[test]
fn guard_open_needs_half_a_second_and_a_resting_pointer() {
    assert!(!guard_open(0.0, Some(0.501), 0.520), "entering at 501 ms, pressing at 520 ms");
    assert!(guard_open(0.0, Some(0.6), 1.15), "entering at 600 ms, pressing at 1,150 ms");
    assert!(!guard_open(0.0, None, 5.0), "nothing under the pointer or focus");
    assert!(!guard_open(4.9, Some(0.0), 5.0), "an ask that just restarted");

    // Presses at 100, 300 and 520 ms at one spot are all refused (each restarts the guard), and a press 500 ms after
    // the last one passes once the button has been rested on since.
    let mut ui = Guard::new(0.0);
    let save = Choice::Save { replaces: None };
    for t in [0.1, 0.3, 0.52] {
        ui.pointed = Some((save.clone(), 0.0));
        assert!(!guard_press(&mut ui, &save, false, t), "press at {t}");
        assert_eq!((ui.shown, ui.pointed.is_none()), (t, true), "the refusal restarts the guard");
    }
    ui.pointed = Some((save.clone(), 0.52));
    assert!(guard_press(&mut ui, &save, false, 1.07), "500 ms after the last press");
    assert!(!guard_press(&mut ui, &Choice::Cancel, false, 5.0), "a choice that was not entered");
    assert!(!guard_escape(&mut ui, 5.1), "escape after a refusal restarted the clock");
    assert!(guard_escape(&mut ui, 5.7));
    // A key press reads the focus's rest, a click the pointer's: neither counts for the other.
    ui.pointed = Some((save.clone(), 0.0));
    assert!(!guard_press(&mut ui, &save, true, 10.0), "a key on a button only the pointer rested on");
    ui.shown = 0.0;
    ui.focused = Some((save.clone(), 0.0));
    assert!(!guard_press(&mut ui, &save, false, 11.0), "a click on a button only the focus rested on");
    ui.shown = 0.0;
    ui.focused = Some((save.clone(), 0.0));
    assert!(guard_press(&mut ui, &save, true, 12.0));
}

#[test]
fn enter_in_a_body_field_counts_once_the_ask_has_rested() {
    let mut g = Guard::new(0.0);
    assert!(!guard_enter(&mut g, 0.3), "too soon");
    assert_eq!(g.shown, 0.3, "the refusal restarts the guard, as Escape's does");
    assert!(!guard_enter(&mut g, 0.7));
    assert!(guard_enter(&mut g, 1.3));
}

#[test]
fn labels_name_a_sibling_asker_and_its_port() {
    let jar = Jar::default();
    let sibling =
        PasskeyAsk { origin: "https://login.a.test:8443".into(), ..create_ask(b"u", "alice", &[], Uv::Discouraged) };
    let labels = passkey_labels(&sibling, &jar);
    assert_eq!(labels.title, "login.a.test:8443 wants to save a passkey for a.test");
    assert_eq!(labels.detail, "Saved in this tab's jar as \"alice\".");
    let signing = PasskeyAsk { origin: "https://login.a.test".into(), ..get_ask(&[], Uv::Discouraged) };
    assert_eq!(passkey_labels(&signing, &jar).title, "login.a.test wants to sign in to a.test with a passkey");

    let own = passkey_labels(&create_ask(b"u", "alice", &[], Uv::Preferred), &jar);
    assert_eq!(own.title, "Save a passkey for a.test?");
    assert_eq!(own.detail, "Saved in this tab's jar as \"alice\". Windows Hello will confirm it's you.");
    let names: Vec<&str> = own.buttons.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(names, ["Cancel", "Save"]);
    assert_eq!(passkey_labels(&get_ask(&[], Uv::Preferred), &jar).title, "Sign in to a.test with a passkey");
    // An origin with a port the rp lacks still names both.
    let local = PasskeyAsk {
        origin: "http://x.localhost:8080".into(),
        rp: "x.localhost".into(),
        ..get_ask(&[], Uv::Discouraged)
    };
    assert_eq!(passkey_labels(&local, &jar).title, "x.localhost:8080 wants to sign in to x.localhost with a passkey");
}

#[test]
fn a_long_host_keeps_its_registrable_end() {
    let host = format!("{}.example.com", "a".repeat(80));
    let ask =
        PasskeyAsk { origin: format!("https://{host}"), rp: "example.com".into(), ..get_ask(&[], Uv::Discouraged) };
    let title = passkey_labels(&ask, &Jar::default()).title;
    let shown = title.strip_suffix(" wants to sign in to example.com with a passkey").expect(&title);
    assert!(shown.starts_with('…') && shown.ends_with(".example.com"), "{shown}");
    assert_eq!(shown.chars().count(), HOST_CAP);
    assert_eq!(host_label("a.test"), "a.test", "a short host is whole");
}

#[test]
fn labels_are_cleaned() {
    let cases = [
        ("a\"b", "ab", "quotes go"),
        ("Cancel", "Cancel", "a name Cancel stays inside its quotes"),
        ("a\u{200b}b", "a<U+200B>b", "a hidden character shows"),
        ("a\u{7}\nb", "a<U+0007><U+000A>b", "control characters show as code points"),
        ("  padded  ", "padded", "trimmed"),
    ];
    for (raw, shown, why) in cases {
        assert_eq!(ask_name(raw), shown, "{why}");
    }
    let (mut app, jar, _tab, _peer) = set_up("pk-clean");
    app.cookies
        .jars
        .get_mut(&jar)
        .unwrap()
        .passkeys
        .push(Passkey { name: "Cancel".into(), ..test_passkey("p1", "a.test", "u1") });
    let labels = passkey_labels(&get_ask(&[], Uv::Discouraged), &app.cookies.jars[&jar]);
    let names: Vec<&str> = labels.buttons.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(names, ["Cancel", "Use \"Cancel\""], "a passkey named Cancel is not the Cancel button");
    let unnamed = Passkey { name: String::new(), ..test_passkey("abcdefghijk", "a.test", "u2") };
    let mut jar2 = Jar::default();
    jar2.passkeys.push(unnamed);
    let labels = passkey_labels(&get_ask(&[], Uv::Discouraged), &jar2);
    assert_eq!(labels.buttons[1].1, "Use passkey abcdefgh");
}

#[test]
fn get_with_none_says_so() {
    let (mut app, _jar, tab, mut peer) = set_up("pk-get-none");
    let labels = passkey_labels(&get_ask(&[], Uv::Preferred), &Jar::default());
    assert_eq!(labels.detail, "This jar has no passkey for a.test.");
    assert_eq!(labels.buttons, [(Choice::Cancel, "Cancel".to_owned())]);
    raise_passkey(&mut app, tab, 1, get_ask(&[], Uv::Preferred));
    settle(&mut app, 0.0);
    let drawn: Vec<&str> = app.debug.controls.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(drawn, ["Cancel"]);
    assert!(peer_answers(&mut peer).is_empty());
}

#[test]
fn a_named_hidden_passkey_is_offered() {
    let (mut app, jar, _tab, _peer) = set_up("pk-hidden");
    let hidden = Passkey { hidden: true, ..test_passkey("h1", "a.test", "u1") };
    app.cookies.jars.get_mut(&jar).unwrap().passkeys.push(hidden);
    let jar = &app.cookies.jars[&jar];
    let plain = passkey_labels(&get_ask(&[], Uv::Discouraged), jar);
    assert_eq!(plain.detail, "This jar has no passkey for a.test.", "a hidden passkey is not offered unasked");
    let named = passkey_labels(&get_ask(&["h1"], Uv::Discouraged), jar);
    let names: Vec<&str> = named.buttons.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(names, ["Cancel", "Use \"alice\""]);
}

#[test]
fn an_excluded_create_shows_save_never_replace_and_skips_hello() {
    let (mut app, jar, tab, mut peer) = set_up("pk-excluded-labels");
    let held = real_passkey(&mut app, jar, b"u1", "old");
    let ask = create_ask(b"u1", "new", &[&held], Uv::Preferred);
    let labels = passkey_labels(&ask, &app.cookies.jars[&jar]);
    let names: Vec<&str> = labels.buttons.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(names, ["Cancel", "Save"], "the ask never says what the jar holds");
    assert!(!labels.detail.contains("replaces"), "{}", labels.detail);
    raise_passkey(&mut app, tab, 1, ask);
    draw_at(&mut app, &[(0.0, vec![])]);
    app.passkey_chosen(tab, 1, Choice::Save { replaces: None });
    assert!(front_ui(&app, tab).is_none(), "no Hello, the ask ended");
    let answered = peer_answers(&mut peer);
    assert_eq!(answered, [(1, Answer::Passkey(r#"{"error":"InvalidStateError"}"#.into()))]);
}

/// A create that replaces says so and names the old passkey.
#[test]
fn a_create_that_replaces_says_so() {
    let (mut app, jar, _tab, _peer) = set_up("pk-replace-labels");
    let old = test_passkey("old1", "a.test", &b64u(b"u1"));
    app.cookies.jars.get_mut(&jar).unwrap().passkeys.push(old);
    let labels = passkey_labels(&create_ask(b"u1", "new", &[], Uv::Discouraged), &app.cookies.jars[&jar]);
    assert_eq!(labels.detail, "This replaces the passkey \"alice\" in this tab's jar.");
    assert_eq!(labels.buttons[1], (Choice::Save { replaces: Some("old1".into()) }, "Replace".to_owned()));
}

#[test]
fn a_press_after_a_frame_gap_is_refused() {
    let (mut app, _jar, tab, mut peer) = set_up("pk-gap");
    raise_passkey(&mut app, tab, 1, create_ask(b"u", "alice", &[], Uv::Discouraged));
    settle(&mut app, 0.0);
    let pos = centre(&app, "Save");
    // The pointer rests on Save from 0.2 s and a press comes at 0.9 s, after frames 0.7 s apart: the gap restarted the
    // guard.
    draw_at(&mut app, &[(0.2, vec![moved(pos)]), (0.9, click(pos))]);
    assert_eq!(queued(&app, tab), 1, "refused");
    assert!(peer_answers(&mut peer).is_empty());

    // The same press after frames 0.12 s apart up to 1.2 s passes.
    let (mut app, _jar, tab, mut peer) = set_up("pk-gap-steady");
    raise_passkey(&mut app, tab, 1, create_ask(b"u", "alice", &[], Uv::Discouraged));
    settle(&mut app, 0.0);
    let pos = centre(&app, "Save");
    let mut frames = vec![(0.2, vec![moved(pos)])];
    frames.extend((2..10).map(|k| (0.12 * f64::from(k), vec![])));
    frames.push((1.2, click(pos)));
    draw_at(&mut app, &frames);
    assert_eq!(queued(&app, tab), 0, "answered");
    assert!(matches!(peer_answers(&mut peer)[..], [(1, Answer::Passkey(_))]));
}

#[test]
fn an_ask_redisplayed_after_a_gap_restarts_its_guard() {
    for front_dialog in [false, true] {
        let (mut app, _jar, tab, mut peer) = set_up("pk-redisplay");
        raise_passkey(&mut app, tab, 1, create_ask(b"u", "alice", &[], Uv::Discouraged));
        settle(&mut app, 0.0);
        let pos = centre(&app, "Save");
        let rest: Vec<_> = (3..8).map(|k| (0.1 * f64::from(k), vec![])).collect();
        draw_at(&mut app, &[(0.2, vec![moved(pos)])]);
        draw_at(&mut app, &rest);
        // Nothing draws for 10 s (a hidden tab); or a dialog sits in front and is answered.
        if front_dialog {
            app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().tab.ask_close_question();
            draw_at(&mut app, &(8..100).map(|k| (0.1 * f64::from(k), vec![])).collect::<Vec<_>>());
            app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().tab.take_ask_at(0);
        }
        let t = 10.7;
        draw_at(&mut app, &[(t, vec![moved(pos)])]);
        draw_at(&mut app, &[(t + 0.1, click(pos))]);
        draw_at(&mut app, &[(t + 0.4, click(pos))]);
        assert_eq!(queued(&app, tab), 1, "presses at +0.1 and +0.4 s are refused (front dialog {front_dialog})");
        // After a leave, a return and 0.5 s of hover, a press passes.
        let off = egui::pos2(5.0, 5.0);
        draw_at(&mut app, &[(t + 0.5, vec![moved(off)]), (t + 0.6, vec![moved(pos)])]);
        draw_at(&mut app, &(7..13).map(|k| (t + 0.1 * f64::from(k), vec![])).collect::<Vec<_>>());
        draw_at(&mut app, &[(t + 1.4, click(pos))]);
        assert_eq!(queued(&app, tab), 0, "front dialog {front_dialog}");
        assert!(matches!(peer_answers(&mut peer)[..], [(1, Answer::Passkey(_))]));
    }
}

#[test]
fn a_pointer_already_on_a_button_counts_only_after_leaving() {
    let (mut app, _jar, tab, mut peer) = set_up("pk-already-on");
    raise_passkey(&mut app, tab, 1, create_ask(b"u", "alice", &[], Uv::Discouraged));
    settle(&mut app, 0.0);
    let pos = centre(&app, "Save");
    // The same ask again, with the pointer on Save from its very first frame.
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().tab.take_ask_at(0);
    raise_passkey(&mut app, tab, 2, create_ask(b"u", "alice", &[], Uv::Discouraged));
    draw_at(&mut app, &[(1.0, vec![moved(pos)])]);
    let rest: Vec<_> = (11..17).map(|k| (0.1 * f64::from(k), vec![])).collect();
    draw_at(&mut app, &rest);
    draw_at(&mut app, &[(1.7, click(pos))]);
    assert_eq!(queued(&app, tab), 1, "refused: it has not left");
    // It leaves, returns and rests 0.5 s: it passes.
    draw_at(&mut app, &[(1.8, vec![moved(egui::pos2(5.0, 5.0))]), (1.9, vec![moved(pos)])]);
    draw_at(&mut app, &(20..26).map(|k| (0.1 * f64::from(k), vec![])).collect::<Vec<_>>());
    draw_at(&mut app, &[(2.6, click(pos))]);
    assert_eq!(queued(&app, tab), 0);
    assert!(matches!(peer_answers(&mut peer)[..], [(2, Answer::Passkey(_))]));
}

#[test]
fn focus_counts_only_after_a_tab_press() {
    let steady = |from: f64, to: f64| -> Vec<(f64, Vec<egui::Event>)> {
        let mut t = from;
        let mut out = vec![];
        while t < to - 1e-9 {
            t += 0.1;
            out.push((t, vec![]));
        }
        out
    };
    // Tab focuses Cancel; Enter on it, 0.6 s later, leaves the ask open (the focus did not come from an arrow).
    let (mut app, _jar, tab, mut peer) = set_up("pk-focus-tab");
    raise_passkey(&mut app, tab, 1, create_ask(b"u", "alice", &[], Uv::Discouraged));
    settle(&mut app, 0.0);
    assert!(!is_selected(&app, "Save") && !is_selected(&app, "Cancel"), "no button is focused when the ask opens");
    draw_at(&mut app, &[(0.2, key(egui::Key::Tab)), (0.3, vec![])]);
    assert!(is_selected(&app, "Cancel"), "Tab focuses Cancel");
    draw_at(&mut app, &steady(0.3, 0.8));
    draw_at(&mut app, &[(0.9, key(egui::Key::Enter))]);
    assert_eq!(queued(&app, tab), 1, "Tab then 0.6 s then Enter leaves the ask open");
    assert!(peer_answers(&mut peer).is_empty());

    // Tab, Down, then under 0.5 s, then Enter: open.
    let (mut app, _jar, tab, mut peer) = set_up("pk-focus-fast");
    raise_passkey(&mut app, tab, 1, create_ask(b"u", "alice", &[], Uv::Discouraged));
    draw_at(&mut app, &[(0.0, vec![]), (0.1, vec![]), (0.2, key(egui::Key::Tab)), (0.3, vec![])]);
    draw_at(&mut app, &[(0.4, key(egui::Key::ArrowDown)), (0.5, vec![])]);
    assert!(is_selected(&app, "Save"), "Down moves to Save");
    draw_at(&mut app, &[(0.6, key(egui::Key::Enter))]);
    assert_eq!(queued(&app, tab), 1, "refused");
    assert!(peer_answers(&mut peer).is_empty());

    // Tab, Down, then 0.6 s, then Enter approves, with no pointer at all.
    let (mut app, _jar, tab, mut peer) = set_up("pk-focus-held");
    raise_passkey(&mut app, tab, 1, create_ask(b"u", "alice", &[], Uv::Discouraged));
    draw_at(&mut app, &[(0.0, vec![]), (0.1, vec![]), (0.2, key(egui::Key::Tab)), (0.3, vec![])]);
    draw_at(&mut app, &[(0.4, key(egui::Key::ArrowDown))]);
    draw_at(&mut app, &steady(0.4, 0.9));
    draw_at(&mut app, &[(1.0, key(egui::Key::Enter))]);
    assert_eq!(queued(&app, tab), 0, "approved");
    assert!(matches!(peer_answers(&mut peer)[..], [(1, Answer::Passkey(_))]));
}

/// Frames at 0.1 s steps over `(from, to]`.
fn steady(from: f64, to: f64) -> Vec<(f64, Vec<egui::Event>)> {
    let mut t = from;
    let mut out = vec![];
    while t < to - 1e-9 {
        t += 0.1;
        out.push((t, vec![]));
    }
    out
}

/// An ask whose keyboard focus an arrow key put on Save at 0.4 s (Tab at 0.2 s focused Cancel first).
fn focus_on_save(name: &str) -> (App, NodeId, FakePeer) {
    let (mut app, _jar, tab, peer) = set_up(name);
    raise_passkey(&mut app, tab, 1, create_ask(b"u", "alice", &[], Uv::Discouraged));
    draw_at(&mut app, &[(0.0, vec![]), (0.1, vec![]), (0.2, key(egui::Key::Tab)), (0.3, vec![])]);
    draw_at(&mut app, &[(0.4, key(egui::Key::ArrowDown))]);
    (app, tab, peer)
}

#[test]
fn a_pointer_resting_on_another_button_does_not_refuse_the_focused_one() {
    let (mut app, tab, mut peer) = focus_on_save("pk-pointer-elsewhere");
    draw_at(&mut app, &[(0.45, vec![])]);
    assert!(is_selected(&app, "Save"));
    // The pointer rests on Cancel (counts as off) while Save keeps keyboard focus: Enter on Save passes.
    let cancel = centre(&app, "Cancel");
    draw_at(&mut app, &[(0.5, vec![moved(cancel)])]);
    draw_at(&mut app, &steady(0.5, 1.1));
    draw_at(&mut app, &[(1.2, key(egui::Key::Enter))]);
    assert_eq!(queued(&app, tab), 0, "approved by the focus's own rest");
    assert!(matches!(peer_answers(&mut peer)[..], [(1, Answer::Passkey(_))]));
}

#[test]
fn a_pointer_resting_on_a_button_cannot_approve_it_by_a_key_before_focus_has_rested() {
    let (mut app, tab, mut peer) = focus_on_save("pk-pointer-key");
    // The pointer rests on Save from 0.5 s; keyboard focus has been on Save only since 0.4 s... then a fresh arrow at
    // 1.0 s (Cancel, then Save again) restarts the focus's rest, so Enter at 1.2 s is refused.
    let save = centre(&app, "Save");
    draw_at(&mut app, &[(0.5, vec![moved(save)])]);
    draw_at(&mut app, &steady(0.5, 0.95));
    draw_at(&mut app, &[(1.0, key(egui::Key::ArrowUp)), (1.1, key(egui::Key::ArrowDown))]);
    draw_at(&mut app, &[(1.2, key(egui::Key::Enter))]);
    assert_eq!(queued(&app, tab), 1, "refused: focus has not rested on Save");
    assert!(peer_answers(&mut peer).is_empty());
}

#[test]
fn a_click_counts_by_the_pointers_rest_not_the_focus() {
    let (mut app, tab, mut peer) = focus_on_save("pk-click-focus");
    draw_at(&mut app, &steady(0.4, 1.1));
    // Focus has rested on Save for 0.7 s, but the pointer arrives and clicks at once.
    let save = centre(&app, "Save");
    draw_at(&mut app, &[(1.2, vec![moved(save)]), (1.3, click(save))]);
    assert_eq!(queued(&app, tab), 1, "refused: the pointer has not rested");
    assert!(peer_answers(&mut peer).is_empty());
}

#[test]
fn only_the_keyboard_ask_takes_focus() {
    let (mut app, _jar, a, mut pa) = set_up("pk-two-asks");
    // A second tab on the same jar, in the split pane, with its own ask.
    let jar = app.tab_jar_id(a).unwrap();
    let (b, mut pb) =
        crate::session_sync::tests::live_tab(&mut app, crate::process_manager::ViewKind::Webview2, "https://a.test/");
    crate::session_sync::tests::bind_jar(&mut app, b, jar);
    app.split_tab = Some(b);
    raise_passkey(&mut app, a, 1, create_ask(b"u", "alice", &[], Uv::Discouraged));
    raise_passkey(&mut app, b, 2, create_ask(b"u", "alice", &[], Uv::Discouraged));
    draw_at(&mut app, &[(0.0, vec![]), (0.1, vec![]), (0.2, key(egui::Key::Tab)), (0.3, vec![])]);
    draw_at(
        &mut app,
        &[(0.4, key(egui::Key::ArrowDown)), (0.5, vec![]), (0.6, key(egui::Key::ArrowDown)), (0.7, vec![])],
    );
    let buttons: Vec<_> = app.debug.controls.iter().filter(|c| c.label == "Save" || c.label == "Cancel").collect();
    assert_eq!(buttons.len(), 4, "two asks drawn: {buttons:?}");
    let focusable: Vec<_> = buttons.iter().filter(|c| c.focusable).collect();
    assert_eq!(focusable.len(), 2, "only the first ask's buttons take focus");
    assert_eq!(buttons.iter().filter(|c| c.selected).count(), 1, "one focused button in all");
    assert!(buttons.iter().filter(|c| c.selected).all(|c| c.focusable));
    assert!(peer_answers(&mut pa).is_empty() && peer_answers(&mut pb).is_empty());
}

#[test]
fn export_shows_a_passkey_ask_its_buttons_armed_and_rested() {
    let (mut app, jar, tab, _peer) = set_up("pk-export");
    let held = test_passkey("p1", "a.test", &b64u(b"u1"));
    app.cookies.jars.get_mut(&jar).unwrap().passkeys.push(held);
    raise_passkey(&mut app, tab, 1, get_ask(&[], Uv::Discouraged));
    settle(&mut app, 0.0);
    let ask = app.export_state()["page_ask"].clone();
    assert_eq!(ask["kind"], "passkey");
    assert_eq!(ask["op"], "get");
    assert_eq!(ask["items"], serde_json::json!(["Use \"alice\""]), "never Cancel");
    assert_eq!((ask["armed"].clone(), ask["rested"].clone()), (false.into(), serde_json::Value::Null));
    let pos = centre(&app, "Use \"alice\"");
    draw_at(&mut app, &[(0.2, vec![moved(pos)])]);
    draw_at(&mut app, &(3..9).map(|k| (0.1 * f64::from(k), vec![])).collect::<Vec<_>>());
    let ask = app.export_state()["page_ask"].clone();
    assert_eq!(ask["armed"], true, "500 ms since it showed");
    assert_eq!(ask["rested"], "Use \"alice\"");
    let text = app.export_state().to_string();
    assert!(!text.contains("PRIVATEKEYb6"), "no key value in the export");
}

#[test]
fn an_ask_with_no_drawn_state_exports_empty_items() {
    let (mut app, _jar, tab, _peer) = set_up("pk-export-undrawn");
    raise_passkey(&mut app, tab, 1, create_ask(b"u", "alice", &[], Uv::Discouraged));
    let ask = app.export_state()["page_ask"].clone();
    assert_eq!((ask["kind"].as_str(), ask["armed"].clone()), (Some("passkey"), false.into()));
}

#[test]
fn a_key_or_press_while_the_guard_is_closed_restarts_it() {
    // The pointer rests on Save from 0.2 s. A key at 0.4 s (guard closed) restarts the 500 ms, so a click at 0.8 s,
    // which the rest alone would allow, is refused; a click 0.5 s after the key passes.
    let (mut app, _jar, tab, mut peer) = set_up("pk-restart");
    raise_passkey(&mut app, tab, 1, create_ask(b"u", "alice", &[], Uv::Discouraged));
    settle(&mut app, 0.0);
    let pos = centre(&app, "Save");
    draw_at(&mut app, &[(0.2, vec![moved(pos)]), (0.3, vec![]), (0.4, key(egui::Key::A))]);
    draw_at(&mut app, &[(0.6, vec![]), (0.8, click(pos))]);
    assert_eq!(queued(&app, tab), 1, "refused: the key restarted the guard");
    // That refusal restarted it again at 0.8 s; the pointer keeps resting.
    draw_at(&mut app, &(9..13).map(|k| (0.1 * f64::from(k), vec![])).collect::<Vec<_>>());
    draw_at(&mut app, &[(1.4, click(pos))]);
    assert_eq!(queued(&app, tab), 0);
    assert!(matches!(peer_answers(&mut peer)[..], [(1, Answer::Passkey(_))]));
}

#[test]
fn labels_stay_as_first_drawn_after_a_signal_mid_ask() {
    let (mut app, jar, tab, _peer) = set_up("pk-frozen");
    app.cookies.jars.get_mut(&jar).unwrap().passkeys.push(test_passkey("p1", "a.test", &b64u(b"u1")));
    raise_passkey(&mut app, tab, 1, get_ask(&[], Uv::Discouraged));
    settle(&mut app, 0.0);
    let before = front_ui(&app, tab).unwrap().labels;
    assert_eq!(before.buttons[1].1, "Use \"alice\"");
    // The page renames the passkey, then hides it, while the ask is up.
    let rename = manifold_view_protocol::PasskeySignal::Details {
        rp: "a.test".into(),
        user_id: b64u(b"u1"),
        name: "zed".into(),
    };
    app.passkey_signal(tab, rename);
    let hide =
        manifold_view_protocol::PasskeySignal::Accepted { rp: "a.test".into(), user_id: b64u(b"u1"), ids: vec![] };
    app.passkey_signal(tab, hide);
    draw_at(&mut app, &[(0.3, vec![]), (0.4, vec![])]);
    assert_eq!(front_ui(&app, tab).unwrap().labels, before, "the words did not move under the pointer");
    assert!(app.debug.controls.iter().any(|c| c.label == "Use \"alice\""));
}
