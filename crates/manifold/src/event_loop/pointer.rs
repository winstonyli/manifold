//! The page's pointer: which tab, if any, owns it, and the press gesture. The rule (`point_owner`) is one position
//! test: the tab of the pane under the pointer, when that pane shows its page and nothing egui draws covers it there.
//! Presses, the wheel and moves go to its answer, so the page and egui never both act on one event, and a press first
//! focuses its pane. A press starts a gesture (`Press`): a page gesture sends every move and the release of its
//! buttons to the tab wherever the pointer goes, as a browser keeps a drag, and an app gesture, begun on anything egui
//! draws, keeps the pages out until it ends. A gesture whose tab stops qualifying is cancelled (`PointerCancel`), so
//! the engine never keeps a button the app has let go. Every point a page is sent is relative to its pane.

use super::*;
use crate::native_host::RectPx;
use manifold_view_protocol::PageCursor;

/// The buttons pressed since no button was down and still held (`PageInput::press`). `page` is the tab the gesture's
/// presses went to, `None` for an app gesture; `held` is a `manifold_view_protocol::buttons` set, never empty, and each
/// move to `page` carries it as `InputEvent::MouseMove::buttons`, so hosts keep no button state of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Press {
    pub(crate) page: Option<NodeId>,
    pub(crate) held: u8,
}

impl App {
    /// Linux: whether `event` is a left press the window frame took (a drag or a resize the window manager now owns),
    /// so neither egui nor the page may see it; the grab takes the release.
    #[cfg(not(windows))]
    pub(super) fn frame_press_taken(&self, event: &WindowEvent) -> bool {
        let WindowEvent::MouseInput { state: ElementState::Pressed, button: winit::event::MouseButton::Left, .. } =
            event
        else {
            return false;
        };
        let (x, y) = self.page_input.cursor_pos;
        match (&self.window, self.headless) {
            (Some(window), false) => crate::window_frame::linux_press(window.as_ref(), egui::pos2(x as f32, y as f32)),
            _ => false,
        }
    }

    /// The pane on screen at `point` (physical window pixels), whatever it shows: none in a gap, outside Tab view,
    /// during a transition, and in a minimized window, whose panes have no area.
    fn pane_at(&self, (x, y): (f64, f64)) -> Option<(NodeId, RectPx)> {
        if self.transition.is_some() {
            return None;
        }
        self.arranged().panes.into_iter().find(|(_, pane)| pane.contains(x, y))
    }

    /// The pane under the pointer, when the pointer is inside the window and nothing egui draws above the background is
    /// between them.
    fn open_pane(&self) -> Option<(NodeId, RectPx)> {
        let (x, y) = self.page_input.cursor_pos;
        let ppp = self.ppp();
        let pane = self.page_input.pointer_inside.then(|| self.pane_at((x, y))).flatten()?;
        (!crate::input::covered(&self.egui_ctx, egui::pos2((x / ppp) as f32, (y / ppp) as f32))).then_some(pane)
    }

    /// The pointer relative to tab `id`'s pane.
    fn pointer_in_pane(&self, id: NodeId) -> (f64, f64) {
        // A pane without area shows no page; its gesture's last events still need a point.
        let pane = self.pane_px(id).unwrap_or_else(|| self.body_px());
        within(pane, self.page_input.cursor_pos)
    }

    /// The focused tab when the app shows it as a page (`tab_in_front`; a JSON or other view egui draws is not one, and
    /// a hidden tab focused since the last frame is shown only by the next).
    pub(crate) fn focused_view_tab(&self) -> Option<NodeId> {
        self.focused.filter(|&id| self.tab_in_front(id))
    }

    /// Who gets a press, the wheel or a move outside a page gesture, with its pane: the tab under the pointer
    /// (`open_pane`) when its page is in front and has no ask over it, which holds the page's pointer. `None` during an
    /// app gesture and, during a page gesture, over any page but the gesture's (read after `settle_press`).
    pub(crate) fn point_owner(&self) -> Option<(NodeId, RectPx)> {
        let owner = self.open_pane().filter(|&(id, _)| self.tab_in_front(id) && !self.tab_shows_ask(id))?;
        self.page_input.press.is_none_or(|press| press.page == Some(owner.0)).then_some(owner)
    }

    /// Ends a page gesture whose tab is no longer in front or now shows an ask, with a cancel while the tab can
    /// still hear it. Focus going to another pane does not end it. Runs first in each pointer event and once per frame
    /// before `sync_tab_visibility`.
    pub(crate) fn settle_press(&mut self) {
        if let Some(page) = self.page_input.press.and_then(|p| p.page) {
            if !self.tab_in_front(page) || self.tab_shows_ask(page) {
                self.cancel_press();
            }
        }
    }

    /// Ends the gesture. A page gesture sends its tab, if still live, one `PointerCancel` for the buttons held, which
    /// ends every button the engine holds; an app gesture sends nothing.
    pub(crate) fn cancel_press(&mut self) {
        let Some(Press { page, held }) = self.page_input.press.take() else { return };
        if let Some(id) = page {
            self.send_input(id, InputEvent::PointerCancel { buttons: held });
            // A leave-based cancel clears the page's hover: the next frame the rule holds sends a re-entry move.
            if let Some(node) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) {
                node.tab.clear_hover();
            }
        }
    }

    pub(crate) fn on_cursor_left(&mut self) {
        self.page_input.pointer_inside = false;
    }

    pub(crate) fn on_cursor_entered(&mut self) {
        self.page_input.pointer_inside = true;
    }

    /// A move goes to the gesture's tab during a page gesture (carrying its held buttons, wherever the pointer is),
    /// else to the rule's owner (no button held).
    pub(crate) fn on_cursor_moved(&mut self, x: f64, y: f64) {
        self.page_input.cursor_pos = (x, y);
        self.page_input.pointer_inside = true;
        self.settle_press();
        let (target, buttons) = match self.page_input.press {
            Some(Press { page: Some(page), held }) => (Some(page), held),
            _ => (self.point_owner().map(|(id, _)| id), 0),
        };
        if let Some(id) = target {
            let (modifiers, at) = (self.page_modifiers(), self.pointer_in_pane(id));
            if let Some(node) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) {
                node.tab.send_move(at, buttons, modifiers);
            }
        }
    }

    /// Once per frame, after `sync_tab_visibility`, with no gesture running: a page that last saw the pointer is told
    /// it left once the pointer is over another pane, and the rule's owner gets one move at the pointer if its
    /// `hover` is not that point (its pane moved, or a focus change, a popup closed, a navigation or a hide since
    /// its last move left it stale; a `ReenterMove` while the tab is armed). Then, gesture or not, writes the
    /// owner's cursor into `out`. Where the rule fails it writes nothing, so over the chrome or a popup, even mid
    /// page drag, egui's cursor stays.
    pub(crate) fn sync_page_pointer(&mut self, out: &mut egui::PlatformOutput) {
        let idle = self.page_input.press.is_none();
        if let Some((over, _)) = self.pane_at(self.page_input.cursor_pos).filter(|_| idle) {
            for (&id, node) in &mut self.nodes {
                if let Some(tab) = node.as_tab_mut().filter(|tab| id != over && tab.tab.hover.is_some()) {
                    tab.tab.send_leave();
                }
            }
        }
        let Some((id, pane)) = self.point_owner() else { return };
        let (modifiers, at) = (self.page_modifiers(), within(pane, self.page_input.cursor_pos));
        let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { return };
        if idle && tab.tab.hover != Some(at) {
            tab.tab.send_move(at, 0, modifiers);
        }
        out.cursor_icon = page_cursor_icon(tab.tab.cursor);
    }

    /// A press with no other button down focuses the pane under it, then goes on as any press there. `consumed_by_egui`
    /// gates only the back and forward buttons, which are app navigation, not page input.
    pub(super) fn on_mouse_input(&mut self, state: ElementState, button: WinitMouseButton, consumed_by_egui: bool) {
        self.settle_press();
        let page_button = translate_mouse_button(button);
        if state == ElementState::Pressed {
            // A button already held lost its release: end that gesture, then judge this press with none.
            let held = self.page_input.press.map_or(0, |p| p.held);
            if page_button.is_some_and(|b| held & b.bit() != 0) {
                self.cancel_press();
            }
            if self.page_input.press.is_none() {
                self.focus_pane_at_pointer();
            }
            if self.showing_tab_view() && !consumed_by_egui {
                self.side_button_nav(button);
            }
        }
        let Some(button) = page_button else { return };
        let bit = button.bit();
        let modifiers = self.page_modifiers();
        match state {
            ElementState::Pressed => {
                let Some((id, pane)) = self.point_owner() else {
                    match &mut self.page_input.press {
                        None => {
                            self.page_input.click_counter.reset();
                            self.page_input.press = Some(Press { page: None, held: bit });
                        }
                        Some(Press { page: None, held }) => *held |= bit,
                        // A page gesture: egui's press joins nothing, and its release reaches no tab.
                        Some(_) => {}
                    }
                    return;
                };
                let at = within(pane, self.page_input.cursor_pos);
                let click_count = if self.page_input.press.is_none() {
                    self.page_input.click_counter.press(id, button, at, std::time::Instant::now())
                } else {
                    self.page_input.click_counter.count_for(button)
                };
                let held = self.page_input.press.map_or(0, |p| p.held);
                self.page_input.press = Some(Press { page: Some(id), held: held | bit });
                self.send_input(id, InputEvent::MouseDown { x: at.0, y: at.1, button, modifiers, click_count });
            }
            ElementState::Released => {
                let Some(press) = self.page_input.press.as_mut().filter(|p| p.held & bit != 0) else { return };
                press.held &= !bit;
                let page = press.page;
                if press.held == 0 {
                    self.page_input.press = None;
                }
                if let Some(id) = page {
                    let click_count = self.page_input.click_counter.count_for(button);
                    let at = self.pointer_in_pane(id);
                    self.send_input(id, InputEvent::MouseUp { x: at.0, y: at.1, button, modifiers, click_count });
                }
            }
        }
    }

    /// Focuses the pane under the pointer: open to it, or under the dialog the pane itself shows.
    fn focus_pane_at_pointer(&mut self) {
        let asked = || {
            let ((x, y), ppp) = (self.page_input.cursor_pos, self.ppp());
            let top = self.egui_ctx.layer_id_at(egui::pos2((x / ppp) as f32, (y / ppp) as f32))?;
            self.pane_at((x, y)).filter(|&(id, _)| self.shown_ask_layer(id) == Some(top))
        };
        if let Some((id, _)) = self.open_pane().or_else(asked).filter(|&(id, _)| self.focused != Some(id)) {
            self.set_focused(Some(id));
            self.save_session();
        }
    }

    pub(super) fn on_wheel(&mut self, delta: winit::event::MouseScrollDelta) {
        self.settle_press();
        let Some((id, pane)) = self.point_owner() else { return };
        let (x, y) = within(pane, self.page_input.cursor_pos);
        let modifiers = self.page_modifiers();
        // Passed on in the device's own unit: each view host turns notches or pixels into its engine's unit once
        // (`ScrollDelta`).
        let delta = match delta {
            winit::event::MouseScrollDelta::LineDelta(x, y) => ScrollDelta::Lines { x: x as f64, y: y as f64 },
            winit::event::MouseScrollDelta::PixelDelta(p) => ScrollDelta::Pixels { x: p.x, y: p.y },
        };
        self.send_input(id, InputEvent::Scroll { x, y, delta, modifiers });
    }

    /// Sends tab `id`'s page a press and a release of `button` at `at`, in points from the page's top-left corner:
    /// the click a menu closed by it never let through. Both go through `send_input`, so the press renews the turn.
    pub(crate) fn click_page(&mut self, id: NodeId, at: egui::Pos2, button: MouseButton) {
        let ppp = self.ppp();
        let at = (f64::from(at.x) * ppp, f64::from(at.y) * ppp);
        let modifiers = self.page_modifiers();
        let click_count = self.page_input.click_counter.press(id, button, at, std::time::Instant::now());
        self.send_input(id, InputEvent::MouseDown { x: at.0, y: at.1, button, modifiers, click_count });
        self.send_input(id, InputEvent::MouseUp { x: at.0, y: at.1, button, modifiers, click_count });
    }

    /// Queues `event` for tab `id`'s engine, if it has a live view. A press renews the page's turn.
    fn send_input(&mut self, id: NodeId, event: InputEvent) {
        let press = matches!(event, InputEvent::MouseDown { .. });
        if let Some(node) = self.nodes.get(&id).and_then(|n| n.as_tab()) {
            node.tab.send(&HostToView::Input(event));
            if press {
                self.renew_turn_by_input(id);
            }
        }
    }
}

/// The window point `(x, y)` relative to `pane`'s corner.
fn within(pane: RectPx, (x, y): (f64, f64)) -> (f64, f64) {
    (x - f64::from(pane.x), y - f64::from(pane.y))
}

/// The egui cursor that shows a page's CSS cursor keyword.
fn page_cursor_icon(c: PageCursor) -> egui::CursorIcon {
    use egui::CursorIcon as I;
    match c {
        PageCursor::None => I::None,
        PageCursor::Default => I::Default,
        PageCursor::Pointer => I::PointingHand,
        PageCursor::ContextMenu => I::ContextMenu,
        PageCursor::Help => I::Help,
        PageCursor::Progress => I::Progress,
        PageCursor::Wait => I::Wait,
        PageCursor::Cell => I::Cell,
        PageCursor::Crosshair => I::Crosshair,
        PageCursor::Text => I::Text,
        PageCursor::VerticalText => I::VerticalText,
        PageCursor::Alias => I::Alias,
        PageCursor::Copy => I::Copy,
        PageCursor::Move => I::Move,
        PageCursor::NoDrop => I::NoDrop,
        PageCursor::NotAllowed => I::NotAllowed,
        PageCursor::Grab => I::Grab,
        PageCursor::Grabbing => I::Grabbing,
        PageCursor::EResize => I::ResizeEast,
        PageCursor::NResize => I::ResizeNorth,
        PageCursor::NeResize => I::ResizeNorthEast,
        PageCursor::NwResize => I::ResizeNorthWest,
        PageCursor::SResize => I::ResizeSouth,
        PageCursor::SeResize => I::ResizeSouthEast,
        PageCursor::SwResize => I::ResizeSouthWest,
        PageCursor::WResize => I::ResizeWest,
        PageCursor::EwResize => I::ResizeHorizontal,
        PageCursor::NsResize => I::ResizeVertical,
        PageCursor::NeswResize => I::ResizeNeSw,
        PageCursor::NwseResize => I::ResizeNwSe,
        PageCursor::ColResize => I::ResizeColumn,
        PageCursor::RowResize => I::ResizeRow,
        PageCursor::AllScroll => I::AllScroll,
        PageCursor::ZoomIn => I::ZoomIn,
        PageCursor::ZoomOut => I::ZoomOut,
    }
}

#[cfg(test)]
mod tests;
