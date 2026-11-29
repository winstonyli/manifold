use egui::{pos2, vec2, Rect};
use winit::window::ResizeDirection::*;

use super::*;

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
