use super::calls::{plan_calls, Call, PARK};
use super::keyboard::{
    handover, keyboard_owner, modifier_bits, modifiers_for, reconcile_modifier_keys, shell_keys_held,
};
#[cfg(windows)]
use super::watchdog::Raised;
use super::watchdog::{probed, Silence, TICK};
use super::*;
use crate::process_manager::view_io::UNRESPONSIVE_AFTER;
use crate::process_manager::{FirstFrame, ViewKind};
use crate::session_sync::tests::{live_tab, Peer};
use manifold_view_protocol::host_env::HOST_WINDOW_CLASS;
use std::time::{Duration, Instant};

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
    app.page_input.native.drain_app_keys(&mut raw);
    assert!(app.page_input.native.app_keys.is_empty());
    assert!(app.menus.omni_popup.open.is_none());
    let mut output = ctx.run_ui(raw, |ui| app.handle_global_shortcuts(ui));
    output.textures_delta.clear();
    assert!(app.menus.omni_popup.open.is_some(), "Ctrl+K opened the quick switcher");
    // An empty drain adds nothing.
    let mut raw = egui::RawInput::default();
    app.page_input.native.drain_app_keys(&mut raw);
    assert!(raw.events.is_empty());
}

#[test]
fn a_modifier_key_is_no_app_key() {
    use manifold_view_protocol::KeyCode;
    assert!(app_key_event(KeyCode::ControlLeft, 0, true, false).is_none());
    let released = app_key_event(KeyCode::KeyK, 0, false, true).expect("key");
    assert!(matches!(released, egui::Event::Key { pressed: false, repeat: true, .. }));
}

/// An app that lifts: a focused, framed WebView2 tab whose host has reported its window, alone in Tab view.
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
    assert_eq!(lifted.origin_client_px.1, app.body_px().y);
}

#[test]
fn the_focused_pane_is_lifted_at_its_own_rectangle() {
    let (mut app, id, _peer) = lifted_app();
    let (beside, _peer_b) = live_tab(&mut app, ViewKind::Cef, "https://b/");
    app.layouts.place(beside, crate::panes::Axis::Row, id);
    let lifted = lift_of(&app).expect("a layout does not keep its focused page down");
    let pane = app.pane_px(id).unwrap();
    assert!(pane.x > 500, "the right half: {pane:?}");
    assert_eq!(lifted.origin_client_px, (pane.x, pane.y));
    assert_eq!(lifted.size_px, (pane.w as u32, pane.h as u32));
}

#[test]
fn a_lifted_page_shows_only_what_it_has_painted() {
    let (mut app, id, _peer) = lifted_app();
    let pane = app.pane_px(id).unwrap();
    let (w, h) = (pane.w as u32, pane.h as u32);
    let mut size_with = |painted| {
        app.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).unwrap().tab.painted = Some(painted);
        lift_of(&app).unwrap().size_px
    };
    assert_eq!(size_with((w - 8, h)), (w - 8, h), "the pane grew in width: its new edge is not painted yet");
    assert_eq!(size_with((w, h - 4)), (w, h - 4), "in height");
    assert_eq!(size_with((w + 20, h - 4)), (w, h - 4), "it shrank in width: never past the pane");
}

/// A window with no region shows an edge the page has not painted, from the moment its host grows it, so a clip with
/// no holes is a region too.
#[cfg(windows)]
#[test]
fn a_clip_with_no_holes_is_the_painted_size() {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::GetWindowRgnBox;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};
    let class: Vec<u16> = "STATIC".encode_utf16().chain([0]).collect();
    let mut clip = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: a hidden window this test owns, a NUL-terminated class name and a local RECT.
    unsafe {
        let none = std::ptr::null_mut();
        let hwnd = CreateWindowExW(0, class.as_ptr(), std::ptr::null(), WS_POPUP, 0, 0, 90, 60, none, none, none, none);
        assert!(!hwnd.is_null());
        assert!(calls::run(0, &Call::Region { hwnd: hwnd as u64, holes: vec![], size: (82, 56) }));
        GetWindowRgnBox(hwnd, &mut clip);
        DestroyWindow(hwnd);
    }
    assert_eq!([clip.left, clip.top, clip.right, clip.bottom], [0, 0, 82, 56]);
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
    assert_eq!(plan_calls(&holed, &a), [region(1, vec![])], "no holes: the painted size alone");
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
fn ours_is_what_the_app_owns() {
    assert!(active::app_owns(0xA, 0xA), "the app, or a window it owns, is in front");
    assert!(!active::app_owns(0xB, 0xA), "another application is");
    assert!(!active::app_owns(0, 0xA), "no window is");
}

#[test]
fn a_host_silent_for_unresponsive_after_is_killed() {
    let t0 = Instant::now();
    let mut silence = Silence::default();
    assert!(!miss_until(&mut silence, t0, UNRESPONSIVE_AFTER - TICK));
    assert!(silence.observe(5, false, t0 + UNRESPONSIVE_AFTER, || ()));
}

/// Misses a probe of window 5 every `TICK` from `t0` to `t0 + span`: whether one of them was the end of it.
fn miss_until(silence: &mut Silence<()>, t0: Instant, span: Duration) -> bool {
    (0..=span.as_millis() / TICK.as_millis()).any(|i| silence.observe(5, false, t0 + TICK * i as u32, || ()))
}

/// The watchdog may get no CPU either, and a laptop sleeps: a host is not silent while nobody asks.
#[test]
fn time_without_probes_is_not_silence() {
    let t0 = Instant::now();
    let mut silence = Silence::default();
    assert!(!silence.observe(5, false, t0, || ()));
    assert!(!silence.observe(5, false, t0 + UNRESPONSIVE_AFTER * 10, || ()), "one late miss");
    assert!(miss_until(&mut silence, t0 + UNRESPONSIVE_AFTER * 10, UNRESPONSIVE_AFTER), "it still counts from there");
}

#[test]
fn an_answer_resets_the_silence() {
    let t0 = Instant::now();
    let mut silence = Silence::default();
    assert!(!silence.observe(5, false, t0, || ()));
    assert!(!silence.observe(5, true, t0 + UNRESPONSIVE_AFTER, || ()));
    let missed_again = t0 + UNRESPONSIVE_AFTER + Duration::from_millis(1);
    assert!(!silence.observe(5, false, missed_again, || ()), "counts from the new miss");
}

#[test]
fn a_host_is_raised_once_for_as_long_as_it_is_silent() {
    let (t0, raised, raises) = (Instant::now(), std::rc::Rc::new(()), std::cell::Cell::new(0));
    let raise = || {
        raises.set(raises.get() + 1);
        raised.clone()
    };
    let seen = || (raises.get(), std::rc::Rc::strong_count(&raised) - 1);
    let mut silence = Silence::default();
    silence.observe(5, true, t0, raise);
    assert_eq!(seen(), (0, 0), "one that answers is left alone");
    silence.observe(5, false, t0, raise);
    silence.observe(5, false, t0 + Duration::from_millis(1), raise);
    assert_eq!(seen(), (1, 1), "the first miss raises it");
    silence.observe(5, true, t0 + Duration::from_millis(2), raise);
    assert_eq!(seen(), (1, 0), "an answer ends that");
    assert!((0..100).any(|i| silence.observe(5, false, t0 + TICK * i, raise)));
    assert_eq!(seen(), (2, 0), "so does the kill");
    silence.observe(5, false, t0, raise);
    silence.retain(&[]);
    assert_eq!(seen(), (3, 0), "and the window going");
}

#[cfg(windows)]
#[test]
fn a_raised_process_gets_its_own_priority_back() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetPriorityClass, HIGH_PRIORITY_CLASS};
    // SAFETY: a query on this process.
    let class = || unsafe { GetPriorityClass(GetCurrentProcess()) };
    let before = class();
    let raised = Raised::new(std::process::id()).expect("a process may raise itself");
    assert_eq!(class(), HIGH_PRIORITY_CLASS);
    drop(raised);
    assert_eq!(class(), before);
}

#[test]
fn gone_windows_are_forgotten() {
    let t0 = Instant::now();
    let mut silence = Silence::default();
    assert!(!miss_until(&mut silence, t0, UNRESPONSIVE_AFTER - TICK));
    silence.retain(&[5]);
    assert!(silence.observe(5, false, t0 + UNRESPONSIVE_AFTER, || ()), "a live one keeps its time");
    assert!(!miss_until(&mut silence, t0, UNRESPONSIVE_AFTER - TICK));
    silence.retain(&[]);
    assert!(!silence.observe(5, false, t0 + UNRESPONSIVE_AFTER, || ()), "a recycled handle starts afresh");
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
        true
    });
    let thread = thread.expect("the thread started");
    mailbox.post(desired(1, (5, 6), vec![]));
    // The thread is inside its first call; these two arrive before it can take either, and the second replaces the
    // first.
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
fn a_failed_call_is_replanned_on_the_next_post_and_a_reached_state_is_not() {
    use std::sync::mpsc::channel;
    let wait = Duration::from_secs(10);
    let (calls_tx, calls) = channel();
    let mut moves_failing = true;
    let (mailbox, thread) = calls::Mailbox::start_with(move |call| {
        calls_tx.send(call.clone()).unwrap();
        !(matches!(call, Call::Move { .. }) && std::mem::take(&mut moves_failing))
    });
    let _thread = thread.expect("the thread started");
    let move_ = Call::Move { hwnd: 1, x: 5, y: 6 };
    let a = desired(1, (5, 6), vec![]);
    mailbox.post(a.clone());
    assert_eq!(calls.recv_timeout(wait).unwrap(), region(1, vec![]));
    assert_eq!(calls.recv_timeout(wait).unwrap(), move_, "the move that fails");
    // The same state again: `prev` stayed at the parked state, so the whole lift is re-sent.
    mailbox.post(a.clone());
    assert_eq!(calls.recv_timeout(wait).unwrap(), region(1, vec![]));
    assert_eq!(calls.recv_timeout(wait).unwrap(), move_, "re-sent, and now it succeeds");
    // Reached: the same state sends nothing but the foreground level, which is observed before each next post so
    // no post is coalesced away.
    let mut with_level = a;
    with_level.host_foreground = Some(9);
    let level = Call::Foreground { hwnd: 9 };
    mailbox.post(with_level.clone());
    assert_eq!(calls.recv_timeout(wait).unwrap(), level, "only the level, no region or move");
    mailbox.post(with_level);
    assert_eq!(calls.recv_timeout(wait).unwrap(), level, "only the level again");
    mailbox.post(desired(1, (7, 6), vec![]));
    assert_eq!(calls.recv_timeout(wait).unwrap(), Call::Move { hwnd: 1, x: 7, y: 6 }, "nothing between");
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
const APP_FG: Foreground = Foreground { hwnd: APP, root_owner: APP };

/// A foreground window the app owns (a host).
fn owned(hwnd: u64) -> Foreground {
    Foreground { hwnd, root_owner: APP }
}

/// A foreground window of another application.
fn other(hwnd: u64) -> Foreground {
    Foreground { hwnd, root_owner: hwnd }
}

/// A press on the page left on the app, as `on_window_focus(false)` clears it: the probe for "it ran".
fn arm_focus_probe(app: &mut App, id: NodeId) {
    app.link.line_press = Some((id, egui::Rect::NOTHING));
}

fn focus_probe_ran(app: &App) -> bool {
    app.link.line_press.is_none()
}

#[test]
fn foreground_edge_names_only_changes() {
    assert_eq!(foreground_edge(APP, true, other(OTHER)), Some(false));
    assert_eq!(foreground_edge(APP, false, APP_FG), Some(true));
    assert_eq!(foreground_edge(APP, false, owned(HOST)), Some(true));
    assert_eq!(foreground_edge(APP, true, owned(HOST)), None, "a page click hands to the host: no edge");
    assert_eq!(foreground_edge(APP, true, APP_FG), None);
    assert_eq!(foreground_edge(APP, false, other(OTHER)), None);
    assert_eq!(foreground_edge(APP, false, Foreground::default()), None);
    assert_eq!(foreground_edge(APP, true, Foreground { hwnd: HOST + 3, root_owner: 0 }), None, "gone before the read");
}

#[test]
fn another_app_in_front_parks_once() {
    let (mut app, id, _peer) = lifted_app();
    app.place_native();
    assert!(app.page_input.native.last_desired().unwrap().lift.is_some(), "lifted before");
    app.page_input.native.app_hwnd = Some(APP);
    arm_focus_probe(&mut app, id);
    app.note_foreground(other(OTHER));
    assert!(!app.page_input.native.app_active);
    assert!(app.page_input.native.last_desired().unwrap().lift.is_none(), "parked");
    assert!(focus_probe_ran(&app));
    arm_focus_probe(&mut app, id);
    app.note_foreground(other(OTHER));
    assert!(!focus_probe_ran(&app), "a second report runs on_window_focus no more");
}

#[test]
fn page_click_hands_to_own_host_without_an_edge() {
    let (mut app, id, _peer) = lifted_app();
    app.focused = None; // nothing lifts, so no window-call thread starts on the made-up handle
    app.page_input.native.app_hwnd = Some(APP);
    arm_focus_probe(&mut app, id);
    app.note_foreground(owned(HOST));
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
    app.note_foreground(other(OTHER));
    assert_eq!(app.page_input.native.last_foreground, OTHER);
    assert!(!app.page_input.native.app_active && focus_probe_ran(&app));
    app.note_foreground(APP_FG);
    assert!(app.page_input.native.app_active, "the app is back in front");
}

#[test]
fn foreground_on_an_unregistered_owned_window_keeps_app_active() {
    // A Ctrl+click's new tab: its host takes the foreground before its `Window` message registers it.
    let (mut app, ..) = lifted_app();
    app.focused = None;
    app.page_input.native.app_hwnd = Some(APP);
    app.note_foreground(owned(HOST + 1));
    assert!(app.page_input.native.app_active, "a window the app owns, registered or not");
    app.note_foreground(other(HOST + 2));
    assert!(!app.page_input.native.app_active, "a window another application owns");
}

#[test]
fn null_foreground_is_ignored() {
    let (mut app, ..) = lifted_app();
    app.focused = None;
    app.page_input.native.app_hwnd = Some(APP);
    app.note_foreground(other(OTHER));
    assert!(!app.page_input.native.app_active);
    app.note_foreground(Foreground::default());
    assert!(!app.page_input.native.app_active, "a null foreground does not bring the app back");
    assert_eq!(app.page_input.native.last_foreground, OTHER);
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
    app.note_foreground(APP_FG);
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
    app.note_foreground(other(OTHER));
    assert!(stale(&app), "losing the foreground is no activity");
    app.note_foreground(other(OTHER + 1));
    assert!(stale(&app), "another app to another app: no edge, no activity");
    app.note_foreground(APP_FG);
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
    app.page_input.native.mailbox = Some(calls::Mailbox::start_with(|_| true).0);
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
    assert_eq!(keyboard_owner(Some(&lifted), false), Owner::Host(HOST));
    assert_eq!(keyboard_owner(Some(&lifted), true), Owner::App, "a text field or modal wants the keys");
    assert_eq!(keyboard_owner(None, false), Owner::App, "nothing lifted");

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
fn no_handover_while_a_button_or_shell_key_is_held_or_sizing_or_inactive() {
    let host = Owner::Host(HOST);
    assert_eq!(handover(host, APP, APP, true, false, false), Some(host), "app in front, host owns: to the host");
    assert_eq!(handover(host, HOST, APP, true, false, false), None, "already there");
    assert_eq!(handover(host, HOST2, APP, true, false, false), Some(Owner::App), "another host: through the app");
    assert_eq!(handover(Owner::App, HOST, APP, true, false, false), Some(Owner::App), "a host in front, app owns");
    assert_eq!(handover(Owner::App, APP, APP, true, false, false), None);
    assert_eq!(handover(Owner::App, 0, APP, true, false, false), None, "no foreground known");
    for to in [host, Owner::App] {
        let front = if to == host { APP } else { HOST };
        assert_eq!(handover(to, front, APP, true, true, false), None, "a button, the Windows key or Alt is held");
        assert_eq!(handover(to, front, APP, true, false, true), None, "a size/move or menu loop runs");
        assert_eq!(handover(to, front, APP, false, false, false), None, "another application is in front");
    }
}

/// An unrequested host-to-app edge (a page click or shell key) moves nothing to a host; the next frame decides.
#[test]
fn an_unrequested_edge_waits_for_a_frame() {
    let (mut app, ..) = lifted_app();
    seat(&mut app);
    app.note_foreground(owned(HOST));
    app.place_native();
    assert_eq!(owner_of(&app), Owner::Host(HOST));
    app.note_foreground(APP_FG);
    assert_eq!((owner_of(&app), level(&app)), (Owner::Host(HOST), None), "the edge posts no level");
    app.place_native();
    assert_eq!(level(&app), Some(HOST), "the frame does");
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

/// The reset runs when the hand-over target changes, not on each frame a refused foreground repeats it.
#[test]
fn handover_to_host_resets_only_on_a_change_of_target() {
    use manifold_view_protocol::{modifiers::CONTROL, HostToView, InputEvent};
    let (mut app, _id, mut peer) = lifted_app();
    seat(&mut app);
    let ups =
        |sent: &[HostToView]| sent.iter().filter(|m| matches!(m, HostToView::Input(InputEvent::KeyUp { .. }))).count();
    let hold = |app: &mut App| {
        app.page_input.keys_down.insert(winit::keyboard::KeyCode::KeyA);
        app.page_input.key_modifiers = CONTROL;
    };
    hold(&mut app);
    peer.sent();
    app.apply_handover(Owner::Host(HOST));
    assert_eq!(app.page_input.key_modifiers, 0, "the first hand-over resets");
    assert_eq!(ups(&peer.sent()), 1, "and releases the held key");
    hold(&mut app);
    app.apply_handover(Owner::Host(HOST));
    assert_eq!(app.page_input.key_modifiers, CONTROL, "a repeat keeps what is held since");
    assert_eq!(ups(&peer.sent()), 0, "and releases nothing");
    app.apply_handover(Owner::App);
    app.apply_handover(Owner::Host(HOST));
    assert_eq!(app.page_input.key_modifiers, 0, "App -> Host resets again");
    assert_eq!(ups(&peer.sent()), 1, "and releases again");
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
    app.note_foreground(owned(HOST));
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
    app.note_foreground(APP_FG);
    app.place_native();
    assert_eq!(level(&app), Some(HOST2));
    app.note_foreground(owned(HOST2));
    app.place_native();
    assert_eq!(level(&app), Some(HOST2), "the request level stays while the host is wanted");

    // b -> a.
    app.focused = Some(a);
    app.place_native();
    assert_eq!((owner_of(&app), level(&app)), (Owner::Host(HOST), None));
    assert_eq!(foreground_requests(&mut pb), 1);
    app.note_foreground(APP_FG);
    app.place_native();
    assert_eq!(level(&app), Some(HOST));
    app.note_foreground(owned(HOST));

    // a -> b again.
    app.focused = Some(b);
    app.place_native();
    assert_eq!(foreground_requests(&mut pa), 1);
    app.note_foreground(APP_FG);
    app.place_native();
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
    app.note_foreground(APP_FG);
    app.place_native();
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
    app.note_foreground(owned(HOST));
    assert_eq!(foreground_requests(&mut pa), 1);
    app.note_foreground(owned(HOST2)); // another host took the foreground before the app got it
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

#[test]
fn reconcile_sets_modifier_keys_to_the_physical_state() {
    // The page click's bounce left Ctrl's release with the host: the app's table says Ctrl (generic and left) is down.
    let mut state = [0u8; 256];
    state[0x11] = 0x80;
    state[0xA2] = 0x81; // down, toggled
    state[0x41] = 0x80; // a letter, not ours to touch
    assert!(reconcile_modifier_keys(&mut state, |_| false), "a stuck Ctrl is corrected");
    assert_eq!((state[0x11], state[0xA2], state[0x41]), (0, 0x01, 0x80), "down bits cleared, toggle and letter kept");
    assert!(!reconcile_modifier_keys(&mut state, |_| false), "nothing left to correct");
    // The press went to the host instead: the keyboard holds Shift, the table does not.
    assert!(reconcile_modifier_keys(&mut state, |vk| vk == 0x10 || vk == 0xA0));
    assert_eq!((state[0x10], state[0xA0], state[0xA1]), (0x80, 0x80, 0));
}

#[test]
fn shell_keys_are_the_windows_keys_and_alt() {
    let held = |keys: &[u16]| shell_keys_held(|vk| keys.contains(&vk));
    for vk in [0x5B, 0x5C, 0x12] {
        assert!(held(&[vk]), "{vk:#x} blocks a hand-over");
    }
    for vk in [0x10, 0x11, 0x01, 0x41] {
        assert!(!held(&[vk]), "{vk:#x} (Shift, Ctrl, a button, a letter) is no shell key");
    }
    assert!(!held(&[]));
}

#[test]
fn the_caption_buttons_cut_no_hole_in_a_lifted_page() {
    let (mut app, ..) = lifted_app();
    let ctx = app.egui_ctx.clone();
    for _ in 0..2 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0))),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| app.build_ui(ui)).textures_delta.clear();
    }
    let lifted = lift_of(&app).expect("lifts");
    assert!(lifted.holes_px.is_empty(), "{:?}", lifted.holes_px);
}
