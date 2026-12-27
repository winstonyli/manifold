//! `sync_page_pointer`: the re-entry move, the cursor write and the clearers (page cursor spec "Re-entry", "Checks").

use super::*;
use std::collections::HashSet;

/// One frame in the app's own order, ending in `sync_page_pointer`; returns the cursor icon the frame put out.
fn sync_frame(app: &mut App, popup: bool) -> egui::CursorIcon {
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
    app.sync_page_pointer(&mut output.platform_output);
    output.platform_output.cursor_icon
}

fn step(app: &mut App) -> egui::CursorIcon {
    sync_frame(app, false)
}

fn tab_of(app: &mut App, id: NodeId) -> &mut crate::node::TabPayload {
    app.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).expect("a tab")
}

fn report(app: &mut App, id: NodeId, url: &str, loading: bool) {
    let msg = ViewToHost::NavigationStateChanged {
        url: url.into(),
        title: String::new(),
        can_go_back: false,
        can_go_forward: false,
        loading,
        user_started: None,
    };
    app.handle_view_message(id, msg);
}

/// `rig` with its first re-entry move already sent and read.
fn settled() -> (App, NodeId, FakePeer) {
    let (mut app, a, mut pa) = rig();
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["mv0"]));
    (app, a, pa)
}

#[test]
fn the_icon_map_is_one_to_one() {
    let icons: HashSet<String> = PageCursor::ALL.iter().map(|&c| format!("{:?}", page_cursor_icon(c))).collect();
    assert_eq!(icons.len(), PageCursor::ALL.len());
}

#[test]
fn sync_page_pointer_sets_the_icon_when_the_rule_holds_and_leaves_it_otherwise() {
    let (mut app, a, _pa) = rig();
    tab_of(&mut app, a).tab.cursor = PageCursor::Pointer;
    assert_eq!(step(&mut app), egui::CursorIcon::PointingHand, "over content");
    sync_frame(&mut app, true);
    place(&mut app, POPUP);
    assert_eq!(sync_frame(&mut app, true), egui::CursorIcon::Default, "over a popup");
    place(&mut app, CONTENT);
    app.on_cursor_left();
    assert_eq!(step(&mut app), egui::CursorIcon::Default, "after CursorLeft");
    app.on_cursor_moved(CONTENT.0, CONTENT.1);
    assert_eq!(step(&mut app), egui::CursorIcon::PointingHand, "back on content");
}

#[test]
fn one_reentry_move_after_a_focus_change_and_none_next_frame() {
    let (mut app, a, mut pa, b, mut pb) = rig2();
    step(&mut app);
    assert_eq!((got(&mut pa), got(&mut pb)), (s(&["mv0"]), s(&[])));
    app.focused = Some(b);
    step(&mut app);
    assert_eq!((got(&mut pa), got(&mut pb)), (s(&[]), s(&["re"])), "B gets one, A none");
    assert_eq!(tab_of(&mut app, a).tab.hover, None, "A was hidden");
    step(&mut app);
    assert_eq!((got(&mut pa), got(&mut pb)), (s(&[]), s(&[])), "none on the next frame");
    app.focused = Some(a);
    step(&mut app);
    assert_eq!((got(&mut pa), got(&mut pb)), (s(&["re"]), s(&[])), "and one back on A");
}

#[test]
fn a_load_end_or_a_new_path_sends_one_and_a_fragment_change_none() {
    let (mut app, a, mut pa) = settled();
    report(&mut app, a, "https://t/", true);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&[]), "a load's start clears nothing");
    report(&mut app, a, "https://t/", false);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["re"]), "a load's end");
    report(&mut app, a, "https://t/#x", false);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&[]), "a fragment change only");
    report(&mut app, a, "https://t/next", false);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["re"]), "a new path with no load seen");
    report(&mut app, a, "https://t/next?q=1", true);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&[]), "a new url that is still loading");
}

#[test]
fn a_new_path_report_after_a_reentry_move_sends_another() {
    let (mut app, a, mut pa) = settled();
    for path in ["https://t/one", "https://t/two"] {
        report(&mut app, a, path, false);
        step(&mut app);
        assert_eq!(got(&mut pa), s(&["re"]), "{path}");
    }
}

#[test]
fn a_to_b_to_a_within_a_frame_sends_a_nothing() {
    let (mut app, a, mut pa, b, mut pb) = rig2();
    step(&mut app);
    got(&mut pa);
    app.focused = Some(b);
    app.focused = Some(a);
    step(&mut app);
    assert_eq!((got(&mut pa), got(&mut pb)), (s(&[]), s(&[])));
}

#[test]
fn a_popup_closed_unmoved_sends_none_closed_after_a_move_sends_one() {
    let (mut app, _a, mut pa) = rig();
    app.on_cursor_moved(POPUP.0, POPUP.1);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["mv0"]), "the move before the popup");
    sync_frame(&mut app, true);
    sync_frame(&mut app, true);
    step(&mut app);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&[]), "a popup opened and closed, the pointer unmoved");
    sync_frame(&mut app, true);
    sync_frame(&mut app, true);
    app.on_cursor_moved(POPUP.0 + 10.0, POPUP.1 + 10.0);
    step(&mut app);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["mv0"]), "the pointer moved under the popup");
}

#[test]
fn a_new_tab_gets_one_once_shown_while_still_loading() {
    let (mut app, _a, _pa) = rig();
    let (c, mut pc) = live_tab(&mut app, ViewKind::Servo, "https://c/");
    tab_of(&mut app, c).loading = true;
    app.focused = Some(c);
    step(&mut app);
    assert_eq!(got(&mut pc), s(&["mv0"]));
    step(&mut app);
    assert_eq!(got(&mut pc), s(&[]));
}

#[test]
fn a_framed_hidden_tab_switched_to_gets_one_after_its_set_visible() {
    let (mut app, _a, _pa, b, mut pb) = rig2();
    step(&mut app);
    raw(&mut pb);
    app.focused = Some(b);
    step(&mut app);
    assert_eq!(raw(&mut pb), s(&["vis true", "re"]));
}

#[test]
fn no_reentry_move_during_a_page_gesture() {
    let (mut app, _a, mut pa) = rig();
    down(&mut app, Win::Left);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["down Left 1"]));
    up(&mut app, Win::Left);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["up Left 1", "mv0"]), "one once the gesture is over");
}

#[test]
fn a_spawn_result_replacing_the_focused_payload_gets_one_once_shown() {
    let (mut app, a, mut pa) = settled();
    let (tab, mut new_peer) = ViewTab::fake(ViewKind::Servo);
    app.test_node(a, crate::store::model::Kind::Tab, crate::node::Runtime::Tab(Box::new(payload(tab))));
    step(&mut app);
    step(&mut app);
    assert_eq!((got(&mut pa), got(&mut new_peer)), (s(&[]), s(&["mv0"])));
}

#[test]
fn during_a_page_drag_over_a_popup_the_icon_stays_eguis() {
    let (mut app, a, _pa) = rig();
    tab_of(&mut app, a).tab.cursor = PageCursor::Pointer;
    down(&mut app, Win::Left);
    sync_frame(&mut app, true);
    app.on_cursor_moved(POPUP.0, POPUP.1);
    assert_eq!(sync_frame(&mut app, true), egui::CursorIcon::Default);
}

#[test]
fn with_none_stored_a_drag_over_the_chrome_leaves_the_icon() {
    let (mut app, a, _pa) = rig();
    tab_of(&mut app, a).tab.cursor = PageCursor::None;
    assert_eq!(step(&mut app), egui::CursorIcon::None, "over content the page hides the pointer");
    down(&mut app, Win::Left);
    app.on_cursor_moved(CHROME.0, CHROME.1);
    assert_eq!(step(&mut app), egui::CursorIcon::Default, "over the chrome during a drag");
}

#[test]
fn focus_loss_then_the_next_frame_with_the_rule_holding_sends_one_reentry_move() {
    let (mut app, _a, mut pa) = settled();
    down(&mut app, Win::Left);
    app.on_window_focus(false);
    app.on_window_focus(true);
    step(&mut app);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["down Left 1", "cancel 1", "re"]));
}

#[test]
fn a_cancel_clears_hover_and_a_real_move_stores_it() {
    let (mut app, a, _pa) = rig();
    app.on_cursor_moved(CONTENT.0, CONTENT.1);
    let top = f64::from(app.body_px().y);
    assert_eq!(tab_of(&mut app, a).tab.hover, Some((CONTENT.0, CONTENT.1 - top)));
    app.on_cursor_moved(CONTENT_B.0, CONTENT_B.1);
    down(&mut app, Win::Left);
    app.cancel_press();
    assert_eq!(tab_of(&mut app, a).tab.hover, None);
}

#[test]
fn a_real_move_needs_no_reentry_move_after_it() {
    let (mut app, _a, mut pa) = rig();
    app.on_cursor_moved(CONTENT.0, CONTENT.1);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["mv0"]));
}

#[test]
fn the_first_frame_after_a_load_end_sends_another_reentry_move_and_a_later_one_none() {
    let (mut app, a, mut pa) = settled();
    app.note_tab_frame(a, Instant::now());
    step(&mut app);
    assert_eq!(got(&mut pa), s(&[]), "a frame with no navigation clears nothing");
    report(&mut app, a, "https://t/next", false);
    app.note_tab_frame(a, Instant::now());
    step(&mut app);
    assert_eq!(
        got(&mut pa),
        s(&["re"]),
        "the load end's own move, which a slow engine drops, after a frame drained with it"
    );
    app.note_tab_frame(a, Instant::now());
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["mv0"]), "the new document's first frame");
    app.note_tab_frame(a, Instant::now());
    step(&mut app);
    assert_eq!(got(&mut pa), s(&[]), "only the first");
}

#[test]
fn a_real_move_after_a_clearer_still_gets_the_second_reentry_move() {
    let (mut app, a, mut pa) = settled();
    tab_of(&mut app, a).tab.clear_hover();
    app.on_cursor_moved(CONTENT_B.0, CONTENT_B.1);
    assert_eq!(got(&mut pa), s(&["re"]), "the real move");
    app.note_tab_frame(a, Instant::now());
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["mv0"]), "the second re-entry move, after the new document's first frame");
}

#[test]
fn a_fragment_change_waits_for_no_frame() {
    let (mut app, a, mut pa) = settled();
    report(&mut app, a, "https://t/#x", false);
    app.note_tab_frame(a, Instant::now());
    step(&mut app);
    assert_eq!(got(&mut pa), s(&[]));
}

#[test]
fn a_tab_shown_again_gets_another_reentry_move_on_its_first_frame() {
    let (mut app, a, mut pa, b, _pb) = rig2();
    step(&mut app);
    raw(&mut pa);
    app.focused = Some(b);
    step(&mut app);
    app.focused = Some(a);
    step(&mut app);
    assert_eq!(raw(&mut pa), s(&["vis false", "vis true", "re"]));
    app.note_tab_frame(a, Instant::now());
    step(&mut app);
    assert_eq!(
        raw(&mut pa),
        s(&["mv0"]),
        "the first frame after the show, which an engine may not have taken input for"
    );
    app.note_tab_frame(a, Instant::now());
    step(&mut app);
    assert_eq!(raw(&mut pa), s(&[]), "only the first");
}

#[test]
fn two_clearers_before_a_move_give_one_reentry() {
    let (mut app, a, mut pa) = settled();
    report(&mut app, a, "https://t/", true);
    report(&mut app, a, "https://t/", false);
    report(&mut app, a, "https://t/next", false);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["re"]), "one re-entry for a load end and a new path");
    app.note_tab_frame(a, Instant::now());
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["mv0"]), "the second pass");
    app.note_tab_frame(a, Instant::now());
    step(&mut app);
    assert_eq!(got(&mut pa), s(&[]), "nothing more");
}

#[test]
fn a_clearer_during_a_press_waits_for_the_first_idle_move() {
    let (mut app, a, mut pa) = settled();
    down(&mut app, Win::Left);
    report(&mut app, a, "https://t/next", false);
    app.on_cursor_moved(CONTENT_B.0, CONTENT_B.1);
    assert_eq!(got(&mut pa), s(&["down Left 1", "mv1"]), "a held move stays a move");
    up(&mut app, Win::Left);
    app.on_cursor_moved(CONTENT.0, CONTENT.1);
    assert_eq!(got(&mut pa), s(&["up Left 1", "re"]), "the first idle move is the re-entry");
}

#[test]
fn a_release_where_the_drag_stopped_still_reenters() {
    let (mut app, a, mut pa) = settled();
    down(&mut app, Win::Left);
    report(&mut app, a, "https://t/next", false);
    app.on_cursor_moved(CONTENT_B.0, CONTENT_B.1);
    up(&mut app, Win::Left);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["down Left 1", "mv1", "up Left 1", "re"]), "the sync re-enters at the same point");
}

#[test]
fn a_reentry_waits_while_the_pointer_is_over_a_popup() {
    let (mut app, a, mut pa) = settled();
    sync_frame(&mut app, true); // egui's layer rects lag a frame
    place(&mut app, POPUP);
    report(&mut app, a, "https://t/next", false);
    sync_frame(&mut app, true);
    assert_eq!(got(&mut pa), s(&[]), "over the popup: nothing");
    place(&mut app, CONTENT);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["re"]), "the first move over the page");
}
