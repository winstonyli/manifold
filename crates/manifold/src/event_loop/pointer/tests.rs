//! The pointer rule and the press gesture (page cursor spec "The press gesture", "The rule", "Checks").
//!
//! A tab is a fake host (`live_tab`); a frame is the app's own order, `settle_press` then `sync_tab_visibility`, on
//! the output of `run_ui` over the app's own context, with a Foreground area standing in for a popup.

use super::*;
use crate::process_manager::FakePeer;
use crate::session_sync::tests::live_tab;
use manifold_view_protocol::buttons::{LEFT, RIGHT};
use std::time::{Duration, Instant};
use winit::event::ElementState::{Pressed, Released};
use winit::event::MouseButton as Win;

/// Over the content, clear of the popup.
const CONTENT: (f64, f64) = (600.0, 500.0);
/// Over the content too, far enough from `CONTENT` not to count as a repeated click.
const CONTENT_B: (f64, f64) = (700.0, 450.0);
/// In the chrome (the tab strip and the toolbar).
const CHROME: (f64, f64) = (500.0, 10.0);
/// Inside the popup, which covers 300..380 on both axes.
const POPUP: (f64, f64) = (330.0, 330.0);
/// Past the window's right edge (1024 px wide with no window).
const OUTSIDE: (f64, f64) = (1100.0, 500.0);

/// One frame, in the order `run_egui_frame` has: the UI (a popup when asked), `settle_press`, `sync_tab_visibility`.
fn frame(app: &mut App, popup: bool) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 768.0))),
        ..Default::default()
    };
    let mut output = app.egui_ctx.run_ui(input, |ui| {
        if popup {
            egui::Area::new(egui::Id::new("popup"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(300.0, 300.0))
                .show(ui.ctx(), |ui| {
                    ui.allocate_exact_size(egui::vec2(80.0, 80.0), egui::Sense::click());
                });
        }
    });
    output.textures_delta.clear();
    app.settle_press();
    app.sync_tab_visibility(false, Instant::now() + Duration::from_secs(10));
}

/// Two frames, so egui's layer rects are the ones of this UI (the hit test reads the last frame's).
fn frames(app: &mut App, popup: bool) {
    frame(app, popup);
    frame(app, popup);
}

/// A new tab that has framed already, so a background one is hidden by the first `sync_tab_visibility`.
fn framed_tab(app: &mut App) -> (NodeId, FakePeer) {
    let (id, peer) = live_tab(app, ViewKind::Servo, "https://t/");
    app.note_tab_frame(id, Instant::now());
    (id, peer)
}

/// The pointer at `at`, with no event sent anywhere.
fn place(app: &mut App, at: (f64, f64)) {
    app.page_input.cursor_pos = at;
    app.page_input.pointer_inside = true;
}

/// An app in Tab view with tab A focused and framed, and the pointer over the content.
fn rig() -> (App, NodeId, FakePeer) {
    let mut app = App::default();
    let (a, pa) = framed_tab(&mut app);
    app.focused = Some(a);
    frames(&mut app, false);
    place(&mut app, CONTENT);
    (app, a, pa)
}

/// `rig` plus a background tab B, framed and so hidden.
fn rig2() -> (App, NodeId, FakePeer, NodeId, FakePeer) {
    let mut app = App::default();
    let (a, pa) = framed_tab(&mut app);
    let (b, pb) = framed_tab(&mut app);
    app.focused = Some(a);
    frames(&mut app, false);
    place(&mut app, CONTENT);
    (app, a, pa, b, pb)
}

fn owner(app: &App) -> Option<NodeId> {
    app.point_owner().map(|(id, _)| id)
}

fn down(app: &mut App, button: Win) {
    app.on_mouse_input(Pressed, button, false);
}

fn up(app: &mut App, button: Win) {
    app.on_mouse_input(Released, button, false);
}

fn show(message: &HostToView) -> String {
    match message {
        HostToView::Input(InputEvent::MouseMove { buttons, .. }) => format!("mv{buttons}"),
        HostToView::Input(InputEvent::ReenterMove { .. }) => "re".into(),
        HostToView::Input(InputEvent::MouseDown { button, click_count, .. }) => {
            format!("down {button:?} {click_count}")
        }
        HostToView::Input(InputEvent::MouseUp { button, click_count, .. }) => format!("up {button:?} {click_count}"),
        HostToView::Input(InputEvent::PointerCancel { buttons }) => format!("cancel {buttons}"),
        HostToView::Input(InputEvent::Scroll { .. }) => "scroll".into(),
        HostToView::Input(InputEvent::KeyDown { key, .. }) => format!("kd {key:?}"),
        HostToView::Input(InputEvent::KeyUp { key, .. }) => format!("ku {key:?}"),
        HostToView::Input(InputEvent::Char { .. }) => "char".into(),
        HostToView::SetVisible(visible) => format!("vis {visible}"),
        other => format!("{other:?}"),
    }
}

/// Everything the tab was sent.
fn raw(peer: &mut FakePeer) -> Vec<String> {
    peer.sent().iter().map(show).collect()
}

/// The input the tab was sent (not its visibility, size or shutdown).
fn got(peer: &mut FakePeer) -> Vec<String> {
    raw(peer).into_iter().filter(|m| !["vis ", "Shutdown", "Resize"].iter().any(|skip| m.starts_with(skip))).collect()
}

fn s(items: &[&str]) -> Vec<String> {
    items.iter().map(|i| (*i).to_owned()).collect()
}

#[test]
fn the_rule_holds_over_content() {
    let (app, a, _pa) = rig();
    assert_eq!(owner(&app), Some(a));
}

#[test]
fn the_rule_fails_over_a_foreground_area() {
    let (mut app, a, _pa) = rig();
    frames(&mut app, true);
    place(&mut app, POPUP);
    assert_eq!(owner(&app), None);
    place(&mut app, CONTENT);
    assert_eq!(owner(&app), Some(a), "content beside the popup");
}

#[test]
fn the_rule_fails_during_a_transition() {
    let (mut app, a, _pa) = rig();
    app.transition = Some(Transition { node_id: a, kind: TransitionKind::ToGraph, start: app.egui_ctx.time() });
    assert_eq!(owner(&app), None);
}

#[test]
fn the_rule_fails_after_cursor_left() {
    let (mut app, _a, _pa) = rig();
    app.on_cursor_left();
    assert_eq!(owner(&app), None);
}

#[test]
fn the_rule_fails_after_a_captured_release_outside() {
    let (mut app, _a, _pa) = rig();
    down(&mut app, Win::Left);
    app.on_cursor_moved(OUTSIDE.0, OUTSIDE.1);
    up(&mut app, Win::Left);
    assert_eq!(app.page_input.press, None);
    assert_eq!(owner(&app), None, "the last point is outside the window");
}

#[test]
fn the_rule_fails_past_the_right_edge_without_cursor_left() {
    let (mut app, _a, _pa) = rig();
    app.on_cursor_moved(1030.0, 500.0);
    assert!(app.page_input.pointer_inside);
    assert_eq!(owner(&app), None);
}

#[test]
fn the_rule_fails_after_entered_without_a_move_then_holds_after_the_next_move() {
    let (mut app, a, _pa) = rig();
    app.on_cursor_moved(OUTSIDE.0, OUTSIDE.1);
    app.on_cursor_left();
    app.on_cursor_entered();
    assert_eq!(owner(&app), None, "the last point is still outside");
    app.on_cursor_moved(CONTENT.0, CONTENT.1);
    assert_eq!(owner(&app), Some(a));
}

#[test]
fn the_rule_fails_on_a_json_view_where_a_press_starts_an_app_gesture() {
    let mut app = App::default();
    let (a, mut pa) = framed_tab(&mut app);
    let note = app.alloc_node_id();
    app.insert_note_at(note, None);
    app.focused = Some(note);
    frames(&mut app, false);
    place(&mut app, CONTENT);
    assert_eq!(owner(&app), None);
    down(&mut app, Win::Left);
    assert_eq!(app.page_input.press, Some(Press { page: None, held: LEFT }));
    up(&mut app, Win::Left);
    assert!(app.nodes.get(&note).is_some_and(|n| n.as_tab().is_none()), "the focused note has no view to send to");
    assert_eq!(got(&mut pa), Vec::<String>::new(), "tab {a:?} was not focused");
}

#[test]
fn the_rule_fails_after_a_press_on_padding_moved_onto_and_off_the_area() {
    let (mut app, a, mut pa) = rig();
    frames(&mut app, true);
    place(&mut app, POPUP);
    down(&mut app, Win::Left);
    assert_eq!(app.page_input.press, Some(Press { page: None, held: LEFT }));
    app.on_cursor_moved(POPUP.0 + 20.0, POPUP.1 + 20.0);
    assert_eq!(owner(&app), None, "moved onto the area");
    app.on_cursor_moved(CONTENT.0, CONTENT.1);
    assert_eq!(owner(&app), None, "moved off it onto content");
    up(&mut app, Win::Left);
    assert_eq!(owner(&app), Some(a), "the gesture ended");
    assert_eq!(got(&mut pa), Vec::<String>::new(), "no page event went through to the release");
}

#[test]
fn a_page_drag_keeps_its_moves_over_a_popup_the_chrome_and_outside() {
    for (button, bit) in [(Win::Left, LEFT), (Win::Right, RIGHT)] {
        let (mut app, a, mut pa) = rig();
        frames(&mut app, true);
        down(&mut app, button);
        let chrome = f64::from(app.body_px().y);
        let mut seen = Vec::new();
        for at in [POPUP, CHROME, OUTSIDE, (-5.0, 500.0)] {
            app.on_cursor_moved(at.0, at.1);
            // Drained after each move, so the send queue cannot merge two of them.
            for message in pa.sent() {
                if let HostToView::Input(InputEvent::MouseMove { x, y, buttons, .. }) = message {
                    seen.push((x, y, buttons));
                }
            }
        }
        let want: Vec<(f64, f64, u8)> =
            [POPUP, CHROME, OUTSIDE, (-5.0, 500.0)].iter().map(|at| (at.0, at.1 - chrome, bit)).collect();
        assert_eq!(seen, want, "{button:?}: every move reached the tab with the button held");
        assert_eq!(app.page_input.press, Some(Press { page: Some(a), held: bit }));
    }
}

#[test]
fn focus_loss_cancels_once_and_the_late_release_reaches_no_tab() {
    let (mut app, _a, mut pa) = rig();
    down(&mut app, Win::Left);
    app.on_window_focus(false);
    app.on_window_focus(false);
    assert_eq!(app.page_input.press, None);
    up(&mut app, Win::Left);
    app.on_cursor_moved(CONTENT.0, CONTENT.1);
    assert_eq!(got(&mut pa), s(&["down Left 1", "cancel 1", "re"]), "one cancel; moves follow the rule again");
}

#[test]
fn a_focus_round_trip_with_no_frame_still_cancels() {
    let (mut app, _a, mut pa) = rig();
    down(&mut app, Win::Left);
    app.on_window_focus(false);
    app.on_window_focus(true);
    assert_eq!(got(&mut pa), s(&["down Left 1", "cancel 1"]));
}

#[test]
fn a_tab_switch_then_a_right_press_before_the_frame_sends_one_cancel_and_no_press() {
    let (mut app, _a, mut pa, b, mut pb) = rig2();
    down(&mut app, Win::Left);
    app.focused = Some(b);
    down(&mut app, Win::Right);
    up(&mut app, Win::Right);
    assert_eq!(got(&mut pa), s(&["down Left 1", "cancel 1"]));
    assert_eq!(got(&mut pb), Vec::<String>::new(), "B is hidden until the next frame shows it");
}

#[test]
fn the_frame_after_a_focus_change_cancels_and_the_release_reaches_neither_tab() {
    let (mut app, _a, mut pa, b, mut pb) = rig2();
    down(&mut app, Win::Left);
    app.focused = Some(b);
    frames(&mut app, false);
    up(&mut app, Win::Left);
    assert_eq!(raw(&mut pa), s(&["down Left 1", "cancel 1", "vis false"]), "the cancel, then the hide");
    assert_eq!(got(&mut pb), Vec::<String>::new());
}

#[test]
fn a_move_or_press_before_that_frame_cancels_at_the_event() {
    let (mut app, _a, mut pa, b, mut pb) = rig2();
    down(&mut app, Win::Left);
    app.focused = Some(b);
    app.on_cursor_moved(CONTENT_B.0, CONTENT_B.1);
    assert_eq!(app.page_input.press, None);
    up(&mut app, Win::Left);
    assert_eq!(got(&mut pa), s(&["down Left 1", "cancel 1"]));
    assert_eq!(got(&mut pb), Vec::<String>::new(), "B is hidden");
    // The right press instead of the move: the cancel comes at the press, which reaches neither tab.
    let (mut app, _a, mut pa, b, mut pb) = rig2();
    down(&mut app, Win::Left);
    app.focused = Some(b);
    down(&mut app, Win::Right);
    assert_eq!(app.page_input.press, Some(Press { page: None, held: RIGHT }), "an app gesture now");
    up(&mut app, Win::Right);
    up(&mut app, Win::Left);
    assert_eq!(got(&mut pa), s(&["down Left 1", "cancel 1"]));
    assert_eq!(got(&mut pb), Vec::<String>::new());
}

#[test]
fn leaving_tab_view_or_opening_an_image_mid_drag_cancels_before_the_hide() {
    for leave in [0, 1] {
        let (mut app, _a, mut pa) = rig();
        down(&mut app, Win::Left);
        let _ = raw(&mut pa);
        if leave == 0 {
            app.view_mode = ViewMode::Graph;
        } else {
            app.viewed_image = Some(crate::card_id::testutil::node(99));
        }
        frames(&mut app, false);
        assert_eq!(raw(&mut pa), s(&["cancel 1", "vis false"]), "case {leave}");
    }
}

#[test]
fn restart_swap_and_spawn_fallback_mid_drag_end_the_gesture_without_a_cancel() {
    for restart in [true, false] {
        let (mut app, a, mut pa) = rig();
        down(&mut app, Win::Left);
        let spawn =
            TabSpawn::new(a, "https://t/".into(), ViewKind::Servo, egui::Vec2::ZERO, SpawnPurpose::Respawn, 1.0);
        if restart {
            app.restart_with(a, spawn);
        } else {
            app.nodes.remove(&a);
            app.respawn_tab(spawn);
        }
        assert_eq!(app.page_input.press, None, "ended at respawn_tab (restart {restart})");
        // The spawn result lands before any frame.
        let (tab, mut new_peer) = ViewTab::fake(ViewKind::Servo);
        app.test_node(a, crate::store::model::Kind::Tab, crate::node::Runtime::Tab(Box::new(payload(tab))));
        app.note_tab_frame(a, Instant::now());
        app.on_cursor_moved(CONTENT.0, CONTENT.1);
        up(&mut app, Win::Left);
        assert_eq!(got(&mut pa), s(&["down Left 1"]), "the old host got no cancel and no release");
        assert_eq!(got(&mut new_peer), s(&["mv0"]), "the new host gets the move and no release");
    }
}

fn payload(tab: ViewTab) -> crate::node::TabPayload {
    crate::node::TabPayload {
        tab,
        url: "https://t/".into(),
        title: String::new(),
        can_go_back: false,
        can_go_forward: false,
        loading: false,
        audio_playing: false,
        capture: Default::default(),
        muted: false,
        zoom_factor: 1.0,
        swap_target: None,
        turn: crate::turn::Turn::new(false),
    }
}

#[test]
fn a_focus_change_and_the_release_in_one_batch_cancel_once() {
    let (mut app, _a, mut pa, b, mut pb) = rig2();
    down(&mut app, Win::Left);
    app.focused = Some(b);
    up(&mut app, Win::Left);
    assert_eq!(got(&mut pa), s(&["down Left 1", "cancel 1"]));
    assert_eq!(got(&mut pb), Vec::<String>::new());
}

#[test]
fn a_chord_on_content_gets_all_four_events_and_ends_at_the_last_release() {
    let (mut app, a, mut pa) = rig();
    frames(&mut app, true);
    down(&mut app, Win::Left);
    down(&mut app, Win::Right);
    place(&mut app, POPUP);
    up(&mut app, Win::Left);
    assert_eq!(app.page_input.press, Some(Press { page: Some(a), held: RIGHT }));
    place(&mut app, CHROME);
    up(&mut app, Win::Right);
    assert_eq!(app.page_input.press, None);
    assert_eq!(got(&mut pa), s(&["down Left 1", "down Right 1", "up Left 1", "up Right 1"]));
}

#[test]
fn a_right_press_over_a_popup_or_the_strip_during_a_left_drag_reaches_no_tab() {
    let (mut app, a, mut pa) = rig();
    frames(&mut app, true);
    down(&mut app, Win::Left);
    for at in [POPUP, CHROME] {
        place(&mut app, at);
        down(&mut app, Win::Right);
        up(&mut app, Win::Right);
    }
    assert_eq!(app.page_input.press, Some(Press { page: Some(a), held: LEFT }), "egui's presses join nothing");
    place(&mut app, CONTENT);
    up(&mut app, Win::Left);
    assert_eq!(got(&mut pa), s(&["down Left 1", "up Left 1"]));
}

#[test]
fn a_chord_begun_on_a_popup_reaches_no_tab() {
    let (mut app, _a, mut pa) = rig();
    frames(&mut app, true);
    place(&mut app, POPUP);
    down(&mut app, Win::Left);
    down(&mut app, Win::Right);
    place(&mut app, CONTENT);
    up(&mut app, Win::Left);
    up(&mut app, Win::Right);
    assert_eq!(app.page_input.press, None);
    assert_eq!(got(&mut pa), Vec::<String>::new());
}

#[test]
fn left_on_a_popup_then_right_on_content_reaches_no_tab() {
    let (mut app, _a, mut pa) = rig();
    frames(&mut app, true);
    place(&mut app, POPUP);
    down(&mut app, Win::Left);
    place(&mut app, CONTENT);
    down(&mut app, Win::Right);
    up(&mut app, Win::Right);
    up(&mut app, Win::Left);
    assert_eq!(app.page_input.press, None);
    assert_eq!(got(&mut pa), Vec::<String>::new());
}

#[test]
fn a_second_press_of_a_lost_button_cancels_then_presses() {
    // A page gesture: the release of the first press was lost.
    let (mut app, _a, mut pa) = rig();
    down(&mut app, Win::Left);
    place(&mut app, CONTENT_B);
    down(&mut app, Win::Left);
    assert_eq!(got(&mut pa), s(&["down Left 1", "cancel 1", "down Left 1"]));
    // An app gesture on a popup's padding: nothing to cancel, and the new press is the page's.
    let (mut app, _a, mut pa) = rig();
    frames(&mut app, true);
    place(&mut app, POPUP);
    down(&mut app, Win::Left);
    place(&mut app, CONTENT);
    down(&mut app, Win::Left);
    assert_eq!(got(&mut pa), s(&["down Left 1"]));
}

#[test]
fn a_navigation_mid_drag_sends_no_cancel_and_the_release_arrives() {
    let (mut app, a, mut pa) = rig();
    down(&mut app, Win::Left);
    let navigated = |url: &str| ViewToHost::NavigationStateChanged {
        url: url.into(),
        title: String::new(),
        can_go_back: false,
        can_go_forward: false,
        loading: false,
        user_started: Some(true),
    };
    app.handle_view_message(a, navigated("https://t/next"));
    frames(&mut app, false);
    up(&mut app, Win::Left);
    assert_eq!(got(&mut pa), s(&["down Left 1", "up Left 1"]));
}

/// Click, then press again at the same point: a double click, left held.
fn double_click_held(app: &mut App) {
    down(app, Win::Left);
    up(app, Win::Left);
    down(app, Win::Left);
}

#[test]
fn a_double_click_drag_keeps_count_two_on_its_release_and_a_chord_button_counts_one() {
    let (mut app, _a, mut pa) = rig();
    double_click_held(&mut app);
    down(&mut app, Win::Right);
    up(&mut app, Win::Right);
    up(&mut app, Win::Left);
    assert_eq!(
        got(&mut pa),
        s(&["down Left 1", "up Left 1", "down Left 2", "down Right 1", "up Right 1", "up Left 2"])
    );
    // The right release first, then the left, and a double click with a right release after it.
    let (mut app, _a, mut pa) = rig();
    double_click_held(&mut app);
    down(&mut app, Win::Right);
    up(&mut app, Win::Left);
    up(&mut app, Win::Right);
    assert_eq!(
        got(&mut pa),
        s(&["down Left 1", "up Left 1", "down Left 2", "down Right 1", "up Left 2", "up Right 1"])
    );
    // A right press over a popup during the drag leaves the left release at 2.
    let (mut app, _a, mut pa) = rig();
    frames(&mut app, true);
    double_click_held(&mut app);
    place(&mut app, POPUP);
    down(&mut app, Win::Right);
    place(&mut app, CONTENT);
    up(&mut app, Win::Left);
    assert_eq!(got(&mut pa), s(&["down Left 1", "up Left 1", "down Left 2", "up Left 2"]));
}

#[test]
fn back_with_history_keeps_the_gesture_back_to_the_trail_parent_cancels_it() {
    // A tab with its own history: Back navigates it and the gesture stays.
    let (mut app, a, mut pa) = rig();
    for url in ["https://t/one", "https://t/two"] {
        app.handle_view_message(
            a,
            ViewToHost::NavigationStateChanged {
                url: url.into(),
                title: String::new(),
                can_go_back: true,
                can_go_forward: false,
                loading: false,
                user_started: Some(true),
            },
        );
    }
    down(&mut app, Win::Left);
    app.on_mouse_input(Pressed, Win::Back, false);
    up(&mut app, Win::Left);
    assert_eq!(app.focused, Some(a));
    assert_eq!(got(&mut pa), s(&["down Left 1", "GoBack", "up Left 1"]));
    // A tab without one: Back moves focus to its parent, and the next move cancels the gesture.
    let (mut app, a, mut pa, parent, mut pp) = rig2();
    app.edit_parent(a, Some(parent));
    down(&mut app, Win::Left);
    app.on_mouse_input(Pressed, Win::Back, false);
    assert_eq!(app.focused, Some(parent));
    app.on_cursor_moved(CONTENT_B.0, CONTENT_B.1);
    up(&mut app, Win::Left);
    assert_eq!(got(&mut pa), s(&["down Left 1", "cancel 1"]));
    assert_eq!(got(&mut pp), Vec::<String>::new());
}

#[test]
fn page_chrome_page_clicks_at_one_point_count_one() {
    let (mut app, _a, mut pa) = rig();
    down(&mut app, Win::Left);
    up(&mut app, Win::Left);
    place(&mut app, CHROME);
    down(&mut app, Win::Left);
    up(&mut app, Win::Left);
    place(&mut app, CONTENT);
    down(&mut app, Win::Left);
    assert_eq!(got(&mut pa), s(&["down Left 1", "up Left 1", "down Left 1"]));
}

#[test]
fn after_a_cancel_a_move_reaches_the_tab_and_the_left_release_does_not() {
    let (mut app, _a, mut pa) = rig();
    down(&mut app, Win::Left);
    app.cancel_press();
    app.on_cursor_moved(CONTENT.0, CONTENT.1);
    up(&mut app, Win::Left);
    assert_eq!(got(&mut pa), s(&["down Left 1", "cancel 1", "re"]));
}

#[test]
fn a_release_outside_after_cursor_left_reaches_the_owner_at_the_last_point() {
    let (mut app, _a, mut pa) = rig();
    down(&mut app, Win::Left);
    app.on_cursor_moved(OUTSIDE.0, OUTSIDE.1);
    app.on_cursor_left();
    up(&mut app, Win::Left);
    let chrome = f64::from(app.body_px().y);
    let release = pa.sent().into_iter().find_map(|m| match m {
        HostToView::Input(InputEvent::MouseUp { x, y, .. }) => Some((x, y)),
        _ => None,
    });
    assert_eq!(release, Some((OUTSIDE.0, OUTSIDE.1 - chrome)));
}

#[test]
fn closing_the_tab_mid_drag_ends_the_gesture_without_a_send() {
    let (mut app, a, mut pa) = rig();
    down(&mut app, Win::Left);
    app.nodes.remove(&a);
    frames(&mut app, false);
    assert_eq!(app.page_input.press, None);
    up(&mut app, Win::Left);
    assert_eq!(got(&mut pa), s(&["down Left 1"]));
}

#[test]
fn one_cursor_moved_from_chrome_into_content_sends_one_move() {
    let (mut app, _a, mut pa) = rig();
    place(&mut app, CHROME);
    app.on_cursor_moved(CONTENT.0, CONTENT.1);
    assert_eq!(got(&mut pa), s(&["mv0"]));
}

#[test]
fn a_return_at_the_same_point_lets_a_press_and_wheel_through() {
    let (mut app, _a, mut pa) = rig();
    app.on_cursor_moved(CONTENT.0, CONTENT.1);
    app.on_cursor_left();
    app.on_cursor_entered();
    down(&mut app, Win::Left);
    app.on_wheel(winit::event::MouseScrollDelta::LineDelta(0.0, -1.0));
    assert_eq!(got(&mut pa), s(&["mv0", "down Left 1", "scroll"]));
}

#[test]
fn a_wheel_over_content_sends_one_scroll_and_no_move_over_a_popup_none_even_mid_drag() {
    let (mut app, _a, mut pa) = rig();
    frames(&mut app, true);
    let wheel = |app: &mut App| app.on_wheel(winit::event::MouseScrollDelta::LineDelta(0.0, -1.0));
    wheel(&mut app);
    place(&mut app, POPUP);
    wheel(&mut app);
    place(&mut app, CONTENT);
    down(&mut app, Win::Left);
    place(&mut app, POPUP);
    wheel(&mut app);
    assert_eq!(got(&mut pa), s(&["scroll", "down Left 1"]));
}

#[test]
fn a_right_press_on_content_reaches_the_page_and_on_a_popup_does_not() {
    let (mut app, _a, mut pa) = rig();
    frames(&mut app, true);
    // egui reports the press consumed: the old bypass was the only thing that let a right press through.
    app.on_mouse_input(Pressed, Win::Right, true);
    app.on_mouse_input(Released, Win::Right, true);
    place(&mut app, POPUP);
    app.on_mouse_input(Pressed, Win::Right, true);
    app.on_mouse_input(Released, Win::Right, true);
    assert_eq!(got(&mut pa), s(&["down Right 1", "up Right 1"]));
}

#[test]
fn a_right_press_just_after_a_popup_closes_reaches_the_page() {
    let (mut app, _a, mut pa) = rig();
    frames(&mut app, true);
    place(&mut app, POPUP);
    frames(&mut app, false);
    app.on_mouse_input(Pressed, Win::Right, true);
    assert_eq!(got(&mut pa), s(&["down Right 1"]));
}

#[test]
fn cursor_left_clears_inside_and_entered_sets_it() {
    let mut app = App::default();
    app.on_cursor_moved(10.0, 10.0);
    assert!(app.page_input.pointer_inside);
    app.on_cursor_left();
    assert!(!app.page_input.pointer_inside);
    app.on_cursor_entered();
    assert!(app.page_input.pointer_inside);
}

#[test]
fn content_ends_at_the_window_edges() {
    let (app, a, _pa) = rig();
    let over = |x, y| app.pane_at((x, y)).map(|(id, _)| id);
    assert_eq!(over(1023.0, 700.0), Some(a));
    assert_eq!(over(1024.0, 700.0), None, "the right edge");
    assert_eq!(over(-1.0, 700.0), None, "left of the window");
    assert_eq!(over(500.0, 768.0), None, "the bottom edge");
}

#[test]
fn a_background_panel_inside_content_is_not_covered_but_a_foreground_area_is() {
    let ctx = crate::theme::testutil::ctx(true);
    let centre = egui::pos2(500.0, 400.0);
    let area_at = egui::pos2(100.0, 100.0);
    let frame = || {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 768.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
            });
            egui::Area::new(egui::Id::new("cover")).order(egui::Order::Foreground).fixed_pos(area_at).show(
                ui.ctx(),
                |ui| {
                    ui.allocate_exact_size(egui::vec2(60.0, 60.0), egui::Sense::click());
                },
            );
        });
        output.textures_delta.clear();
    };
    frame();
    frame();
    assert!(crate::input::covered(&ctx, area_at + egui::vec2(30.0, 30.0)), "the foreground area's centre");
    assert!(!crate::input::covered(&ctx, centre), "bare content under a background panel");
}

/// The host raises a dialog on tab `id`; `frame` then shows it (or not, on a hidden tab).
fn ask(app: &mut App, id: NodeId) {
    let confirm = manifold_view_protocol::Ask::Dialog {
        message: "m".into(),
        kind: manifold_view_protocol::DialogKind::Confirm,
        origin: None,
    };
    app.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).unwrap().tab.receive_ask(1, confirm, "");
}

fn key(app: &mut App, code: winit::keyboard::KeyCode, state: winit::event::ElementState, to_page: bool, text: &str) {
    key_repeating(app, code, state, to_page, text, false);
}

/// `key`, with winit's `repeat` flag: the system's auto-repeat of a key held down.
fn key_repeating(
    app: &mut App,
    code: winit::keyboard::KeyCode,
    state: winit::event::ElementState,
    to_page: bool,
    text: &str,
    repeat: bool,
) {
    let text = (!text.is_empty()).then_some(text);
    app.page_key(winit::keyboard::PhysicalKey::Code(code), state, text, text, to_page, repeat);
}

#[test]
fn an_ask_takes_the_pointer_from_its_page() {
    let (mut app, a, mut pa) = rig();
    ask(&mut app, a);
    frames(&mut app, false);
    assert_eq!(owner(&app), None);
    app.on_wheel(winit::event::MouseScrollDelta::LineDelta(0.0, -1.0));
    app.on_cursor_moved(CONTENT_B.0, CONTENT_B.1);
    assert_eq!(got(&mut pa), Vec::<String>::new(), "no wheel, no move while it shows");
    app.answer_page_ask(a, manifold_view_protocol::Answer::Ok);
    let mut out = egui::PlatformOutput::default();
    app.sync_page_pointer(&mut out);
    assert_eq!(got(&mut pa).iter().filter(|m| m.starts_with("Answer")).count(), 1, "the answer");
    assert_eq!(owner(&app), Some(a));
}

#[test]
fn the_move_after_an_answer_is_the_re_entry_move() {
    let (mut app, a, mut pa) = rig();
    app.on_cursor_moved(CONTENT.0, CONTENT.1);
    let _ = got(&mut pa);
    ask(&mut app, a);
    frames(&mut app, false);
    app.on_cursor_moved(CONTENT_B.0, CONTENT_B.1);
    app.answer_page_ask(a, manifold_view_protocol::Answer::Ok);
    let _ = got(&mut pa);
    frames(&mut app, false);
    app.sync_page_pointer(&mut egui::PlatformOutput::default());
    assert!(got(&mut pa).iter().any(|m| m == "mv0" || m == "re"), "a move at the pointer");
}

#[test]
fn a_press_in_progress_ends_when_the_ask_shows() {
    let (mut app, a, mut pa) = rig();
    down(&mut app, Win::Left);
    ask(&mut app, a);
    frames(&mut app, false);
    assert_eq!(app.page_input.press, None);
    assert_eq!(got(&mut pa), s(&["down Left 1", "cancel 1"]));
    // An ask on a hidden tab leaves the focused tab's press alone.
    let (mut app, _a, mut pa, b, _pb) = rig2();
    down(&mut app, Win::Left);
    ask(&mut app, b);
    frames(&mut app, false);
    assert_eq!(app.page_input.press, Some(Press { page: Some(_a), held: LEFT }));
    assert_eq!(got(&mut pa), s(&["down Left 1"]));
}

#[test]
fn a_key_held_before_the_ask_is_released_to_the_page() {
    use winit::keyboard::KeyCode::KeyA;
    let (mut app, a, mut pa) = rig();
    key(&mut app, KeyA, Pressed, true, "a");
    ask(&mut app, a);
    frames(&mut app, false);
    key(&mut app, KeyA, Released, false, "");
    let sent = got(&mut pa);
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert!(sent[0].starts_with("kd ") && sent[1] == "char" && sent[2].starts_with("ku "), "{sent:?}");
    assert!(app.page_input.keys_down.is_empty());
}

#[test]
fn a_key_pressed_during_an_ask_never_reaches_the_page() {
    use winit::keyboard::KeyCode::KeyB;
    let (mut app, a, mut pa) = rig();
    ask(&mut app, a);
    frames(&mut app, false);
    key(&mut app, KeyB, Pressed, true, "b");
    key(&mut app, KeyB, Released, true, "");
    app.answer_page_ask(a, manifold_view_protocol::Answer::Ok);
    key(&mut app, KeyB, Released, true, "");
    assert!(got(&mut pa).iter().all(|m| m.starts_with("Answer")), "no KeyDown, Char or KeyUp");
}

#[test]
fn a_claimed_chords_release_stays_home() {
    use winit::keyboard::KeyCode::KeyW;
    let (mut app, _a, mut pa) = rig();
    app.page_input.key_modifiers = manifold_view_protocol::modifiers::CONTROL;
    key(&mut app, KeyW, Pressed, true, "w");
    app.page_input.key_modifiers = 0;
    key(&mut app, KeyW, Released, true, "");
    assert_eq!(got(&mut pa), Vec::<String>::new());
    assert!(app.page_input.keys_down.is_empty());
}

#[test]
fn a_chord_is_read_by_the_layouts_letter() {
    use winit::keyboard::KeyCode::{KeyW, KeyZ};
    let (mut app, _a, mut pa) = rig();
    app.page_input.key_modifiers = manifold_view_protocol::modifiers::CONTROL;
    // AZERTY: QWERTY's W types "z". Ctrl+it is undo, the page's; QWERTY's Z typing "w" is Ctrl+W, the app's.
    key(&mut app, KeyW, Pressed, true, "z");
    let sent = got(&mut pa);
    assert!(sent.first().is_some_and(|m| m.starts_with("kd ")), "{sent:?}");
    key(&mut app, KeyZ, Pressed, true, "w");
    assert_eq!(got(&mut pa), Vec::<String>::new());
}

#[test]
fn losing_focus_releases_held_keys_to_the_page() {
    use winit::keyboard::KeyCode::KeyA;
    let (mut app, _a, mut pa) = rig();
    key(&mut app, KeyA, Pressed, true, "");
    app.on_window_focus(false);
    assert!(app.page_input.keys_down.is_empty());
    let sent = got(&mut pa);
    assert!(sent.len() == 2 && sent[1].starts_with("ku "), "{sent:?}");
}

/// Spends tab `id`'s turn as a `print()` of its page would now.
fn spent(app: &mut App, id: NodeId) -> Option<bool> {
    let page = app.committed_url(id);
    app.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).unwrap().turn.spend(&page, Instant::now())
}

#[test]
fn a_press_and_a_fresh_key_renew_but_a_held_keys_repeats_do_not() {
    use winit::keyboard::KeyCode::KeyA;
    let (mut app, a, _pa) = rig();
    assert_eq!(spent(&mut app, a), None, "a restored tab starts without a turn");
    down(&mut app, Win::Left);
    assert_eq!(spent(&mut app, a), Some(true), "a press renews it, asked for");
    key(&mut app, KeyA, Pressed, true, "a");
    assert_eq!(spent(&mut app, a), Some(true), "a fresh key renews it");
    key(&mut app, KeyA, Pressed, true, "a");
    key(&mut app, KeyA, Pressed, true, "a");
    assert_eq!(spent(&mut app, a), None, "the repeats of a held key do not");
    key(&mut app, KeyA, Released, true, "");
    key(&mut app, KeyA, Pressed, true, "a");
    assert_eq!(spent(&mut app, a), Some(true), "pressed again, it is fresh");
}

#[test]
fn a_key_held_while_an_ask_closes_does_not_renew_when_it_repeats() {
    use winit::keyboard::KeyCode::KeyA;
    let (mut app, a, mut pa) = rig();
    ask(&mut app, a);
    frames(&mut app, false);
    key(&mut app, KeyA, Pressed, true, "a");
    app.answer_page_ask(a, manifold_view_protocol::Answer::Ok);
    let _ = got(&mut pa);
    // The key is still down: its first repeat finds the ask gone and the page not holding the key.
    key_repeating(&mut app, KeyA, Pressed, true, "a", true);
    assert!(got(&mut pa).iter().any(|m| m.starts_with("kd ")), "the page still gets the key");
    assert_eq!(spent(&mut app, a), None, "a repeat is never fresh");
    // Let go, press again: a real press renews.
    key(&mut app, KeyA, Released, true, "");
    key(&mut app, KeyA, Pressed, true, "a");
    assert_eq!(spent(&mut app, a), Some(true), "a new press renews");
}

#[test]
fn a_release_or_a_scroll_does_not_renew() {
    use winit::keyboard::KeyCode::KeyA;
    let (mut app, a, _pa) = rig();
    down(&mut app, Win::Left);
    assert_eq!(spent(&mut app, a), Some(true));
    up(&mut app, Win::Left);
    app.on_wheel(winit::event::MouseScrollDelta::LineDelta(0.0, -1.0));
    app.on_cursor_moved(CONTENT_B.0, CONTENT_B.1);
    key(&mut app, KeyA, Released, true, "");
    assert_eq!(spent(&mut app, a), None);
    // A key no page gets (the app's chord) renews nothing either.
    app.page_input.key_modifiers = manifold_view_protocol::modifiers::CONTROL;
    key(&mut app, winit::keyboard::KeyCode::KeyW, Pressed, true, "w");
    assert_eq!(spent(&mut app, a), None);
}

mod sync;

/// A layout `[a, [b, c]]` (A on the left, B over C on the right) of framed tabs, A focused, the pointer over A.
struct Panes {
    app: App,
    ids: [NodeId; 3],
    peers: [FakePeer; 3],
}

const A: usize = 0;
const B: usize = 1;
const C: usize = 2;

fn panes() -> Panes {
    let mut app = App::default();
    let mut tab = || {
        let (id, peer) = live_tab(&mut app, ViewKind::Cef, "https://t/");
        app.note_tab_frame(id, Instant::now());
        (id, peer)
    };
    let [(a, pa), (b, pb), (c, pc)] = [tab(), tab(), tab()];
    app.layouts.place(a, crate::panes::Axis::Row, b);
    app.layouts.place(b, crate::panes::Axis::Column, c);
    app.focused = Some(a);
    frames(&mut app, false);
    let mut p = Panes { app, ids: [a, b, c], peers: [pa, pb, pc] };
    p.go(A, 100);
    let _ = p.got();
    p
}

impl Panes {
    /// The window point `inset` pixels right of and below `pane`'s corner.
    fn at(&self, pane: usize, inset: i32) -> (f64, f64) {
        let r = self.app.pane_px(self.ids[pane]).unwrap();
        (f64::from(r.x + inset), f64::from(r.y + inset))
    }

    /// The pointer there, with no event.
    fn go(&mut self, pane: usize, inset: i32) {
        let at = self.at(pane, inset);
        place(&mut self.app, at);
    }

    fn sync(&mut self) {
        frames(&mut self.app, false);
        self.app.sync_page_pointer(&mut egui::PlatformOutput::default());
    }

    /// The input each page got, with its points.
    fn got(&mut self) -> [Vec<String>; 3] {
        self.peers.each_mut().map(|peer| {
            let input = |m: HostToView| match m {
                HostToView::Input(e) => Some(e),
                _ => None,
            };
            peer.sent().into_iter().filter_map(input).map(pointed).collect()
        })
    }
}

fn pointed(event: InputEvent) -> String {
    let name = show(&HostToView::Input(event));
    match event {
        InputEvent::MouseMove { x, y, .. }
        | InputEvent::ReenterMove { x, y, .. }
        | InputEvent::MouseDown { x, y, .. }
        | InputEvent::MouseUp { x, y, .. }
        | InputEvent::Scroll { x, y, .. } => format!("{name} @{x},{y}"),
        _ => name,
    }
}

fn wheel(app: &mut App) {
    app.on_wheel(winit::event::MouseScrollDelta::LineDelta(0.0, -1.0));
}

#[test]
fn a_press_in_an_unfocused_pane_focuses_it_and_reaches_it_once() {
    let mut p = panes();
    p.go(C, 40);
    down(&mut p.app, Win::Left);
    up(&mut p.app, Win::Left);
    assert_eq!(p.app.focused, Some(p.ids[C]));
    assert_eq!(p.got(), [s(&[]), s(&[]), s(&["down Left 1 @40,40", "up Left 1 @40,40"])]);
}

#[test]
fn the_wheel_goes_to_the_pane_under_the_pointer_and_keeps_focus() {
    let mut p = panes();
    p.go(B, 30);
    wheel(&mut p.app);
    assert_eq!(p.app.focused, Some(p.ids[A]));
    assert_eq!(p.got(), [s(&[]), s(&["scroll @30,30"]), s(&[])]);
}

#[test]
fn a_drag_across_a_gap_stays_with_its_page() {
    let mut p = panes();
    down(&mut p.app, Win::Left);
    let (x, y) = p.at(B, 10);
    p.app.on_cursor_moved(x, y);
    up(&mut p.app, Win::Left);
    let a = p.app.pane_px(p.ids[A]).unwrap();
    let home = format!("@{},{}", x - f64::from(a.x), y - f64::from(a.y));
    let want = ["down Left 1 @100,100".to_owned(), format!("mv1 {home}"), format!("up Left 1 {home}")];
    assert_eq!(p.got(), [want.to_vec(), s(&[]), s(&[])]);
    assert_eq!(p.app.focused, Some(p.ids[A]));
}

#[test]
fn a_second_button_over_another_pane_reaches_no_page() {
    let mut p = panes();
    down(&mut p.app, Win::Left);
    p.go(B, 10);
    down(&mut p.app, Win::Right);
    up(&mut p.app, Win::Right);
    wheel(&mut p.app);
    assert_eq!(p.app.focused, Some(p.ids[A]));
    assert_eq!(p.got(), [s(&["down Left 1 @100,100"]), s(&[]), s(&[])]);
}

#[test]
fn a_gesture_outlives_a_focus_change_and_ends_with_its_pane() {
    let mut p = panes();
    down(&mut p.app, Win::Left);
    p.app.set_focused(Some(p.ids[B]));
    p.sync();
    let (x, y) = p.at(A, 110);
    p.app.on_cursor_moved(x, y);
    assert_eq!(p.got()[A], s(&["down Left 1 @100,100", "mv1 @110,110"]));
    p.app.layouts.remove(p.ids[A]);
    p.sync();
    assert_eq!(p.app.page_input.press, None);
    assert_eq!(p.got()[A], s(&["cancel 1"]));
}

#[test]
fn a_lost_release_does_not_keep_a_press_from_focusing_its_pane() {
    let mut p = panes();
    down(&mut p.app, Win::Left);
    p.go(B, 10);
    down(&mut p.app, Win::Left);
    assert_eq!(p.app.focused, Some(p.ids[B]));
    assert_eq!(p.got(), [s(&["down Left 1 @100,100", "cancel 1"]), s(&["down Left 1 @10,10"]), s(&[])]);
}

#[test]
fn entering_another_pane_tells_the_one_left_once() {
    let mut p = panes();
    let (x, y) = p.at(A, 100);
    p.app.on_cursor_moved(x, y);
    p.sync();
    let _ = p.got();
    let (x, y) = p.at(B, 10);
    p.app.on_cursor_moved(x, y);
    p.sync();
    p.sync();
    assert_eq!(p.got(), [s(&["mv0 @-1,-1"]), s(&["mv0 @10,10"]), s(&[])]);
}

#[test]
fn a_drag_over_another_pane_tells_its_page_of_no_leaving_until_it_ends() {
    let mut p = panes();
    down(&mut p.app, Win::Left);
    let (x, y) = p.at(B, 10);
    p.app.on_cursor_moved(x, y);
    p.sync();
    assert!(!p.got()[A].contains(&"mv0 @-1,-1".to_owned()));
    up(&mut p.app, Win::Left);
    p.sync();
    assert_eq!(p.got()[A].last().map(String::as_str), Some("mv0 @-1,-1"));
}

#[test]
fn a_pane_that_moves_under_a_still_pointer_gets_a_move() {
    let mut p = panes();
    p.go(C, 40);
    p.sync();
    let _ = p.got();
    let (x, y) = p.app.page_input.cursor_pos;
    p.app.layouts.remove(p.ids[B]);
    p.app.set_focused(Some(p.ids[C]));
    p.sync();
    let c = p.app.pane_px(p.ids[C]).unwrap();
    assert_eq!(p.got()[C], [format!("mv0 @{},{}", x - f64::from(c.x), y - f64::from(c.y))]);
}

#[test]
fn a_press_on_a_dead_pane_focuses_it() {
    let mut p = panes();
    let dead = crate::session_sync::tests::sleeping_tab("https://b/", "B");
    p.app.nodes.insert(p.ids[B], GraphNode { runtime: dead });
    p.go(B, 10);
    down(&mut p.app, Win::Left);
    assert_eq!(p.app.focused, Some(p.ids[B]));
    assert_eq!(p.app.page_input.press, Some(Press { page: None, held: LEFT }));
    assert_eq!([p.got()[A].len(), p.got()[C].len()], [0, 0]);
}

#[test]
fn a_press_in_a_gap_reaches_no_page() {
    let mut p = panes();
    let (x, y) = p.at(B, 10);
    // Three points left of B: inside the six between it and A.
    place(&mut p.app, (x - 13.0, y));
    down(&mut p.app, Win::Left);
    up(&mut p.app, Win::Left);
    assert_eq!(p.app.focused, Some(p.ids[A]));
    assert_eq!(p.got(), [s(&[]), s(&[]), s(&[])]);
}

/// A press on another pane's dialog focuses that pane, whose dialog then has the keyboard; a menu drawn over the pane
/// is not the pane's.
#[test]
fn a_click_on_another_panes_dialog_focuses_it() {
    let mut p = panes();
    ask(&mut p.app, p.ids[B]);
    let ctx = p.app.egui_ctx.clone();
    let draw = |p: &mut Panes, menu_at: Option<egui::Pos2>| {
        for _ in 0..3 {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 768.0));
            let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| {
                p.app.build_page_dialogs(ui);
                if let Some(at) = menu_at {
                    let menu = egui::Area::new(egui::Id::new("menu")).order(egui::Order::Tooltip).fixed_pos(at);
                    menu.show(ui.ctx(), |ui| ui.allocate_exact_size(egui::vec2(80.0, 80.0), egui::Sense::click()));
                }
            });
            out.textures_delta.clear();
        }
    };
    draw(&mut p, None);
    let dialog = p.app.pane_points(p.ids[B]).unwrap().center();
    assert!(crate::input::covered(&ctx, dialog), "the dialog is in the middle of its pane");
    place(&mut p.app, (f64::from(dialog.x), f64::from(dialog.y)));

    draw(&mut p, Some(dialog - egui::vec2(40.0, 40.0)));
    down(&mut p.app, Win::Left);
    up(&mut p.app, Win::Left);
    assert_eq!(p.app.focused, Some(p.ids[A]), "the press was the menu's");

    draw(&mut p, None);
    down(&mut p.app, Win::Left);
    assert_eq!(p.app.focused, Some(p.ids[B]));
    assert!(p.app.modal_open());
}
