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
    app.split_in(a, Axis::Row, ViewKind::Cef);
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

fn has(controls: &[DrawnControl], label: &str) -> bool {
    controls.iter().any(|c| c.label == label)
}

/// `n` live tabs side by side, the first focused.
fn row_of(n: usize) -> (App, Vec<NodeId>, Vec<crate::session_sync::tests::Peer>) {
    let mut app = App::default();
    let (tabs, peers): (Vec<_>, Vec<_>) =
        (0..n).map(|i| live_tab(&mut app, ViewKind::Servo, &format!("https://{i}/"))).unzip();
    for pair in tabs.windows(2) {
        app.layouts.place(pair[0], Axis::Row, pair[1]);
    }
    app.focus_tab(tabs[0]);
    (app, tabs, peers)
}

#[test]
fn split_is_greyed_out_where_a_half_would_be_too_small() {
    // The last pane is 252 points wide, and half of that is under 160.
    let (mut app, tabs, _peers) = row_of(3);
    app.focus_tab(tabs[2]);
    click(&mut app, "Split view");
    let controls = draw(&mut app, vec![]);
    assert!(!find(&controls, "Split right").focusable && find(&controls, "Split down").focusable);
    click(&mut app, "Split down");
    assert_eq!(app.menus.open_popup, None);
    assert!(
        matches!(app.omni_popup.choice, crate::omnibar::Choice::Place { beside, axis: Axis::Column } if beside == tabs[2])
    );
    assert!(app.menus.omni_popup.open.is_some());
}

/// Moves the pointer to `at` (points), with the button as `pressed` says if it changes.
fn point(app: &mut App, at: egui::Pos2, pressed: Option<bool>) {
    let button = pressed.map(|pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    });
    draw(app, std::iter::once(egui::Event::PointerMoved(at)).chain(button).collect());
}

fn width(app: &App, id: NodeId) -> i32 {
    app.pane_px(id).unwrap().w
}

#[test]
fn a_gap_drag_resizes_its_two_sides() {
    let (mut app, tabs, _peers) = row_of(3);
    let widths = |app: &App| [width(app, tabs[0]), width(app, tabs[1]), width(app, tabs[2])];
    let [a, b, c] = widths(&app);
    let gap = app.arranged().dividers[0].rect.points(1.0);
    let at = |dx: f32| gap.center() + egui::vec2(1.0 + dx, 0.0);
    draw(&mut app, vec![]);
    point(&mut app, at(0.0), Some(true));
    assert_eq!(widths(&app), [a, b, c], "a press moves nothing");
    point(&mut app, at(40.0), None);
    assert_eq!(widths(&app), [a + 40, b - 40, c]);
    point(&mut app, at(-2000.0), None);
    assert_eq!(widths(&app), [160, a + b - 160, c], "stopped at the smallest pane");
    point(&mut app, at(-30.0), None);
    assert_eq!(widths(&app), [a - 30, b + 30, c], "back past the stop, the gap is under the pointer again");
    let release = egui::Event::PointerButton {
        pos: at(-50.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    };
    draw(&mut app, vec![egui::Event::PointerMoved(at(-50.0)), release, egui::Event::PointerMoved(at(70.0))]);
    assert_eq!(widths(&app), [a - 50, b + 50, c], "in the release's frame, moves count up to the release");
    point(&mut app, at(100.0), None);
    assert_eq!(widths(&app), [a - 50, b + 50, c], "let go");
}

#[test]
fn a_drag_on_a_changed_layout_ends() {
    let (mut app, tabs, _peers) = row_of(2);
    let (new, _peer) = live_tab(&mut app, ViewKind::Servo, "https://new/");
    let gap = app.arranged().dividers[0].rect.points(1.0).center();
    draw(&mut app, vec![]);
    point(&mut app, gap, Some(true));
    point(&mut app, gap + egui::vec2(20.0, 0.0), None);
    app.layouts.place(tabs[1], Axis::Row, new);
    let before = app.arranged();
    point(&mut app, gap + egui::vec2(60.0, 0.0), None);
    point(&mut app, gap + egui::vec2(90.0, 0.0), None);
    assert_eq!(app.arranged(), before);
}

#[test]
fn one_pane_has_no_outline_and_no_close_button() {
    let (mut app, tabs, _peers) = row_of(2);
    assert!(has(&draw(&mut app, vec![]), "Close Pane"));
    assert_eq!(outlined(&mut app), [app.pane_points(tabs[0]).unwrap()]);
    app.focus_tab(tabs[1]);
    assert_eq!(outlined(&mut app), [app.pane_points(tabs[1]).unwrap()], "it follows focus");
    app.close_pane();
    assert!(!has(&draw(&mut app, vec![]), "Close Pane"));
    assert!(outlined(&mut app).is_empty());
}

/// The rectangles Item view outlines from outside in the accent color.
fn outlined(app: &mut App) -> Vec<egui::Rect> {
    let ctx = app.egui_ctx.clone();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 768.0));
    let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
    let mut color = egui::Color32::TRANSPARENT;
    let mut out = ctx.run_ui(input, |ui| {
        color = accent(ui.visuals());
        app.build_item_ui(ui);
    });
    out.textures_delta.clear();
    out.shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.stroke.color == color && r.stroke_kind == egui::StrokeKind::Outside => {
                Some(r.rect)
            }
            _ => None,
        })
        .collect()
}

/// A tab that turned out to be a file becomes that card, which no pane can hold.
#[test]
fn a_converted_tab_gives_its_pane_up() {
    let (mut app, tabs, _peers) = row_of(2);
    let node = crate::card_id::testutil::node(900);
    let dir = crate::store::testutil::temp_dir("pane_convert");
    let body = crate::redirect_fetch::save(&dir, node, crate::content::ContentKind::Json, b"[1]".to_vec()).unwrap();
    app.redirect_tab_to_content(tabs[0], node, "https://0/".into(), body);
    assert!(app.nodes[&node].as_json().is_some());
    assert_eq!((app.view_mode, app.focused, app.shown_panes()), (ViewMode::Item, Some(tabs[1]), vec![tabs[1]]));
    assert!(app.layouts.is_empty());
}

/// A popup closed from the keyboard gives focus back to its button, but the box the split menu opens is typed into.
#[test]
fn the_keyboard_goes_from_the_split_menu_to_the_box() {
    let (mut app, tabs, _peers) = row_of(1);
    let ctx = app.egui_ctx.clone();
    let mut time = 0.0;
    let mut frame = |app: &mut App, events: Vec<egui::Event>| {
        time += 0.2;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 768.0));
        let input = egui::RawInput { screen_rect: Some(screen), events, time: Some(time), ..Default::default() };
        ctx.run_ui(input, |ui| app.build_ui(ui)).textures_delta.clear();
    };
    app.menus.open_popup = Some(AnchoredPopup::Split);
    (0..4).for_each(|_| frame(&mut app, vec![]));
    let press = |key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    // The menu opens on its first row.
    frame(&mut app, vec![press(egui::Key::ArrowDown)]);
    frame(&mut app, vec![press(egui::Key::Enter)]);
    assert!(matches!(app.omni_popup.choice, crate::omnibar::Choice::Place { axis: Axis::Column, .. }));
    assert_eq!((app.menus.open_popup, app.menus.omni_popup.open), (None, Some(())), "the box, and no menu");
    (0..3).for_each(|_| frame(&mut app, vec![]));
    frame(&mut app, vec![egui::Event::Text("z".into())]);
    frame(&mut app, vec![]);
    assert_eq!(app.omni_popup.text, "z");
    assert_eq!(app.shown_panes(), tabs, "nothing was chosen yet");
}

/// egui gives a press near a widget to it; the page beside the gap takes that press too.
#[test]
fn a_press_beside_a_gap_is_the_pages_alone() {
    let (mut app, tabs, _peers) = row_of(2);
    let gap = app.arranged().dividers[0].rect.points(1.0);
    let before = app.arranged();
    for x in [gap.left() - 2.0, gap.right() + 2.0, gap.right()] {
        let at = egui::pos2(x, gap.center().y);
        draw(&mut app, vec![]);
        app.page_input.cursor_pos = (f64::from(at.x), f64::from(at.y));
        app.page_input.pointer_inside = true;
        assert!(app.point_owner().is_some_and(|(id, _)| tabs.contains(&id)), "{x}: the page has it");
        point(&mut app, at, None);
        assert_ne!(cursor(&mut app), egui::CursorIcon::ResizeHorizontal, "{x}");
        point(&mut app, at, Some(true));
        point(&mut app, at + egui::vec2(40.0, 0.0), None);
        point(&mut app, at + egui::vec2(60.0, 0.0), None);
        assert_eq!(app.arranged(), before, "{x}");
        point(&mut app, at + egui::vec2(60.0, 0.0), Some(false));
    }
    point(&mut app, gap.center(), None);
    assert_eq!(cursor(&mut app), egui::CursorIcon::ResizeHorizontal, "over the gap itself");
}

/// The cursor Item view asks for where the pointer rests.
fn cursor(app: &mut App) -> egui::CursorIcon {
    let ctx = app.egui_ctx.clone();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 768.0));
    let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| app.build_item_ui(ui));
    out.textures_delta.clear();
    out.platform_output.cursor_icon
}

#[test]
fn the_find_bar_sits_on_the_pane_it_searches() {
    let (mut app, tabs, _peers) = row_of(2);
    for id in tabs {
        app.focus_tab(id);
        app.open_find_bar_shortcut();
        let ctx = app.egui_ctx.clone();
        for _ in 0..3 {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 768.0));
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            ctx.run_ui(input, |ui| app.build_find_bar(ui)).textures_delta.clear();
        }
        let bar = ctx.memory(|m| m.area_rect(egui::Id::new("find_bar"))).unwrap();
        let pane = app.pane_points(id).unwrap();
        assert!(pane.contains_rect(bar), "{bar:?} in {pane:?}");
        assert!((pane.right() - bar.right() - 12.0).abs() < 1.0, "at its right: {bar:?} in {pane:?}");
    }
}

/// The box is the Ctrl+K one; only its hint says that the choice goes into a new pane.
#[test]
fn the_split_box_says_where_its_choice_goes() {
    let (mut app, _tabs, _peers) = row_of(1);
    app.open_place_popup(Axis::Row);
    let ctx = app.egui_ctx.clone();
    let mut shapes = Vec::new();
    for _ in 0..3 {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 768.0));
        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| app.build_ui(ui));
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    let says = |s: &egui::Shape| matches!(s, egui::Shape::Text(t) if t.galley.text() == "Open in the new pane...");
    assert!(shapes.iter().any(|s| says(&s.shape)));
}
