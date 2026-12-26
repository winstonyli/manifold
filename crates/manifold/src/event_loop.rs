//! The winit event loop: the ApplicationHandler impl, each frame's egui
//! pass and render, window-event dispatch, the headless debug commands and
//! the engine processes' messages.

use super::*;
use crate::tabs::{AfterCrash, Held, LeftClosed};
use winit::window::Icon;

mod fetchers;
mod frame;
mod pacing;
mod pointer;
mod view_ipc;
mod view_message;

pub(crate) use fetchers::Workers;
pub(crate) use pacing::*;

/// What the window events leave for forwarding input to pages (`App::page_input`).
#[derive(Default)]
pub(crate) struct PageInput {
    /// The last real `CursorMoved` position, in physical pixels.
    pub(crate) cursor_pos: (f64, f64),
    /// Whether the pointer is in the window: no `CursorLeft` since the last move or enter (`pointer`).
    pub(crate) pointer_inside: bool,
    /// The page's press: the tab its buttons went down on and which are still down (`pointer`).
    pub(crate) press: Option<pointer::Press>,
    /// Bitflags (see `manifold_view_protocol::modifiers`), tracked from winit's
    /// `WindowEvent::ModifiersChanged` so every forwarded `KeyDown`/`KeyUp`
    /// carries the modifier state at the time of that key, not just the
    /// currently-pressed key itself.
    pub(crate) key_modifiers: u8,
    /// Click counts for page presses (`InputEvent::MouseDown::click_count`).
    pub(crate) click_counter: click_count::ClickCounter,
    /// The keys whose press the page got: a release reaches the page exactly when its key is here (`page_key`).
    pub(crate) keys_down: std::collections::HashSet<WinitKeyCode>,
    /// The app window's handle for the hosts it owns (`native_host`).
    pub(crate) native: crate::native_host::NativeHost,
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        // Undecorated: the app draws its own caption buttons (`window_frame`).
        let mut attrs = Window::default_attributes()
            .with_title("manifold")
            .with_window_icon(load_app_icon())
            .with_decorations(false);
        if self.headless {
            // NOT `.with_visible(false)`: found live that a genuinely
            // invisible window's swapchain never successfully acquires a
            // frame on Windows (DWM permanently reports it occluded, so
            // `Surface::get_current_texture()` never returns `Success` —
            // confirmed by instrumenting `gpu::GpuState::render` and seeing
            // it bail out at that exact point on *every* frame, forever).
            // Positioning a real, visible-but-off-screen window instead
            // keeps DWM compositing it normally (frames actually render,
            // screenshots actually work) while it never overlaps the user's
            // actual screen — solving the real problem (focus/visual
            // contention with the user's own desktop use) without hitting
            // this platform limitation. `with_skip_taskbar` keeps it out of
            // the taskbar/alt-tab list since there's nothing to switch to.
            // `with_active(false)`: shown with `SW_SHOWNOACTIVATE` rather than winit's
            // default `SW_SHOW`, which activated it and, whenever Windows allowed it, took
            // the OS foreground from the user's own app (scripts/foreground-watch.ps1).
            attrs = attrs.with_position(winit::dpi::PhysicalPosition::new(-32000, -32000)).with_active(false);
            // A Windows-only window attribute; elsewhere the headless window shows in the task list.
            #[cfg(windows)]
            {
                attrs = attrs.with_skip_taskbar(true);
            }
        } else {
            // The shadow stays on the undecorated window; `window_frame::win32::install` removes the DWM border.
            #[cfg(windows)]
            {
                use winit::platform::windows::WindowAttributesExtWindows;
                attrs = attrs.with_undecorated_shadow(true);
            }
            // Restore the window to where the user last left it -- see
            // `Settings::window_width`'s own doc comment for why this is
            // `LogicalSize`, not `PhysicalSize`: winit/Windows converts a
            // logical size to whatever physical size is correct for the
            // monitor the window actually lands on, rather than reapplying
            // a stale physical pixel count that Per-Monitor-V2 would then
            // rescale (and this app would then re-save, compounding it
            // further on every launch). `None` (no saved geometry yet)
            // just leaves `attrs` untouched, falling back to winit's own
            // default the same as before this existed.
            if let (Some(width), Some(height)) = (self.settings.value.window_width, self.settings.value.window_height) {
                attrs = attrs.with_inner_size(winit::dpi::LogicalSize::new(width as f64, height as f64));
            }
            if let (Some(x), Some(y)) = (self.settings.value.window_x, self.settings.value.window_y) {
                attrs = attrs.with_position(winit::dpi::PhysicalPosition::new(x, y));
            }
        }
        // The accesskit adapter must exist before the window is shown, so the real window is
        // created hidden and shown once it is wired up (the headless one stays as it is: no
        // screen reader there).
        let real_window = !self.headless;
        let window = Arc::new(event_loop.create_window(attrs.with_visible(!real_window)).expect("create window"));
        window.set_theme(window_theme(self.settings.value.theme));
        self.gpu = Some(GpuState::new(window.clone()));
        let mut egui_state = egui_winit::State::new(
            self.egui_ctx.clone(),
            egui::ViewportId::ROOT,
            window.as_ref(),
            Some(window.scale_factor() as f32),
            window.theme(),
            None,
        );
        if real_window {
            if let Some(proxy) = self.event_proxy.clone() {
                egui_state.init_accesskit(event_loop, window.as_ref(), proxy);
            }
            // Before the first show, so the window never appears with the system border or caption behaviour.
            #[cfg(windows)]
            if let Some(app) = crate::native_host::hwnd_of(&window) {
                crate::window_frame::win32::install(app);
            }
            window.set_visible(true);
        }
        // Debug commands find controls by name in the accesskit tree (`App::debug.controls`), screen reader or not.
        if self.headless || self.debug_commands {
            self.egui_ctx.enable_accesskit();
        }
        if self.headless {
            crate::theme::steady_caret(&self.egui_ctx);
        }
        self.egui_state = Some(egui_state);
        self.page_input.native.app_hwnd = crate::native_host::hwnd_of(&window);
        if let Some(app) = self.page_input.native.owner_hwnd(self.headless) {
            crate::native_host::watchdog::start(app);
            #[cfg(windows)]
            {
                if let Some(proxy) = self.event_proxy.clone() {
                    crate::native_host::install(app, proxy);
                }
            }
        }
        self.window = Some(window);
        if !self.headless {
            // One read after the hook is installed, so an app launched into the background starts inactive.
            self.frame_native();
        }
        self.open_store();
        let restored = self.restore_session();
        if self.ensure_default_jar() {
            self.save_session();
        }
        if !restored {
            if self.settings.value.has_shown_first_launch_demo {
                self.spawn_root_tab();
            } else {
                self.spawn_first_launch_demo();
                self.settings.value.has_shown_first_launch_demo = true;
                self.save_settings();
            }
        }
        self.prune_backing_dirs();
        self.request_site_sweep();
    }

    /// A clean exit (a window close, or headless `QUIT`): a window geometry
    /// change still waiting (`flush_pending_settings`), every host ended at
    /// once and its reaper joined with its last cookies (`end_all_hosts`,
    /// `HOST_EXIT_WAIT` at most), the jars and the store's last save and close, then everything tied to the window,
    /// while the event loop still exists. `run_app` drops the event loop (on Wayland, its
    /// display connection) before `main` drops `App`, and egui-winit's
    /// clipboard worker releases its Wayland objects on that connection when
    /// dropped: dropped after it, it crashed with SIGSEGV on every quit under
    /// WSLg. Children before the window: egui's state and the surface hold
    /// handles to it.
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        telemetry::flush();
        self.flush_pending_settings();
        self.end_all_hosts();
        self.apply_done(process_manager::join_reapers(true));
        self.flush_dirty_jars(None); // the last pulls' changes, and any round still open
        self.close_store();
        self.egui_state = None;
        self.gpu = None;
        self.window = None;
    }

    /// Paces the loop: every state says how long it waits (`ControlFlow`), so none is left polling by default.
    ///
    /// A minimized window shows nothing, so instead of redrawing every frame the loop sleeps and ticks every
    /// `BOOKKEEPING_TICK`: just the work that doesn't need a frame (engine messages, store, idle sleep), no egui pass
    /// and no present. Polling a minimized window costs about 16% of a core.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let minimized = self.is_minimized();
        let flow = if minimized {
            self.minimized_tick();
            ControlFlow::WaitUntil(std::time::Instant::now() + BOOKKEEPING_TICK)
        } else if self.headless {
            // It draws only when a command, an engine or the OS asks, and each of those wakes the loop. Polling here
            // held a core for as long as a script slept.
            ControlFlow::WaitUntil(std::time::Instant::now() + BOOKKEEPING_TICK)
        } else if self.pacing.was_minimized {
            // The next frame's `sync_tab_visibility` shows the tabs on screen again.
            self.redraw_and_poll()
        } else if self.is_idle() {
            // Nothing changed for a while: draw at `IDLE_FRAME` (or sooner when egui asks) instead of
            // every vsync (a frame costs ~4 ms of CPU in the present wait
            // even when nothing moved). Any event wakes the loop at once.
            let now = std::time::Instant::now();
            if now >= self.pacing.next_idle_frame {
                self.pacing.next_idle_frame = now + self.pacing.idle_interval;
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            ControlFlow::WaitUntil(self.pacing.next_idle_frame)
        } else {
            let due = if self.present_blocks() { None } else { Some(self.pacing.last_present + self.frame_interval()) };
            match due.filter(|d| std::time::Instant::now() < *d) {
                Some(due) => ControlFlow::WaitUntil(due),
                None => self.redraw_and_poll(),
            }
        };
        event_loop.set_control_flow(flow);
        self.pacing.was_minimized = minimized;
        self.release_expired_cookie_holds();
        if self.cookies.jar_last_pull.is_none_or(|t| t.elapsed() >= JAR_PULL_EVERY) {
            self.jar_pull_all();
            self.cookies.jar_last_pull = Some(std::time::Instant::now());
        }
        // Ended hosts' last pulls, once their reapers finish; then their profiles, no longer live, may be swept.
        let done = process_manager::join_reapers(false);
        let any = !done.is_empty();
        self.apply_done(done);
        if any {
            self.request_site_sweep();
        }
        self.seat_sweep();
        // A pull round's changed jars, once its replies are in or `JAR_FLUSH_AFTER` has passed. The loop wakes at
        // least every `IDLE_FRAME` or `BOOKKEEPING_TICK` (100 ms), so a due jar is written about 100 ms later at most
        // while the loop turns (a modal file dialog or a long frame holds it).
        self.flush_dirty_jars(Some(std::time::Instant::now()));
        // A window drag's geometry, once it has been quiet for `SETTINGS_SAVE_DELAY`. The loop wakes at least
        // every idle frame or `BOOKKEEPING_TICK`, so it lands within about a second.
        self.flush_settings_if_due(std::time::Instant::now());
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        if is_activity(&event) {
            tracing::trace!(target: "input", "user event");
            self.mark_active();
        }
        match event {
            UserEvent::ViewMessage => self.on_view_wake(),
            UserEvent::Foreground(foreground) => self.note_foreground(foreground),
            UserEvent::Passkey(verified) => self.passkey_verified(verified),
            UserEvent::Accessibility(event) => {
                use egui_winit::accesskit_winit::WindowEvent as A11y;
                match event.window_event {
                    A11y::InitialTreeRequested => {
                        self.egui_ctx.enable_accesskit();
                        self.egui_ctx.request_repaint();
                    }
                    A11y::ActionRequested(request) => {
                        if let Some(state) = self.egui_state.as_mut() {
                            state.on_accesskit_action_request(request);
                        }
                        self.egui_ctx.request_repaint();
                    }
                    A11y::AccessibilityDeactivated if !(self.headless || self.debug_commands) => {
                        self.egui_ctx.disable_accesskit()
                    }
                    A11y::AccessibilityDeactivated => {}
                }
            }
            UserEvent::Debug(cmd) => {
                // Pointer input is hit-tested against the last frame's widgets, so draw the current state first
                // (`DebugJob::pointer`).
                let pointer = cmd.pointer;
                if self.headless && pointer {
                    self.draw_asked_frame(event_loop);
                }
                self.run_debug_job(event_loop, cmd);
                // The off-screen headless window can get `RedrawRequested`
                // (WM_PAINT) only sporadically -- measured ~40 frames in
                // 20 s under load (another process on the GPU, engines
                // starting), ~60 fps on a quiet machine -- so several commands could
                // land in one frame: a `MOUSEDOWN` and the `MOUSEMOVE`s after
                // it were hit-tested at the pointer's final position, turning
                // a card drag into a background pan. Rendering a frame right
                // here gives every command its own frame.
                if self.headless {
                    self.draw_asked_frame(event_loop);
                }
            }
            UserEvent::TabSpawned(outcome) => self.handle_tab_spawn_result(*outcome),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        #[cfg(not(windows))]
        if self.frame_press_taken(&event) {
            return;
        }
        let consumed_by_egui = match (&mut self.egui_state, &self.window) {
            (Some(state), Some(window)) => state.on_window_event(window.as_ref(), &event).consumed,
            _ => false,
        };
        let in_tab_view = self.showing_tab_view();
        if !matches!(event, WindowEvent::RedrawRequested) {
            // Keyboard events are named (a key, held modifiers, focus), so a trace shows what the app's keyboard
            // state was built from; the rest stay anonymous.
            tracing::trace!(target: "input", label = crate::input::key_label(&event).as_str());
            self.mark_active();
        }

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Focused(focused) => {
                if focused {
                    self.reconcile_modifiers_on_focus();
                }
                self.on_focused(focused);
            }
            WindowEvent::ScaleFactorChanged { .. } => self.on_scale_factor_changed(),
            WindowEvent::Resized(size) => self.on_resized(size),
            WindowEvent::Moved(position) => {
                if !self.headless {
                    self.settings.value.window_x = Some(position.x);
                    self.settings.value.window_y = Some(position.y);
                    self.note_settings_changed();
                }
                self.place_native();
            }
            WindowEvent::CursorMoved { position, .. } => self.on_cursor_moved(position.x, position.y),
            WindowEvent::CursorLeft { .. } => self.on_cursor_left(),
            WindowEvent::CursorEntered { .. } => self.on_cursor_entered(),
            // The page never receives the drop (spec "Drag and drop").
            // winit 0.30 sends no `CursorMoved` during an OLE drag, so the
            // drop point is read from the OS (`cursor_point`), falling back
            // to the last real `CursorMoved` off Windows or if that read
            // fails. `render_frame` saves once per batch (`drop_batch`).
            WindowEvent::DroppedFile(path) => {
                let point = self.cursor_point().unwrap_or_else(|| self.last_pointer_point());
                self.drop_file(path, point);
            }
            WindowEvent::MouseInput { state, button, .. } => self.on_mouse_input(state, button, consumed_by_egui),
            WindowEvent::MouseWheel { delta, .. } => self.on_wheel(delta),
            WindowEvent::ModifiersChanged(new_modifiers) => {
                self.page_input.key_modifiers = winit_modifiers_to_bits(new_modifiers.state());
            }
            WindowEvent::KeyboardInput { event, .. } => self.on_key(&event, in_tab_view && !consumed_by_egui),
            // No frame while minimized, and no `request_redraw`, so the loop
            // stops spinning; `about_to_wait` ticks it instead.
            WindowEvent::RedrawRequested if self.is_minimized() => {}
            WindowEvent::RedrawRequested => {
                let _frame = tracing::info_span!("frame").entered();
                self.poll_store();
                self.poll_trail_focus();
                self.poll_view_installs();
                self.sync_host_settings();
                let focused_tab = self
                    .focused
                    .and_then(|id| self.nodes.get(&id))
                    .and_then(|n| n.as_tab())
                    .map(|t| format!("{:?} {}", t.tab.kind, crash_report::redacted_url(&t.url)));
                crash_report::record_state(format!(
                    "view_mode={:?} headless={} node_count={} focused_tab={:?}",
                    self.view_mode,
                    self.headless,
                    self.nodes.len(),
                    focused_tab
                ));
                self.drain_tab_events();
                // Ends a finished `Transition` first, on this frame's time.
                let egui_output = tracing::info_span!("egui").in_scope(|| self.run_egui_frame());
                // The close button; `draw_asked_frame` (headless) comes through here too.
                if self.take_close_request() {
                    event_loop.exit();
                }
                // egui asks for the next frame itself while something it
                // draws is animating.
                let repaint_in =
                    egui_output.as_ref().and_then(|o| o.viewport_output.values().map(|v| v.repaint_delay).min());
                self.debug.egui_wants_frame = repaint_in.is_some_and(|d| d.is_zero());
                if self.debug.egui_wants_frame {
                    // What keeps an idle window drawing: the `request_repaint` call sites, as `file:line reason`.
                    if tracing::enabled!(target: "repaint", tracing::Level::TRACE) {
                        let causes: Vec<String> =
                            self.egui_ctx.repaint_causes().iter().map(ToString::to_string).collect();
                        tracing::trace!(target: "repaint", label = causes.join(" | ").as_str());
                    }
                }
                // An animation asking for the next frame at once is drawn at the display's rate, not counted as
                // activity: a blinking caret asks every half second, and counting it kept the loop out of idle.
                let animation_pace = self.frame_interval();
                self.pacing.idle_interval = repaint_in.map_or(IDLE_FRAME, |d| d.max(animation_pace).min(IDLE_FRAME));

                tracing::info_span!("render").in_scope(|| self.render_frame(egui_output));
                self.pacing.last_present = std::time::Instant::now();
                if !self.is_idle() && self.present_blocks() {
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }

                self.headless_end_of_frame(event_loop);
            }
            _ => {}
        }
    }
}

impl App {
    fn focused_tab_mut(&mut self) -> Option<&mut TabPayload> {
        let id = self.focused?;
        self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut())
    }

    fn resize_panes(&mut self) {
        if let Some(id) = self.focused {
            self.send_resize_to(id);
        }
        if let Some(id) = self.split_tab {
            self.send_resize_to(id);
        }
    }

    /// Fires when the window moves to a monitor with a different
    /// scale factor (also on a live resolution/scaling change).
    /// Confirmed live this was a real gap, not just theoretical:
    /// instrumenting a live cross-monitor drag showed a transitional
    /// `send_resize_to` call computed with the size already updated
    /// for the new monitor but `window.scale_factor()` still
    /// reporting the *old* monitor's value -- a genuine race between
    /// winit's size and scale-factor updates that `Resized` alone
    /// doesn't protect against. This handler re-triggers the same
    /// tab-resize notification `Resized` does, so whichever event
    /// actually lands last with the fully-settled state (typically
    /// this one, since it specifically announces the scale change
    /// completed) corrects any bad intermediate value the other
    /// sent. `window.inner_size()` (not the stale pre-change size)
    /// is used for the GPU surface for the same reason.
    pub(crate) fn on_scale_factor_changed(&mut self) {
        if let Some(gpu) = &mut self.gpu {
            if let Some(size) = self.window.as_ref().map(|w| w.inner_size()) {
                gpu.resize(size.width, size.height);
            }
        }
        self.resize_panes();
        self.place_native();
    }

    fn on_resized(&mut self, size: winit::dpi::PhysicalSize<u32>) {
        if let Some(gpu) = &mut self.gpu {
            gpu.resize(size.width, size.height);
        }
        // A minimized window's size leaves the pane no area, which `send_resize_to` does not send.
        self.resize_panes();
        self.place_native();
        // Not saved in headless mode -- see `Settings::window_width`'s
        // own doc comment for why that would corrupt a real saved
        // geometry with the deliberate off-screen placeholder size.
        // Converted to logical points here (dividing out `ppp`) --
        // see that same doc comment for why saving raw physical
        // pixels compounded into runaway window growth across
        // launches on a mixed-DPI multi-monitor setup. A minimized window's size (0x0, or the 160x28 iconic rect
        // without OS decorations) is not the window's.
        if !self.headless && !self.is_minimized() && size.width > 0 && size.height > 0 {
            let ppp = self.ppp();
            self.settings.value.window_width = Some((size.width as f64 / ppp).round() as u32);
            self.settings.value.window_height = Some((size.height as f64 / ppp).round() as u32);
            self.note_settings_changed();
        }
    }

    /// `to_page`: the tab view is showing and egui didn't take the event.
    fn on_key(&mut self, event: &winit::event::KeyEvent, to_page: bool) {
        let typed = match &event.logical_key {
            winit::keyboard::Key::Character(text) => Some(text.as_str()),
            _ => None,
        };
        self.page_key(event.physical_key, event.state, event.text.as_deref(), typed, to_page, event.repeat);
    }

    /// A press reaches the page only when `to_page`, no shortcut claims it and the focused tab shows no ask; a
    /// press that reaches it joins `keys_down`. A release reaches the page exactly when its key is in `keys_down`,
    /// whatever `to_page` says, so a held key is always let go and a chord's or an ask-time key's release stays home.
    /// `typed` is winit's `logical_key` text, which decides the chord with the physical key (`chord_key`). `repeat` is
    /// winit's: the press is the system's auto-repeat of a held key.
    pub(crate) fn page_key(
        &mut self,
        key: PhysicalKey,
        state: ElementState,
        text: Option<&str>,
        typed: Option<&str>,
        to_page: bool,
        repeat: bool,
    ) {
        let code = match key {
            PhysicalKey::Code(code) => Some(code),
            PhysicalKey::Unidentified(_) => None,
        };
        let modifiers = self.page_input.key_modifiers;
        match state {
            ElementState::Pressed => {
                let held_back = self.focused.is_some_and(|id| self.tab_shows_ask(id));
                if !to_page
                    || held_back
                    || manifold_view_protocol::chord_key(typed, translate_key_code(key))
                        .is_some_and(|k| manifold_view_protocol::app_claims_chord(k, modifiers))
                {
                    return;
                }
                // A key the system says it is repeating, or the page already holds, is no new press (a key held while
                // an ask closed has repeats the page does not hold yet); one with no code cannot be told, so it is
                // never fresh.
                let fresh = !repeat && code.is_some_and(|c| !self.page_input.keys_down.contains(&c));
                let Some(node) = self.focused_tab_mut() else { return };
                let mut sent = false;
                if let Some(key) = translate_key_code(key) {
                    node.tab.send(&HostToView::Input(InputEvent::KeyDown { key, modifiers }));
                    sent = true;
                }
                // The produced text (after layout/shift/dead-key processing) is separate from the physical key
                // above: a page's text field wants this, a shortcut wants the key. winit reports `text` on the
                // press only.
                for ch in text.unwrap_or_default().chars() {
                    node.tab.send(&HostToView::Input(InputEvent::Char { codepoint: ch as u32 }));
                    sent = true;
                }
                if let Some(code) = code {
                    self.page_input.keys_down.insert(code);
                }
                // A fresh press the page got renews its turn (`turn.rs`); a held key's repeats do not.
                if let Some(id) = self.focused.filter(|_| fresh && sent) {
                    self.renew_turn_by_input(id);
                }
            }
            ElementState::Released => {
                if !code.is_some_and(|c| self.page_input.keys_down.remove(&c)) {
                    return;
                }
                if let (Some(node), Some(key)) = (self.focused_tab_mut(), translate_key_code(key)) {
                    node.tab.send(&HostToView::Input(InputEvent::KeyUp { key, modifiers }));
                }
            }
        }
    }
}

/// The app's own window/taskbar icon -- embedded at compile time (`include_
/// bytes!`, same posture `IBMPlexSerif-Regular.ttf` already uses) rather
/// than loaded from disk at runtime, so the binary stays self-contained.
/// `None` on decode failure rather than panicking -- a missing icon just
/// means winit's own default, not a reason to fail to start.
fn load_app_icon() -> Option<Icon> {
    let bytes = include_bytes!("../assets/icon/icon-64.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Icon::from_rgba(img.into_raw(), width, height).ok()
}
