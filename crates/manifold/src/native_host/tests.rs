use super::calls::{plan_calls, Call, PARK};
use super::keyboard::{edge_holds, handover, keyboard_owner, modifier_bits, modifiers_for, CHORD_HOLD};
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
    // The shadow is offset, so its margin is negative on some sides (the default's top and left): the hole is the
    // popup and its shadow together, never the shadow alone.
    let margin = ctx.global_style().visuals.popup_shadow.margin();
    assert!(margin.left < 0.0 || margin.top < 0.0, "the default shadow is offset: {margin:?}");
    let shadow = egui::Rect::from_min_max(
        egui::pos2(rect.min.x - margin.left, rect.min.y - margin.top),
        egui::pos2(rect.max.x + margin.right, rect.max.y + margin.bottom),
    );
    let want = (rect.union(shadow) * ppp).translate(egui::vec2(-(pane.x as f32), -(pane.y as f32)));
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

// Keyboard owner and foreground hand-over (spec §3).

const HOST2: u64 = 0x78;

/// The app's window handle and a mailbox that makes no Win32 calls, so `place_native` runs on made-up handles.
fn seat(app: &mut App) {
    app.page_input.native.app_hwnd = Some(APP);
    app.page_input.native.mailbox = Some(calls::Mailbox::start_with(|_| {}).0);
}

fn lift_at(hwnd: u64) -> Lift {
    Lift { hwnd, origin_client_px: (0, 0), size_px: (800, 600), holes_px: vec![] }
}

fn owner_of(app: &App) -> Owner {
    app.page_input.native.owner
}

fn level(app: &App) -> Option<u64> {
    app.page_input.native.last_desired().expect("posted").host_foreground
}

fn foreground_requests(peer: &mut Peer) -> usize {
    peer.sent().iter().filter(|m| matches!(m, manifold_view_protocol::HostToView::ForegroundToApp)).count()
}

#[test]
fn owner_is_host_only_when_lifted_and_app_wants_no_keys() {
    let lifted = lift_at(HOST);
    assert_eq!(keyboard_owner(Some(&lifted), false, false), Owner::Host(HOST));
    assert_eq!(keyboard_owner(Some(&lifted), true, false), Owner::App, "a text field or modal wants the keys");
    assert_eq!(keyboard_owner(Some(&lifted), false, true), Owner::App, "a hold keeps the app");
    assert_eq!(keyboard_owner(None, false, false), Owner::App, "nothing lifted");

    let (mut app, ..) = lifted_app();
    seat(&mut app);
    app.place_native();
    assert_eq!(owner_of(&app), Owner::Host(HOST));
    app.menus.shortcuts_help_open = true;
    app.place_native();
    assert_eq!(owner_of(&app), Owner::App, "an open modal takes the keyboard");
}

#[test]
fn a_focused_button_does_not_take_the_keyboard() {
    let (mut app, ..) = lifted_app();
    seat(&mut app);
    let ctx = app.egui_ctx.clone();
    for _ in 0..2 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let button = ui.button("a button");
            if !button.has_focus() {
                button.request_focus();
            }
        });
        out.textures_delta.clear();
    }
    assert!(ctx.memory(|m| m.focused()).is_some(), "the button holds egui's focus");
    assert!(!app.app_wants_keyboard());
    app.place_native();
    assert_eq!(owner_of(&app), Owner::Host(HOST));
}

#[test]
fn open_palette_keeps_the_keyboard_with_the_app() {
    let (mut app, ..) = lifted_app();
    seat(&mut app);
    app.menus.omni_popup.open = Some(());
    assert!(!crate::shortcuts::text_field_has_keys(&app.egui_ctx) && !app.modal_open());
    assert!(app.app_wants_keyboard(), "the Ctrl+K palette is open though its field lost focus");
    app.place_native();
    assert_eq!(owner_of(&app), Owner::App);
}

#[test]
fn pending_focus_keeps_the_keyboard_with_the_app() {
    let (mut app, ..) = lifted_app();
    seat(&mut app);
    app.pending_focus = Some(crate::popups::FocusTarget::Omni(crate::omnibar::Host::Graph));
    assert!(!crate::shortcuts::text_field_has_keys(&app.egui_ctx) && !app.modal_open());
    assert!(app.app_wants_keyboard());
    app.place_native();
    assert_eq!(owner_of(&app), Owner::App);
    app.pending_focus = None;
    app.place_native();
    assert_eq!(owner_of(&app), Owner::Host(HOST));
}

#[test]
fn no_handover_while_a_button_or_windows_key_is_held_or_sizing_or_inactive() {
    let host = Owner::Host(HOST);
    assert_eq!(handover(host, APP, APP, true, false, false), Some(host), "app in front, host owns: to the host");
    assert_eq!(handover(host, HOST, APP, true, false, false), None, "already there");
    assert_eq!(handover(host, HOST2, APP, true, false, false), Some(Owner::App), "another host: through the app");
    assert_eq!(handover(Owner::App, HOST, APP, true, false, false), Some(Owner::App), "a host in front, app owns");
    assert_eq!(handover(Owner::App, APP, APP, true, false, false), None);
    assert_eq!(handover(Owner::App, 0, APP, true, false, false), None, "no foreground known");
    for to in [host, Owner::App] {
        let front = if to == host { APP } else { HOST };
        assert_eq!(handover(to, front, APP, true, true, false), None, "a button or the Windows key is held");
        assert_eq!(handover(to, front, APP, true, false, true), None, "a size/move or menu loop runs");
        assert_eq!(handover(to, front, APP, false, false, false), None, "another application is in front");
    }
}

/// A host foreground, then the app takes it back unasked, as a chord does; `key_before_edge` orders the chord's
/// `AppKey` against the foreground edge.
fn chord_edge(key_before_edge: bool) {
    use manifold_view_protocol::{modifiers::CONTROL, KeyCode};
    let (mut app, ..) = lifted_app();
    seat(&mut app);
    app.note_foreground(HOST);
    assert_eq!(owner_of(&app), Owner::Host(HOST));
    assert_eq!(level(&app), None, "the host already holds the foreground");
    let key = app_key_event(KeyCode::KeyK, CONTROL, true, false).unwrap();
    if key_before_edge {
        app.page_input.native.app_keys.push(key.clone());
    }
    app.note_foreground(APP);
    assert!(app.page_input.native.hold.is_some(), "an unrequested edge holds");
    assert_eq!((owner_of(&app), level(&app)), (Owner::App, None));
    if !key_before_edge {
        app.page_input.native.app_keys.push(key);
    }
    app.place_native();
    assert_eq!((owner_of(&app), level(&app)), (Owner::App, None), "the chord has not replayed");
    app.page_input.native.drain_app_keys(&mut egui::RawInput::default());
    assert!(app.page_input.native.hold.is_none(), "the replaying frame clears the hold");
    app.place_native();
    assert_eq!((owner_of(&app), level(&app)), (Owner::Host(HOST), Some(HOST)), "then the host gets it back");
}

#[test]
fn unrequested_edge_holds_the_app_until_the_chord_replays() {
    chord_edge(true);
    chord_edge(false);
}

#[test]
fn edge_holds_only_for_an_unrequested_buttonless_edge() {
    assert!(edge_holds(false, false, false));
    assert!(!edge_holds(true, false, false), "the app asked for it");
    assert!(!edge_holds(false, true, false), "a chord replayed just now");
    assert!(!edge_holds(false, false, true), "a page click activates the app natively");
}

#[test]
fn hold_expires_after_250_ms() {
    let mut native = NativeHost::default();
    let t = Instant::now();
    assert!(!native.holding(t));
    native.hold = Some(t);
    assert!(native.holding(t + CHORD_HOLD - Duration::from_millis(1)));
    assert!(!native.holding(t + CHORD_HOLD));
    assert_eq!(CHORD_HOLD, Duration::from_millis(250));
}

#[test]
fn handover_to_host_releases_keys_down() {
    use manifold_view_protocol::{modifiers::CONTROL, HostToView, InputEvent};
    let (mut app, _id, mut peer) = lifted_app();
    seat(&mut app);
    app.page_input.keys_down.insert(winit::keyboard::KeyCode::KeyA);
    app.page_input.key_modifiers = CONTROL;
    peer.sent();
    app.apply_handover(Owner::Host(HOST));
    let ups =
        |sent: &[HostToView]| sent.iter().filter(|m| matches!(m, HostToView::Input(InputEvent::KeyUp { .. }))).count();
    assert_eq!(ups(&peer.sent()), 1, "the page gets the key-up");
    assert!(app.page_input.keys_down.is_empty() && app.page_input.key_modifiers == 0);
    app.apply_handover(Owner::Host(HOST));
    assert_eq!(ups(&peer.sent()), 0, "idempotent");
    app.place_native();
    assert_eq!(level(&app), Some(HOST));
}

#[test]
fn page_modifiers_follow_the_owner() {
    use manifold_view_protocol::modifiers::{CONTROL, SHIFT};
    assert_eq!(modifiers_for(&Owner::Host(HOST), CONTROL, SHIFT), CONTROL, "a host owner: the keys' real state");
    assert_eq!(modifiers_for(&Owner::App, CONTROL, SHIFT), SHIFT, "the app owner: winit's");
    let mut app = App::default();
    app.page_input.key_modifiers = SHIFT;
    assert_eq!(app.page_modifiers(), SHIFT);
}

#[test]
fn rapid_ctrl_tab_hands_over_once_per_step() {
    let (mut app, a, mut pa) = lifted_app();
    seat(&mut app);
    let (b, mut pb) = live_tab(&mut app, ViewKind::Webview2, "https://b/");
    let tab = app.nodes.get_mut(&b).and_then(|n| n.as_tab_mut()).unwrap();
    tab.tab.first_frame = FirstFrame::Framed;
    tab.tab.hwnd = Some(HOST2);
    app.note_foreground(HOST);
    assert_eq!(owner_of(&app), Owner::Host(HOST));
    foreground_requests(&mut pa);
    foreground_requests(&mut pb);

    // a -> b: through the app.
    app.focused = Some(b);
    app.place_native();
    assert_eq!((owner_of(&app), level(&app)), (Owner::Host(HOST2), None));
    assert_eq!(foreground_requests(&mut pa), 1, "a is asked to give the foreground up");
    app.place_native();
    assert_eq!(foreground_requests(&mut pa), 0, "once per step");
    app.note_foreground(APP);
    assert!(app.page_input.native.hold.is_none(), "the app asked for that edge");
    assert_eq!(level(&app), Some(HOST2));
    app.note_foreground(HOST2);
    assert_eq!(level(&app), Some(HOST2), "the request level stays while the host is wanted");

    // b -> a.
    app.focused = Some(a);
    app.place_native();
    assert_eq!((owner_of(&app), level(&app)), (Owner::Host(HOST), None));
    assert_eq!(foreground_requests(&mut pb), 1);
    app.note_foreground(APP);
    assert_eq!(level(&app), Some(HOST));
    app.note_foreground(HOST);

    // a -> b again.
    app.focused = Some(b);
    app.place_native();
    assert_eq!(foreground_requests(&mut pa), 1);
    app.note_foreground(APP);
    assert_eq!(level(&app), Some(HOST2));
}

/// One egui frame carrying `events`, so `ctx.input` reads them afterwards.
fn egui_frame(app: &App, events: Vec<egui::Event>) {
    let raw = egui::RawInput { events, ..Default::default() };
    app.egui_ctx.run_ui(raw, |_| {}).textures_delta.clear();
}

fn primary(pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: egui::pos2(5.0, 5.0),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn a_held_button_gates_the_foreground_level_until_it_lifts() {
    let (mut app, ..) = lifted_app();
    seat(&mut app);
    app.note_foreground(APP);
    assert_eq!(level(&app), Some(HOST), "the app is in front and the host owns the keys: the level is up");
    egui_frame(&app, vec![egui::Event::PointerMoved(egui::pos2(5.0, 5.0)), primary(true)]);
    assert!(app.button_down());
    app.place_native();
    assert_eq!(owner_of(&app), Owner::Host(HOST), "the owner is unchanged");
    assert_eq!(level(&app), None, "a click or drag on the app must not lose the foreground to the host");
    egui_frame(&app, vec![primary(false)]);
    app.place_native();
    assert_eq!(level(&app), Some(HOST), "the level resumes when the button lifts");
}

#[test]
fn a_foreground_request_follows_the_host_in_front() {
    let (mut app, _a, mut pa) = lifted_app();
    seat(&mut app);
    let (b, mut pb) = live_tab(&mut app, ViewKind::Webview2, "https://b/");
    let tab = app.nodes.get_mut(&b).and_then(|n| n.as_tab_mut()).unwrap();
    tab.tab.hwnd = Some(HOST2);
    app.menus.shortcuts_help_open = true; // a modal: the app wants the keyboard
    app.note_foreground(HOST);
    assert_eq!(foreground_requests(&mut pa), 1);
    app.note_foreground(HOST2); // another host took the foreground before the app got it
    assert_eq!(foreground_requests(&mut pb), 1, "asked again, at the host now in front");
    app.place_native();
    assert_eq!((foreground_requests(&mut pa), foreground_requests(&mut pb)), (0, 0), "and only once");
}

#[test]
fn modifier_bits_map_virtual_keys() {
    use manifold_view_protocol::modifiers::{ALT, CONTROL, SHIFT, SUPER};
    let held = |keys: &'static [u16]| modifier_bits(move |vk| keys.contains(&vk));
    assert_eq!(held(&[]), 0);
    assert_eq!(held(&[0x10]), SHIFT);
    assert_eq!(held(&[0x11]), CONTROL);
    assert_eq!(held(&[0x12]), ALT);
    assert_eq!(held(&[0x5B]), SUPER);
    assert_eq!(held(&[0x5C]), SUPER);
    assert_eq!(held(&[0x5B, 0x5C]), SUPER);
    assert_eq!(held(&[0x10, 0x11, 0x12, 0x5C]), SHIFT | CONTROL | ALT | SUPER);
    assert_eq!(held(&[0x41]), 0, "a letter is no modifier");
}
