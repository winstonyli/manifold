//! The list of a page's `<select>` (`Ask::Select`): an app popup under the element, flipped above when it does not
//! fit. `App::build_page_dialogs` places it and answers with what it returns.

use super::*;
use manifold_view_protocol::SelectItem;

/// One row's height: the menu rows' (`menu_item_style`).
const ROW_HEIGHT: f32 = 26.0;
/// Rows shown before the list scrolls.
const MAX_ROWS: usize = 20;
/// How many pickable rows PageUp and PageDown step.
const PAGE_STEP: isize = 20;
/// The popup frame's margin and stroke, top and bottom, for the flip decision.
const FRAME_HEIGHT: f32 = 10.0;
/// The widest a label makes the list (the element's own width, if wider, wins).
const MAX_WIDTH: f32 = 420.0;

/// A move of the highlight.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    By(isize),
    First,
    Last,
}

fn pickable(item: &SelectItem) -> bool {
    item.enabled && !item.group
}

/// `row` after `step`: only rows the user could pick count, and it stops at the ends. With no highlight, a step
/// forward lands on the first pickable row and one back on the last.
fn step_row(items: &[SelectItem], row: Option<u32>, step: Step) -> Option<u32> {
    let rows: Vec<u32> = (0..items.len() as u32).filter(|&i| pickable(&items[i as usize])).collect();
    if rows.is_empty() {
        return row;
    }
    let at = row.and_then(|r| rows.iter().position(|&p| p == r));
    let to = match (step, at) {
        (Step::First, _) => 0,
        (Step::Last, _) => rows.len() - 1,
        (Step::By(delta), Some(at)) => step_index(at, delta, rows.len(), false),
        (Step::By(delta), None) if delta > 0 => 0,
        (Step::By(_), None) => rows.len() - 1,
    };
    Some(rows[to])
}

/// The list's anchor point and pivot: below `anchor` when the visible rows fit there in `bounds`, else above it when
/// that has more room.
fn placement(bounds: egui::Rect, anchor: egui::Rect, rows: usize) -> (egui::Pos2, egui::Align2) {
    let need = rows.min(MAX_ROWS) as f32 * ROW_HEIGHT + FRAME_HEIGHT;
    let below = bounds.bottom() - anchor.bottom();
    let above = anchor.top() - bounds.top();
    if need > below && above > below {
        (anchor.left_top(), egui::Align2::LEFT_BOTTOM)
    } else {
        (anchor.left_bottom(), egui::Align2::LEFT_TOP)
    }
}

/// A page's `<select>` list under `anchor` (the element's rect in points), as popup `area_id`, kept inside `bounds`
/// (the page's pane). `row` is the highlight (the selected item on open): keys (when `keys`) and the pointer move
/// it. `Some(Some(i))` is item `i` picked, `Some(None)` is a cancel (Escape, a click outside), `None` is still
/// open. Group headers and disabled items are drawn but never picked or highlighted.
pub(crate) fn page_list(
    ui: &mut egui::Ui,
    area_id: &str,
    anchor: egui::Rect,
    bounds: egui::Rect,
    items: &[SelectItem],
    row: &mut Option<u32>,
    keys: bool,
) -> Option<Option<u32>> {
    let mut moved = false;
    let mut result = None;
    if keys {
        let (downs, ups, first, last, page_down, page_up, enter, escape) = ui.input_mut(|i| {
            let none = egui::Modifiers::NONE;
            (
                i.count_and_consume_key(none, egui::Key::ArrowDown),
                i.count_and_consume_key(none, egui::Key::ArrowUp),
                i.consume_key(none, egui::Key::Home),
                i.consume_key(none, egui::Key::End),
                i.consume_key(none, egui::Key::PageDown),
                i.consume_key(none, egui::Key::PageUp),
                i.consume_key(none, egui::Key::Enter),
                i.consume_key(none, egui::Key::Escape),
            )
        });
        let steps = [
            (downs != 0 || ups != 0).then(|| Step::By(downs as isize - ups as isize)),
            first.then_some(Step::First),
            last.then_some(Step::Last),
            page_down.then_some(Step::By(PAGE_STEP)),
            page_up.then_some(Step::By(-PAGE_STEP)),
        ];
        for step in steps.into_iter().flatten() {
            let to = step_row(items, *row, step);
            moved |= to != *row;
            *row = to;
        }
        if enter && row.is_some_and(|r| items.get(r as usize).is_some_and(pickable)) {
            result = Some(*row);
        } else if escape {
            result = Some(None);
        }
    }
    // Scrolls to the highlight on open, then whenever the keys moved it. Not tied to `keys`: a pane without the
    // keys still opens on its selected item.
    let just_opened = popup_just_opened(ui.ctx(), egui::Id::new((area_id, "just_opened")), true);
    let pointer_moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);

    let font = egui::TextStyle::Body.resolve(ui.style());
    let widest = items
        .iter()
        .map(|item| ui.painter().layout_no_wrap(item.label.clone(), font.clone(), egui::Color32::WHITE).size().x)
        .fold(0.0, f32::max);
    let width = (widest + 28.0).min(MAX_WIDTH).max(anchor.width());
    let (pos, pivot) = placement(bounds, anchor, items.len());
    let area = egui::Area::new(egui::Id::new(area_id)).fixed_pos(pos).pivot(pivot).constrain_to(bounds);
    let shown = menu_popup(ui.ctx(), area, 1.0, |ui| {
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        ui.set_width(width);
        // The area lays its contents out inside its last size, so a list taller than that needs the room said.
        ui.set_max_height(MAX_ROWS as f32 * ROW_HEIGHT);
        egui::ScrollArea::vertical().max_height(MAX_ROWS as f32 * ROW_HEIGHT).show(ui, |ui| {
            for (i, item) in items.iter().enumerate() {
                let i = i as u32;
                let sense = if pickable(item) { egui::Sense::click() } else { egui::Sense::hover() };
                let size = egui::vec2(ui.available_width(), ROW_HEIGHT);
                let (rect, response) = ui.allocate_exact_size(size, sense);
                let (kind, enabled) =
                    if item.group { (egui::WidgetType::Label, true) } else { (egui::WidgetType::Button, item.enabled) };
                response.widget_info(|| egui::WidgetInfo::labeled(kind, enabled, &item.label));
                if pickable(item) {
                    if response.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        if pointer_moved {
                            *row = Some(i);
                        }
                    }
                    if response.clicked() {
                        result = Some(Some(i));
                    }
                }
                if *row == Some(i) {
                    if just_opened || moved {
                        response.scroll_to_me(Some(egui::Align::Center));
                    }
                    let fill = ui.visuals().widgets.hovered.weak_bg_fill;
                    ui.painter().rect_filled(rect, egui::CornerRadius::same(5), fill);
                }
                if ui.is_rect_visible(rect) {
                    let visuals = ui.visuals();
                    let (color, indent) = match (item.group, item.enabled) {
                        (true, _) => (visuals.strong_text_color(), 10.0),
                        (false, true) => (visuals.text_color(), 18.0),
                        (false, false) => (visuals.weak_text_color(), 18.0),
                    };
                    let galley =
                        ui.painter().layout(item.label.clone(), font.clone(), color, rect.width() - indent - 8.0);
                    let at = egui::pos2(rect.left() + indent, rect.center().y - galley.size().y / 2.0);
                    ui.painter().with_clip_rect(rect).galley(at, galley, color);
                }
            }
        });
    });
    // The release of the press that opened the list lands on the element, so only a click elsewhere cancels; a new
    // press on the element closes the list, as a browser's own does (the page doesn't get it: an ask holds its
    // pointer). The opening press comes no later than the list's first frame.
    let pressed_element = !just_opened
        && ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| anchor.contains(p)));
    if result.is_none() && (pressed_element || clicked_outside_popup(ui, shown.rect, Some(anchor))) {
        result = Some(None);
    }
    result
}

#[cfg(test)]
mod tests;
