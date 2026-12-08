//! Each frame: the egui pass, the render, the OS cursor and window focus, screenshots and the headless end of frame.

use super::*;
use crate::process_manager::runtime::HostRuntime;
use manifold_view_protocol::HostSettings;

impl App {
    /// `RedrawRequested`: builds this frame's UI (`build_ui`), with the
    /// raw input adjusted first. `None` without a window or egui state yet.
    pub(crate) fn run_egui_frame(&mut self) -> Option<egui::FullOutput> {
        match (self.egui_state.take(), self.window.clone()) {
            (Some(mut state), Some(window)) => {
                let mut raw_input = state.take_egui_input(window.as_ref());
                // Taken live too, where the wall clock is the time, so the `SLEEP`s of a live run add up to nothing.
                let step = self.debug.clock_step.take();
                if self.headless {
                    crate::frame_time::headless_input(&self.egui_ctx, &mut raw_input, step);
                } else {
                    crate::frame_time::mark_live(&self.egui_ctx, &raw_input);
                }
                // Before the UI is built and the wheel is mapped below, so a transition that has run its course
                // already shows its destination this frame.
                self.finish_transition_if_done(crate::frame_time::of_input(&self.egui_ctx, &raw_input));
                // `egui::Scene` (the graph view's pan/zoom container)
                // hardcodes ctrl+scroll as its zoom gesture and plain
                // scroll as pan -- not configurable via its builder,
                // since `register_pan_and_zoom` reads
                // `zoom_delta()`/`smooth_scroll_delta()` straight off
                // `InputState`. Forcing every `MouseWheel` event's
                // modifiers to ctrl+command here, before egui ever
                // computes those derived deltas, makes plain scroll
                // register as the zoom gesture instead -- the graph
                // already has a separate pan gesture (dragging empty
                // background), so losing scroll-as-pan costs nothing.
                // Tab view's own page-content scroll is untouched:
                // that's a distinct `InputEvent::Scroll` forwarded to
                // the focused tab's view-host, not egui's Scene.
                // `egui` treats "is this scroll a zoom gesture" as a
                // single frame-wide flag (`InputState::begin_pass`
                // computes it once from the whole event list, not
                // per-widget or per-hover-region) -- forcing it
                // unconditionally would silently zero out
                // `smooth_scroll_delta` for *any* `ScrollArea` shown
                // over Graph view, not just `Scene`. Scoped to
                // `ViewMode::Graph` specifically, so the Settings
                // page's own `ScrollArea` (a separate `ViewMode` now)
                // always keeps normal scroll.
                if self.view_mode == ViewMode::Graph {
                    for event in &mut raw_input.events {
                        if let egui::Event::MouseWheel { modifiers, .. } = event {
                            modifiers.ctrl = true;
                            modifiers.command = true;
                        }
                    }
                }
                // The hidden headless window never has OS focus, and egui
                // reports no widget focus (`Response::has_focus`) in an
                // unfocused window, so the address bar could never take
                // the typed text. A window under `--debug-commands` may
                // not have it either (an elevated profiling task cannot
                // take the foreground).
                if self.headless || self.debug_commands {
                    raw_input.focused = true;
                } else if cfg!(windows) {
                    // The foreground hook owns it (`note_foreground`): a host holding the foreground is still
                    // "focused".
                    raw_input.focused = self.page_input.native.app_active;
                }
                raw_input.events.append(&mut self.debug.debug_input_events);
                self.page_input.native.drain_app_keys(&mut raw_input);
                if self.omni.focused {
                    if let Some(text) = self.debug.debug_address_bar_typing.take() {
                        raw_input.events.push(egui::Event::Text(text));
                    }
                }
                // A press the window frame took, which egui never saw: a click outside everything, so open menus close.
                let frame_press = crate::window_frame::take_frame_press();
                if frame_press {
                    let modifiers = self.egui_ctx.input(|i| i.modifiers);
                    raw_input.events.extend(crate::window_frame::outside_click(modifiers));
                }
                self.update_window_title();
                let ctx = self.egui_ctx.clone();
                let mut output = crate::window_frame::hold_focus(&ctx, frame_press, || {
                    ctx.run_ui(raw_input, |ui| self.build_ui(ui))
                });
                crate::window_frame::update_interactive(&ctx);
                crate::identity::finish_icon_frame(&ctx);
                // Before the hide below, so a cancel reaches a tab this frame stopped showing while it is shown.
                self.settle_press();
                self.sync_tab_visibility(self.is_minimized(), std::time::Instant::now());
                self.sync_page_pointer(&mut output.platform_output);
                #[cfg(not(windows))]
                if !self.headless {
                    crate::window_frame::linux_cursor(&ctx, window.as_ref(), &mut output.platform_output);
                }
                if let Some(update) = &output.platform_output.accesskit_update {
                    self.debug.controls = crate::identity::controls_in(&ctx, update);
                }
                state.handle_platform_output(window.as_ref(), output.platform_output.clone());
                self.egui_state = Some(state);
                Some(output)
            }
            (state, _) => {
                self.egui_state = state;
                None
            }
        }
    }

    /// The content quad's rect(s) (points, screen space) and
    /// which tab's texture to draw at each — a `Transition`
    /// overrides this to one entry, the animated in-between rect
    /// and that tab's id, regardless of `view_mode`; otherwise
    /// the normal Tab-view rule, which is two entries (primary +
    /// secondary, side by side) while a split is open, one
    /// otherwise, none in Graph view.
    pub(crate) fn content_panes_points(&self, ppp: f32) -> Vec<(egui::Rect, egui::Rect, NodeId)> {
        if let Some(transition) = &self.transition {
            // Only a Tab has a GPU pane; an Image's transition is
            // painted through egui instead (see `build_ui`).
            if self.nodes.get(&transition.node_id).is_some_and(|n| n.as_tab().is_some()) {
                let (viewport, clip) = self.transition_content_rects_points(transition);
                vec![(viewport, clip, transition.node_id)]
            } else {
                vec![]
            }
        } else if self.showing_tab_view() {
            let screen = self.window_size_px();
            let top = self.chrome_height_points();
            let full_rect = egui::Rect::from_min_size(
                egui::pos2(0.0, top),
                egui::vec2(screen.width as f32 / ppp, (screen.height as f32 / ppp - top).max(0.0)),
            );
            match (self.focused, self.split_tab) {
                (Some(focused_id), Some(split_id)) => {
                    let mid_x = full_rect.center().x;
                    let left = egui::Rect::from_min_max(full_rect.min, egui::pos2(mid_x, full_rect.max.y));
                    let right = egui::Rect::from_min_max(egui::pos2(mid_x, full_rect.min.y), full_rect.max);
                    vec![(left, left, focused_id), (right, right, split_id)]
                }
                (Some(focused_id), None) => vec![(full_rect, full_rect, focused_id)],
                (None, _) => vec![],
            }
        } else {
            vec![]
        }
    }

    /// `RedrawRequested`: draws the content panes and the egui output,
    /// taking a pending screenshot (and print-to-PDF) along the way.
    pub(crate) fn render_frame(&mut self, egui_output: Option<egui::FullOutput>) {
        self.frame_native();
        // One save for the files dropped since the last frame, then reset
        // here, the one place every frame reaches, so no count goes stale.
        if self.drop_batch > 0 {
            self.save_session();
        }
        self.drop_batch = 0;
        let ppp = self.window.as_ref().map_or(1.0, |w| w.scale_factor()) as f32;
        let content_panes_pts = self.content_panes_points(ppp);
        let px = |rect: &egui::Rect| (rect.min.x * ppp, rect.min.y * ppp, rect.width() * ppp, rect.height() * ppp);
        let content_panes_px: Vec<(gpu::PanePx, NodeId)> = content_panes_pts
            .iter()
            .map(|(viewport, clip, id)| (gpu::PanePx { viewport: px(viewport), clip: px(clip) }, *id))
            .collect();

        let content_on_top = self.transition.is_some();
        // Not taken yet -- a transient surface-acquire failure
        // (Outdated/Occluded/...) means the screenshot was never
        // attempted this frame, and the request must survive to
        // retry on a later one instead of being silently dropped.
        let screenshot_path = self.debug.pending_screenshot.clone();
        let mut lost = None;
        let canvas = crate::theme::palette(&self.egui_ctx.global_style().visuals).canvas;
        if let Some(gpu) = &mut self.gpu {
            let outcome = match egui_output {
                Some(output) => gpu.render(
                    &content_panes_px,
                    content_on_top,
                    Some((&self.egui_ctx, output)),
                    screenshot_path.as_deref(),
                    canvas,
                ),
                None => gpu.render(&content_panes_px, content_on_top, None, screenshot_path.as_deref(), canvas),
            };
            lost = gpu.take_device_lost();
            if outcome.surface_ok {
                self.debug.pending_screenshot = None;
                // The PNG is written by now (`render` saves it). A headless
                // `SCREENSHOT` (one with a waiter) isn't toasted: the toast
                // would sit over the window's bottom-left for 4s, in later
                // screenshots and under the script's next clicks.
                let mut headless = false;
                if outcome.screenshot_result.is_some() {
                    if let Some(waiter) = self.debug.screenshot_waiter.take() {
                        let _ = waiter.send(());
                        headless = true;
                    }
                }
                let screenshot_path = screenshot_path.filter(|_| !headless);
                self.handle_screenshot_result(screenshot_path, outcome.screenshot_result);
            }
        }
        if let Some(message) = lost {
            self.queue_toast(format!("The graphics device was lost ({message}). Restart manifold to draw again."));
        }
    }

    /// The pointer's position (window points) straight from the OS, for
    /// `WindowEvent::DroppedFile` -- winit 0.30 sends no `CursorMoved`
    /// during an OLE drag (`self.page_input.cursor_pos` still holds
    /// wherever the pointer was *before* the drag started), so the drop
    /// point has to be read some other way. `None` off Windows, or if the
    /// window handle/OS call fails; `last_pointer_point` is the fallback.
    #[cfg(target_os = "windows")]
    pub(super) fn cursor_point(&self) -> Option<egui::Pos2> {
        use windows_sys::Win32::{
            Foundation::POINT, Graphics::Gdi::ScreenToClient, UI::WindowsAndMessaging::GetCursorPos,
        };
        let hwnd = self.page_input.native.app_hwnd?;
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY: plain Win32 calls on our own window handle and a local
        // POINT that outlives them both.
        let ok = unsafe { GetCursorPos(&mut p) != 0 && ScreenToClient(hwnd as _, &mut p) != 0 };
        let ppp = self.ppp() as f32;
        ok.then(|| egui::pos2(p.x as f32 / ppp, p.y as f32 / ppp))
    }

    #[cfg(not(target_os = "windows"))]
    pub(super) fn cursor_point(&self) -> Option<egui::Pos2> {
        None
    }

    /// `self.page_input.cursor_pos` (physical pixels, last real `CursorMoved`) as
    /// window points -- the fallback `WindowEvent::DroppedFile` uses when
    /// `cursor_point` can't read the OS cursor position directly.
    pub(super) fn last_pointer_point(&self) -> egui::Pos2 {
        let ppp = self.ppp() as f32;
        egui::pos2(self.page_input.cursor_pos.0 as f32 / ppp, self.page_input.cursor_pos.1 as f32 / ppp)
    }

    /// The app stopped being the active window: the true-to-false edge of `app_active` (`note_foreground`; winit's
    /// `Focused(false)` headless and off Windows, `on_focused`), not a page click that hands the foreground to a host.
    /// A key's up can be lost while the window is in the background (Alt-Tab mid-chord): the
    /// page gets a `KeyUp` for each key it saw go down, or it would see the key stuck. A mouse button's up can be lost
    /// the same way, and egui keeps it down: a connect-drag (and a line press) ends here, or the next ordinary
    /// click would link. A card drag ends as a release where the card is (`release_drag` saves its pos), never as a
    /// drop onto what is under it, and egui's own drag stops too: with the button still down it would carry on, the
    /// card following the pointer again (or a pan going on) until the next real release, which would then drop it.
    /// The page's press is forgotten likewise; its engine gets no release (one outside the view clicks, page cursor
    /// spec "Cancel").
    pub(crate) fn on_window_focus(&mut self, focused: bool) {
        if !focused {
            self.release_page_keys();
            self.cancel_connect();
            self.link.line_press = None;
            if self.interaction.dragging.is_some() {
                self.release_drag();
                self.interaction.drag_origin.clear();
            }
            // Clears a press that is not a drag yet too, so the stale button can't start one.
            self.egui_ctx.stop_dragging();
            // The page's press too, at the event: a minimized window runs no frame to find it unqualified, and the
            // engine must not keep the button (`pointer`).
            self.cancel_press();
        }
    }

    /// The page gets a `KeyUp` for each key it saw go down (`keys_down`); a second call finds nothing held. Used when
    /// the app stops being active and when the keyboard moves to a host, whose native key-ups cannot match them.
    pub(crate) fn release_page_keys(&mut self) {
        let held: Vec<_> = self.page_input.keys_down.iter().copied().collect();
        for code in held {
            let released = winit::event::ElementState::Released;
            self.page_key(winit::keyboard::PhysicalKey::Code(code), released, None, None, false);
        }
    }

    /// A screenshot `render_frame` just took: toasts where it went, or
    /// turns it into the pending PDF. Only the capture `start_print_to_pdf`
    /// asked for (its temp PNG) takes the PDF target; a failed one clears it.
    /// `screenshot_path` is `None` for a headless `SCREENSHOT`, which isn't toasted.
    pub(crate) fn handle_screenshot_result(
        &mut self,
        screenshot_path: Option<String>,
        result: Option<Result<(), String>>,
    ) {
        let Some(result) = result else { return };
        let Some(path) = screenshot_path else {
            if let Err(err) = result {
                eprintln!("screenshot: {err}");
            }
            return;
        };
        let pdf = self.debug.pending_print_to_pdf.take_if(|(png, _)| *png == path).map(|(_, pdf)| pdf);
        match (result, pdf) {
            (Ok(()), Some(pdf_path)) => {
                match pdf::write_image_as_pdf(std::path::Path::new(&path), std::path::Path::new(&pdf_path)) {
                    Ok(()) => self.queue_toast(format!("Saved {pdf_path}")),
                    Err(err) => {
                        eprintln!("print to pdf: {err}");
                        self.queue_toast(format!("Couldn't print to PDF: {err}"));
                    }
                }
                let _ = std::fs::remove_file(&path);
            }
            (Ok(()), None) => self.queue_toast(format!("Saved {path}")),
            (Err(err), Some(_)) => {
                eprintln!("print to pdf: capture failed: {err}");
                self.queue_toast(format!("Couldn't print to PDF: {err}"));
                let _ = std::fs::remove_file(&path);
            }
            (Err(err), None) => {
                eprintln!("screenshot: {err}");
                self.queue_toast(format!("Couldn't save the screenshot: {err}"));
            }
        }
    }

    /// `RedrawRequested`'s headless bookkeeping: keeps frames coming for
    /// pending debug input, and quits once `QUIT`'s frames have run.
    pub(crate) fn headless_end_of_frame(&mut self, event_loop: &ActiveEventLoop) {
        // `ADDRESSBAR` text is typed in the first frame the address
        // bar has focus; keep frames coming until then. Dropped if
        // Tab view went away, since the bar won't be built again.
        if self.debug.debug_address_bar_typing.is_some() {
            if self.showing_tab_view() || self.transition.is_some() {
                self.ask_frame();
            } else {
                eprintln!("ADDRESSBAR: left Tab view before the address bar took focus; text dropped");
                self.debug.debug_address_bar_typing = None;
            }
        }

        self.release_idle_waiters();
        self.release_index_waiters();

        // See `quit_after_redraws`'s doc comment.
        if let Some(left) = self.debug.quit_after_redraws {
            if !self.debug_input_pending() || left == 0 {
                event_loop.exit();
            } else {
                self.debug.quit_after_redraws = Some(left - 1);
                self.ask_frame();
            }
        }
    }
}

impl App {
    /// Applies a theme choice everywhere it lands at once: egui's preference, and the native window's (which owns
    /// the theme of the window's system parts). Under `System` the window re-reports its own theme, so egui's input is
    /// refreshed at once.
    pub(crate) fn choose_theme(&mut self, choice: ThemeChoice) {
        self.settings.value.theme = choice;
        apply_theme_choice(&self.egui_ctx, choice);
        let Some(window) = &self.window else { return };
        window.set_theme(window_theme(choice));
        if let (ThemeChoice::System, Some(state)) = (choice, &mut self.egui_state) {
            state.egui_input_mut().system_theme = window.theme().map(|t| match t {
                winit::window::Theme::Light => egui::Theme::Light,
                winit::window::Theme::Dark => egui::Theme::Dark,
            });
        }
    }

    /// What a host that runs as `runtime` is told of the app's settings, at spawn (`spawn_tab_async`) and on a change
    /// (`sync_host_settings`): the theme the app shows, and the download folder (`download_folder`).
    pub(crate) fn host_settings(&self, runtime: HostRuntime) -> HostSettings {
        let dark = self.egui_ctx.theme() == egui::Theme::Dark;
        crate::process_manager::host_settings(runtime, dark, self.download_folder().as_deref())
    }

    /// Keeps every tab's host settings equal to the app's (`ViewTab::set_settings` sends only a difference: a change,
    /// or a tab that spawned before one landed). After the first frame, a theme change also reloads the tabs showing
    /// a `manifold://` page so they take the new palette.
    pub(crate) fn sync_host_settings(&mut self) {
        let now = self.egui_ctx.theme();
        let first = self.last_theme.is_none();
        // The first frame only records the theme: the spawn environment already carried it.
        let reload_pages = theme_changed(&mut self.last_theme, now) && !first;
        let native = self.host_settings(HostRuntime::Native);
        let wsl = self.host_settings(HostRuntime::Wsl);
        let scheme = format!("{}://", manifold_pages::SCHEME);
        for node in self.nodes.values_mut() {
            let Some(tab) = node.as_tab_mut() else { continue };
            let wanted = if HostRuntime::of(tab.tab.kind) == Some(HostRuntime::Wsl) { &wsl } else { &native };
            tab.tab.set_settings(wanted);
            if reload_pages && tab.url.starts_with(&scheme) {
                tab.tab.send(&HostToView::Reload);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_sync::tests::live_tab;

    /// The settings in what a fake host was sent.
    fn settings_sent(sent: Vec<HostToView>) -> Vec<HostSettings> {
        sent.into_iter()
            .filter_map(|msg| match msg {
                HostToView::SetSettings(settings) => Some(settings),
                _ => None,
            })
            .collect()
    }

    /// What a fake host was sent, by kind.
    fn kinds(sent: Vec<HostToView>) -> Vec<&'static str> {
        sent.iter()
            .map(|msg| match msg {
                HostToView::SetSettings(_) => "settings",
                HostToView::Reload => "reload",
                _ => "other",
            })
            .collect()
    }

    /// Review Focus 5: a folder change reaches each open tab once, however many frames follow, and a tab whose
    /// spawn lands after it.
    #[test]
    fn a_folder_change_reaches_each_tab_once_and_a_tab_landing_later() {
        let mut app = App::default();
        let (_, mut first) = live_tab(&mut app, crate::ViewKind::Servo, "https://a.test/");
        app.sync_host_settings();
        let _ = first.sent();
        let folder = crate::store::testutil::temp_dir("host-settings").join("Zoë Q downloads");
        app.set_download_directory(folder.to_str().unwrap());
        let wanted = app.host_settings(HostRuntime::Native);
        assert_eq!(wanted.download_dir.as_deref(), folder.to_str());
        app.sync_host_settings();
        app.sync_host_settings();
        assert_eq!(settings_sent(first.sent()), std::slice::from_ref(&wanted), "once, though synced twice");
        let (_, mut later) = live_tab(&mut app, crate::ViewKind::Servo, "https://b.test/");
        app.sync_host_settings();
        assert_eq!(settings_sent(later.sent()), [wanted]);
        assert!(first.sent().is_empty(), "nothing new for the first tab");
    }

    #[test]
    fn a_theme_change_resends_the_settings_then_reloads_only_the_manifold_pages() {
        let mut app = App::default();
        let (_, mut web) = live_tab(&mut app, crate::ViewKind::Servo, "https://a.test/");
        let (_, mut page) = live_tab(&mut app, crate::ViewKind::Servo, "manifold://start");
        app.choose_theme(ThemeChoice::Dark);
        app.sync_host_settings();
        assert!(!kinds(page.sent()).contains(&"reload"), "the first frame only records the theme");
        let _ = web.sent();
        app.choose_theme(ThemeChoice::Light);
        app.sync_host_settings();
        assert_eq!(kinds(web.sent()), ["settings"]);
        assert_eq!(kinds(page.sent()), ["settings", "reload"]);
    }

    #[test]
    fn a_failed_print_capture_clears_the_pdf_target() {
        let mut app = App::default();
        app.debug.pending_print_to_pdf = Some(("p.png".into(), "out.pdf".into()));
        app.handle_screenshot_result(Some("p.png".into()), Some(Err("no surface".into())));
        assert!(app.debug.pending_print_to_pdf.is_none());
        assert!(
            app.toasts.save_toast_queue.iter().any(|t| t.contains("Couldn't print")),
            "{:?}",
            app.toasts.save_toast_queue
        );
    }

    #[test]
    fn an_ordinary_screenshot_never_takes_a_pdf_target() {
        let mut app = App::default();
        app.debug.pending_print_to_pdf = Some(("p.png".into(), "out.pdf".into()));
        app.handle_screenshot_result(Some("shot.png".into()), Some(Ok(())));
        assert!(app.toasts.save_toast_queue.iter().any(|t| t == "Saved shot.png"));
        assert!(app.debug.pending_print_to_pdf.is_some(), "still waiting for its own capture");
    }

    #[test]
    fn losing_focus_forgets_the_page_press() {
        use crate::store::model::{ActorId, NodeId};
        let mut app = App::default();
        let page = NodeId { actor: ActorId(1), counter: 7 };
        app.page_input.press =
            Some(super::super::pointer::Press { page: Some(page), held: manifold_view_protocol::buttons::LEFT });
        app.on_window_focus(false);
        assert_eq!(app.page_input.press, None, "a lost release must not leave later moves carrying the button");
    }
}
