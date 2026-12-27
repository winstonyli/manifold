//! Viewport geometry, window title, zoom and navigation helpers of `App`.

use super::*;
use crate::native_host::RectPx;
use crate::panes::Arranged;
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

    /// Tab view's content area: the window below the toolbar.
    pub(crate) fn body_px(&self) -> RectPx {
        let window = self.window_size_px();
        let top = (f64::from(CHROME_HEIGHT_POINTS) * self.ppp()).round() as i32;
        RectPx { x: 0, y: top, w: window.width as i32, h: (window.height as i32 - top).max(0) }
    }

    /// Where the panes on screen and the gaps between them go.
    pub(crate) fn arranged(&self) -> Arranged<NodeId> {
        match self.focused.filter(|_| !self.shown_panes().is_empty()) {
            Some(focused) => self.layouts.arrange(focused, self.body_px(), self.ppp()),
            None => Arranged::default(),
        }
    }

    /// Where tab `id`'s pane goes in its own layout, on screen or not. `None` while it has no area.
    pub(crate) fn pane_px(&self, id: NodeId) -> Option<RectPx> {
        let panes = self.layouts.arrange(id, self.body_px(), self.ppp()).panes;
        let (_, rect) = panes.into_iter().find(|(pane, _)| *pane == id)?;
        (rect.w > 0 && rect.h > 0).then_some(rect)
    }

    pub(crate) fn pane_points(&self, id: NodeId) -> Option<egui::Rect> {
        self.pane_px(id).map(|rect| rect.points(self.ppp() as f32))
    }

    /// Sends each tab that renders its pane's size and scale, when they differ from what its host was last sent: the
    /// only place that resizes an engine. A background tab gets the size it would open at. A pane with no area is
    /// skipped, since an engine resized to nothing crashes (WebView2's capture reads a null texture in `d3d11.dll`).
    pub(crate) fn sync_pane_sizes(&mut self) {
        let dpi_scale = self.ppp();
        let ids: Vec<NodeId> = self.nodes.keys().copied().filter(|&id| self.tab_visible(id, false)).collect();
        for id in ids {
            let Some(rect) = self.pane_px(id) else { continue };
            let (width, height) = (rect.w as u32, rect.h as u32);
            let Some(node) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { continue };
            if node.tab.sent_size != Some((width, height, dpi_scale)) {
                node.tab.sent_size = Some((width, height, dpi_scale));
                node.tab.send(&HostToView::Resize { width, height, dpi_scale });
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panes::Axis::Row;
    use crate::process_manager::ViewKind;
    use crate::session_sync::tests::{live_tab, live_tab_at, Peer};

    const BODY_H: u32 = 768 - CHROME_HEIGHT_POINTS as u32;
    /// Half of the 1024 pixel window inside its two edges, less half the gap; and the body's height inside its edges.
    const HALF: (u32, u32) = (507, BODY_H - 4);

    fn sizes(peer: &mut Peer) -> Vec<(u32, u32)> {
        let size = |m| if let HostToView::Resize { width, height, .. } = m { Some((width, height)) } else { None };
        peer.sent().into_iter().filter_map(size).collect()
    }

    #[test]
    fn each_pane_is_sent_its_own_size_once() {
        let mut app = App::default();
        let (a, mut pa) = live_tab(&mut app, ViewKind::Webview2, "https://a/");
        let (b, mut pb) = live_tab(&mut app, ViewKind::Webview2, "https://b/");
        app.focus_tab(a);
        app.sync_pane_sizes();
        assert_eq!(sizes(&mut pa), [(1024, BODY_H)], "alone");
        pb.sent();
        app.layouts.place(a, Row, b);
        app.sync_pane_sizes();
        app.sync_pane_sizes();
        assert_eq!((sizes(&mut pa), sizes(&mut pb)), (vec![HALF], vec![HALF]));
        app.debug.scale = Some(1.0);
        app.sync_pane_sizes();
        assert_eq!(sizes(&mut pa), []);
        app.debug.scale = Some(2.0);
        app.sync_pane_sizes();
        assert_eq!(sizes(&mut pa).len(), 1, "another scale");
    }

    #[test]
    fn a_restarted_host_is_sent_its_size() {
        let mut app = App::default();
        let (a, _pa) = live_tab(&mut app, ViewKind::Webview2, "https://a/");
        app.focus_tab(a);
        app.sync_pane_sizes();
        let mut new = live_tab_at(&mut app, a, ViewKind::Webview2, "https://a/");
        app.sync_pane_sizes();
        assert_eq!(sizes(&mut new), [(1024, BODY_H)]);
    }

    /// An engine resized to nothing crashes (WebView2's capture reads a null texture in `d3d11.dll`). A minimized
    /// window has no pane: it reports 0x0 with OS decorations and the 160x28 iconic rect without them, less than the
    /// toolbar (run `2026-11-30-decorations-f2-full`). Here the toolbar covers the window.
    #[test]
    fn a_pane_without_area_is_sent_no_size() {
        let mut app = App::default();
        let (a, mut pa) = live_tab(&mut app, ViewKind::Webview2, "https://a/");
        app.focus_tab(a);
        app.debug.scale = Some(30.0);
        app.sync_pane_sizes();
        assert_eq!((app.pane_px(a), sizes(&mut pa)), (None, vec![]));
        app.debug.scale = None;
        app.sync_pane_sizes();
        assert_eq!(sizes(&mut pa), [(1024, BODY_H)], "once it has some");
    }

    /// A tab that renders for its card's thumbnail does so at its pane's size, so opening it does not resize it.
    #[test]
    fn a_background_tab_is_sent_the_size_it_would_open_at() {
        let mut app = App::default();
        let (a, _pa) = live_tab(&mut app, ViewKind::Webview2, "https://a/");
        let (b, mut pb) = live_tab(&mut app, ViewKind::Webview2, "https://b/");
        let (lone, mut pl) = live_tab(&mut app, ViewKind::Webview2, "https://c/");
        app.layouts.place(a, Row, b);
        app.view_mode = ViewMode::Graph;
        app.sync_pane_sizes();
        assert_eq!((sizes(&mut pb), sizes(&mut pl)), (vec![HALF], vec![(1024, BODY_H)]));
        app.focus_tab(lone);
        app.focus_tab(b);
        app.sync_pane_sizes();
        assert_eq!((sizes(&mut pb), sizes(&mut pl)), (vec![], vec![]));
    }

    /// An engine is resized only by `sync_pane_sizes`, which never sends a pane with no area.
    #[test]
    fn resizes_are_sent_in_one_place() {
        let offenders = crate::src_scan::offenders(&["send(&HostToView::Resize"], "viewport.rs");
        assert_eq!(offenders, Vec::<String>::new(), "App::sync_pane_sizes() resizes engines");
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
