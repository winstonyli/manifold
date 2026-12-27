//! Which live tabs render (`HostToView::SetVisible`): one rule, `tab_visible`, applied once per frame by
//! `sync_tab_visibility`, instead of each focus, layout, transition and minimize path sending its own.

use super::*;

impl App {
    /// Whether live tab `id` should be capturing and sending frames: every pane on screen; the focused tab while a
    /// transition animates it; and any tab whose loaded page has not yet settled into a frame
    /// (`ViewTab::first_frame`), so a tab opened in the background gets its card's thumbnail (M5 lets only shown tabs
    /// send frames, and the card spins until then). Nothing renders behind a minimized window.
    pub(crate) fn tab_visible(&self, id: NodeId, minimized: bool) -> bool {
        let Some(tab) = self.nodes.get(&id).and_then(|n| n.as_tab()) else { return false };
        let moving = self.focused == Some(id)
            && self.viewed_image.is_none()
            && self.transition.as_ref().is_some_and(|t| t.node_id == id);
        !minimized && (moving || self.shown_panes().contains(&id) || !tab.tab.first_frame.framed())
    }

    /// Settles each live tab's first frame as of `now`, then sends it `tab_visible`'s answer; `ViewTab::set_visible`
    /// sends only a change. Runs once per frame after the UI (and on the minimized tick), so a new view host, which
    /// starts out visible, is corrected on the frame it lands.
    pub(crate) fn sync_tab_visibility(&mut self, minimized: bool, now: std::time::Instant) {
        let ids: Vec<NodeId> = self.nodes.iter().filter(|(_, n)| n.as_tab().is_some()).map(|(&id, _)| id).collect();
        for id in ids {
            if let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) {
                tab.tab.first_frame.settle(now, minimized);
            }
            let visible = self.tab_visible(id, minimized);
            if let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) {
                tab.tab.set_visible(visible);
            }
        }
    }

    /// Whether tab `id`'s full-size texture stays on the GPU: while it renders, and while it is the focused tab or
    /// shares its layout, so coming back from the graph shows a picture at once.
    pub(crate) fn keeps_texture(&self, id: NodeId, minimized: bool) -> bool {
        self.focused.is_some_and(|f| self.layouts.shown(f).contains(&id)) || self.tab_visible(id, minimized)
    }

    /// Frees the full-size texture of every tab `keeps_texture` refuses (its thumbnail stays). Runs right after
    /// `sync_tab_visibility`; a tab that closes, sleeps or fails frees its own at once.
    pub(crate) fn free_hidden_textures(&mut self, minimized: bool) {
        let tabs = self.nodes.iter().filter(|(_, n)| n.as_tab().is_some()).map(|(&id, _)| id);
        let hidden: Vec<NodeId> = tabs.filter(|&id| !self.keeps_texture(id, minimized)).collect();
        let Some(gpu) = &mut self.gpu else { return };
        for id in hidden {
            gpu.free_tab_texture(id);
        }
    }

    /// A frame came in from tab `id`'s engine at `now`; it starts or extends its settling (`FirstFrame`), from the
    /// load's end if the page is still loading.
    pub(crate) fn note_tab_frame(&mut self, id: NodeId, now: std::time::Instant) {
        if let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) {
            tab.tab.first_frame.note(now, tab.loading);
            tab.tab.framed();
        }
    }

    /// Tab `id`'s host reported at `now` whether its page is loading; the end of a load starts `FirstFrame`'s cap for
    /// a page that never sends a frame.
    pub(crate) fn note_tab_loading(&mut self, id: NodeId, loading: bool, now: std::time::Instant) {
        if let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) {
            tab.tab.first_frame.loading(loading, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process_manager::ViewKind;
    use crate::session_sync::tests::live_tab;
    use manifold_view_protocol::HostToView;
    use std::time::{Duration, Instant};

    fn visibility(sent: Vec<HostToView>) -> Vec<bool> {
        sent.into_iter().filter_map(|m| if let HostToView::SetVisible(v) = m { Some(v) } else { None }).collect()
    }

    fn ms(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    fn framed(app: &App, id: NodeId) -> bool {
        app.nodes.get(&id).and_then(|n| n.as_tab()).unwrap().tab.first_frame.framed()
    }

    /// A tab opened in the background keeps rendering until its loaded page has gone quiet (`FRAME_QUIET` with no new
    /// frame), then stops, once: its card keeps the settled page, not the first paint.
    #[test]
    fn a_background_tab_renders_until_its_loaded_page_goes_quiet() {
        let mut app = App::default();
        let (id, mut peer) = live_tab(&mut app, ViewKind::Webview2, "https://a/");
        let t0 = Instant::now();
        app.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).unwrap().loading = true;
        app.note_tab_frame(id, t0);
        app.sync_tab_visibility(false, ms(t0, 1000));
        assert!(!framed(&app, id), "a frame from before the load finished doesn't count");
        app.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).unwrap().loading = false;
        app.note_tab_frame(id, ms(t0, 1000));
        app.sync_tab_visibility(false, ms(t0, 1100));
        app.note_tab_frame(id, ms(t0, 1200));
        app.sync_tab_visibility(false, ms(t0, 1450));
        assert!(!framed(&app, id), "the page is still painting");
        assert_eq!(visibility(peer.sent()), Vec::<bool>::new(), "a new host starts visible; nothing to send");
        app.sync_tab_visibility(false, ms(t0, 1500));
        app.sync_tab_visibility(false, ms(t0, 1600));
        assert!(framed(&app, id));
        assert_eq!(visibility(peer.sent()), vec![false], "hidden once quiet");
    }

    /// A page that never stops changing is cut off `FRAME_CAP` after its first loaded frame.
    #[test]
    fn a_page_that_keeps_changing_stops_at_the_cap() {
        let mut app = App::default();
        let (id, _peer) = live_tab(&mut app, ViewKind::Webview2, "https://a/");
        let t0 = Instant::now();
        for i in 0..30 {
            app.note_tab_frame(id, ms(t0, i * 100));
            app.sync_tab_visibility(false, ms(t0, i * 100 + 50));
        }
        assert!(!framed(&app, id), "2.95 s in");
        app.sync_tab_visibility(false, ms(t0, 3000));
        assert!(framed(&app, id));
    }

    /// Minimizing stops the settling: the host is hidden and sends nothing, so on restore it starts over from the
    /// whole frame the host sends when shown again.
    #[test]
    fn minimizing_restarts_the_settling() {
        let mut app = App::default();
        let (id, _peer) = live_tab(&mut app, ViewKind::Webview2, "https://a/");
        let t0 = Instant::now();
        app.note_tab_frame(id, t0);
        app.sync_tab_visibility(true, ms(t0, 100));
        app.sync_tab_visibility(false, ms(t0, 5000));
        assert!(!framed(&app, id), "the frame from before the minimize doesn't count");
        app.note_tab_frame(id, ms(t0, 5000));
        app.sync_tab_visibility(false, ms(t0, 5400));
        assert!(framed(&app, id));
    }

    /// A page that finished loading but sends no frame (a blank page, or an engine that paints nothing while hidden)
    /// settles `FRAME_CAP` after its host said it stopped loading, not never: otherwise it renders in the background
    /// and holds `WAITIDLE` for good. The cap runs from that report, not from the spawn, so a host still starting up
    /// is not cut short.
    #[test]
    fn a_loaded_page_that_never_paints_settles_at_the_cap() {
        let mut app = App::default();
        let (id, _peer) = live_tab(&mut app, ViewKind::Cef, "https://a/");
        let t0 = Instant::now();
        app.sync_tab_visibility(false, ms(t0, 10_000));
        assert!(!framed(&app, id), "no report from the host yet");
        app.note_tab_loading(id, true, ms(t0, 10_000));
        app.note_tab_loading(id, false, ms(t0, 11_000));
        app.sync_tab_visibility(false, ms(t0, 13_900));
        assert!(!framed(&app, id), "2.9 s after the load ended");
        app.sync_tab_visibility(false, ms(t0, 14_000));
        assert!(framed(&app, id));
    }

    /// Another load before the cap starts it over; a frame after the load settles as usual.
    #[test]
    fn a_new_load_restarts_the_cap_and_a_frame_settles_as_usual() {
        let mut app = App::default();
        let (id, _peer) = live_tab(&mut app, ViewKind::Cef, "https://a/");
        let t0 = Instant::now();
        app.note_tab_loading(id, false, t0);
        app.note_tab_loading(id, true, ms(t0, 2000));
        app.note_tab_loading(id, false, ms(t0, 2500));
        app.sync_tab_visibility(false, ms(t0, 5000));
        assert!(!framed(&app, id), "the cap runs from the second load's end");
        app.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).unwrap().loading = false;
        app.note_tab_frame(id, ms(t0, 5000));
        app.sync_tab_visibility(false, ms(t0, 5300));
        assert!(framed(&app, id), "quiet for FRAME_QUIET after its frame");
    }

    /// A page whose only frame came while it loaded (an iframe that reloads itself keeps CEF's whole-tab loading
    /// flipping) settles `FRAME_QUIET` after the load ends, and the next reload doesn't start it over: the frame is
    /// on screen already (run `2026-12-15-u1-framenav-loading-log-x10`).
    #[test]
    fn a_frame_that_came_while_loading_settles_after_the_load_ends() {
        let mut app = App::default();
        let (id, _peer) = live_tab(&mut app, ViewKind::Cef, "https://a/");
        let t0 = Instant::now();
        let set_loading = |app: &mut App, loading: bool, at: Instant| {
            app.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).unwrap().loading = loading;
            app.note_tab_loading(id, loading, at);
        };
        set_loading(&mut app, true, t0);
        app.note_tab_frame(id, ms(t0, 500));
        app.sync_tab_visibility(false, ms(t0, 1500));
        assert!(!framed(&app, id), "still loading");
        set_loading(&mut app, false, ms(t0, 2000));
        set_loading(&mut app, true, ms(t0, 2100));
        app.sync_tab_visibility(false, ms(t0, 2250));
        assert!(!framed(&app, id), "250 ms after the load ended");
        app.sync_tab_visibility(false, ms(t0, 2300));
        assert!(framed(&app, id), "quiet for FRAME_QUIET since the load ended, though a reload began");
    }

    /// While minimized the host is hidden and paints nothing, so the cap waits for the restore.
    #[test]
    fn minimizing_holds_the_cap_of_a_page_that_never_paints() {
        let mut app = App::default();
        let (id, _peer) = live_tab(&mut app, ViewKind::Cef, "https://a/");
        let t0 = Instant::now();
        app.note_tab_loading(id, false, t0);
        app.sync_tab_visibility(true, ms(t0, 5000));
        app.sync_tab_visibility(false, ms(t0, 7900));
        assert!(!framed(&app, id), "2.9 s since the restore");
        app.sync_tab_visibility(false, ms(t0, 8000));
        assert!(framed(&app, id));
    }

    /// Each reason a framed tab renders, and minimizing overriding them all.
    #[test]
    fn tab_visible_follows_focus_transition_and_minimize() {
        let mut app = App::default();
        let (id, _peer) = live_tab(&mut app, ViewKind::Webview2, "https://a/");
        let t0 = Instant::now();
        app.note_tab_frame(id, t0);
        app.sync_tab_visibility(false, ms(t0, 5000));
        app.view_mode = ViewMode::Graph;
        assert!(!app.tab_visible(id, false), "a framed background tab");
        app.focused = Some(id);
        assert!(!app.tab_visible(id, false), "focused, but the Graph shows");
        app.transition = Some(Transition { node_id: id, kind: TransitionKind::ToGraph, start: app.egui_ctx.time() });
        assert!(app.tab_visible(id, false), "animating to or from its card");
        app.transition = None;
        app.view_mode = ViewMode::Item;
        assert!(app.tab_visible(id, false), "Tab view shows it");
        app.viewed_image = Some(crate::card_id::testutil::node(99));
        assert!(!app.tab_visible(id, false), "an image is shown in front of it");
        app.viewed_image = None;
        assert!(!app.tab_visible(id, true), "minimized");
    }

    /// Every pane of the shown layout renders in Tab view and while one of them opens; the one that leaves for the
    /// graph is alone from the start.
    #[test]
    fn every_pane_on_screen_is_visible() {
        let mut app = App::default();
        let t0 = Instant::now();
        let tabs = ["https://a/", "https://b/", "https://c/"].map(|url| {
            let (id, _peer) = live_tab(&mut app, ViewKind::Webview2, url);
            app.note_tab_frame(id, t0);
            id
        });
        let [a, b, other] = tabs;
        app.sync_tab_visibility(false, ms(t0, 5000));
        app.layouts.place(a, crate::panes::Axis::Row, b);
        let visible = |app: &App| tabs.map(|id| app.tab_visible(id, false));
        app.view_mode = ViewMode::Graph;
        app.focused = Some(b);
        assert_eq!(visible(&app), [false; 3], "the graph shows");
        app.start_transition_to_item(b);
        assert_eq!(visible(&app), [true, true, false], "opening");
        app.transition = None;
        assert_eq!(visible(&app), [true, true, false], "Tab view");
        app.viewed_image = Some(crate::card_id::testutil::node(99));
        assert_eq!(visible(&app), [false; 3], "an image in front");
        app.viewed_image = None;
        app.leave_to_graph();
        assert_eq!(visible(&app), [false, true, false], "leaving");
        assert!(tabs.iter().all(|&id| !app.tab_visible(id, true)), "minimized");
        app.transition = None;
        app.view_mode = ViewMode::Graph;
        assert!(app.keeps_texture(a, false) && app.keeps_texture(b, false), "a picture for coming back");
        assert!(!app.keeps_texture(other, false));
    }

    /// Minimizing stops a tab still waiting for its first loaded frame too.
    #[test]
    fn minimizing_stops_an_unframed_tab() {
        let mut app = App::default();
        let (id, _peer) = live_tab(&mut app, ViewKind::Webview2, "https://a/");
        assert!(app.tab_visible(id, false));
        assert!(!app.tab_visible(id, true));
    }
}
