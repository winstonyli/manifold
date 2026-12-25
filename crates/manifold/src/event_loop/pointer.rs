//! The page's pointer: which tab, if any, owns it, and the press gesture. The rule (`point_owner`) is one position
//! test (the pointer is over the page and nothing egui draws covers it) on the focused tab that shows a view
//! (`focused_view_tab`); presses, the wheel and moves go to its answer, so the page and egui never both act on one
//! event. A press starts a gesture (`Press`): a page gesture sends every move and the release of its buttons to the
//! tab wherever the pointer goes, as a browser keeps a drag, and an app gesture, begun on anything egui draws, keeps
//! the page out until it ends. A gesture whose tab stops qualifying is cancelled (`PointerCancel`), so the engine
//! never keeps a button the app has let go.

use super::*;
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

    /// Whether the pointer at `(x, y)` (physical window pixels) is over the primary pane's content: inside the window
    /// (the size `viewport.rs` reads), below the chrome and, while a split is open, left of its divider.
    pub(super) fn pointer_in_content(&self, x: f64, y: f64) -> bool {
        let size = self.window_size_px();
        let in_primary_pane = self.split_divider_x_px().is_none_or(|divider| x < divider);
        let in_window = x >= 0.0 && x < size.width as f64 && y < size.height as f64;
        in_window && y >= self.chrome_height_px() as f64 && in_primary_pane
    }

    /// The tab the app shows as a page: Tab view with no transition running, and the focused node a tab whose view
    /// is shown (a JSON or other view egui draws is not one; a hidden tab focused since the last frame is shown only
    /// by the next).
    pub(crate) fn focused_view_tab(&self) -> Option<NodeId> {
        if !self.showing_tab_view() || self.transition.is_some() {
            return None;
        }
        let id = self.focused?;
        self.nodes.get(&id)?.as_tab()?.tab.shown().then_some(id)
    }

    /// Who gets a press, the wheel or a move outside a page gesture: `None` during an app gesture, else the focused
    /// view tab when the pointer is over the page (inside the window, over the content, and not under anything egui
    /// draws above the background). Read after `settle_press`, so during a page gesture it is the gesture's tab or
    /// `None`.
    pub(crate) fn point_owner(&self) -> Option<NodeId> {
        if self.page_input.press.is_some_and(|p| p.page.is_none()) || !self.page_input.pointer_inside {
            return None;
        }
        let (x, y) = self.page_input.cursor_pos;
        let ppp = self.ppp();
        let over_page = self.pointer_in_content(x, y)
            && !crate::input::covered(&self.egui_ctx, egui::pos2((x / ppp) as f32, (y / ppp) as f32));
        // An ask over the tab holds its page's pointer (`tab_shows_ask`).
        over_page.then(|| self.focused_view_tab()).flatten().filter(|&id| !self.tab_shows_ask(id))
    }

    /// Ends a page gesture whose tab is no longer the focused view tab or now shows an ask, with a cancel while the
    /// old tab can still hear it. Runs first in each pointer event and once per frame before `sync_tab_visibility`.
    pub(crate) fn settle_press(&mut self) {
        if let Some(page) = self.page_input.press.and_then(|p| p.page) {
            if self.focused_view_tab() != Some(page) || self.tab_shows_ask(page) {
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
            _ => (self.point_owner(), 0),
        };
        if let Some(id) = target {
            let (modifiers, top) = (self.page_modifiers(), self.chrome_height_px() as f64);
            if let Some(node) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) {
                node.tab.send_move((x, y), top, buttons, modifiers);
            }
        }
    }

    /// Once per frame, after `sync_tab_visibility`: when the rule holds with no page gesture, sends the owner one
    /// move at the pointer if its `hover` is not that point (a focus change, a popup closed, a navigation or a hide
    /// since its last move left it stale; a `ReenterMove` while the tab is armed), then writes the owner's cursor into
    /// `out`. Where the rule fails it writes
    /// nothing, so over the chrome or a popup, even mid page drag, egui's cursor stays.
    pub(crate) fn sync_page_pointer(&mut self, out: &mut egui::PlatformOutput) {
        let Some(id) = self.point_owner() else { return };
        let at = self.page_input.cursor_pos;
        let (modifiers, top) = (self.page_modifiers(), self.chrome_height_px() as f64);
        let idle = self.page_input.press.is_none();
        let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { return };
        if idle && tab.tab.hover != Some(at) {
            tab.tab.send_move(at, top, 0, modifiers);
        }
        out.cursor_icon = page_cursor_icon(tab.tab.cursor);
    }

    /// `consumed_by_egui` gates only the back and forward buttons, which are app navigation, not page input.
    pub(super) fn on_mouse_input(&mut self, state: ElementState, button: WinitMouseButton, consumed_by_egui: bool) {
        if state == ElementState::Pressed && self.showing_tab_view() && !consumed_by_egui {
            self.side_button_nav(button);
        }
        let Some(button) = translate_mouse_button(button) else { return };
        self.settle_press();
        let bit = button.bit();
        let (x, y) = self.page_input.cursor_pos;
        let at = (x, y - self.chrome_height_px() as f64);
        let modifiers = self.page_modifiers();
        match state {
            ElementState::Pressed => {
                // A button already held lost its release: end that gesture, then judge this press with none.
                if self.page_input.press.is_some_and(|p| p.held & bit != 0) {
                    self.cancel_press();
                }
                let Some(id) = self.point_owner() else {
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
                    self.send_input(id, InputEvent::MouseUp { x: at.0, y: at.1, button, modifiers, click_count });
                }
            }
        }
    }

    pub(super) fn on_wheel(&mut self, delta: winit::event::MouseScrollDelta) {
        self.settle_press();
        let Some(id) = self.point_owner() else { return };
        let (x, y) = self.page_input.cursor_pos;
        let modifiers = self.page_modifiers();
        // Passed on in the device's own unit: each view host turns notches or pixels into its engine's unit once
        // (`ScrollDelta`).
        let delta = match delta {
            winit::event::MouseScrollDelta::LineDelta(x, y) => ScrollDelta::Lines { x: x as f64, y: y as f64 },
            winit::event::MouseScrollDelta::PixelDelta(p) => ScrollDelta::Pixels { x: p.x, y: p.y },
        };
        self.send_input(id, InputEvent::Scroll { x, y: y - self.chrome_height_px() as f64, delta, modifiers });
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
