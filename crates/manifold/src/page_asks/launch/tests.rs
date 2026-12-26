use super::*;
use crate::jar::Grant;
use crate::page_asks::passkey::tests::{press_after_rest, settle};
use crate::page_asks::tests::{answers, queued, raise, rig, set_url};
use crate::session_sync::tests::passkey_app;
use crate::store::testutil::temp_dir;

const PAGE: &str = "https://a.test/";

fn launch(url: &str, origin: &str) -> Ask {
    Ask::launch(url, origin).expect("an outside url")
}

/// A focused tab on `PAGE` with a loaded jar, as the permission tests have it.
fn set_up(name: &str) -> (App, NodeId, NodeId, crate::process_manager::FakePeer) {
    let (mut app, jar, tab, peer) = passkey_app(&temp_dir(name));
    set_url(&mut app, tab, PAGE);
    (app, jar, tab, peer)
}

/// The user pressed the page: the next request is asked for.
fn click_page(app: &mut App, tab: NodeId) {
    app.renew_turn_by_input(tab);
}

/// The user loaded the page: it has a turn, which no press asked for.
fn load_page(app: &mut App, tab: NodeId) {
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().turn.renew_by_load();
}

fn toasts(app: &App) -> Vec<String> {
    let shown = app.toasts.save_toast.iter().map(|(m, _)| m.clone());
    shown.chain(app.toasts.save_toast_queue.iter().cloned()).collect()
}

fn grants(app: &App, jar: NodeId) -> Vec<Grant> {
    app.cookies.jars[&jar].grants.clone()
}

fn launch_grant(origin: &str, scheme: &str, allow: bool) -> Grant {
    Grant { origin: origin.into(), kind: GrantKind::Launch(scheme.into()), allow }
}

fn front_box(app: &App, tab: NodeId) -> Option<PermissionUi> {
    match &app.nodes.get(&tab)?.as_tab()?.tab.asks.front()?.ui {
        AskUi::Launch(ui) => ui.shown.clone(),
        _ => None,
    }
}

#[test]
fn a_dangerous_scheme_is_refused_in_any_case() {
    for scheme in ["javascript", "VBScript", "ms-msdt", "search-ms", "ms-cxh-full", "c", "Z", "local+foo", "file"] {
        assert!(refused_scheme(scheme), "{scheme}");
    }
    for scheme in ["mailto", "tel", "zoommtg", "ftp", "ms-settings", "localhost", "ab", "local"] {
        assert!(!refused_scheme(scheme), "{scheme}");
    }
}

/// `verdict` for `scheme` with a program, as the table rows give the rest.
fn judged(scheme: &str, own_origin: bool, grant: Option<bool>, turn: Option<bool>) -> Verdict {
    verdict(&Facts { scheme, program: true, own_origin, grant, turn })
}

#[test]
fn the_verdict_follows_the_four_steps() {
    let no_program =
        |scheme| verdict(&Facts { scheme, program: false, own_origin: true, grant: None, turn: Some(true) });
    // 1: a refused scheme, or none with a program, before anything else, whatever was remembered.
    assert_eq!(judged("javascript", true, Some(true), Some(true)), Verdict::Refused);
    assert_eq!(no_program("javascript"), Verdict::Refused, "refused beats no program");
    assert_eq!(no_program("zoommtg"), Verdict::NoProgram);
    // 2: a remembered Block, or no turn left, even with a remembered Allow.
    assert_eq!(judged("zoommtg", true, Some(false), Some(true)), Verdict::Drop);
    assert_eq!(judged("mailto", true, Some(false), Some(true)), Verdict::Drop, "a Block beats an asked-for turn");
    assert_eq!(judged("zoommtg", true, Some(true), None), Verdict::Drop, "no turn, though Allowed");
    assert_eq!(judged("mailto", true, None, None), Verdict::Drop);
    // 3: Allow on the page's own origin opens; from another origin's frame it asks.
    assert_eq!(judged("zoommtg", true, Some(true), Some(false)), Verdict::Open);
    assert_eq!(judged("zoommtg", false, Some(true), Some(false)), Verdict::Ask);
    // 3: mail and phone open on an asked-for turn, from the page's own origin only.
    for scheme in ["mailto", "tel"] {
        assert_eq!(judged(scheme, true, None, Some(true)), Verdict::Open, "{scheme}");
        assert_eq!(judged(scheme, true, None, Some(false)), Verdict::Ask, "{scheme}: a turn no press asked for");
        assert_eq!(judged(scheme, false, None, Some(true)), Verdict::Ask, "{scheme}: another origin's frame");
    }
    assert_eq!(judged("zoommtg", true, None, Some(true)), Verdict::Ask, "an app link is never plain");
    // 4: otherwise the box.
    assert_eq!(judged("zoommtg", true, None, Some(false)), Verdict::Ask);
}

#[test]
fn a_clicked_mail_link_opens_and_a_second_needs_another_click() {
    let (mut app, _jar, tab, mut peer) = set_up("launch-mail");
    click_page(&mut app, tab);
    raise(&mut app, tab, 1, launch("mailto:a@b.c", "https://a.test"));
    assert_eq!(answers(&mut peer), [(1, Answer::Ok)]);
    assert_eq!(app.debug.opened, ["link:mailto:a@b.c"]);
    assert_eq!(queued(&app, tab), 0);

    raise(&mut app, tab, 2, launch("mailto:a@b.c", "https://a.test"));
    assert_eq!(answers(&mut peer), [(2, Answer::Cancel)], "the click is spent");
    assert_eq!(app.debug.opened.len(), 1);
    assert_eq!(toasts(&app), [crate::turn::NO_TURN]);

    click_page(&mut app, tab);
    raise(&mut app, tab, 3, launch("tel:+1555", "https://a.test"));
    assert_eq!(answers(&mut peer), [(3, Answer::Ok)]);
    assert_eq!(app.debug.opened, ["link:mailto:a@b.c", "link:tel:+1555"]);
}

#[test]
fn a_mail_link_nobody_clicked_gets_the_box() {
    let (mut app, _jar, tab, mut peer) = set_up("launch-mail-load");
    load_page(&mut app, tab);
    raise(&mut app, tab, 1, launch("mailto:a@b.c", "https://a.test"));
    assert_eq!(queued(&app, tab), 1, "a turn no press asked for");
    assert!(answers(&mut peer).is_empty() && app.debug.opened.is_empty());
}

#[test]
fn allow_opens_and_is_remembered_for_the_scheme_only() {
    let (mut app, jar, tab, mut peer) = set_up("launch-allow");
    let zoom = "zoommtg://zoom.us/join?confno=1";
    load_page(&mut app, tab);
    raise(&mut app, tab, 1, launch(zoom, "https://a.test"));
    assert_eq!(queued(&app, tab), 1);
    let looked_up = match &app.nodes[&tab].as_tab().unwrap().tab.asks.front().unwrap().ui {
        AskUi::Launch(ui) => ui.program.clone(),
        _ => None,
    };
    assert_eq!(looked_up.as_deref(), Some("Test Program"), "looked up once, when it arrived");
    settle(&mut app, 0.0);
    let shown = front_box(&app, tab).expect("drawn");
    assert_eq!(shown.labels.title, "a.test wants to open Test Program");
    let buttons: Vec<&str> = shown.labels.buttons.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(buttons, ["Block", "Allow"]);
    assert_eq!(shown.remember, Some(true), "the page's own frame can be remembered");
    press_after_rest(&mut app, "Allow", 0.0);
    assert_eq!(answers(&mut peer), [(1, Answer::Ok)]);
    assert_eq!(app.debug.opened, [format!("link:{zoom}")]);
    assert_eq!(grants(&app, jar), [launch_grant("https://a.test", "zoommtg", true)]);

    // The remembered Allow opens the next one on a turn no press asked for ...
    load_page(&mut app, tab);
    raise(&mut app, tab, 2, launch(zoom, "https://a.test"));
    assert_eq!(answers(&mut peer), [(2, Answer::Ok)]);
    assert_eq!(app.debug.opened.len(), 2);
    // ... but another scheme still asks, and so does the same scheme without a turn.
    load_page(&mut app, tab);
    raise(&mut app, tab, 3, launch("webex://x", "https://a.test"));
    assert_eq!(queued(&app, tab), 1, "another scheme");
    raise(&mut app, tab, 4, launch(zoom, "https://a.test"));
    assert_eq!(answers(&mut peer), [(4, Answer::Cancel)], "the turn went to the webex box");
    assert_eq!(app.debug.opened.len(), 2);
}

#[test]
fn block_is_remembered_and_leaves_the_turn() {
    let (mut app, jar, tab, mut peer) = set_up("launch-block");
    let zoom = "zoommtg://zoom.us/join?confno=1";
    load_page(&mut app, tab);
    raise(&mut app, tab, 1, launch(zoom, "https://a.test"));
    press_after_rest(&mut app, "Block", 0.0);
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
    assert!(app.debug.opened.is_empty());
    assert_eq!(grants(&app, jar), [launch_grant("https://a.test", "zoommtg", false)]);
    assert!(
        !peer.sent().iter().any(|m| matches!(m, manifold_view_protocol::HostToView::Revoke { .. })),
        "a launch grant tells no host"
    );

    load_page(&mut app, tab);
    raise(&mut app, tab, 2, launch(zoom, "https://a.test"));
    assert_eq!(answers(&mut peer), [(2, Answer::Cancel)], "dropped, even from the page's own frame");
    assert_eq!(queued(&app, tab), 0);
    assert!(toasts(&app).is_empty(), "quietly");
    assert_eq!(app.spend_turn(tab, std::time::Instant::now()), Some(false), "the page's turn is still there");
}

#[test]
fn a_frame_of_another_origin_gets_no_remember_tick() {
    let (mut app, jar, tab, mut peer) = set_up("launch-frame");
    click_page(&mut app, tab);
    raise(&mut app, tab, 1, launch("mailto:a@b.c", "https://ads.test"));
    assert_eq!(queued(&app, tab), 1, "mail from another origin's frame asks");
    settle(&mut app, 0.0);
    let shown = front_box(&app, tab).expect("drawn");
    assert_eq!(shown.labels.title, "An embedded page at ads.test wants to open Test Program");
    assert_eq!(shown.remember, None);
    press_after_rest(&mut app, "Allow", 0.0);
    assert_eq!(answers(&mut peer), [(1, Answer::Ok)]);
    assert_eq!(app.debug.opened, ["link:mailto:a@b.c"], "the user's Allow opens it");
    assert!(grants(&app, jar).is_empty());

    // A remembered Allow does not carry to the frame either.
    app.cookies.jars.get_mut(&jar).unwrap().put_grant("https://a.test", GrantKind::Launch("zoommtg".into()), true);
    load_page(&mut app, tab);
    raise(&mut app, tab, 2, launch("zoommtg://x", "https://ads.test"));
    assert_eq!(queued(&app, tab), 1);
}

#[test]
fn a_launch_in_a_hidden_tab_is_refused_unseen() {
    let (mut app, _a, _pa, b, mut pb) = rig();
    assert!(!app.tab_in_front(b));
    load_page(&mut app, b);
    raise(&mut app, b, 1, launch("mailto:a@b.c", "https://b"));
    assert_eq!(answers(&mut pb), [(1, Answer::Cancel)]);
    assert_eq!(queued(&app, b), 0);
    assert!(app.debug.opened.is_empty() && toasts(&app).is_empty());
    assert_eq!(app.spend_turn(b, std::time::Instant::now()), Some(false), "unseen, it spent nothing");
}

#[test]
fn a_box_whose_tab_moved_opens_nothing() {
    let (mut app, jar, tab, mut peer) = set_up("launch-moved");
    load_page(&mut app, tab);
    raise(&mut app, tab, 1, launch("zoommtg://x", "https://a.test"));
    settle(&mut app, 0.0);
    set_url(&mut app, tab, "https://b.test/");
    press_after_rest(&mut app, "Allow", 0.0);
    assert_eq!(answers(&mut peer), [(1, Answer::Ok)], "the press went through before the sweep");
    assert!(app.debug.opened.is_empty(), "the page that asked is gone");
    assert!(grants(&app, jar).is_empty());
}

#[test]
fn a_box_is_cancelled_when_the_tab_leaves_its_origin() {
    let (mut app, _jar, tab, mut peer) = set_up("launch-swept");
    load_page(&mut app, tab);
    raise(&mut app, tab, 1, launch("zoommtg://x", "https://a.test"));
    set_url(&mut app, tab, "https://b.test/");
    app.sweep_page_asks();
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
}

#[test]
fn a_refused_link_toasts_once() {
    let (mut app, _jar, tab, mut peer) = set_up("launch-refused");
    load_page(&mut app, tab);
    for id in 1..=3 {
        raise(&mut app, tab, id, launch("ms-msdt:/id x", "https://a.test"));
    }
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel), (2, Answer::Cancel), (3, Answer::Cancel)]);
    assert_eq!(toasts(&app), ["Links that start with ms-msdt: can't be opened"]);
    raise(&mut app, tab, 4, launch("nothing-handles-this:x", "https://a.test"));
    assert_eq!(answers(&mut peer), [(4, Answer::Cancel)]);
    assert_eq!(toasts(&app).last().map(String::as_str), Some("No program is set up for nothing-handles-this: links"));
    assert!(app.debug.opened.is_empty());
    assert_eq!(app.spend_turn(tab, std::time::Instant::now()), Some(false), "neither spent the turn");
}

#[test]
fn a_launch_ask_for_a_link_a_page_keeps_is_cancelled() {
    let (mut app, _jar, tab, mut peer) = set_up("launch-forged");
    load_page(&mut app, tab);
    raise(&mut app, tab, 1, Ask::Launch { url: "https://a.test/".into(), origin: "https://a.test".into() });
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
    assert!(app.debug.opened.is_empty());
}

#[test]
fn the_box_shows_in_the_export_and_names_a_long_program_on_one_line() {
    let (mut app, _jar, tab, _peer) = set_up("launch-export");
    load_page(&mut app, tab);
    raise(&mut app, tab, 1, launch("zoommtg://x", "https://a.test"));
    let state = app.export_state();
    assert_eq!((&state["page_ask"]["kind"], &state["page_ask"]["drawn"]), (&"launch".into(), &false.into()));
    settle(&mut app, 0.0);
    let state = app.export_state();
    assert_eq!((&state["page_ask"]["kind"], &state["page_ask"]["drawn"]), (&"launch".into(), &true.into()));
    assert_eq!(state["page_ask"]["title"], "a.test wants to open Test Program");
    let labels = launch_labels("https://a.test", PAGE, &format!("Zoom\n{}\u{7}", "x".repeat(200)));
    assert!(!labels.title.contains(['\n', '\u{7}']));
    assert!(labels.title.chars().count() < 120, "{}", labels.title);
}

#[test]
fn an_asker_with_no_real_origin_is_something_on_the_page_s_host() {
    let title = |origin: &str, page: &str| launch_labels(origin, page, "Mail").title;
    // No origin is named (a typed load, a referrer the page withheld), or the engine's is opaque (a sandboxed
    // `srcdoc` frame): the box does not claim the page itself asks.
    for origin in ["", "null", "about:srcdoc", "about:blank", "not a url"] {
        assert_eq!(title(origin, PAGE), "Something on a.test wants to open Mail", "{origin:?}");
    }
    assert_eq!(title("", "about:blank"), "Something on this page wants to open Mail");
    // A real origin keeps its wording: the page's own, and another site's frame.
    assert_eq!(title("https://a.test", PAGE), "a.test wants to open Mail");
    assert_eq!(title("https://ads.test", PAGE), "An embedded page at ads.test wants to open Mail");
}
