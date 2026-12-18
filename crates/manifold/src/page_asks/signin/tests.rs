//! The sign-in ask's words, fields and dialog.

use super::*;
use crate::page_asks::passkey::tests::{centre, key, moved, settle};
use crate::page_asks::permission::tests::click_on;
use crate::page_asks::tests::{answers, draw_at, queued, raise, set_url, steady};
use crate::process_manager::{AskUi, FakePeer};
use crate::session_sync::tests::passkey_app;
use crate::store::testutil::temp_dir;

fn challenge(origin: &str, realm: &str) -> Ask {
    Ask::SignIn { origin: origin.into(), realm: realm.into() }
}

fn set_up(name: &str) -> (App, NodeId, FakePeer) {
    let (app, _jar, tab, peer) = passkey_app(&temp_dir(name));
    (app, tab, peer)
}

fn front_ui(app: &App, tab: NodeId) -> Option<SignInUi> {
    match &app.nodes.get(&tab)?.as_tab()?.tab.asks.front()?.ui {
        AskUi::SignIn(ui) => ui.clone(),
        _ => None,
    }
}

fn typed(text: &str) -> Vec<egui::Event> {
    vec![egui::Event::Text(text.into())]
}

fn credentials(user: &str, password: &str) -> Answer {
    Answer::SignIn { user: user.into(), password: Secret(password.into()) }
}

/// The ask drawn from 0.0 to 0.1, Tab into the user field, `u` typed there, Tab to the password field and `p` typed
/// there.
fn typed_credentials(app: &mut App, tab: NodeId) {
    let mut frames = steady(0.0, 0.1);
    frames.extend([(0.15, key(egui::Key::Tab)), (0.2, typed("u")), (0.25, key(egui::Key::Tab)), (0.3, typed("p"))]);
    draw_at(app, &frames);
    let ui = front_ui(app, tab).expect("drawn");
    assert_eq!((ui.user.as_str(), ui.password.0.as_str()), ("u", "p"));
}

#[test]
fn keys_before_a_field_is_chosen_reach_no_field() {
    let (mut app, tab, mut peer) = set_up("signin-no-autofocus");
    raise(&mut app, tab, 1, challenge("https://a.test", "realm"));
    // Typing that was meant for the page goes on as the ask arrives, and Enter comes after the rest.
    let mut frames = steady(0.0, 0.1);
    frames.extend([(0.15, typed("secret")), (0.2, vec![])]);
    frames.extend(steady(0.3, 0.9));
    frames.push((1.0, key(egui::Key::Enter)));
    draw_at(&mut app, &frames);
    let ui = front_ui(&app, tab).expect("drawn");
    assert_eq!((ui.user.as_str(), ui.password.0.as_str()), ("", ""), "no field has the keyboard until chosen");
    assert!(answers(&mut peer).is_empty(), "Enter with no field chosen sends nothing");
}

#[test]
fn choosing_a_field_restarts_the_guard() {
    let (mut app, tab, mut peer) = set_up("signin-field-rests");
    raise(&mut app, tab, 1, challenge("https://a.test", "realm"));
    // Long shown, then Tab into the user field, a name and Enter within the rest: refused.
    let mut frames = steady(0.0, 2.0);
    frames.extend([(2.05, key(egui::Key::Tab)), (2.1, typed("u")), (2.2, key(egui::Key::Enter))]);
    draw_at(&mut app, &frames);
    assert!(answers(&mut peer).is_empty(), "the rest runs from the field taking the keyboard");
    let mut frames = steady(2.3, 2.8);
    frames.push((2.9, key(egui::Key::Enter)));
    draw_at(&mut app, &frames);
    assert_eq!(answers(&mut peer), [(1, credentials("u", ""))]);
}

#[test]
fn signin_sends_credentials_after_guard() {
    let (mut app, tab, mut peer) = set_up("signin-enter");
    raise(&mut app, tab, 1, challenge("https://a.test", "realm"));
    typed_credentials(&mut app, tab);
    assert_eq!(front_ui(&app, tab).unwrap().guard.shown, 0.2, "the user field taking the keyboard restarts it");

    // Enter before the rest sends nothing and restarts the guard; after a rest it sends.
    draw_at(&mut app, &[(0.35, key(egui::Key::Enter))]);
    assert_eq!(queued(&app, tab), 1);
    assert!(answers(&mut peer).is_empty(), "too soon");
    let mut frames = steady(0.4, 0.8);
    frames.push((0.9, key(egui::Key::Enter)));
    draw_at(&mut app, &frames);
    assert_eq!(answers(&mut peer), [(1, credentials("u", "p"))]);
    assert_eq!(queued(&app, tab), 0);
}

#[test]
fn signin_button_sends_after_rest() {
    let (mut app, tab, mut peer) = set_up("signin-button");
    raise(&mut app, tab, 1, challenge("https://a.test", "realm"));
    typed_credentials(&mut app, tab);
    let mut t = 0.3;
    click_on(&mut app, "Sign in", &mut t);
    assert_eq!(answers(&mut peer), [(1, credentials("u", "p"))]);

    // Cancel sends nothing of what was typed.
    let (mut app, tab, mut peer) = set_up("signin-cancel");
    raise(&mut app, tab, 1, challenge("https://a.test", "realm"));
    typed_credentials(&mut app, tab);
    let mut t = 0.3;
    click_on(&mut app, "Cancel", &mut t);
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
}

#[test]
fn fields_are_forgotten_when_the_ask_ends() {
    let area = |tab: NodeId| format!("page_ask_{tab}_Host(1)");
    let held = |app: &App, tab: NodeId| {
        ["user", "password"]
            .map(|f| egui::text_edit::TextEditState::load(&app.egui_ctx, field_id(&area(tab), f)).is_some())
    };
    // An answer, a withdrawal and a sweep (the tab moved on).
    for how in ["answer", "withdraw", "sweep"] {
        let (mut app, tab, _peer) = set_up("signin-forget");
        raise(&mut app, tab, 1, challenge("https://a.test", "realm"));
        typed_credentials(&mut app, tab);
        assert_eq!(held(&app, tab), [true, true], "{how}: both fields keep state while up");
        let tab_node = app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap();
        match how {
            "answer" => {
                tab_node.tab.answer_at(0, Answer::Cancel);
            }
            "withdraw" => tab_node.tab.withdraw_ask(1),
            _ => {
                set_url(&mut app, tab, "https://b.test/");
                app.sweep_page_asks();
            }
        }
        draw_at(&mut app, &[(0.8, vec![])]);
        assert_eq!(held(&app, tab), [false, false], "{how}: gone with the ask");
    }
}

#[test]
fn signin_labels_name_the_site_and_warn_on_http() {
    let https = signin_labels("https://a.test", "My \"realm\"");
    assert_eq!(https.title, "Sign in to a.test");
    assert_eq!(https.detail, "The site says: \"My realm\"");
    assert_eq!(https.buttons, [(Choice::Cancel, "Cancel".to_owned()), (Choice::SignIn, "Sign in".to_owned())]);
    let http = signin_labels("http://a.test", "r");
    assert_eq!(http.detail, "The site says: \"r\" Your password will be sent unencrypted.");
    let long = signin_labels(&format!("https://{}.example.com", "a".repeat(80)), "r");
    assert!(long.title.starts_with("Sign in to …") && long.title.ends_with(".example.com"), "{}", long.title);
    assert_eq!(signin_labels("garbage", "r").title, "Sign in to this site");
    // No realm: no empty quotes.
    assert_eq!(signin_labels("https://a.test", "").detail, "");
    assert_eq!(signin_labels("http://a.test", "").detail, "Your password will be sent unencrypted.");
}

#[test]
fn signin_http_warns_unencrypted() {
    let (mut app, tab, _peer) = set_up("signin-http");
    raise(&mut app, tab, 1, challenge("http://a.test", "r"));
    settle(&mut app, 0.0);
    let ui = front_ui(&app, tab).unwrap();
    assert!(ui.labels.detail.ends_with("Your password will be sent unencrypted."), "{}", ui.labels.detail);
}

#[test]
fn pointer_on_sign_in_is_not_off() {
    let (mut app, tab, _peer) = set_up("signin-off-seen");
    raise(&mut app, tab, 1, challenge("https://a.test", "r"));
    settle(&mut app, 0.0);
    let pos = centre(&app, "Sign in");
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().tab.take_ask_at(0);
    raise(&mut app, tab, 2, challenge("https://a.test", "r"));
    let mut frames = vec![(1.0, vec![moved(pos)])];
    frames.extend(steady(1.1, 1.5));
    draw_at(&mut app, &frames);
    assert!(!front_ui(&app, tab).unwrap().guard.off_seen, "resting on Sign in is not being off it");
}

#[test]
fn export_signin_has_no_password() {
    let (mut app, tab, _peer) = set_up("signin-export");
    raise(&mut app, tab, 1, challenge("https://a.test", "realm"));
    typed_credentials(&mut app, tab);
    draw_at(&mut app, &steady(0.3, 0.7));
    let Some(AskUi::SignIn(Some(ui))) =
        app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).and_then(|t| t.tab.asks.front_mut()).map(|a| &mut a.ui)
    else {
        panic!("drawn")
    };
    ui.password = Secret("hunter2".into());
    let state = app.export_state();
    let ask = &state["page_ask"];
    assert_eq!(ask["kind"], "signin");
    assert_eq!(ask["tab"], serde_json::json!(tab));
    assert_eq!(ask["title"], "Sign in to a.test");
    assert_eq!(ask["armed"], true, "half a second on, typing restarted nothing");
    assert!(ask["rested"].is_null());
    assert!(!state.to_string().contains("hunter2"), "no password in the export");
    let controls: Vec<&str> = app.debug.controls.iter().map(|c| c.label.as_str()).collect();
    assert!(controls.contains(&"user") && controls.contains(&"password"), "{controls:?}");
}
