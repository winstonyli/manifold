use super::*;
use crate::process_manager::{FakePeer, ViewKind};
use crate::session_sync::tests::live_tab;
use crate::view_modes::{Transition, TransitionKind, ViewMode};
use manifold_view_protocol::{DialogKind, HostToView, Rect, SelectItem, ViewToHost};

fn confirm() -> Ask {
    Ask::Dialog { message: "m".into(), kind: DialogKind::Confirm, origin: None }
}

fn select() -> Ask {
    let items = vec![SelectItem { label: "a".into(), group: false, enabled: true }];
    Ask::Select { rect: Rect { x: 0.0, y: 0.0, w: 10.0, h: 10.0 }, items, selected: None }
}

/// The host raises ask `ask_id` on tab `id`, as its pipe would deliver it.
pub(crate) fn raise(app: &mut App, id: NodeId, ask_id: u32, ask: Ask) {
    app.handle_view_message(id, ViewToHost::Ask { id: ask_id, ask });
}

pub(crate) fn queued(app: &App, id: NodeId) -> usize {
    app.nodes.get(&id).and_then(|n| n.as_tab()).unwrap().tab.asks.len()
}

/// The answers the app sent so far, in order.
pub(crate) fn answers(peer: &mut FakePeer) -> Vec<(u32, Answer)> {
    peer.sent()
        .into_iter()
        .filter_map(|m| if let HostToView::Answer { id, answer } = m { Some((id, answer)) } else { None })
        .collect()
}

/// Two live tabs, the first focused in Tab view.
pub(crate) fn rig() -> (App, NodeId, FakePeer, NodeId, FakePeer) {
    let mut app = App::default();
    let (a, pa) = live_tab(&mut app, ViewKind::Servo, "https://a/");
    let (b, pb) = live_tab(&mut app, ViewKind::Servo, "https://b/");
    app.focused = Some(a);
    (app, a, pa, b, pb)
}

#[test]
fn a_select_not_at_the_front_of_a_shown_tab_is_cancelled() {
    let (mut app, a, mut pa, b, mut pb) = rig();

    // On a tab that is not shown.
    raise(&mut app, b, 1, select());
    app.sweep_page_asks();
    assert_eq!(answers(&mut pb), [(1, Answer::Cancel)]);
    assert_eq!(queued(&app, b), 0);

    // Behind a dialog.
    raise(&mut app, a, 2, confirm());
    raise(&mut app, a, 3, select());
    app.sweep_page_asks();
    assert_eq!(answers(&mut pa), [(3, Answer::Cancel)]);
    assert_eq!(queued(&app, a), 1, "the dialog stays");
    app.nodes.get_mut(&a).and_then(|n| n.as_tab_mut()).unwrap().tab.answer_at(0, Answer::Ok);
    answers(&mut pa);

    // Shown and alone: it stays.
    raise(&mut app, a, 4, select());
    app.sweep_page_asks();
    assert_eq!(queued(&app, a), 1);
    assert!(answers(&mut pa).is_empty());

    // A new ask queued behind it cancels it.
    raise(&mut app, a, 5, confirm());
    app.sweep_page_asks();
    assert_eq!(answers(&mut pa), [(4, Answer::Cancel)]);
    assert_eq!(queued(&app, a), 1);
    app.nodes.get_mut(&a).and_then(|n| n.as_tab_mut()).unwrap().tab.answer_at(0, Answer::Ok);
    answers(&mut pa);

    // Shown, then its tab stops being shown.
    raise(&mut app, a, 6, select());
    app.sweep_page_asks();
    assert_eq!(queued(&app, a), 1);
    app.focused = Some(b);
    app.sweep_page_asks();
    assert_eq!(answers(&mut pa), [(6, Answer::Cancel)]);
    assert_eq!(queued(&app, a), 0);

    // Of two selects queued in one drain, the second shows.
    app.focused = Some(a);
    raise(&mut app, a, 7, select());
    raise(&mut app, a, 8, select());
    app.sweep_page_asks();
    assert_eq!(answers(&mut pa), [(7, Answer::Cancel)]);
    assert_eq!(queued(&app, a), 1);
}

#[test]
fn another_panes_ask_shows_and_a_hidden_tabs_waits() {
    let (mut app, a, _pa, b, mut pb) = rig();
    assert!(!app.tab_shows_ask(a), "no ask, nothing to show");
    raise(&mut app, a, 1, confirm());
    raise(&mut app, b, 2, confirm());
    assert!(app.tab_shows_ask(a), "the focused tab in Tab view");
    assert!(!app.tab_shows_ask(b), "a tab in the background");

    app.layouts.place(a, crate::panes::Axis::Row, b);
    assert!(app.tab_shows_ask(b), "the other pane's tab");
    assert!(app.tab_shows_ask(a), "both panes show their dialogs");

    app.transition = Some(Transition { node_id: a, kind: TransitionKind::ToGraph, start: app.egui_ctx.time() });
    assert!(!app.tab_shows_ask(a) && !app.tab_shows_ask(b), "mid-transition");
    app.transition = None;

    app.view_mode = ViewMode::Graph;
    assert!(!app.tab_shows_ask(a) && !app.tab_shows_ask(b), "in graph view");
    app.view_mode = ViewMode::Item;
    assert!(app.tab_shows_ask(a));

    app.nodes.get_mut(&a).and_then(|n| n.as_tab_mut()).unwrap().tab.set_visible(false);
    assert!(!app.tab_shows_ask(a), "a hidden tab");
    app.sweep_page_asks();
    assert_eq!(queued(&app, a), 1, "its dialog stays queued");

    // The other pane's tab, hidden (a minimized window): its dialog waits and its list is cancelled.
    app.nodes.get_mut(&a).and_then(|n| n.as_tab_mut()).unwrap().tab.set_visible(true);
    let split = app.nodes.get_mut(&b).and_then(|n| n.as_tab_mut()).unwrap();
    split.tab.set_visible(false);
    assert!(!app.tab_shows_ask(b), "a hidden tab in another pane");
    app.sweep_page_asks();
    assert_eq!(queued(&app, b), 1, "its dialog stays queued");
    raise(&mut app, b, 3, select());
    app.sweep_page_asks();
    assert_eq!(queued(&app, b), 1, "the list was cancelled, the dialog stays");
    assert_eq!(answers(&mut pb), [(3, Answer::Cancel)]);
}

fn prompt() -> Ask {
    Ask::Dialog { message: "name?".into(), kind: DialogKind::Prompt { default: "bob".into() }, origin: None }
}

#[test]
fn answering_the_front_sends_its_answer_and_pops_it() {
    let (mut app, a, mut pa, _b, _pb) = rig();
    raise(&mut app, a, 1, confirm());
    raise(&mut app, a, 2, confirm());
    app.answer_page_ask(a, Answer::Ok);
    assert_eq!(answers(&mut pa), [(1, Answer::Ok)]);
    assert_eq!(queued(&app, a), 1);
    app.answer_page_ask(a, Answer::Cancel);
    assert_eq!(answers(&mut pa), [(2, Answer::Cancel)]);
    assert_eq!(queued(&app, a), 0);
    app.answer_page_ask(a, Answer::Ok);
    assert!(answers(&mut pa).is_empty(), "nothing to answer");
}

#[test]
fn a_shown_ask_counts_as_modal() {
    let (mut app, a, _pa, b, _pb) = rig();
    assert!(!app.modal_open());
    raise(&mut app, b, 1, confirm());
    assert!(!app.modal_open(), "a hidden tab's ask is not shown");
    raise(&mut app, a, 2, confirm());
    assert!(app.modal_open(), "a dialog");
    app.answer_page_ask(a, Answer::Ok);
    assert!(!app.modal_open());
    raise(&mut app, a, 3, select());
    assert!(app.modal_open(), "a list");
}

#[test]
fn the_title_names_the_tabs_host() {
    let dialog = Ask::Dialog { message: "hi".into(), kind: DialogKind::Alert, origin: None };
    let title = |url: &str| page_dialog_labels(&dialog, url).unwrap().title;
    assert_eq!(title("https://example.com/x?y"), "example.com says");
    assert_eq!(title("about:blank"), "This page says");
    assert_eq!(page_dialog_labels(&select(), "https://a/"), None, "a list is not a dialog");
}

#[test]
fn a_cross_origin_frame_is_named_not_the_tab() {
    let from = |origin: Option<&str>| Ask::Dialog {
        message: "hi".into(),
        kind: DialogKind::Confirm,
        origin: origin.map(str::to_owned),
    };
    let title = |origin: Option<&str>| page_dialog_labels(&from(origin), "https://example.com:8443/x").unwrap().title;
    assert_eq!(title(Some("https://ads.test")), "An embedded page at ads.test says");
    assert_eq!(title(Some("https://www.Ads.test:9000")), "An embedded page at ads.test says", "host only");
    assert_eq!(title(Some("http://example.com:8443")), "An embedded page at example.com says", "scheme differs");
    assert_eq!(title(Some("https://example.com")), "An embedded page at example.com says", "port differs");
    assert_eq!(title(Some("https://example.com:8443")), "example.com says", "same origin");
    assert_eq!(title(Some("HTTPS://Example.com:8443")), "example.com says", "case is not a difference");
    assert_eq!(title(None), "example.com says", "no origin");
    for malformed in
        ["", "ads.test", "null", "https://", "about:blank", "data:text/html,x", "blob:null/1", "file:///c/x"]
    {
        assert_eq!(title(Some(malformed)), "example.com says", "{malformed:?}");
    }
    let on = |tab: &str, origin: &str| page_dialog_labels(&from(Some(origin)), tab).unwrap().title;
    assert_eq!(on("https://a.test/x", "https://a.test:443"), "a.test says", "a default port is no difference");
    assert_eq!(on("http://[::1]:8080/", "http://[::2]:8080"), "An embedded page at [::2] says", "IPv6 host");
    let leave =
        Ask::Dialog { message: String::new(), kind: DialogKind::Leave, origin: Some("https://ads.test".into()) };
    assert_eq!(page_dialog_labels(&leave, "https://example.com/").unwrap().title, "Leave site?");
}

#[test]
fn a_leave_question_uses_leave_and_stay() {
    let leave = Ask::Dialog { message: String::new(), kind: DialogKind::Leave, origin: None };
    let labels = page_dialog_labels(&leave, "https://example.com/").unwrap();
    assert_eq!(labels.title, "Leave site?");
    assert_eq!(labels.detail, "Changes you made may not be saved.");
    assert_eq!((labels.ok, labels.cancel), ("Leave", Some("Stay")));
    let alert = Ask::Dialog { message: "m".into(), kind: DialogKind::Alert, origin: None };
    let labels = page_dialog_labels(&alert, "https://a/").unwrap();
    assert_eq!((labels.detail.as_str(), labels.ok, labels.cancel), ("m", "OK", None));
}

/// The title names the page the dialog came from, the tab's url when it arrived: a url that moves while it shows (an
/// address-bar load, a synced edit, a late report) does not rename it.
#[test]
fn a_dialogs_title_is_fixed_when_it_arrives() {
    let (mut app, a, _pa, _b, _pb) = rig();
    raise(&mut app, a, 1, Ask::Dialog { message: "hi".into(), kind: DialogKind::Alert, origin: None });
    app.nodes.get_mut(&a).and_then(|n| n.as_tab_mut()).unwrap().url = "https://b/".into();
    let shown = app.export_state()["page_ask"].clone();
    assert_eq!((&shown["title"], &shown["page"]), (&"a says".into(), &"https://a/".into()));
}

#[test]
fn enter_answers_only_the_focused_panes_dialog() {
    let (mut app, a, mut pa, b, mut pb) = rig();
    app.layouts.place(a, crate::panes::Axis::Row, b);
    assert!(app.shown_asks().is_empty());
    raise(&mut app, b, 1, confirm());
    assert_eq!(app.shown_asks(), [b]);
    raise(&mut app, a, 2, confirm());
    assert_eq!(app.shown_asks(), [a, b]);

    let ctx = app.egui_ctx.clone();
    let mut frame = |n: usize, events: Vec<egui::Event>| {
        let raw = egui::RawInput {
            time: Some(n as f64),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 768.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.build_page_dialogs(ui));
        out.textures_delta.clear();
    };
    for n in 0..4 {
        frame(n, vec![]);
    }
    frame(4, vec![crate::theme::testutil::key_event(egui::Key::Enter)]);
    assert_eq!(answers(&mut pa), [(2, Answer::Ok)], "the focused tab's dialog took Enter");
    assert!(answers(&mut pb).is_empty(), "the other pane's did not");
    // With the focused tab's dialog gone, the other pane's still waits for its pane to be focused.
    frame(5, vec![]);
    frame(6, vec![crate::theme::testutil::key_event(egui::Key::Enter)]);
    assert!(answers(&mut pb).is_empty(), "Enter was not meant for it");
}

/// It holds its own page, not the app: Ctrl+T and the rest still work from the focused pane.
#[test]
fn another_panes_dialog_blocks_no_shortcut() {
    let (mut app, a, _pa, b, _pb) = rig();
    app.layouts.place(a, crate::panes::Axis::Row, b);
    raise(&mut app, b, 1, confirm());
    assert_eq!(app.shown_asks(), [b], "it shows");
    assert!(!app.modal_open());
    app.set_focused(Some(b));
    assert!(app.modal_open());
}

#[test]
fn a_prompt_opens_with_its_default_and_answers_with_the_field() {
    let (mut app, a, mut pa, _b, _pb) = rig();
    raise(&mut app, a, 1, prompt());
    let ctx = app.egui_ctx.clone();
    let mut frame = |n: usize, events: Vec<egui::Event>| {
        let raw = egui::RawInput {
            time: Some(n as f64),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 768.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.build_page_dialogs(ui));
        out.textures_delta.clear();
    };
    for n in 0..4 {
        frame(n, vec![]);
    }
    frame(4, vec![crate::theme::testutil::key_event(egui::Key::Enter)]);
    assert_eq!(answers(&mut pa), [(1, Answer::Text("bob".into()))]);
}

/// A list of three items, the middle one selected, on a 100x20 element at (40, 60) physical pixels.
fn list() -> Ask {
    let items = ["a", "b", "c"].map(|l| SelectItem { label: l.into(), group: false, enabled: true }).to_vec();
    Ask::Select { rect: Rect { x: 40.0, y: 60.0, w: 100.0, h: 20.0 }, items, selected: Some(1) }
}

/// Draws the app's page asks `n` frames, the last with `events`.
pub(crate) fn draw(app: &mut App, from: usize, n: usize, events: Vec<egui::Event>) {
    let ctx = app.egui_ctx.clone();
    for k in 0..n {
        let raw = egui::RawInput {
            time: Some((from + k) as f64),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 768.0))),
            events: if k + 1 == n { events.clone() } else { vec![] },
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.build_page_dialogs(ui));
        out.textures_delta.clear();
    }
}

/// Draws the app's page asks one frame per entry of `frames`: its time in seconds and its input events. Pointer input
/// is hit-tested against the last frame's widgets, so a click needs a frame drawn before it. Turns accesskit on once,
/// and after each frame sets `app.debug.controls` from its tree as the event loop does, so a test reads button rects
/// there (one frame late).
pub(crate) fn draw_at(app: &mut App, frames: &[(f64, Vec<egui::Event>)]) {
    let ctx = app.egui_ctx.clone();
    ctx.enable_accesskit();
    for (time, events) in frames {
        let raw = egui::RawInput {
            time: Some(*time),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 768.0))),
            events: events.clone(),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.build_page_dialogs(ui));
        out.textures_delta.clear();
        if let Some(update) = &out.platform_output.accesskit_update {
            app.debug.controls = crate::identity::controls_in(&ctx, update);
        }
    }
}

#[test]
fn a_list_opens_on_its_selected_item_and_answers_the_pick_or_a_cancel() {
    use crate::theme::testutil::key_event as key;
    let (mut app, a, mut pa, _b, _pb) = rig();
    raise(&mut app, a, 1, list());
    draw(&mut app, 0, 4, vec![]);
    assert!(answers(&mut pa).is_empty(), "it waits");
    draw(&mut app, 4, 1, vec![key(egui::Key::ArrowDown)]);
    draw(&mut app, 5, 1, vec![key(egui::Key::Enter)]);
    assert_eq!(answers(&mut pa), [(1, Answer::Pick(2))]);

    raise(&mut app, a, 2, list());
    draw(&mut app, 6, 4, vec![]);
    draw(&mut app, 10, 1, vec![key(egui::Key::Enter)]);
    assert_eq!(answers(&mut pa), [(2, Answer::Pick(1))], "the selected item is the highlight on open");
    raise(&mut app, a, 3, list());
    draw(&mut app, 11, 4, vec![]);
    draw(&mut app, 15, 1, vec![key(egui::Key::Escape)]);
    assert_eq!(answers(&mut pa), [(3, Answer::Cancel)]);
}

#[test]
fn a_list_sits_under_its_element_in_its_tabs_pane() {
    let (mut app, a, _pa, _b, _pb) = rig();
    raise(&mut app, a, 1, list());
    draw(&mut app, 0, 4, vec![]);
    let ppp = app.ppp() as f32;
    let pane = app.content_panes_points(ppp)[0].0;
    let rect = app.egui_ctx.memory(|m| m.area_rect(egui::Id::new(format!("page_ask_{a}_Host(1)"))));
    let rect = rect.expect("the list is drawn");
    let (x, bottom) = (pane.min.x + 40.0 / ppp, pane.min.y + 80.0 / ppp);
    assert!((rect.left() - x).abs() < 1.0 && (rect.top() - bottom).abs() < 1.0, "{rect:?} vs ({x}, {bottom})");
}

fn leave() -> Ask {
    Ask::Dialog { message: String::new(), kind: DialogKind::Leave, origin: None }
}

fn tab_url(app: &App, id: NodeId) -> String {
    app.nodes.get(&id).and_then(|n| n.as_tab()).unwrap().url.clone()
}

/// Whether the tab's trail still waits on a move's arrival (a deadline long past would end it).
fn waits_on_a_move(app: &mut App, id: NodeId) -> bool {
    let far = std::time::Instant::now() + std::time::Duration::from_secs(3600);
    app.scoped.nav_history.get_mut(&id).unwrap().expire(far).is_some()
}

/// Stay on a `Leave` the app's own navigation raised: nothing will report, so the app takes the page's url back at
/// once, as at the move's deadline, and the trail waits on nothing.
#[test]
fn staying_on_a_navigation_restores_the_url_at_once() {
    let (mut app, a, _pa, _b, _pb) = rig();
    app.scoped.nav_history.insert(a, crate::trail::history::NavHistory::visited(&["https://a/"]));
    app.navigate_tab(a, "https://new/".into());
    assert_eq!(tab_url(&app, a), "https://new/");
    raise(&mut app, a, 1, leave());
    app.answer_page_ask(a, Answer::Cancel);
    assert_eq!(tab_url(&app, a), "https://a/");
    assert!(!waits_on_a_move(&mut app, a), "the move is abandoned");
}

/// Leave on the same ask lets the navigation go on; Stay on a page's own `Leave` (no move of ours) changes nothing.
#[test]
fn leaving_or_a_pages_own_leave_keeps_the_trail() {
    let (mut app, a, _pa, _b, _pb) = rig();
    app.scoped.nav_history.insert(a, crate::trail::history::NavHistory::visited(&["https://a/"]));
    raise(&mut app, a, 1, leave());
    app.answer_page_ask(a, Answer::Cancel);
    assert_eq!(tab_url(&app, a), "https://a/");
    assert!(!waits_on_a_move(&mut app, a));
    app.navigate_tab(a, "https://new/".into());
    raise(&mut app, a, 2, leave());
    app.answer_page_ask(a, Answer::Ok);
    assert_eq!(tab_url(&app, a), "https://new/");
    assert!(waits_on_a_move(&mut app, a), "Leave: the move goes on");
}

/// A page-chosen message of any size leaves the dialog inside its tab's pane, buttons included.
#[test]
fn a_huge_dialog_stays_inside_its_pane() {
    let (mut app, a, _pa, _b, _pb) = rig();
    let message = (0..500).map(|i| format!("line {i} {}", "x".repeat(8))).collect::<Vec<_>>().join("\n");
    assert!(message.chars().count() <= 10_000);
    raise(&mut app, a, 1, Ask::Dialog { message, kind: DialogKind::Confirm, origin: None });
    draw(&mut app, 0, 4, vec![]);
    let pane = app.content_panes_points(app.ppp() as f32)[0].0;
    let rect = app.egui_ctx.memory(|m| m.area_rect(egui::Id::new(format!("page_ask_{a}_Host(1)")))).unwrap();
    assert!(pane.contains_rect(rect), "dialog {rect:?} not inside pane {pane:?}");
    assert!(rect.width() <= 420.0 + 1.0, "{rect:?}");
}

/// A list whose element lies wholly outside the pane (a forged open) is cancelled and drawn nowhere; one partly
/// outside is drawn inside the pane.
#[test]
fn a_list_is_confined_to_its_pane() {
    let (mut app, a, mut pa, _b, _pb) = rig();
    let ppp = app.ppp() as f32;
    let pane = app.content_panes_points(ppp)[0].0;
    let at = |x: f32, y: f32| {
        let (x, y) = (f64::from(x), f64::from(y));
        let items = ["a", "b"].map(|l| SelectItem { label: l.into(), group: false, enabled: true }).to_vec();
        Ask::Select { rect: Rect { x, y, w: 100.0, h: 20.0 }, items, selected: None }
    };
    let list_id = |n: u32| egui::Id::new(format!("page_ask_{a}_Host({n})"));
    // Right of the pane (over the other pane, or off the window).
    raise(&mut app, a, 1, at((pane.width() + 50.0) * ppp, 10.0));
    draw(&mut app, 0, 2, vec![]);
    assert_eq!(answers(&mut pa), [(1, Answer::Cancel)]);
    assert!(app.egui_ctx.memory(|m| m.area_rect(list_id(1))).is_none());
    // Partly outside, past the pane's right edge.
    raise(&mut app, a, 2, at((pane.width() - 5.0) * ppp, 10.0));
    draw(&mut app, 2, 4, vec![]);
    assert!(answers(&mut pa).is_empty());
    let rect = app.egui_ctx.memory(|m| m.area_rect(list_id(2))).expect("drawn");
    assert!(pane.contains_rect(rect), "list {rect:?} not inside pane {pane:?}");
}

/// Steady frames 0.1 s apart from `from` to `to`, each with no events.
pub(crate) fn steady(from: f64, to: f64) -> Vec<(f64, Vec<egui::Event>)> {
    (0..=((to - from) / 0.1).round() as u32).map(|k| (from + 0.1 * f64::from(k), vec![])).collect()
}

/// The tab's page becomes `url`, committed: the address bar and the trail's cursor (`App::committed_url`) both move.
pub(crate) fn set_url(app: &mut App, id: NodeId, url: &str) {
    app.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).unwrap().url = url.into();
    app.scoped.nav_history.entry(id).or_default().observe(url, "", false, false, std::time::Instant::now());
}

#[test]
fn bound_ask_cancelled_when_tab_moves() {
    use crate::page_asks::passkey::tests::{create_ask, raise_passkey};
    use crate::store::testutil::temp_dir;
    use manifold_view_protocol::Uv;
    for (to, stays) in [("https://b.test/", false), ("https://a.test/y", true)] {
        let (mut app, _jar, tab, mut peer) = crate::session_sync::tests::passkey_app(&temp_dir("bound-moves"));
        set_url(&mut app, tab, "https://a.test/x");
        raise_passkey(&mut app, tab, 1, create_ask(b"u", "alice", &[], Uv::Discouraged));
        assert_eq!(queued(&app, tab), 1);
        set_url(&mut app, tab, to);
        app.sweep_page_asks();
        assert_eq!(queued(&app, tab), usize::from(stays), "moved to {to}");
        let want: Vec<(u32, Answer)> = if stays { vec![] } else { vec![(1, Answer::Cancel)] };
        assert_eq!(answers(&mut peer), want, "moved to {to}");
    }
}

#[test]
fn ask_arrived_refuses_front_only_on_hidden_tab() {
    use crate::page_asks::passkey::tests::{create_ask, raise_passkey};
    use crate::store::testutil::temp_dir;
    use manifold_view_protocol::Uv;
    let (mut app, jar, _tab, _peer) = crate::session_sync::tests::passkey_app(&temp_dir("front-only-hidden"));
    let (other, mut peer) = live_tab(&mut app, ViewKind::Webview2, "https://a.test/");
    crate::session_sync::tests::bind_jar(&mut app, other, jar);
    assert!(!app.tab_in_front(other));
    raise_passkey(&mut app, other, 4, create_ask(b"u", "alice", &[], Uv::Discouraged));
    assert_eq!(answers(&mut peer), [(4, Answer::Cancel)]);
    assert_eq!(queued(&app, other), 0);
}

#[test]
fn ask_arrived_queues_dialog_on_hidden_tab() {
    let (mut app, _a, _pa, b, mut pb) = rig();
    assert!(!app.tab_in_front(b));
    raise(&mut app, b, 1, Ask::Dialog { message: "m".into(), kind: DialogKind::Alert, origin: None });
    assert_eq!(queued(&app, b), 1);
    assert!(answers(&mut pb).is_empty());
}

#[test]
fn same_origin_rules() {
    assert!(same_origin("http://127.0.0.1:8080/a", "http://127.0.0.1:8080/b"));
    assert!(!same_origin("https://a.test", "http://a.test"));
    assert!(same_origin("about:blank", "about:blank"));
    assert!(!same_origin("file:///a", "file:///b"));
}

#[test]
fn capture_and_refused_messages() {
    let (mut app, a, _pa, _b, _pb) = rig();
    app.handle_view_message(a, ViewToHost::Capture { video: true, audio: false });
    let capture = app.nodes.get(&a).and_then(|n| n.as_tab()).unwrap().capture;
    assert_eq!((capture.video, capture.audio), (true, false));
    app.handle_view_message(a, ViewToHost::Refused(manifold_view_protocol::Refusal::Picker));
    app.handle_view_message(a, ViewToHost::Refused(manifold_view_protocol::Refusal::ScreenShare));
    let toasts: Vec<_> = app.toasts.save_toast_queue.iter().cloned().collect();
    assert!(toasts.contains(&"This kind of file picker isn't supported in this engine yet".to_owned()), "{toasts:?}");
    assert!(toasts.contains(&"Screen sharing isn't supported yet".to_owned()), "{toasts:?}");
}
