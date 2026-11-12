use super::*;
use crate::store::model::ActorId;
use manifold_view_protocol::buttons::{LEFT, MIDDLE, RIGHT};

fn page(n: u64) -> NodeId {
    NodeId { actor: ActorId(1), counter: n }
}

#[test]
fn a_second_button_on_the_same_page_joins_the_press() {
    let p = pressed(None, page(1), LEFT);
    assert_eq!(p, Press { page: page(1), held: LEFT });
    assert_eq!(pressed(Some(p), page(1), RIGHT), Press { page: page(1), held: LEFT | RIGHT });
}

#[test]
fn a_press_on_another_page_leaves_the_first_page_holding_its_buttons() {
    let p = Press { page: page(1), held: LEFT | MIDDLE };
    assert_eq!(pressed(Some(p), page(2), RIGHT), p, "page 1 still gets its releases");
}

#[test]
fn a_held_release_goes_to_the_press_page_and_the_last_ends_the_press() {
    let mut p = Some(Press { page: page(3), held: LEFT | RIGHT });
    assert_eq!(released(&mut p, LEFT), Some(page(3)));
    assert_eq!(p, Some(Press { page: page(3), held: RIGHT }));
    assert_eq!(released(&mut p, RIGHT), Some(page(3)));
    assert_eq!(p, None);
}

#[test]
fn a_release_of_a_button_not_held_has_no_page() {
    let mut p = Some(Press { page: page(3), held: LEFT });
    assert_eq!(released(&mut p, MIDDLE), None);
    assert_eq!(p, Some(Press { page: page(3), held: LEFT }));
    assert_eq!(released(&mut None, LEFT), None);
}

#[test]
fn moves_carry_the_held_set_only_to_the_press_page() {
    let p = Some(Press { page: page(1), held: LEFT | MIDDLE });
    assert_eq!(held_on(p, page(1)), LEFT | MIDDLE);
    assert_eq!(held_on(p, page(2)), 0);
    assert_eq!(held_on(None, page(1)), 0);
}

#[test]
fn content_ends_at_the_window_edges() {
    let app = App::default();
    assert!(app.pointer_in_content(1023.0, 700.0));
    assert!(!app.pointer_in_content(1024.0, 700.0), "the right edge");
    assert!(!app.pointer_in_content(-1.0, 700.0), "left of the window");
    assert!(!app.pointer_in_content(500.0, 768.0), "the bottom edge");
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
