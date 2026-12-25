//! Viewport geometry, window title, zoom and navigation helpers of `App`.

use super::*;
use crate::store::model::NodeId;

impl App {
    /// winit's own DPI scale factor, or the headless `SCALE` override: physical pixels per logical point. The one
    /// reader of the window's scale (`the_window_scale_is_read_in_one_place`).
    ///
    /// **Not applied to outgoing `InputEvent::Mouse*`/`Scroll` coordinates.**
    /// Those are sent in the engine's own *physical-pixel surface* space,
    /// the exact same space as `HostToView::Resize`'s `width`/`height`
    /// (see `manifold_view_protocol::InputEvent`'s doc comment) — every view-host
    /// renders a surface of precisely that pixel size, so a physical offset
    /// into the on-screen content quad is already the right value to send,
    /// with no conversion at all. Used instead for the two places that
    /// genuinely need logical points: saving window geometry
    /// (`Settings::window_width`) and placing egui UI at a coordinate an
    /// engine reported back (an ask's anchor: `Ask::Select`'s rect, `Ask::Menu`'s point).
    pub(crate) fn ppp(&self) -> f64 {
        self.debug.scale.unwrap_or_else(|| self.window_scale())
    }

    /// The window's own scale, which egui-winit reads too (a headless `SCALE` sets egui's zoom against it).
    pub(crate) fn window_scale(&self) -> f64 {
        self.window.as_ref().map_or(1.0, |w| w.scale_factor())
    }

    pub(crate) fn chrome_height_points(&self) -> f32 {
        match self.view_mode {
            ViewMode::Item => CHROME_HEIGHT_POINTS,
            ViewMode::Graph | ViewMode::Settings => GRAPH_TOOLBAR_HEIGHT_POINTS,
        }
    }

    /// Item view showing a Tab -- the case every engine-facing path (input
    /// forwarding, content panes, address bar, find bar) cares about.
    pub(crate) fn showing_tab_view(&self) -> bool {
        self.view_mode == ViewMode::Item && self.viewed_image.is_none()
    }

    pub(crate) fn showing_image_view(&self) -> bool {
        self.view_mode == ViewMode::Item && self.viewed_image.is_some()
    }

    /// The window's inner size in physical pixels, 1024x768 with no window (headless and tests).
    pub(crate) fn window_size_px(&self) -> winit::dpi::PhysicalSize<u32> {
        self.window.as_ref().map_or(winit::dpi::PhysicalSize::new(1024, 768), |w| w.inner_size())
    }

    pub(crate) fn screen_size_points(&self) -> egui::Vec2 {
        let screen = self.window_size_px();
        let ppp = self.ppp() as f32;
        egui::vec2(screen.width as f32 / ppp, screen.height as f32 / ppp)
    }

    /// Item view's content area (points, screen space): everything below
    /// the toolbar.
    pub(crate) fn item_body_rect(&self) -> egui::Rect {
        let screen = self.screen_size_points();
        egui::Rect::from_min_max(
            egui::pos2(0.0, CHROME_HEIGHT_POINTS),
            egui::pos2(screen.x, screen.y.max(CHROME_HEIGHT_POINTS)),
        )
    }

    /// Keeps the OS window title in sync with the focused tab's own title
    /// -- following every real browser's "the window
    /// represents the page you're looking at" convention. Reflects
    /// `self.focused` regardless of `view_mode` (it's "the last tab you
    /// were looking at" even from Graph/Settings, same reasoning
    /// `self.focused` already uses as the default parent for a new tab
    /// there). Falls back to the url if the title hasn't arrived yet
    /// (early in a fresh navigation), and to the plain app name if nothing
    /// is focused at all (no tabs open, or a tab that's since vanished).
    /// Called once a frame; only actually calls `Window::set_title` when
    /// the computed title changed from `last_window_title`. In Image view,
    /// the image's filename instead.
    pub(crate) fn update_window_title(&mut self) {
        let Some(window) = &self.window else { return };
        let image_title = self
            .viewed_image
            .filter(|_| self.view_mode == ViewMode::Item)
            .and_then(|id| self.nodes.get(&id))
            .and_then(|n| n.as_image())
            .map(|i| download_filename(&i.path).to_owned());
        let title = image_title
            .or_else(|| {
                self.focused.and_then(|id| self.nodes.get(&id)).and_then(|n| n.as_tab()).map(|n| {
                    if n.title.is_empty() {
                        n.url.clone()
                    } else {
                        n.title.clone()
                    }
                })
            })
            .filter(|t| !t.is_empty())
            .map(|t| format!("{t} — manifold"))
            .unwrap_or_else(|| "manifold".to_string());
        if title != self.last_window_title {
            window.set_title(&title);
            self.last_window_title = title;
        }
    }

    pub(crate) fn chrome_height_px(&self) -> u32 {
        let ppp = self.ppp() as f32;
        (self.chrome_height_points() * ppp).round() as u32
    }

    /// The view-host's rendered surface only needs to cover the area
    /// below chrome — telling it to render at the full window size (when
    /// the compositor only ever displays it in the smaller content
    /// viewport, see `gpu::GpuState::render`) would waste work and,
    /// because the viewport stretches whatever the engine sends to fill
    /// it, visibly squash the page. Halved (no divider gap reserved) while
    /// `split_tab` is set -- both the primary and secondary pane are
    /// exactly half the window wide on screen, so each engine should
    /// render at that same real footprint rather than the full width, the
    /// same "match the actual on-screen size" reasoning this already
    /// applied to chrome height. `send_resize_to` is the only caller, and
    /// both `focused` and `split_tab` get resent through it whenever this
    /// value would change for either of them (window resize, or a split
    /// opening/closing) -- see those call sites. `None` while the pane has no area (`pane_px`).
    pub(crate) fn content_size_px(&self) -> Option<(u32, u32)> {
        pane_px(self.window_size_px(), self.chrome_height_px(), self.split_tab.is_some())
    }

    /// The on-screen boundary (physical pixels, x) between the primary and
    /// secondary pane while a split is open -- `None` when there's no
    /// split, meaning the whole content width belongs to the primary pane.
    /// `window_event`'s mouse handlers only ever forward to the primary
    /// pane (`self.focused`) in this first cut -- the secondary pane is
    /// view-only, see `split_tab`'s own doc comment -- so they gate on the
    /// cursor being left of this boundary (or there being no split at all)
    /// on top of the existing below-chrome check.
    pub(crate) fn split_divider_x_px(&self) -> Option<f64> {
        self.split_tab.as_ref()?;
        let width = self.window_size_px().width;
        Some(width as f64 / 2.0)
    }

    /// Sends nothing while the pane has no area: an engine resized to it crashes (WebView2's capture reads a null
    /// texture in `d3d11.dll`), and the next size with an area is sent when it comes.
    pub(crate) fn send_resize_to(&mut self, tab_id: NodeId) {
        let Some((width, height)) = self.content_size_px() else { return };
        let dpi_scale = self.ppp();
        if let Some(node) = self.nodes.get_mut(&tab_id).and_then(|n| n.as_tab_mut()) {
            node.tab.send(&HostToView::Resize { width, height, dpi_scale });
        }
    }

    /// Sends `tab_id`'s own `TabPayload::zoom_factor` to its engine — called
    /// right after spawning it (already initialized from `Settings::
    /// zoom_factor` at that point, see `TabPayload::zoom_factor`'s own doc
    /// comment) and again whenever `set_focused_zoom` changes that specific
    /// tab's value. Deliberately reads the *tab's own* field, not `self.
    /// settings.zoom_factor` directly -- see `set_focused_zoom`'s own doc
    /// comment for the bug this replaced.
    pub(crate) fn send_zoom_to(&mut self, tab_id: NodeId) {
        if let Some(node) = self.nodes.get_mut(&tab_id).and_then(|n| n.as_tab_mut()) {
            let factor = node.zoom_factor;
            node.tab.send(&HostToView::SetZoom { factor });
        }
    }

    /// The focused tab's own real zoom, for the Settings page's display and
    /// as the base the `+`/`-` shortcuts adjust from -- falls back to
    /// `Settings::zoom_factor` (the default for new tabs) only when nothing
    /// is focused at all (e.g. Graph view, nothing selected), since there's
    /// no tab-specific value to show in that case.
    pub(crate) fn focused_zoom_factor(&self) -> f64 {
        self.focused
            .and_then(|id| self.nodes.get(&id))
            .and_then(|n| n.as_tab())
            .map(|t| t.zoom_factor)
            .unwrap_or(self.settings.value.zoom_factor)
    }

    /// Sets `factor` as both the new default for future tabs (`Settings::
    /// zoom_factor`, persisted) and, immediately, the focused tab's own
    /// zoom -- replaces the old `apply_zoom_change`, which only ever
    /// touched the shared global value and re-sent *that* to the focused
    /// tab. Confirmed live to cause a real bug: zooming tab A then
    /// switching to tab B left the Settings page's zoom control showing
    /// tab A's value (the stale global) while tab B's engine was still at
    /// its own different real zoom -- pressing "-" from that display then
    /// jumped tab B's actual zoom by an unexpected amount, not the 10%
    /// step the button claimed. Now every read/write of "the current zoom"
    /// goes through this pair (`focused_zoom_factor`/`set_focused_zoom`)
    /// instead of `self.settings.value.zoom_factor` directly, so the display and
    /// the tab it's supposedly controlling can't diverge.
    pub(crate) fn set_focused_zoom(&mut self, factor: f64) {
        self.settings.value.zoom_factor = factor;
        self.save_settings();
        if let Some(id) = self.focused {
            if let Some(node) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) {
                node.zoom_factor = factor;
            }
            self.send_zoom_to(id);
        }
    }

    /// Sends tab `tab_id` to `url` as a new page of its trail: the trail hides the page it leaves until the engine
    /// reports the arrival (`NavHistory::navigate`).
    pub(crate) fn navigate_tab(&mut self, tab_id: NodeId, url: String) {
        if let Some(h) = self.scoped.nav_history.get_mut(&tab_id) {
            h.navigate(&url, std::time::Instant::now());
        }
        self.load_url(tab_id, url);
    }

    /// Loads `url` in tab `tab_id`, shown and shared at once, with the trail left to its caller.
    pub(crate) fn load_url(&mut self, tab_id: NodeId, url: String) {
        // The browsing history gets the page when the engine reports it (the trail's arrival,
        // `NavigationStateChanged`).
        if let Some(node) = self.nodes.get_mut(&tab_id).and_then(|n| n.as_tab_mut()) {
            node.url = url.clone();
            node.turn.renew_by_load();
            node.tab.send(&HostToView::Navigate { url: url.clone(), referrer: None });
            // Until the engine labels the navigation, a report can still
            // carry the old url (CEF reported loading before the new address,
            // unlabelled): that isn't the user's either.
            self.note_host_load(tab_id);
            // The typed url, whatever the page then redirects to.
            self.edit_url(tab_id, &url);
            // Saved now so other replicas follow at once. Only a save that
            // doesn't commit leaves the edit for a later one.
            self.save_session();
            // The new origin's favicon: `NavigationStateChanged` asks on a url change, but sees none here.
            self.request_favicons([url.as_str()]);
        }
    }
}

/// The pane's size (physical pixels) in a window of `full` with `chrome_px` of chrome above it, halved across a split;
/// `None` when it has no area. A minimized window has none: it reports 0x0 with OS decorations and the 160x28 iconic
/// rect without them, less than the chrome (run `2026-11-30-decorations-f2-full`).
fn pane_px(full: winit::dpi::PhysicalSize<u32>, chrome_px: u32, split: bool) -> Option<(u32, u32)> {
    let height = full.height.saturating_sub(chrome_px);
    let width = if split { full.width / 2 } else { full.width };
    (width > 0 && height > 0).then_some((width, height))
}

#[cfg(test)]
mod tests {
    use super::pane_px;
    use winit::dpi::PhysicalSize;

    #[test]
    fn a_minimized_window_has_no_pane() {
        assert_eq!(pane_px(PhysicalSize::new(160, 28), 38, false), None);
        assert_eq!(pane_px(PhysicalSize::new(0, 0), 38, false), None);
        assert_eq!(pane_px(PhysicalSize::new(1, 600), 0, true), None);
        assert_eq!(pane_px(PhysicalSize::new(800, 600), 38, false), Some((800, 562)));
        assert_eq!(pane_px(PhysicalSize::new(800, 600), 38, true), Some((400, 562)));
    }

    /// An engine is resized only through `send_resize_to`, which never sends a pane with no area.
    #[test]
    fn resizes_are_sent_in_one_place() {
        let offenders = crate::src_scan::offenders(&["send(&HostToView::Resize"], "viewport.rs");
        assert_eq!(offenders, Vec::<String>::new(), "resize an engine with App::send_resize_to()");
    }

    /// The no-window default size is read in one place (`App::window_size_px`).
    #[test]
    fn the_default_window_size_is_stated_once() {
        let offenders = crate::src_scan::offenders(&["PhysicalSize::new(1024, 768)"], "viewport.rs");
        assert_eq!(offenders, Vec::<String>::new(), "read the window size with App::window_size_px()");
    }

    /// The window's scale is read in one place, `App::ppp` (which a headless `SCALE` overrides): the only other
    /// readers are egui-winit's start-up value (`event_loop.rs`) and the Linux frame, which has only the window.
    #[test]
    fn the_window_scale_is_read_in_one_place() {
        let mut readers: Vec<String> = crate::src_scan::prod_texts()
            .into_iter()
            .filter(|(_, text)| {
                text.lines().any(|l| l.contains(".scale_factor()") && !l.trim_start().starts_with("//"))
            })
            .map(|(rel, _)| rel)
            .collect();
        readers.sort();
        assert_eq!(readers, ["event_loop.rs", "viewport.rs", "window_frame.rs"], "read the scale with App::ppp()");
    }
}
