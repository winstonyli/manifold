use crate::session_sync::tests::passkey_app;
use crate::store::testutil::temp_dir;
use manifold_view_protocol::PasskeySignal;
use std::sync::atomic::Ordering;

fn saves(app: &crate::App) -> usize {
    app.jar_saves.load(Ordering::Relaxed)
}

#[test]
fn a_signal_saves_its_jar_only_when_it_changes() {
    let (mut app, jar, tab, _peer) = passkey_app(&temp_dir("pk-signal-saves"));
    let jars = app.jars_dir().unwrap();
    app.cookies.jars.get_mut(&jar).unwrap().passkeys.push(crate::jar::test_passkey("a1", "a.test", "u1"));
    let before = saves(&app);

    let rename = || PasskeySignal::Details { rp: "a.test".into(), user_id: "u1".into(), name: "Alice B".into() };
    app.passkey_signal(tab, rename());
    assert_eq!(saves(&app) - before, 1, "a change saves");
    assert_eq!(crate::jar::Jar::load(&jars, jar).passkeys[0].name, "Alice B", "to the file");

    app.passkey_signal(tab, rename());
    app.passkey_signal(tab, PasskeySignal::Unknown { rp: "a.test".into(), id: "nope".into() });
    app.passkey_signal(tab, PasskeySignal::Unknown { rp: "other.test".into(), id: "a1".into() });
    assert_eq!(saves(&app) - before, 1, "no change, no save");

    app.passkey_signal(tab, PasskeySignal::Unknown { rp: "a.test".into(), id: "a1".into() });
    assert_eq!(saves(&app) - before, 2);
    assert!(crate::jar::Jar::load(&jars, jar).passkeys.is_empty());
}

#[test]
fn a_signal_for_an_ephemeral_jar_does_nothing() {
    let (mut app, jar, tab, _peer) = passkey_app(&temp_dir("pk-signal-ephemeral"));
    let jars = app.jars_dir().unwrap();
    app.set_jar_ephemeral(jar, true);
    app.cookies.jars.get_mut(&jar).unwrap().passkeys.push(crate::jar::test_passkey("a1", "a.test", "u1"));
    let before = saves(&app);

    app.passkey_signal(tab, PasskeySignal::Unknown { rp: "a.test".into(), id: "a1".into() });

    assert_eq!(app.cookies.jars[&jar].passkeys.len(), 1, "the passkey stays");
    assert_eq!(saves(&app), before);
    assert!(!crate::jar::Jar::path(&jars, jar).exists());
}

#[test]
fn a_signal_from_a_tab_without_a_jar_does_nothing() {
    let (mut app, jar, tab, _peer) = passkey_app(&temp_dir("pk-signal-unbound"));
    app.cookies.jars.get_mut(&jar).unwrap().passkeys.push(crate::jar::test_passkey("a1", "a.test", "u1"));
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().tab.jar = None;
    let before = saves(&app);
    app.passkey_signal(tab, PasskeySignal::Unknown { rp: "a.test".into(), id: "a1".into() });
    assert_eq!(app.cookies.jars[&jar].passkeys.len(), 1);
    assert_eq!(saves(&app), before);
}

// The ask flow: `passkey_arrived`, `passkey_chosen`, `passkey_verified` and what they write.

use crate::hello::{Hello, PasskeyVerified};
use crate::jar::Jar;
use crate::page_asks::passkey::tests::{create_ask, front_ui, get_ask, press_after_rest, raise_passkey, real_passkey};
use crate::page_asks::tests::{answers, draw_at, queued};
use crate::process_manager::Choice;
use manifold_view_protocol::{b64u, unb64u, Answer, Uv, ViewToHost};

const INVALID_STATE: &str = r#"{"error":"InvalidStateError"}"#;
const SAVE: Choice = Choice::Save { replaces: None };

fn toasts(app: &crate::App) -> Vec<String> {
    app.toasts.save_toast_queue.iter().cloned().collect()
}

/// The `credential` of a passkey answer.
fn credential(answer: &Answer) -> serde_json::Value {
    let Answer::Passkey(text) = answer else { panic!("not a passkey answer: {answer:?}") };
    serde_json::from_str::<serde_json::Value>(text).unwrap()["credential"].clone()
}

/// The flags byte of a reply's authenticator data.
fn flags(answer: &Answer) -> u8 {
    unb64u(credential(answer)["response"]["authenticatorData"].as_str().unwrap()).unwrap()[32]
}

fn passkeys(app: &crate::App, jar: crate::store::model::NodeId) -> Vec<crate::jar::Passkey> {
    app.cookies.jars[&jar].passkeys.clone()
}

/// An app with `ask` raised as ask 1 and drawn once, so its `PasskeyUi` exists.
fn asked(
    name: &str,
    ask: manifold_view_protocol::PasskeyAsk,
) -> (crate::App, crate::store::model::NodeId, crate::store::model::NodeId, crate::process_manager::FakePeer) {
    let (mut app, jar, tab, peer) = passkey_app(&temp_dir(name));
    raise_passkey(&mut app, tab, 1, ask);
    draw_at(&mut app, &[(0.0, vec![])]);
    (app, jar, tab, peer)
}

#[test]
fn a_jarless_ask_is_refused_unseen() {
    let (mut app, _jar, tab, mut peer) = passkey_app(&temp_dir("pk-jarless"));
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().tab.jar = None;
    raise_passkey(&mut app, tab, 7, create_ask(b"u", "alice", &[], Uv::Preferred));
    assert_eq!(answers(&mut peer), [(7, Answer::Cancel)]);
    assert_eq!(queued(&app, tab), 0);
}

#[test]
fn an_ephemeral_create_is_refused_with_a_toast() {
    let (mut app, jar, tab, mut peer) = passkey_app(&temp_dir("pk-eph-create"));
    app.set_jar_ephemeral(jar, true);
    raise_passkey(&mut app, tab, 1, create_ask(b"u", "alice", &[], Uv::Preferred));
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
    assert_eq!(queued(&app, tab), 0);
    assert_eq!(toasts(&app), ["Passkeys aren't saved in an ephemeral jar"]);
    // A get is for what the jar kept: it shows.
    raise_passkey(&mut app, tab, 2, get_ask(&[], Uv::Preferred));
    assert_eq!(queued(&app, tab), 1);
}

#[test]
fn a_hundred_ephemeral_creates_queue_one_toast() {
    let (mut app, jar, tab, mut peer) = passkey_app(&temp_dir("pk-eph-flood"));
    app.set_jar_ephemeral(jar, true);
    for id in 0..100 {
        raise_passkey(&mut app, tab, id, create_ask(b"u", "alice", &[], Uv::Preferred));
    }
    assert_eq!(answers(&mut peer).len(), 100);
    assert_eq!(toasts(&app).len(), 1, "one toast for one cause");
    app.toasts.save_toast_queue.clear();
    app.toasts.save_toast = Some(("Passkeys aren't saved in an ephemeral jar".to_owned(), 0.0));
    raise_passkey(&mut app, tab, 200, create_ask(b"u", "alice", &[], Uv::Preferred));
    assert!(toasts(&app).is_empty(), "the toast on screen is not queued again");
}

#[test]
fn an_ask_from_an_unshown_tab_is_refused() {
    let (mut app, jar, _tab, _peer) = passkey_app(&temp_dir("pk-unshown"));
    let (other, mut peer) =
        crate::session_sync::tests::live_tab(&mut app, crate::process_manager::ViewKind::Webview2, "https://a.test/");
    crate::session_sync::tests::bind_jar(&mut app, other, jar);
    raise_passkey(&mut app, other, 3, create_ask(b"u", "alice", &[], Uv::Preferred));
    assert_eq!(answers(&mut peer), [(3, Answer::Cancel)], "a tab that is not in front");
    assert_eq!(queued(&app, other), 0);
}

#[test]
fn an_ask_whose_tab_changed_origin_is_cancelled_unwritten() {
    let (mut app, jar, tab, mut peer) = asked("pk-moved", create_ask(b"u", "alice", &[], Uv::Discouraged));
    // A post that crossed a navigation: the ask's origin is not the tab's now.
    let stale = manifold_view_protocol::PasskeyAsk {
        origin: "https://b.test".into(),
        rp: "b.test".into(),
        ..create_ask(b"u", "x", &[], Uv::Discouraged)
    };
    raise_passkey(&mut app, tab, 2, stale);
    assert_eq!(answers(&mut peer), [(2, Answer::Cancel)], "refused on arrival");
    // The tab moves on while the ask is up.
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().url = "https://b.test/".into();
    app.sweep_page_asks();
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
    assert_eq!(queued(&app, tab), 0);
    app.passkey_chosen(tab, 1, SAVE);
    assert!(passkeys(&app, jar).is_empty(), "nothing is written for it");
    assert!(answers(&mut peer).is_empty());
}

#[test]
fn save_signs_saves_and_answers() {
    let (mut app, jar, tab, mut peer) = passkey_app(&temp_dir("pk-save"));
    let jars = app.jars_dir().unwrap();
    raise_passkey(&mut app, tab, 1, create_ask(b"u1", "alice", &[], Uv::Discouraged));
    let saves_before = saves(&app);
    press_after_rest(&mut app, "Save", 0.0);
    let reply = answers(&mut peer);
    assert!(matches!(reply[..], [(1, Answer::Passkey(_))]), "{reply:?}");
    let kept = passkeys(&app, jar);
    assert_eq!(kept.len(), 1);
    assert_eq!(credential(&reply[0].1)["id"], kept[0].id.as_str());
    assert_eq!(
        (kept[0].rp.as_str(), kept[0].name.as_str(), kept[0].user_id.as_str()),
        ("a.test", "alice", b64u(b"u1").as_str())
    );
    assert_eq!(saves(&app) - saves_before, 1);
    assert_eq!(Jar::load(&jars, jar).passkeys, kept, "to the file");
    assert_eq!(queued(&app, tab), 0);
    assert_eq!(flags(&reply[0].1), 0x49, "discouraged: no Windows Hello, no UV");
}

#[test]
fn save_replaces_the_same_user_and_says_so() {
    let (mut app, jar, tab, mut peer) = passkey_app(&temp_dir("pk-replace"));
    let old = crate::jar::test_passkey("old1", "a.test", &b64u(b"u1"));
    let other = crate::jar::test_passkey("other", "a.test", &b64u(b"u2"));
    app.cookies.jars.get_mut(&jar).unwrap().passkeys.extend([old, other]);
    raise_passkey(&mut app, tab, 1, create_ask(b"u1", "new", &[], Uv::Discouraged));
    draw_at(&mut app, &[(0.0, vec![])]);
    let ui = front_ui(&app, tab).unwrap();
    assert!(ui.labels.detail.contains("This replaces the passkey \"alice\""), "{}", ui.labels.detail);
    app.passkey_chosen(tab, 1, ui.labels.buttons[0].0.clone());
    let kept = passkeys(&app, jar);
    assert_eq!(
        kept.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        ["alice", "new"],
        "the other user's stays, the same user's is replaced"
    );
    assert!(kept.iter().all(|p| p.id != "old1"));
    assert!(matches!(answers(&mut peer)[..], [(1, Answer::Passkey(_))]));
}

#[test]
fn a_record_that_appears_under_the_ask_is_not_replaced() {
    let (mut app, jar, tab, mut peer) = asked("pk-appears", create_ask(b"u1", "new", &[], Uv::Discouraged));
    let appeared = crate::jar::test_passkey("late", "a.test", &b64u(b"u1"));
    app.cookies.jars.get_mut(&jar).unwrap().passkeys.push(appeared.clone());
    app.passkey_chosen(tab, 1, SAVE);
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
    assert_eq!(passkeys(&app, jar), [appeared], "untouched");
    assert_eq!(toasts(&app), ["The passkeys for a.test changed; try again"]);
}

#[test]
fn a_failed_save_or_undecodable_field_restores_answers_cancel_and_toasts() {
    let held = crate::jar::test_passkey("held", "a.test", &b64u(b"other"));
    // A failed save: no jars folder.
    let (mut app, jar, tab, mut peer) = asked("pk-save-fails", create_ask(b"u1", "new", &[], Uv::Discouraged));
    app.cookies.jars.get_mut(&jar).unwrap().passkeys.push(held.clone());
    app.jars_dir_override = None;
    app.passkey_chosen(tab, 1, SAVE);
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
    assert_eq!(passkeys(&app, jar), std::slice::from_ref(&held), "restored");
    assert_eq!(toasts(&app), ["A passkey for a.test could not be saved"]);
    // A field that does not decode.
    let bad =
        manifold_view_protocol::PasskeyAsk { challenge: "!".into(), ..create_ask(b"u1", "new", &[], Uv::Discouraged) };
    let (mut app, jar, tab, mut peer) = asked("pk-bad-field", bad);
    app.cookies.jars.get_mut(&jar).unwrap().passkeys.push(held.clone());
    app.passkey_chosen(tab, 1, SAVE);
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
    assert_eq!(passkeys(&app, jar), [held]);
    assert_eq!(toasts(&app), ["A passkey for a.test could not be saved"]);
}

#[test]
fn a_create_that_finishes_after_its_jar_turned_ephemeral_gets_the_ephemeral_notice() {
    let (mut app, jar, tab, mut peer) = asked("pk-turned-eph", create_ask(b"u1", "new", &[], Uv::Discouraged));
    app.set_jar_ephemeral(jar, true);
    let saves_before = saves(&app);
    app.passkey_chosen(tab, 1, SAVE);
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
    assert!(passkeys(&app, jar).is_empty(), "nothing kept");
    assert_eq!(saves(&app), saves_before);
    assert_eq!(toasts(&app), ["Passkeys aren't saved in an ephemeral jar"]);
}

#[test]
fn an_excluded_create_ends_invalid_state_and_writes_nothing() {
    let (mut app, jar, tab, mut peer) = passkey_app(&temp_dir("pk-excluded"));
    let held = real_passkey(&mut app, jar, b"u1", "old");
    raise_passkey(&mut app, tab, 1, create_ask(b"u2", "new", &[&held], Uv::Required));
    draw_at(&mut app, &[(0.0, vec![])]);
    let (before, saves_before) = (passkeys(&app, jar), saves(&app));
    app.passkey_chosen(tab, 1, SAVE);
    assert_eq!(answers(&mut peer), [(1, Answer::Passkey(INVALID_STATE.into()))], "no Hello was asked");
    assert_eq!((passkeys(&app, jar), saves(&app)), (before, saves_before));
}

#[test]
fn pick_answers_with_that_passkey() {
    let (mut app, jar, tab, mut peer) = passkey_app(&temp_dir("pk-pick"));
    let id = real_passkey(&mut app, jar, b"u1", "alice");
    raise_passkey(&mut app, tab, 1, get_ask(&[], Uv::Discouraged));
    draw_at(&mut app, &[(0.0, vec![])]);
    app.passkey_chosen(tab, 1, Choice::Pick(id.clone()));
    let reply = answers(&mut peer);
    assert_eq!(credential(&reply[0].1)["id"], id.as_str());
    assert!(credential(&reply[0].1)["response"]["signature"].is_string());
    assert_eq!(queued(&app, tab), 0);
}

#[test]
fn get_pick_must_be_visible_and_allowed() {
    let (mut app, jar, tab, mut peer) = passkey_app(&temp_dir("pk-pick-rules"));
    let shown = real_passkey(&mut app, jar, b"u1", "shown");
    let hidden = real_passkey(&mut app, jar, b"u2", "hidden");
    app.cookies.jars.get_mut(&jar).unwrap().passkeys[1].hidden = true;
    let other_rp = {
        let (mut p, _) = crate::webauthn::create(&create_ask(b"u3", "x", &[], Uv::Discouraged), false).unwrap();
        p.rp = "b.test".into();
        let id = p.id.clone();
        app.cookies.jars.get_mut(&jar).unwrap().passkeys.push(p);
        id
    };
    let tries = [
        (vec![], &hidden, false, "a hidden one is not offered unasked"),
        (vec![], &shown, true, "a visible one is"),
        (vec![], &other_rp, false, "another rp's never"),
        (vec![hidden.as_str()], &hidden, true, "a named hidden one is offered"),
        (vec![hidden.as_str()], &shown, false, "one the list does not name is not"),
    ];
    for (n, (allow, pick, ok, why)) in tries.into_iter().enumerate() {
        let id = n as u32 + 1;
        raise_passkey(&mut app, tab, id, get_ask(&allow, Uv::Discouraged));
        draw_at(&mut app, &[(n as f64, vec![])]);
        app.passkey_chosen(tab, id, Choice::Pick(pick.clone()));
        let reply = answers(&mut peer);
        assert_eq!(matches!(reply[..], [(_, Answer::Passkey(_))]), ok, "{why}: {reply:?}");
        assert_eq!(queued(&app, tab), 0);
    }
}

#[test]
fn a_choice_for_a_withdrawn_ask_does_not_answer_the_next_one() {
    let (mut app, jar, tab, mut peer) = asked("pk-withdrawn", create_ask(b"u1", "alice", &[], Uv::Discouraged));
    app.handle_view_message(tab, ViewToHost::AskWithdrawn { id: 1 });
    raise_passkey(&mut app, tab, 2, create_ask(b"u1", "bob", &[], Uv::Discouraged));
    draw_at(&mut app, &[(1.0, vec![])]);
    app.passkey_chosen(tab, 1, SAVE);
    assert!(answers(&mut peer).is_empty(), "ask 1 is gone");
    assert_eq!(queued(&app, tab), 1);
    assert!(passkeys(&app, jar).is_empty());
    app.passkey_chosen(tab, 2, SAVE);
    assert!(matches!(answers(&mut peer)[..], [(2, Answer::Passkey(_))]));
}

/// The nonce the front ask waits on.
fn waiting_nonce(app: &crate::App, tab: crate::store::model::NodeId) -> u64 {
    front_ui(app, tab).and_then(|u| u.verifying).expect("the ask waits on Hello").nonce
}

#[test]
fn discouraged_skips_hello_and_preferred_or_required_sets_verifying_and_a_verified_result_sets_uv() {
    for (uv, hello) in [(Uv::Discouraged, false), (Uv::Preferred, true), (Uv::Required, true)] {
        let (mut app, jar, tab, mut peer) = asked("pk-hello", create_ask(b"u1", "alice", &[], uv));
        app.passkey_chosen(tab, 1, SAVE);
        if !hello {
            let reply = answers(&mut peer);
            assert_eq!(flags(&reply[0].1), 0x49, "no UV without Hello");
            continue;
        }
        let nonce = waiting_nonce(&app, tab);
        assert!(answers(&mut peer).is_empty(), "it waits for Hello ({uv:?})");
        assert!(passkeys(&app, jar).is_empty());
        // A second press while it waits changes nothing.
        app.passkey_chosen(tab, 1, SAVE);
        app.passkey_chosen(tab, 1, Choice::Pick("x".into()));
        assert_eq!(waiting_nonce(&app, tab), nonce);
        app.passkey_verified(PasskeyVerified { nonce, hello: Hello::Verified });
        let reply = answers(&mut peer);
        assert!(matches!(reply[..], [(1, Answer::Passkey(_))]), "{reply:?}");
        assert_eq!(flags(&reply[0].1), 0x4d, "UV set after a verified Hello ({uv:?})");
        assert_eq!(passkeys(&app, jar).len(), 1);
    }
}

#[test]
fn hello_that_cannot_run_on_preferred_answers_without_uv() {
    let (mut app, jar, tab, mut peer) = asked("pk-hello-preferred", create_ask(b"u1", "alice", &[], Uv::Preferred));
    app.passkey_chosen(tab, 1, SAVE);
    let nonce = waiting_nonce(&app, tab);
    app.passkey_verified(PasskeyVerified { nonce, hello: Hello::Unavailable });
    let reply = answers(&mut peer);
    assert_eq!(flags(&reply[0].1), 0x49);
    assert_eq!(passkeys(&app, jar).len(), 1);
    assert!(toasts(&app).is_empty());
}

#[test]
fn hello_that_cannot_run_cancels_a_required_ask_with_a_toast() {
    let (mut app, jar, tab, mut peer) = asked("pk-hello-required", create_ask(b"u1", "alice", &[], Uv::Required));
    app.passkey_chosen(tab, 1, SAVE);
    let nonce = waiting_nonce(&app, tab);
    app.passkey_verified(PasskeyVerified { nonce, hello: Hello::Unavailable });
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
    assert_eq!(queued(&app, tab), 0);
    assert!(passkeys(&app, jar).is_empty());
    assert_eq!(toasts(&app), ["Windows Hello isn't available, so a.test got no passkey"]);
}

#[test]
fn a_refused_hello_cancels_preferred_and_required_without_a_toast() {
    for uv in [Uv::Preferred, Uv::Required] {
        let (mut app, jar, tab, mut peer) = asked("pk-hello-refused", create_ask(b"u1", "alice", &[], uv));
        app.passkey_chosen(tab, 1, SAVE);
        let nonce = waiting_nonce(&app, tab);
        app.passkey_verified(PasskeyVerified { nonce, hello: Hello::Refused });
        assert_eq!(answers(&mut peer), [(1, Answer::Cancel)], "{uv:?}");
        assert_eq!(queued(&app, tab), 0);
        assert!(passkeys(&app, jar).is_empty(), "nothing saved without the user ({uv:?})");
        assert!(toasts(&app).is_empty(), "the user cancelled it themselves ({uv:?})");
    }
}

#[test]
fn cancel_or_withdraw_during_hello_then_verified_leaves_the_jar_unchanged() {
    // Cancel takes the ask even while Hello is open.
    let (mut app, jar, tab, mut peer) = asked("pk-hello-cancel", create_ask(b"u1", "alice", &[], Uv::Required));
    app.passkey_chosen(tab, 1, SAVE);
    let nonce = waiting_nonce(&app, tab);
    app.passkey_chosen(tab, 1, Choice::Cancel);
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
    app.passkey_verified(PasskeyVerified { nonce, hello: Hello::Verified });
    assert!(answers(&mut peer).is_empty() && passkeys(&app, jar).is_empty());
    // A withdrawal.
    let (mut app, jar, tab, mut peer) = asked("pk-hello-withdraw", create_ask(b"u1", "alice", &[], Uv::Required));
    app.passkey_chosen(tab, 1, SAVE);
    let nonce = waiting_nonce(&app, tab);
    app.handle_view_message(tab, ViewToHost::AskWithdrawn { id: 1 });
    app.passkey_verified(PasskeyVerified { nonce, hello: Hello::Verified });
    assert!(answers(&mut peer).is_empty() && passkeys(&app, jar).is_empty());
    // A navigation to another origin.
    let (mut app, jar, tab, mut peer) = asked("pk-hello-moved", create_ask(b"u1", "alice", &[], Uv::Required));
    app.passkey_chosen(tab, 1, SAVE);
    let nonce = waiting_nonce(&app, tab);
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().url = "https://b.test/".into();
    app.sweep_page_asks();
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
    app.passkey_verified(PasskeyVerified { nonce, hello: Hello::Verified });
    assert!(answers(&mut peer).is_empty() && passkeys(&app, jar).is_empty());
}

#[test]
fn a_hello_result_with_a_stale_nonce_is_ignored() {
    let (mut app, jar, tab, mut peer) = asked("pk-hello-stale", create_ask(b"u1", "alice", &[], Uv::Required));
    app.passkey_chosen(tab, 1, SAVE);
    let nonce = waiting_nonce(&app, tab);
    app.passkey_verified(PasskeyVerified { nonce: nonce + 1000, hello: Hello::Verified });
    assert!(answers(&mut peer).is_empty() && passkeys(&app, jar).is_empty(), "still waiting");
    assert_eq!(waiting_nonce(&app, tab), nonce);
    app.passkey_verified(PasskeyVerified { nonce, hello: Hello::Verified });
    assert!(matches!(answers(&mut peer)[..], [(1, Answer::Passkey(_))]));
}

#[test]
fn a_hello_result_after_a_navigation_but_before_the_sweep_cancels_unwritten() {
    let (mut app, jar, tab, mut peer) = asked("pk-hello-nav-race", create_ask(b"u1", "alice", &[], Uv::Required));
    app.passkey_chosen(tab, 1, SAVE);
    let nonce = waiting_nonce(&app, tab);
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().url = "https://b.test/".into();
    app.passkey_verified(PasskeyVerified { nonce, hello: Hello::Verified });
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
    assert!(passkeys(&app, jar).is_empty(), "nothing is signed or saved for the old origin");
    assert_eq!(queued(&app, tab), 0);
}
