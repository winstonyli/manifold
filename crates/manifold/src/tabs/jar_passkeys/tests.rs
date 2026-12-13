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
