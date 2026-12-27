//! Panes whose tab has no live page, drawn by the app's own frame.

use super::*;
use crate::identity::DrawnControl;
use crate::session_sync::tests::{add, failed_tab, live_tab, sleeping_tab};
use crate::store::model::Kind;
use crate::view_install::ViewStatus;

/// Draws frames of Item view, the last one with `events`, and gives the controls it drew. Not `build_ui`, which would
/// read the engines on this machine again (`view_status_cache`).
fn draw(app: &mut App, events: Vec<egui::Event>) -> Vec<DrawnControl> {
    let ctx = app.egui_ctx.clone();
    ctx.enable_accesskit();
    let mut frame = |events: Vec<egui::Event>| {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 768.0));
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| app.build_item_ui(ui));
        out.textures_delta.clear();
        crate::identity::controls_in(&ctx, &out.platform_output.accesskit_update.expect("accesskit on"))
    };
    frame(vec![]);
    frame(vec![]);
    frame(events)
}

fn find<'a>(controls: &'a [DrawnControl], label: &str) -> &'a DrawnControl {
    let names: Vec<&str> = controls.iter().map(|c| c.label.as_str()).collect();
    controls.iter().find(|c| c.label == label).unwrap_or_else(|| panic!("no {label:?} in {names:?}"))
}

fn click(app: &mut App, label: &str) {
    let pos = find(&draw(app, vec![]), label).rect.center();
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    draw(app, vec![egui::Event::PointerMoved(pos), button(true), button(false)]);
}

/// A failed tab, alone and focused in Tab view, whose engine reads as `status`.
fn failed(status: ViewStatus) -> (App, NodeId) {
    let mut app = App::default();
    let id = add(&mut app, Kind::Tab, failed_tab("https://broken/", 1.0));
    let kind = app.doc.mirror.view_kind(id);
    app.view_ui.view_status_cache.borrow_mut().insert(kind, status);
    app.focused = Some(id);
    app.view_mode = ViewMode::Item;
    (app, id)
}

#[test]
fn a_starting_pane_leaves_the_others_working() {
    let mut app = App::default();
    let (a, _peer) = live_tab(&mut app, ViewKind::Servo, "https://a/");
    app.focus_tab(a);
    app.split_in(Axis::Row, ViewKind::Cef);
    let new = app.focused.unwrap();
    let tab = app.pane_tab(new).expect("it is starting");
    assert_eq!((tab.url.as_str(), tab.kind), ("https://a/", ViewKind::Cef));
    assert!(matches!(tab.state, PaneState::Starting(_)), "{tab:?}");
    assert!(!find(&draw(&mut app, vec![]), "Reload (Ctrl+R)").focusable, "it has no page to reload");
    assert_eq!((app.view_mode, app.shown_panes()), (ViewMode::Item, vec![a, new]));

    let pane = app.pane_px(a).unwrap();
    app.page_input.cursor_pos = (f64::from(pane.x + 20), f64::from(pane.y + 20));
    app.page_input.pointer_inside = true;
    assert_eq!(app.point_owner().map(|(id, _)| id), Some(a), "the page beside it takes the pointer");
    app.set_focused(Some(a));
    assert!(find(&draw(&mut app, vec![]), "Reload (Ctrl+R)").focusable);
}

#[test]
fn a_sleeping_or_waking_tab_is_starting() {
    let mut app = App::default();
    let id = add(&mut app, Kind::Tab, sleeping_tab("https://s/", "S"));
    for _ in 0..2 {
        assert!(matches!(app.pane_tab(id).unwrap().state, PaneState::Starting(_)));
        app.focus_tab(id);
    }
    assert_eq!(app.pane_tab(crate::card_id::testutil::node(999)), None, "no such tab");
}

#[test]
fn a_lone_failed_tab_stays_in_tab_view() {
    let (mut app, id) = failed(ViewStatus::Installed);
    let tab = app.pane_tab(id).unwrap();
    let PaneState::Failed { text, button } = &tab.state else { panic!("{tab:?}") };
    assert!(text.starts_with("Couldn't start ") && text.ends_with(": x"), "{text}");
    assert_eq!(*button, Some("Retry"));
    draw(&mut app, vec![]);
    assert_eq!((app.view_mode, app.focused), (ViewMode::Item, Some(id)));
}

#[test]
fn retry_starts_the_engine_again() {
    let (mut app, id) = failed(ViewStatus::Installed);
    click(&mut app, "Retry");
    assert_eq!(app.test_spawns.iter().map(|(s, _)| s.id).collect::<Vec<_>>(), [id]);
    assert!(matches!(app.pane_tab(id).unwrap().state, PaneState::Starting(_)));
}

#[test]
fn a_dead_pane_keeps_its_address_and_the_way_out() {
    let (mut app, id) = failed(ViewStatus::Installed);
    let (live, _peer) = live_tab(&mut app, ViewKind::Servo, "https://live/");
    app.layouts.place(id, Axis::Row, live);
    let controls = draw(&mut app, vec![]);
    for name in ["Back to Graph (Esc, Ctrl+G)", "Split view", "Close Pane"] {
        assert!(find(&controls, name).focusable, "{name} works");
    }
    for name in ["Back", "Forward", "Reload (Ctrl+R)", "Go to home page", "Bookmark"] {
        assert!(!find(&controls, name).focusable, "{name} needs a page");
    }
    assert_eq!(app.omni.text, "https://broken/");
    assert!(!find(&controls, "Search or enter address").focusable, "the address is read-only");
    click(&mut app, "Close Pane");
    assert_eq!((app.focused, app.shown_panes()), (Some(live), vec![live]));
}

#[test]
fn a_missing_engine_offers_its_download() {
    let (mut app, _id) = failed(ViewStatus::NotInstalled { size: 1 << 20 });
    click(&mut app, "Download Engine");
    assert!(app.confirm_open(), "asks before it downloads");
    assert!(app.test_spawns.is_empty(), "a retry could not work");
}

/// Trying again could not help, so there is no button.
#[test]
fn an_unavailable_engine_says_why() {
    let (app, id) = failed(ViewStatus::Unavailable("wrong system".into()));
    let PaneState::Failed { text, button } = app.pane_tab(id).unwrap().state else { panic!() };
    assert!(text.ends_with("is unavailable: wrong system"), "{text}");
    assert_eq!(button, None);
}
