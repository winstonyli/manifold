use egui::{pos2, vec2, Rect};
use winit::window::ResizeDirection::*;

use super::*;
use crate::App;

const S: f32 = 1.5;

fn size() -> Vec2 {
    vec2(1200.0, 800.0)
}

fn buttons() -> Vec<Rect> {
    button_rects(size(), S).to_vec()
}

#[test]
fn edges_and_corners() {
    let b = resize_border(S);
    let interactive = buttons();
    let at = |x, y| hit(size(), S, false, &interactive, pos2(x, y));
    assert_eq!(at(1.0, 400.0), Hit::Edge(West));
    assert_eq!(at(1199.0, 400.0), Hit::Edge(East));
    assert_eq!(at(600.0, 799.0), Hit::Edge(South));
    assert_eq!(at(1.0, 799.0), Hit::Edge(SouthWest));
    assert_eq!(at(1.0, 1.0), Hit::Edge(NorthWest));
    assert_eq!(at(600.0, -1.0), Hit::Edge(North));
    assert_eq!(at(600.0, b - 0.5), Hit::Edge(North));
}

#[test]
fn no_edges_when_maximized() {
    let interactive = buttons();
    let at = |x, y| hit(size(), S, true, &interactive, pos2(x, y));
    for (x, y) in [(1.0, 400.0), (1199.0, 400.0), (600.0, 799.0), (1.0, 799.0), (1.0, 1.0), (600.0, -1.0)] {
        assert!(!matches!(at(x, y), Hit::Edge(_)), "({x}, {y})");
    }
    assert_eq!(at(600.0, 1.0), Hit::Caption);
}

#[test]
fn buttons_hit() {
    for (size, maximized) in [(size(), false), (vec2(2560.0, 1392.0), true)] {
        let interactive = button_rects(size, S).to_vec();
        let kinds: Vec<Hit> = interactive.iter().map(|r| hit(size, S, maximized, &interactive, r.center())).collect();
        assert_eq!(kinds, [Hit::Client, Hit::Maximize, Hit::Client]);
    }
    let close = button_rects(vec2(2560.0, 1392.0), S)[2];
    assert!(2560.0 - close.center().x <= BUTTON_WIDTH_POINTS * S);
}

#[test]
fn band_and_interactive() {
    let r = Rect::from_min_size(pos2(100.0, 10.0), vec2(80.0, 40.0));
    let mut interactive = buttons();
    interactive.push(r);
    let at = |x, y| hit(size(), S, false, &interactive, pos2(x, y));
    assert_eq!(at(300.0, 30.0), Hit::Caption);
    assert_eq!(at(120.0, 30.0), Hit::Client);
    assert_eq!(at(300.0, CHROME_HEIGHT_POINTS * S + 1.0), Hit::Client);
}

#[test]
fn top_strip_yields_to_interactive() {
    let r = Rect::from_min_size(pos2(100.0, 0.0), vec2(80.0, 40.0));
    let mut interactive = buttons();
    interactive.push(r);
    let at = |x, y| hit(size(), S, false, &interactive, pos2(x, y));
    assert_eq!(at(120.0, 1.0), Hit::Client);
    assert_eq!(at(button_rects(size(), S)[2].center().x, 1.0), Hit::Client);
    assert_eq!(at(1199.0, 1.0), Hit::Edge(East));
}

#[test]
fn band_wide_scrim_leaves_buttons() {
    let scrim = Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, CHROME_HEIGHT_POINTS * S));
    let mut interactive = buttons();
    interactive.push(scrim);
    let at = |x, y| hit(size(), S, false, &interactive, pos2(x, y));
    assert_eq!(at(button_rects(size(), S)[1].center().x, 30.0), Hit::Maximize);
    assert_eq!(at(300.0, 30.0), Hit::Client);
}

/// `interactive_rects` after the second of two passes (the first lays the widgets out, the second records them) of
/// a `toolbar_panel` row on an 800x600 screen at 1 px per point.
fn toolbar_rects(mut content: impl FnMut(&mut egui::Ui)) -> Vec<Rect> {
    let ctx = egui::Context::default();
    ctx.set_pixels_per_point(1.0);
    let input = || egui::RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
        ..Default::default()
    };
    for _ in 0..2 {
        let mut output = ctx.run_ui(input(), |ui| crate::theme::toolbar_panel("test_row", ui, |ui| content(ui)));
        output.textures_delta.clear();
    }
    interactive_rects(&ctx)
}

#[test]
fn label_in_toolbar_adds_no_rect() {
    assert_eq!(toolbar_rects(|ui| drop(ui.label("Title"))), []);
}

#[test]
fn button_adds_its_rect() {
    let rects = toolbar_rects(|ui| drop(ui.button("x")));
    assert_eq!(rects.len(), 1, "{rects:?}");
    assert!(rects[0].min.y >= 0.0 && rects[0].max.y <= CHROME_HEIGHT_POINTS, "{rects:?}");
}

#[test]
fn clipped_widget_frees_band() {
    let rects = toolbar_rects(|ui| {
        ui.horizontal(|ui| {
            for _ in 0..40 {
                drop(ui.button("button"));
            }
        });
    });
    let limit = 800.0 - 3.0 * BUTTON_WIDTH_POINTS;
    assert!(!rects.is_empty());
    assert!(rects.iter().all(|r| r.max.x <= limit + 0.5), "{rects:?} vs {limit}");
}

#[test]
fn toolbar_reserves_buttons() {
    let rects = toolbar_rects(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| drop(ui.button("r")));
    });
    assert_eq!(rects.len(), 1, "{rects:?}");
    assert!(rects[0].max.x <= 800.0 - 3.0 * BUTTON_WIDTH_POINTS, "{rects:?}");
}

fn screen_input() -> egui::RawInput {
    egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))), ..Default::default() }
}

/// Two passes of `App::build_ui` (the first lays out, the second records last pass's widgets); the second's output.
fn two_passes(app: &mut App, ctx: &egui::Context) -> egui::FullOutput {
    let mut output = ctx.run_ui(screen_input(), |ui| app.build_ui(ui));
    output.textures_delta.clear();
    let mut output = ctx.run_ui(screen_input(), |ui| app.build_ui(ui));
    output.textures_delta.clear();
    output
}

#[test]
fn overflowing_label_row_adds_no_rect() {
    let rects = toolbar_rects(|ui| {
        for i in 0..60 {
            ui.label(format!("a long label number {i}"));
        }
    });
    // Whatever egui adds for the overflow (a scroll bar), the band must still drag at x = 300.
    assert!(
        !rects.iter().any(|r| r.x_range().contains(300.0) && r.y_range().contains(CHROME_HEIGHT_POINTS / 2.0)),
        "{rects:?}"
    );
}

#[test]
fn caption_button_names_are_unique() {
    let mut app = App::default();
    let ctx = crate::theme::testutil::ctx(true);
    ctx.enable_accesskit();
    let output = two_passes(&mut app, &ctx);
    let update = output.platform_output.accesskit_update.expect("accesskit update");
    for name in ["Minimize window", "Maximize window", "Close window"] {
        let n = update.nodes.iter().filter(|(_, node)| node.label() == Some(name)).count();
        assert_eq!(n, 1, "{name}");
    }
}

#[test]
fn buttons_above_foreground_area() {
    let ctx = crate::theme::testutil::ctx(true);
    for _ in 0..2 {
        let mut output = ctx.run_ui(screen_input(), |ui| {
            egui::Area::new(egui::Id::new("cover")).order(egui::Order::Foreground).fixed_pos(pos2(0.0, 0.0)).show(
                ui.ctx(),
                |ui| {
                    ui.allocate_exact_size(vec2(800.0, CHROME_HEIGHT_POINTS), egui::Sense::click());
                },
            );
            caption_buttons(ui.ctx(), None);
        });
        output.textures_delta.clear();
    }
    let close = button_rects(vec2(800.0, 600.0), 1.0)[2].center();
    let layer = ctx.layer_id_at(close).expect("a layer at the close button");
    assert_eq!(layer.id, egui::Id::new("caption_buttons"));
}

/// Two passes of every view that fills the band, then a point on the band's centre line is still `Caption`.
#[test]
fn every_view_leaves_a_caption_gap() {
    use crate::session_sync::tests::{add_group, add_note, live_tab};
    let band_y = CHROME_HEIGHT_POINTS / 2.0;
    let gap = |app: &mut App, what: &str, min: i32| {
        let ctx = crate::theme::testutil::ctx(true);
        // The default window size.
        let input =
            egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size())), ..Default::default() };
        for _ in 0..2 {
            ctx.run_ui(input.clone(), |ui| app.build_ui(ui)).textures_delta.clear();
        }
        let interactive = interactive_rects(&ctx);
        let (mut run, mut longest) = (0, 0);
        for x in 0..size().x as i32 {
            let at = pos2(x as f32 + 0.5, band_y);
            run = if hit(size(), 1.0, false, &interactive, at) == Hit::Caption { run + 1 } else { 0 };
            longest = longest.max(run);
        }
        assert!(longest >= min, "{what}: longest caption run {longest} px: {interactive:?}");
    };
    let mut app = App::default();
    gap(&mut app, "graph, empty", super::CAPTION_GAP_POINTS as i32);
    add_note(&mut app, "a note");
    add_group(&mut app, "a group");
    gap(&mut app, "graph, with cards", super::CAPTION_GAP_POINTS as i32);
    app.view_mode = crate::ViewMode::Settings;
    gap(&mut app, "settings", super::CAPTION_GAP_POINTS as i32);
    let mut app = App::default();
    let (tab, _peer) = live_tab(&mut app, crate::ViewKind::Servo, "https://a.test/");
    app.focused = Some(tab);
    app.view_mode = crate::ViewMode::Item;
    // The address field takes the free width; `toolbar_panel` stops it short of the gap.
    gap(&mut app, "tab view", super::CAPTION_GAP_POINTS as i32);
}

#[test]
fn clicking_close_requests_close() {
    let app = App::default();
    let ctx = app.egui_ctx.clone();
    let close = button_rects(vec2(800.0, 600.0), 1.0)[2].center();
    let button = |pressed| egui::Event::PointerButton {
        pos: close,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let frame = |events: Vec<egui::Event>| {
        let input = egui::RawInput { events, ..screen_input() };
        ctx.run_ui(input, |ui| caption_buttons(ui.ctx(), None)).textures_delta.clear();
    };
    frame(vec![]);
    frame(vec![egui::Event::PointerMoved(close)]);
    assert!(!app.take_close_request());
    frame(vec![button(true)]);
    frame(vec![button(false)]);
    assert!(app.take_close_request());
    assert!(!app.take_close_request(), "taken once");
}

#[test]
fn caption_buttons_are_not_a_popup_in_the_export() {
    let mut app = App::default();
    let ctx = app.egui_ctx.clone();
    for _ in 0..2 {
        ctx.run_ui(screen_input(), |ui| app.build_ui(ui)).textures_delta.clear();
    }
    assert!(ctx.memory(|m| m.area_rect(caption_id())).is_some(), "the buttons were drawn");
    let popups = app.export_state()["popups"].to_string();
    assert!(!popups.contains("caption_buttons") && !popups.contains(&format!("{:?}", caption_id())), "{popups}");
}

#[test]
fn take_press_toggles_only_its_own_press() {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    let flag = AtomicBool::new(false);
    assert!(!take_press(&flag, true), "no press, no click");
    flag.store(true, Relaxed);
    assert!(take_press(&flag, true), "pressed and released on the button");
    assert!(!flag.load(Relaxed), "the click clears the press");
    flag.store(true, Relaxed);
    assert!(!take_press(&flag, false), "released elsewhere is no click");
    assert!(!flag.load(Relaxed), "and clears the press");
    flag.store(true, Relaxed);
    flag.store(false, Relaxed); // WM_NCMOUSELEAVE
    assert!(!take_press(&flag, true), "a leave cancels the press");
}

#[cfg(windows)]
#[test]
fn hit_codes_match_the_edges_they_name() {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let code = |h| win32::hit_code(h);
    assert_eq!(code(Hit::Client), HTCLIENT);
    assert_eq!(code(Hit::Caption), HTCAPTION);
    assert_eq!(code(Hit::Maximize), HTMAXBUTTON);
    let edges = [
        (North, HTTOP),
        (South, HTBOTTOM),
        (West, HTLEFT),
        (East, HTRIGHT),
        (NorthWest, HTTOPLEFT),
        (NorthEast, HTTOPRIGHT),
        (SouthWest, HTBOTTOMLEFT),
        (SouthEast, HTBOTTOMRIGHT),
    ];
    for (direction, expected) in edges {
        assert_eq!(code(Hit::Edge(direction)), expected, "{direction:?}");
    }
}

/// The caption Area is exactly the buttons' span on every frame and at every size, so it covers none of the toolbar.
#[test]
fn caption_area_is_exactly_the_buttons_span() {
    let ctx = crate::theme::testutil::ctx(true);
    for width in [1280.0, 1600.0, 1000.0] {
        let screen = vec2(width, 800.0);
        let input =
            || egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), screen)), ..Default::default() };
        let mut interactive = Vec::new();
        for _ in 0..3 {
            ctx.run_ui(input(), |ui| caption_buttons(ui.ctx(), None)).textures_delta.clear();
            interactive = interactive_rects(&ctx);
        }
        let [minimize, _, close] = button_rects(screen, 1.0);
        let span = minimize.union(close);
        assert_eq!(ctx.memory(|m| m.area_rect(caption_id())), Some(span), "area at {width}");
        let left_of_buttons = pos2(minimize.min.x - 100.0, CHROME_HEIGHT_POINTS / 2.0);
        let layer = ctx.layer_id_at(left_of_buttons);
        assert!(layer.is_none_or(|l| l.id != caption_id()), "caption layer 100 pt left of the buttons at {width}");
        assert!(interactive.iter().all(|r| span.contains_rect(*r)), "{interactive:?} outside {span:?} at {width}");
    }
}

#[test]
fn tab_never_focuses_a_caption_button() {
    let mut app = App::default();
    let ctx = app.egui_ctx.clone();
    for _ in 0..2 {
        ctx.run_ui(screen_input(), |ui| app.build_ui(ui)).textures_delta.clear();
    }
    let widgets = crate::identity::widget_rects(&ctx);
    let buttons: Vec<egui::Id> = widgets.iter().filter(|w| w.layer_id.id == caption_id()).map(|w| w.id).collect();
    assert!(buttons.len() >= 3, "{buttons:?}");
    let tab = egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    };
    for press in 0..30 {
        let input = egui::RawInput { events: vec![tab.clone()], ..screen_input() };
        ctx.run_ui(input, |ui| app.build_ui(ui)).textures_delta.clear();
        let focused = ctx.memory(|m| m.focused());
        assert!(focused.is_none_or(|f| !buttons.contains(&f)), "Tab press {press} focused a caption button");
    }
}

#[test]
fn frame_press_decides_drag_resize_and_double_click() {
    use crate::click_count::MULTI_CLICK_TIME;
    use std::time::{Duration, Instant};
    let size = vec2(800.0, 600.0);
    let band = pos2(400.0, CHROME_HEIGHT_POINTS / 2.0);
    let t0 = Instant::now();
    let mut last = None;
    let mut press = |interactive: &[Rect], p, t| frame_press(size, 1.0, false, interactive, p, t, &mut last);
    assert_eq!(press(&[], band, t0), Some(FrameAction::Drag));
    assert_eq!(press(&[], band, t0 + Duration::from_millis(100)), Some(FrameAction::ToggleMaximize));
    assert_eq!(press(&[], band, t0 + Duration::from_millis(150)), Some(FrameAction::Drag));
    assert_eq!(press(&[], pos2(799.0, 300.0), t0), Some(FrameAction::Resize(East)));
    assert_eq!(press(&[], pos2(400.0, 300.0), t0), None);
    let r = Rect::from_min_size(pos2(380.0, 10.0), vec2(40.0, 20.0));
    assert_eq!(press(&[r], band, t0), None);
    let later = t0 + MULTI_CLICK_TIME + Duration::from_millis(200);
    assert_eq!(press(&[], band, later), Some(FrameAction::Drag));
}

/// A press the frame took reaches the popups' shared outside-click check (`clicked_outside_popup`) as a click outside,
/// for the one pass that carries it, even for a popup covering the window, and clicks no widget, even one under the
/// press (the maximize button, a view under a resize edge). In `hold_focus` a focused field keeps its focus, as on a
/// native title bar; without it egui's own rule drops it.
#[test]
fn a_frame_press_is_a_click_outside_that_clicks_nothing() {
    let ctx = egui::Context::default();
    let popup = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
    let field = egui::Id::new("field");
    let clicks = std::cell::Cell::new(0);
    // One pass, held when it carries a frame press as the event loop runs it; whether it saw a click outside the popup.
    let frame = |events: Vec<egui::Event>, hold: bool| {
        let mut outside = false;
        let mut output = hold_focus(&ctx, hold, || {
            ctx.run_ui(egui::RawInput { events, ..screen_input() }, |ui| {
                ui.add(egui::TextEdit::singleline(&mut String::new()).id(field));
                outside = crate::popups::clicked_outside_popup(ui, popup, None);
                let whole = ui.allocate_rect(ui.max_rect(), egui::Sense::click());
                clicks.set(clicks.get() + whole.clicked() as u32 + whole.secondary_clicked() as u32);
            })
        });
        output.textures_delta.clear();
        outside
    };
    let press = || outside_click(egui::Modifiers::NONE);
    frame(vec![egui::Event::PointerMoved(pos2(400.0, 300.0))], false);
    ctx.memory_mut(|m| m.request_focus(field));
    assert!(!frame(vec![], false));
    assert!(frame(press(), true), "a click outside the popup");
    assert!(!frame(vec![], false), "for one pass only");
    assert_eq!(clicks.get(), 0, "the widget covering the window was not clicked");
    assert!(ctx.memory(|m| m.has_focus(field)), "held: the field keeps focus");
    assert_eq!(ctx.input(|i| i.pointer.latest_pos()), None, "the pointer is gone until the next move");
    assert_eq!(ctx.options(|o| o.input_options.surrender_focus_on), egui::SurrenderFocusOn::Clicks, "restored");
    frame(press(), false);
    assert!(!ctx.memory(|m| m.has_focus(field)), "not held: egui's own rule drops it");
}
