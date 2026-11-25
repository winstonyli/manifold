use super::calls::{plan_calls, Call, PARK};
use super::watchdog::{probed, Silence};
use super::*;
use crate::process_manager::view_io::UNRESPONSIVE_AFTER;
use crate::process_manager::{FirstFrame, ViewKind};
use crate::session_sync::tests::{live_tab, Peer};
use manifold_view_protocol::host_env::HOST_WINDOW_CLASS;
use std::time::Duration;

const HOST: u64 = 0x77;

#[test]
fn headless_owns_nothing_but_keeps_the_handle() {
    let host = NativeHost { app_hwnd: Some(0x1234), ..Default::default() };
    assert_eq!(host.owner_hwnd(false), Some(0x1234));
    assert_eq!(host.owner_hwnd(true), None);
    assert_eq!(host.app_hwnd, Some(0x1234));
    assert_eq!(NativeHost::default().owner_hwnd(false), None);
}

#[test]
fn app_key_replays_into_the_next_frame() {
    use manifold_view_protocol::{modifiers::CONTROL, KeyCode};
    let mut app = App::default();
    let ctx = app.egui_ctx.clone();
    let event = app_key_event(KeyCode::KeyK, CONTROL, true, false).expect("K is a key");
    app.page_input.native.app_keys.push(event);
    let mut raw = egui::RawInput::default();
    assert!(app.page_input.native.last_replayed.is_none());
    app.page_input.native.drain_app_keys(&mut raw);
    assert!(app.page_input.native.app_keys.is_empty());
    assert!(app.page_input.native.last_replayed.is_some(), "replay, not receipt, stamps the time");
    assert!(app.menus.omni_popup.open.is_none());
    let mut output = ctx.run_ui(raw, |ui| app.handle_global_shortcuts(ui));
    output.textures_delta.clear();
    assert!(app.menus.omni_popup.open.is_some(), "Ctrl+K opened the quick switcher");
    // An empty drain stamps nothing and adds nothing.
    let before = app.page_input.native.last_replayed;
    let mut raw = egui::RawInput::default();
    app.page_input.native.drain_app_keys(&mut raw);
    assert!(raw.events.is_empty() && app.page_input.native.last_replayed == before);
}

#[test]
fn a_modifier_key_is_no_app_key() {
    use manifold_view_protocol::KeyCode;
    assert!(app_key_event(KeyCode::ControlLeft, 0, true, false).is_none());
    let released = app_key_event(KeyCode::KeyK, 0, false, true).expect("key");
    assert!(matches!(released, egui::Event::Key { pressed: false, repeat: true, .. }));
}

/// An app that lifts: a focused, framed WebView2 tab whose host has reported its window, in Tab view with no split.
fn lifted_app() -> (App, NodeId, Peer) {
    let mut app = App::default();
    let (id, peer) = live_tab(&mut app, ViewKind::Webview2, "https://a/");
    app.focused = Some(id);
    let tab = app.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).unwrap();
    tab.tab.first_frame = FirstFrame::Framed;
    tab.tab.hwnd = Some(HOST);
    (app, id, peer)
}

fn lift_of(app: &App) -> Option<Lift> {
    lift(app, &app.egui_ctx)
}

#[test]
fn lift_requires_every_condition() {
    let (app, ..) = lifted_app();
    let lifted = lift_of(&app).expect("every condition holds");
    assert_eq!(lifted.hwnd, HOST);
    assert!(lifted.holes_px.is_empty());

    let (mut a, ..) = lifted_app();
    a.focused = None;
    assert!(lift_of(&a).is_none(), "no focused tab");
    let (mut a, id, ..) = lifted_app();
    a.split_tab = Some(id);
    assert!(lift_of(&a).is_none(), "split open");
    let (mut a, id, ..) = lifted_app();
    a.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).unwrap().tab.first_frame = FirstFrame::Waiting;
    assert!(lift_of(&a).is_none(), "waiting for the first frame");
    let (mut a, ..) = lifted_app();
    a.page_input.native.app_active = false;
    assert!(lift_of(&a).is_none(), "app inactive");
    let (mut a, ..) = lifted_app();
    a.headless = true;
    assert!(lift_of(&a).is_none(), "headless");
    let (mut a, id, ..) = lifted_app();
    a.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).unwrap().tab.hwnd = None;
    assert!(lift_of(&a).is_none(), "no hwnd");
}

#[test]
fn lifted_rect_is_the_single_pane_quad() {
    let (app, id, _peer) = lifted_app();
    let ppp = app.ppp() as f32;
    let (quad, _, quad_id) = app.content_panes_points(ppp).remove(0);
    assert_eq!(quad_id, id);
    let lifted = lift_of(&app).unwrap();
    assert_eq!(lifted.origin_client_px, ((quad.min.x * ppp).round() as i32, (quad.min.y * ppp).round() as i32));
    assert_eq!(lifted.size_px, ((quad.width() * ppp).round() as u32, (quad.height() * ppp).round() as u32));
    assert_eq!(lifted.origin_client_px.1 as u32, app.chrome_height_px());
    assert_eq!(lifted.size_px, app.content_size_px());
}

/// Runs one egui frame with an area per `(name, order, pos)` (points) and returns their rects.
fn areas(ctx: &egui::Context, specs: &[(&str, egui::Order, [f32; 2])]) -> Vec<egui::Rect> {
    let mut rects = Vec::new();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        for &(name, order, pos) in specs {
            let shown = egui::Area::new(egui::Id::new(name)).order(order).fixed_pos(pos).show(ui.ctx(), |ui| {
                ui.label("popup");
            });
            rects.push(shown.response.rect);
        }
    });
    output.textures_delta.clear();
    rects
}

#[test]
fn holes_cover_a_popup_with_its_shadow_and_skip_background_layers() {
    let ctx = egui::Context::default();
    let ppp = 1.5;
    let pane = RectPx { x: 0, y: 150, w: 800, h: 500 };
    let rects = areas(
        &ctx,
        &[
            ("above_the_pane", egui::Order::Foreground, [10.0, 10.0]),
            ("in_the_pane", egui::Order::Foreground, [100.0, 200.0]),
            ("background_in_the_pane", egui::Order::Background, [300.0, 150.0]),
        ],
    );
    let rect = rects[1];
    let found = holes(&ctx, pane, ppp);
    assert_eq!(found.len(), 1, "one popup meets the pane; the Background layer and the one above get none: {found:?}");
    let margin = ctx.global_style().visuals.popup_shadow.margin();
    let want = egui::Rect::from_min_max(
        egui::pos2(rect.min.x - margin.left, rect.min.y - margin.top) * ppp,
        egui::pos2(rect.max.x + margin.right, rect.max.y + margin.bottom) * ppp,
    )
    .translate(egui::vec2(-(pane.x as f32), -(pane.y as f32)));
    let h = found[0];
    let got = egui::Rect::from_min_size(egui::pos2(h.x as f32, h.y as f32), egui::vec2(h.w as f32, h.h as f32));
    assert!(got.contains_rect(want), "the hole {got:?} covers the popup and its shadow {want:?}");
    assert!(want.expand(1.0).contains_rect(got), "and by no more than a pixel of rounding");
    assert!(h.x >= 0 && h.y >= 0 && h.x + h.w <= pane.w && h.y + h.h <= pane.h, "clipped to the pane: {h:?}");
}

fn desired(hwnd: u64, origin: (i32, i32), holes: Vec<RectPx>) -> Desired {
    Desired {
        lift: Some(Lift { hwnd, origin_client_px: origin, size_px: (800, 600), holes_px: holes }),
        origin_screen_px: origin,
        host_foreground: None,
    }
}

fn parked() -> Desired {
    Desired::default()
}

const HOLE: RectPx = RectPx { x: 10, y: 20, w: 30, h: 40 };

fn region(hwnd: u64, holes: Vec<RectPx>) -> Call {
    Call::Region { hwnd, holes, size: (800, 600) }
}

#[test]
fn plan_calls_emits_only_changes() {
    let a = desired(1, (5, 6), vec![]);
    assert_eq!(
        plan_calls(&parked(), &a),
        [region(1, vec![]), Call::Move { hwnd: 1, x: 5, y: 6 }],
        "a lift: region, then move"
    );
    assert_eq!(plan_calls(&a, &a), []);
    assert_eq!(plan_calls(&a, &desired(1, (7, 6), vec![])), [Call::Move { hwnd: 1, x: 7, y: 6 }]);
    let holed = desired(1, (5, 6), vec![HOLE]);
    assert_eq!(plan_calls(&a, &holed), [region(1, vec![HOLE])]);
    assert_eq!(plan_calls(&holed, &a), [region(1, vec![])], "no holes: a null region");
    let mut bigger = a.clone();
    bigger.lift.as_mut().unwrap().size_px = (900, 600);
    assert_eq!(plan_calls(&a, &bigger), [Call::Region { hwnd: 1, holes: vec![], size: (900, 600) }]);
    // Lifted with holes, parked, lifted with none: the region goes out again.
    assert_eq!(plan_calls(&holed, &parked()), [Call::Move { hwnd: 1, x: PARK, y: PARK }]);
    assert_eq!(plan_calls(&parked(), &a), [region(1, vec![]), Call::Move { hwnd: 1, x: 5, y: 6 }]);
    assert_eq!(plan_calls(&parked(), &parked()), []);
}

#[test]
fn switching_tabs_parks_the_old_host_first() {
    let calls = plan_calls(&desired(1, (5, 6), vec![HOLE]), &desired(2, (5, 6), vec![HOLE]));
    assert_eq!(
        calls,
        [Call::Move { hwnd: 1, x: PARK, y: PARK }, region(2, vec![HOLE]), Call::Move { hwnd: 2, x: 5, y: 6 }]
    );
}

#[test]
fn foreground_is_requested_on_every_post_while_wanted() {
    let mut a = desired(1, (5, 6), vec![]);
    a.host_foreground = Some(1);
    assert_eq!(plan_calls(&a, &a), [Call::Foreground { hwnd: 1 }], "a level, repeated on an unchanged post");
    assert_eq!(plan_calls(&parked(), &a).last(), Some(&Call::Foreground { hwnd: 1 }), "after the placement");
    a.host_foreground = None;
    assert_eq!(plan_calls(&a, &a), []);
}

#[test]
fn foreground_call_needs_the_app_in_front() {
    assert!(calls::may_hand_over(0xA, 0xA), "the app, or a host it owns, is in front");
    assert!(!calls::may_hand_over(0xB, 0xA), "another application is");
    assert!(!calls::may_hand_over(0, 0xA), "no window is");
}

#[test]
fn a_host_silent_for_unresponsive_after_is_killed() {
    let t0 = Instant::now();
    let mut silence = Silence::default();
    assert!(!silence.observe(5, false, t0));
    assert!(!silence.observe(5, false, t0 + UNRESPONSIVE_AFTER - Duration::from_millis(1)));
    assert!(silence.observe(5, false, t0 + UNRESPONSIVE_AFTER));
}

#[test]
fn an_answer_resets_the_silence() {
    let t0 = Instant::now();
    let mut silence = Silence::default();
    assert!(!silence.observe(5, false, t0));
    assert!(!silence.observe(5, true, t0 + UNRESPONSIVE_AFTER));
    assert!(!silence.observe(5, false, t0 + UNRESPONSIVE_AFTER + Duration::from_millis(1)), "counts from the new miss");
}

#[test]
fn gone_windows_are_forgotten() {
    let t0 = Instant::now();
    let mut silence = Silence::default();
    silence.observe(5, false, t0);
    silence.observe(6, false, t0);
    silence.retain(&[6]);
    assert!(!silence.observe(5, false, t0 + UNRESPONSIVE_AFTER), "a recycled handle starts afresh");
    assert!(silence.observe(6, false, t0 + UNRESPONSIVE_AFTER), "a live one keeps its time");
}

#[test]
fn only_other_processes_host_windows_are_probed() {
    assert!(probed(0xA, 0xA, HOST_WINDOW_CLASS, 200, 100));
    assert!(!probed(0xA, 0xA, HOST_WINDOW_CLASS, 100, 100), "our own process");
    assert!(!probed(0xB, 0xA, HOST_WINDOW_CLASS, 200, 100), "owned by another window");
    assert!(!probed(0xA, 0xA, "Chrome_WidgetWin_1", 200, 100), "another class");
}

#[test]
fn a_zero_content_size_lift_shows_nothing() {
    let zero = Lift { hwnd: 1, origin_client_px: (0, 0), size_px: (0, 0), holes_px: vec![] };
    let next = Desired { lift: Some(zero), origin_screen_px: (0, 0), host_foreground: None };
    let calls = plan_calls(&parked(), &next);
    assert_eq!(calls, [Call::Region { hwnd: 1, holes: vec![], size: (0, 0) }, Call::Move { hwnd: 1, x: 0, y: 0 }]);
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_SHOWWINDOW};
        assert_ne!(calls::MOVE_FLAGS & SWP_NOACTIVATE, 0);
        assert_eq!(calls::MOVE_FLAGS & SWP_SHOWWINDOW, 0);
    }
}

#[test]
fn place_native_posts_the_lift_and_without_a_window_keeps_client_coordinates() {
    let (mut app, ..) = lifted_app();
    assert!(app.page_input.native.last_desired().is_none());
    app.place_native();
    let d = app.page_input.native.last_desired().expect("posted");
    let lifted = d.lift.as_ref().expect("lifted");
    assert_eq!(d.origin_screen_px, lifted.origin_client_px, "no window: no ClientToScreen");
    app.page_input.native.app_active = false;
    app.place_native();
    assert!(app.page_input.native.last_desired().unwrap().lift.is_none(), "an inactive app parks");
}

#[test]
fn the_mailbox_acts_on_the_newest_post_and_ends_when_dropped() {
    use std::sync::mpsc::{channel, RecvTimeoutError};
    let wait = Duration::from_secs(10);
    let (calls_tx, calls) = channel();
    let (gate_tx, gate) = channel::<()>();
    let mut first = true;
    let (mailbox, thread) = calls::Mailbox::start_with(move |call| {
        calls_tx.send(call.clone()).unwrap();
        if std::mem::take(&mut first) {
            gate.recv_timeout(Duration::from_secs(10)).unwrap();
        }
    });
    let thread = thread.expect("the thread started");
    mailbox.post(desired(1, (5, 6), vec![]));
    // The thread is inside its first call; these two arrive before it can take either, and the second replaces the first.
    assert_eq!(calls.recv_timeout(wait).unwrap(), region(1, vec![]));
    mailbox.post(desired(2, (5, 6), vec![]));
    mailbox.post(desired(3, (5, 6), vec![]));
    gate_tx.send(()).unwrap();
    let mut seen = vec![];
    while seen.last() != Some(&Call::Move { hwnd: 3, x: 5, y: 6 }) {
        seen.push(calls.recv_timeout(wait).expect("the newest post is acted on"));
    }
    assert!(seen.iter().all(|c| !matches!(c, Call::Move { hwnd: 2, .. } | Call::Region { hwnd: 2, .. })), "{seen:?}");
    // Dropping the mailbox ends the thread.
    drop(mailbox);
    let (done_tx, done) = channel();
    std::thread::spawn(move || done_tx.send(thread.join().is_ok()));
    assert_eq!(done.recv_timeout(wait), Ok(true), "the thread ended");
    assert_eq!(calls.recv_timeout(Duration::from_millis(1)), Err(RecvTimeoutError::Disconnected));
}

#[test]
fn no_thread_starts_without_an_app_window() {
    let mut host = NativeHost::default();
    host.post(desired(1, (5, 6), vec![]));
    assert!(host.mailbox.is_none(), "no app_hwnd: no thread");
    assert_eq!(host.last_desired(), Some(&desired(1, (5, 6), vec![])));
}

const APP: u64 = 0x10;
const OTHER: u64 = 0x999;

/// A press on the page left on the app, as `on_window_focus(false)` clears it: the probe for "it ran".
fn arm_focus_probe(app: &mut App, id: NodeId) {
    app.link.line_press = Some((id, egui::Rect::NOTHING));
}

fn focus_probe_ran(app: &App) -> bool {
    app.link.line_press.is_none()
}

#[test]
fn foreground_edge_names_only_changes() {
    assert_eq!(foreground_edge(APP, &[HOST], true, OTHER), Some(false));
    assert_eq!(foreground_edge(APP, &[HOST], false, APP), Some(true));
    assert_eq!(foreground_edge(APP, &[HOST], false, HOST), Some(true));
    assert_eq!(foreground_edge(APP, &[HOST], true, HOST), None, "a page click hands to the host: no edge");
    assert_eq!(foreground_edge(APP, &[HOST], true, APP), None);
    assert_eq!(foreground_edge(APP, &[HOST], false, OTHER), None);
    assert_eq!(foreground_edge(APP, &[HOST], false, 0), None);
}

#[test]
fn another_app_in_front_parks_once() {
    let (mut app, id, _peer) = lifted_app();
    app.place_native();
    assert!(app.page_input.native.last_desired().unwrap().lift.is_some(), "lifted before");
    app.page_input.native.app_hwnd = Some(APP);
    arm_focus_probe(&mut app, id);
    app.note_foreground(OTHER);
    assert!(!app.page_input.native.app_active);
    assert!(app.page_input.native.last_desired().unwrap().lift.is_none(), "parked");
    assert!(focus_probe_ran(&app));
    arm_focus_probe(&mut app, id);
    app.note_foreground(OTHER);
    assert!(!focus_probe_ran(&app), "a second report runs on_window_focus no more");
}

#[test]
fn page_click_hands_to_own_host_without_an_edge() {
    let (mut app, id, _peer) = lifted_app();
    app.focused = None; // nothing lifts, so no window-call thread starts on the made-up handle
    app.page_input.native.app_hwnd = Some(APP);
    arm_focus_probe(&mut app, id);
    app.note_foreground(HOST);
    assert!(app.page_input.native.app_active);
    assert_eq!(app.page_input.native.last_foreground, HOST);
    assert!(!focus_probe_ran(&app), "a page click cancels nothing");
}

#[test]
fn missed_event_heals_on_the_next_read() {
    let (mut app, id, _peer) = lifted_app();
    app.focused = None;
    app.page_input.native.app_hwnd = Some(APP);
    arm_focus_probe(&mut app, id);
    app.note_foreground(OTHER);
    assert_eq!(app.page_input.native.last_foreground, OTHER);
    assert!(!app.page_input.native.app_active && focus_probe_ran(&app));
    app.note_foreground(APP);
    assert!(app.page_input.native.app_active, "the app is back in front");
}

#[test]
fn foreground_on_an_unknown_window_is_app_lost() {
    let (mut app, ..) = lifted_app();
    app.focused = None;
    app.page_input.native.app_hwnd = Some(APP);
    app.note_foreground(HOST + 1);
    assert!(!app.page_input.native.app_active, "a window that is neither the app nor a known host");
}

#[test]
fn null_foreground_is_ignored() {
    let (mut app, ..) = lifted_app();
    app.focused = None;
    app.page_input.native.app_hwnd = Some(APP);
    app.note_foreground(OTHER);
    assert!(!app.page_input.native.app_active);
    app.note_foreground(0);
    assert!(!app.page_input.native.app_active, "a null foreground does not bring the app back");
    assert_eq!(app.page_input.native.last_foreground, OTHER);
}

#[test]
fn caption_stays_active_while_app_active() {
    assert!(nc_active(false, true));
    assert!(!nc_active(false, false));
    assert!(nc_active(true, false));
    assert!(nc_active(true, true));
}

#[test]
fn headless_takes_app_active_from_focused() {
    let (mut app, id, _peer) = lifted_app();
    app.headless = true;
    app.page_input.native.app_hwnd = Some(APP);
    arm_focus_probe(&mut app, id);
    app.on_focused(false);
    assert!(!app.page_input.native.app_active);
    assert!(focus_probe_ran(&app));
    app.note_foreground(APP);
    assert!(!app.page_input.native.app_active, "note_foreground changes nothing headless");
    app.on_focused(true);
    assert!(app.page_input.native.app_active);
}

#[test]
fn only_gaining_the_foreground_wakes_the_loop() {
    let (mut app, ..) = lifted_app();
    app.focused = None;
    app.page_input.native.app_hwnd = Some(APP);
    app.pacing.last_activity = Instant::now() - Duration::from_secs(3600);
    app.note_foreground(OTHER);
    assert!(stale(&app), "losing the foreground is no activity");
    app.note_foreground(OTHER + 1);
    assert!(stale(&app), "another app to another app: no edge, no activity");
    app.note_foreground(APP);
    assert!(!stale(&app), "gaining the foreground wakes the loop");
}

/// Whether `last_activity` is still the hour-old stamp the test set.
fn stale(app: &App) -> bool {
    app.pacing.last_activity.elapsed() > Duration::from_secs(60)
}
