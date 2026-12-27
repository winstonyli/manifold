//! What Tab view draws around its pages: a pane whose tab is starting or whose engine failed, the focused pane's
//! outline, the gaps that resize panes, and the split button's menu.

use super::*;
use crate::panes::{fits_split, Axis};

/// A tab Tab view can hold, whether or not its engine runs.
#[derive(Debug, PartialEq)]
pub(crate) struct PaneTab {
    pub(crate) url: String,
    pub(crate) kind: ViewKind,
    pub(crate) state: PaneState,
}

#[derive(Debug, PartialEq)]
pub(crate) enum PaneState {
    Live,
    /// Its engine is on its way: what the pane says meanwhile.
    Starting(&'static str),
    /// `button` names what trying again does (`App::retry_missing_file`), `None` when nothing would help.
    Failed {
        text: String,
        button: Option<&'static str>,
    },
}

/// Where `event` let a mouse button go.
fn released_at(event: &egui::Event) -> Option<egui::Pos2> {
    match event {
        egui::Event::PointerButton { pos, pressed: false, .. } => Some(*pos),
        _ => None,
    }
}

impl App {
    /// Tab `id` as a pane shows it; `None` when there is no such tab.
    pub(crate) fn pane_tab(&self, id: NodeId) -> Option<PaneTab> {
        let Some(node) = self.nodes.get(&id) else {
            // No card while its engine starts, for the first time or again (then the mirror still has it).
            let spawn = self.spawns.spawning.get(&id)?;
            let state = PaneState::Starting(if self.doc.mirror.has(id) { "Reconnecting…" } else { "Loading…" });
            return Some(PaneTab { url: spawn.url(), kind: spawn.view_kind(), state });
        };
        if let Some(tab) = node.as_tab() {
            return Some(PaneTab { url: tab.url.clone(), kind: tab.tab.kind, state: PaneState::Live });
        }
        let tab = node.as_unloaded()?;
        let kind = self.doc.mirror.view_kind(id);
        let state = match &tab.state {
            UnloadedState::Sleeping | UnloadedState::Waking => PaneState::Starting("Loading…"),
            UnloadedState::Failed(error) => {
                let failure = self.tab_failure(kind, error);
                PaneState::Failed { text: failure.text, button: failure.click.map(|(button, _)| button) }
            }
        };
        Some(PaneTab { url: tab.url.clone(), kind, state })
    }

    /// Draws each pane that has no page to show: a spinner until its first frame, or why its engine failed and the
    /// button that tries again.
    pub(crate) fn build_pane_states(&mut self, ui: &mut egui::Ui) {
        for id in self.shown_panes() {
            let (Some(rect), Some(tab)) = (self.pane_points(id), self.pane_tab(id)) else { continue };
            if tab.state == PaneState::Live && !self.pane_waits_for_frame(id) {
                continue;
            }
            let mut retry = false;
            let at = egui::UiBuilder::new().id_salt(("pane_state", id)).max_rect(rect);
            ui.scope_builder(at.layout(egui::Layout::top_down(egui::Align::Center)), |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(rect));
                if tab.state != PaneState::Live {
                    // Over what the tab's last page left in the pane.
                    ui.painter().rect_filled(rect, 0.0, ui.visuals().panel_fill);
                }
                ui.add_space((rect.height() / 2.0 - 32.0).max(0.0));
                match &tab.state {
                    PaneState::Live => {
                        ui.add(egui::Spinner::new().size(32.0));
                    }
                    PaneState::Starting(label) => {
                        ui.add(egui::Spinner::new().size(32.0));
                        ui.label(*label);
                    }
                    PaneState::Failed { text, button } => {
                        ui.label(text);
                        retry = button.is_some_and(|label| ui.button(label).clicked());
                    }
                }
            });
            if retry {
                self.retry_missing_file(id);
            }
        }
    }

    /// Outlines the focused pane and lets the gaps between panes be dragged. One pane has neither.
    pub(crate) fn build_pane_frame(&mut self, ui: &mut egui::Ui) {
        let arranged = self.arranged();
        if arranged.dividers.is_empty() {
            return;
        }
        let Some(focused) = self.focused else { return };
        let ppp = self.ppp();
        let tabs: Vec<NodeId> = arranged.panes.iter().map(|(id, _)| *id).collect();
        let (mut drag, mut stopped) = (None, false);
        for divider in arranged.dividers {
            // The tabs are part of the name: when the layout changes under a drag, the gap dragged is gone and egui
            // ends the drag, instead of moving whichever gap took its place.
            let id = egui::Id::new(("pane_gap", &tabs, &divider.path, divider.after));
            let rect = divider.rect.points(ppp as f32);
            let (cursor, along): (_, fn(egui::Vec2) -> f32) = match divider.axis {
                Axis::Row => (egui::CursorIcon::ResizeHorizontal, |v| v.x),
                Axis::Column => (egui::CursorIcon::ResizeVertical, |v| v.y),
            };
            let gap = ui.interact(rect, id, egui::Sense::drag());
            // egui also gives a widget the pointer near it, where the page beside the gap has it (`point_owner`).
            let inside = |at: &egui::Pos2| divider.rect.contains(f64::from(at.x) * ppp, f64::from(at.y) * ppp);
            if gap.drag_started() {
                // Where in the gap it was taken: that point stays under the pointer, also back from beyond the stop.
                let origin = ui.input(|i| i.pointer.press_origin()).filter(inside);
                ui.data_mut(|d| d.insert_temp(id, origin.map(|at| at - rect.min)));
            }
            let held = ui.data(|d| d.get_temp::<Option<egui::Vec2>>(id)).flatten();
            let held = held.filter(|_| gap.dragged() || gap.drag_stopped());
            if held.is_some() || (gap.hovered() && gap.hover_pos().as_ref().is_some_and(inside)) {
                ui.ctx().set_cursor_icon(cursor);
                ui.painter().rect_filled(rect, 0.0, accent(ui.visuals()).gamma_multiply(0.5));
            }
            let Some(held) = held else { continue };
            // The frame a drag ends in may also hold moves from before the release, and from after it.
            let pointer = if gap.drag_stopped() {
                stopped = true;
                ui.input(|i| i.events.iter().find_map(released_at))
            } else {
                gap.interact_pointer_pos()
            };
            if let Some(pointer) = pointer {
                let by = along(pointer - rect.min - held);
                drag = Some((divider, (f64::from(by) * ppp).round() as i32));
            }
        }
        if let Some((divider, by)) = drag {
            self.layouts.resize(focused, self.body_px(), ppp, &divider, by);
        }
        if stopped {
            self.save_session();
        }
        if let Some(rect) = self.pane_points(focused) {
            let stroke = egui::Stroke::new(OUTLINE, accent(ui.visuals()));
            ui.painter().rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Outside);
        }
    }

    /// The split button's menu: which side the new pane goes. Either row opens the Ctrl+K box to choose its tab.
    pub(super) fn build_split_menu(&mut self, ui: &egui::Ui, anchor: egui::Rect, focused_id: NodeId, fade: f32) {
        let mut chosen = None;
        let open = self.menus.open_popup == Some(AnchoredPopup::Split);
        let area = egui::Area::new(egui::Id::new("split_menu")).fixed_pos(anchor.left_bottom()).interactable(open);
        let area = menu_popup(ui.ctx(), area, fade, |ui| {
            for (label, axis) in [("Split right", Axis::Row), ("Split down", Axis::Column)] {
                let fits = self.pane_px(focused_id).is_some_and(|pane| fits_split(pane, axis, self.ppp()));
                let row = ui.add_enabled(fits, egui::Button::new(label));
                if fits {
                    nav_row(ui, &row);
                }
                if row.on_disabled_hover_text("This pane is too small to split").clicked() {
                    chosen = Some(axis);
                }
            }
            list_row_nav(ui, open);
        });
        let outside = clicked_outside_popup(ui, area.rect, Some(anchor));
        settle_popup(&mut self.menus.open_popup, AnchoredPopup::Split, chosen.is_some(), outside);
        if let Some(axis) = chosen {
            self.open_place_popup(axis);
        }
    }
}

/// How wide the focused pane's outline is, in points: `panes` keeps that much free around the panes.
const OUTLINE: f32 = 2.0;

#[cfg(test)]
mod tests;
