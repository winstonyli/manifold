//! The headless debug commands' input: window events fed by a probe, idle waiters and the timed click.

use crate::*;

impl App {
    /// Feeds a synthetic `WindowEvent` through the exact same handling real
    /// OS input goes through (`Self::window_event`) — used by
    /// `handle_debug_command` for mouse commands, so headless mouse-driven
    /// testing exercises real egui hit-testing/rendering-timing rather than
    /// bypassing it (see `debug`'s doc comment for why this matters:
    /// it's the only way headless testing could have caught the dropdown
    /// click-swallowing bug fixed in the autocomplete feature). A no-op if
    /// the window doesn't exist yet (shouldn't happen in practice — commands
    /// only arrive after `resumed` has created it).
    pub(crate) fn dispatch_window_event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        let Some(window) = &self.window else { return };
        let id = window.id();
        self.window_event(event_loop, id, event);
    }

    /// Debug input that still needs a frame: queued keys, `ADDRESSBAR`
    /// text not typed yet, a focus request, or a screenshot.
    pub(crate) fn debug_input_pending(&self) -> bool {
        !self.debug.debug_input_events.is_empty()
            || self.debug.debug_address_bar_typing.is_some()
            || self.pending_focus == Some(FocusTarget::Omni(Host::Item))
            || self.debug.pending_screenshot.is_some()
    }

    /// What `WAITIDLE` waits for: no debug input still needs a frame, no
    /// view transition is running, the Graph camera isn't easing or gliding (only a frame that draws the Graph
    /// advances it, so in another view it is not waited on), no address-bar suggestion is on its way, egui did not
    /// ask for the next frame at once (`egui_wants_frame`: a fade, hover easing, smooth scroll or a popup still
    /// sizing itself), and neither the focused tab nor the split's pane is loading, waking or short of its first frame.
    /// It must hold for `QUIET_FRAMES` frame ends in a row (see `release_idle_waiters`).
    fn debug_idle(&self) -> bool {
        self.debug_idle_blockers().is_empty()
    }

    /// What keeps `debug_idle` from holding, one name per condition (none when idle); a `WAITIDLE` that times out
    /// prints them.
    pub(crate) fn debug_idle_blockers(&self) -> Vec<&'static str> {
        let shown = || self.focused.into_iter().chain(self.shown_panes()).filter_map(|id| self.nodes.get(&id));
        let tab = |f: fn(&crate::node::TabPayload) -> bool| shown().any(|n| n.as_tab().is_some_and(f));
        [
            (self.debug_input_pending(), "debug input"),
            (self.transition.is_some(), "a view transition"),
            (self.view_mode == ViewMode::Graph && self.camera.is_moving(), "the Graph camera"),
            (self.omni.fetcher.is_busy(), "an address-bar suggestion"),
            (self.omni_popup.fetcher.is_busy(), "an address-popup suggestion"),
            (self.debug.egui_wants_frame, "egui asking for a frame"),
            (self.scoped.pending_closes.iter().any(|c| c.is_probing()), "a close waiting on its pages"),
            (tab(|t| t.loading), "a tab loading"),
            (tab(|t| !t.tab.first_frame.framed()), "a tab short of its first frame"),
            (shown().any(|n| n.as_unloaded().is_some_and(|t| t.state == UnloadedState::Waking)), "a tab waking"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect()
    }

    /// Releases the `WAITIDLE` commands waiting once `debug_idle` has held for `QUIET_FRAMES` frame ends in a row,
    /// and until then asks for the next frame: a headless window draws only when asked, and the camera, queued
    /// input and loads all advance on frames. Several frames, because one that sizes a new card is not the frame
    /// that places it, and a click aimed at what the first drew can miss.
    pub(crate) fn release_idle_waiters(&mut self) {
        const QUIET_FRAMES: u8 = 3;
        self.release_when(
            |app| &mut app.debug.idle_waiters,
            |app| {
                app.debug.idle_frames = if app.debug_idle() { app.debug.idle_frames.saturating_add(1) } else { 0 };
                app.debug.idle_frames >= QUIET_FRAMES
            },
        );
    }

    /// Releases the waiters `waiters` names once `ready` holds, and until then asks for the next frame: a headless
    /// window draws only when asked. `ready` runs only while someone waits.
    fn release_when(
        &mut self,
        waiters: fn(&mut Self) -> &mut crate::debug::reader::Waiters,
        ready: impl FnOnce(&mut Self) -> bool,
    ) {
        if waiters(self).is_empty() {
            return;
        }
        if ready(self) {
            waiters(self).release();
        } else {
            self.ask_frame();
        }
    }

    /// Asks for the next frame on the debug commands' behalf, so it steps the headless clock (`frame_time`).
    pub(crate) fn ask_frame(&mut self) {
        self.debug.clock_step.get_or_insert(crate::frame_time::HEADLESS_FRAME_STEP);
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// Draws a frame now on the debug commands' behalf, stepping the headless clock (`frame_time`).
    pub(crate) fn draw_asked_frame(&mut self, event_loop: &ActiveEventLoop) {
        self.debug.clock_step.get_or_insert(crate::frame_time::HEADLESS_FRAME_STEP);
        self.dispatch_window_event(event_loop, WindowEvent::RedrawRequested);
    }

    /// Whether the page-text index has caught up: every live tab whose text is wanted has the text of the page it
    /// shows, no request is awaited or due, a sync pass has run since the last answer, and the worker has no job
    /// left.
    fn index_settled(&self) -> bool {
        let read =
            self.nodes.iter().all(|(&id, n)| n.as_tab().is_none() || !self.text_wanted(id) || !self.text_is_stale(id));
        read && self.page_text.is_quiet() && self.search.synced() && !self.search.service.busy()
    }

    /// Releases the `WAITINDEX` commands waiting once `index_settled` holds, and until then asks for the next frame
    /// (the sync pass runs on the tick, and a headless window draws only when asked).
    pub(crate) fn release_index_waiters(&mut self) {
        self.release_when(|app| &mut app.debug.index_waiters, |app| app.index_settled());
    }

    /// Moves the pointer to (x, y), then presses and releases `button`
    /// `count` times. All of it lands in one egui frame, so for `count` 2
    /// the second release is always within egui's double-click delay
    /// (0.3 s between frame times). Two `CLICK`s are a frame or more apart,
    /// and a slow headless frame pushes them past that. A double click waits
    /// out the triple-click window of the click before it, or egui would
    /// count it as a triple. Egui measures that window in its own frame times,
    /// so the wait reads egui's `time_since_last_click` (after a frame, so it
    /// is current), which counts every click, not only the debug ones.
    pub(crate) fn debug_click(
        &mut self,
        event_loop: &ActiveEventLoop,
        x: f64,
        y: f64,
        button: WinitMouseButton,
        count: u8,
        ctrl: bool,
    ) {
        // Egui calls a release a triple click when the click before the last was under twice its double-click delay
        // ago, wherever that click was, so a double click needs that long since any earlier click. The margin covers
        // the frame after the wait starting later than the frame read here.
        const TRIPLE_CLICK_WINDOW: f32 = 0.6;
        const MARGIN: f32 = 0.05;
        if count >= 2 {
            // Frames until the window has passed on egui's clock: a headless one steps a frame at a time
            // (`frame_time`), a live one is the wall clock, so it sleeps out the rest first.
            self.draw_asked_frame(event_loop);
            let mut since = self.egui_ctx.input(|i| i.pointer.time_since_last_click());
            while since < TRIPLE_CLICK_WINDOW + MARGIN {
                if !self.headless {
                    std::thread::sleep(std::time::Duration::from_secs_f32(TRIPLE_CLICK_WINDOW + MARGIN - since));
                }
                self.draw_asked_frame(event_loop);
                let before = since;
                since = self.egui_ctx.input(|i| i.pointer.time_since_last_click());
                if since <= before {
                    // No frame ran (a minimized live window ticks instead of drawing): waiting more can't help.
                    break;
                }
            }
        }
        self.dispatch_window_event(
            event_loop,
            WindowEvent::CursorMoved { device_id: DeviceId::dummy(), position: PhysicalPosition::new(x, y) },
        );
        if ctrl {
            self.dispatch_window_event(
                event_loop,
                WindowEvent::ModifiersChanged(winit::keyboard::ModifiersState::CONTROL.into()),
            );
        }
        for _ in 0..count {
            for state in [ElementState::Pressed, ElementState::Released] {
                self.dispatch_window_event(
                    event_loop,
                    WindowEvent::MouseInput { device_id: DeviceId::dummy(), state, button },
                );
            }
        }
        if ctrl {
            // The click's frame, with Ctrl still down, before it is let go.
            self.draw_asked_frame(event_loop);
            self.dispatch_window_event(event_loop, WindowEvent::ModifiersChanged(Default::default()));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::process_manager::ViewKind;
    use crate::session_sync::tests::{add, live_tab, sleeping_tab};
    use crate::store::model::Kind;
    use crate::view_modes::ViewMode;
    use crate::App;

    /// The camera advances only in a frame that draws the Graph, so an ease left running when the view changed
    /// (`NEWTAB`, then `TOGGLEVIEW`) never finishes; `WAITIDLE` must not wait on it there.
    #[test]
    fn a_stalled_graph_ease_does_not_hold_idle_outside_the_graph() {
        let mut app = App::default();
        app.camera.ease_to(egui::Rect::from_min_size(egui::pos2(500.0, 500.0), egui::vec2(100.0, 100.0)), 0.0);
        assert!(app.camera.is_moving());
        app.view_mode = ViewMode::Graph;
        assert!(!app.debug_idle(), "the Graph is drawing it");
        app.view_mode = ViewMode::Item;
        assert!(app.debug_idle(), "nothing will advance it");
    }

    /// At a zoom that draws no header a waking card has no spinner to keep frames coming, so only its state says the
    /// card is about to change (`shots-aa`, 2026-11-06: one run's shot caught it waking, the other's live).
    #[test]
    fn a_waking_focused_tab_holds_idle() {
        let mut app = App::default();
        let id = add(&mut app, Kind::Tab, sleeping_tab("https://a/", "A"));
        app.focused = Some(id);
        assert!(app.debug_idle(), "asleep, nothing will wake it");
        app.wake_focused();
        assert!(!app.debug_idle(), "its engine is starting");
    }

    /// A pane with no frame yet draws its placeholder, and nothing asks for a frame while the engine paints
    /// (`shots-aa`, 2026-11-06: `tabview-split`, now `tabview-panes`, was shot with an empty pane once `SLEEP` stopped
    /// covering for it).
    #[test]
    fn a_pane_holds_idle_until_its_first_frame() {
        let mut app = App::default();
        let beside = add(&mut app, Kind::Tab, sleeping_tab("https://b/", "B"));
        let (id, _peer) = live_tab(&mut app, ViewKind::Webview2, "https://a/");
        app.layouts.place(beside, crate::panes::Axis::Row, id);
        app.focused = Some(beside);
        app.view_mode = ViewMode::Item;
        assert_eq!(app.debug_idle_blockers(), ["a tab short of its first frame"], "its page hasn't painted");
        let now = std::time::Instant::now();
        app.note_tab_frame(id, now);
        app.sync_tab_visibility(false, now + std::time::Duration::from_secs(1));
        assert!(app.debug_idle(), "its first frame settled");
    }
}
