//! The Graph view's camera: its transform, easing, pan momentum, zoom requests and minimap, and the level-of-detail
//! count.

use super::*;

impl GraphCamera {
    pub(crate) fn new() -> Self {
        Self {
            rect: default_graph_scene_rect(),
            zoom_pct: 100.0,
            tween: None,
            momentum: None,
            drag_history: std::collections::VecDeque::new(),
            frame_restored: false,
            strip_tab: None,
            reveal: None,
            area: None,
        }
    }

    /// Moves straight to `rect`.
    pub(crate) fn jump_to(&mut self, rect: egui::Rect) {
        self.rect = rect;
        self.tween = None;
        self.momentum = None;
        self.reveal = None;
    }

    /// Eases from the current rect to `to` over `TRANSITION_DURATION`, from frame time `now` (`frame_time::now`).
    pub(crate) fn ease_to(&mut self, to: egui::Rect, now: f64) {
        self.tween = Some(GraphCameraTween { from: self.rect, to, start: now });
        self.momentum = None;
    }

    /// Zooms with `zoom` (a rect to the zoomed rect): `rect` now, and a running ease's ends too, so the rest of the
    /// ease runs at the new zoom rather than writing its old frames back over it. A zoom asked for mid-ease would
    /// otherwise be lost (`trail`'s `GRAPHZOOM 100` during the strip's pan, 2026-11-13), and zooming only the
    /// target would jump back toward the old scale for a frame.
    pub(crate) fn zoom(&mut self, zoom: impl Fn(egui::Rect) -> egui::Rect) {
        self.rect = zoom(self.rect);
        if let Some(tween) = &mut self.tween {
            tween.from = zoom(tween.from);
            tween.to = zoom(tween.to);
        }
    }

    /// Where the camera is headed: the running ease's target, else where it is. A frame of a running ease is not a
    /// place the user chose (`App::live_level_view`, the JSON level's reveal check).
    pub(crate) fn target(&self) -> egui::Rect {
        self.tween.as_ref().map_or(self.rect, |t| t.to)
    }

    /// Whether an ease or a pan glide is still moving `rect`.
    pub(crate) fn is_moving(&self) -> bool {
        self.tween.is_some() || self.momentum.is_some()
    }

    /// Eased camera move into/out of a group -- see `GraphCameraTween`'s
    /// doc comment for why this is a separate mechanism from
    /// `Transition`. Recomputed fresh from the tween's fixed `from`/`to`
    /// every frame (not derived from `rect`, which
    /// `build_graph_ui`'s `Scene::show` may also nudge from user pan/zoom input this
    /// same frame) so an in-progress user pan can't throw off where the
    /// animation is actually headed.
    pub(crate) fn advance(&mut self, now: f64) {
        if let Some(tween) = self.tween {
            let elapsed = crate::frame_time::since(tween.start, now);
            let eased = crate::frame_time::smoothstep(tween.start, now, TRANSITION_DURATION);
            self.rect = egui::Rect::from_min_max(
                tween.from.min + (tween.to.min - tween.from.min) * eased,
                tween.from.max + (tween.to.max - tween.from.max) * eased,
            );
            if elapsed >= TRANSITION_DURATION {
                self.tween = None;
            }
        } else if let Some(momentum) = self.momentum {
            // Pan momentum -- see `PanMomentum`'s own doc comment.
            // Mutually exclusive with the tween above (both would
            // otherwise fight over `camera.rect` the same frame).
            let elapsed = crate::frame_time::since(momentum.start, now);
            let t = elapsed.as_secs_f32();
            let decay = (-PAN_MOMENTUM_DECAY * t).exp();
            let displacement = momentum.initial_velocity * ((1.0 - decay) / PAN_MOMENTUM_DECAY);
            let size = self.rect.size();
            self.rect = egui::Rect::from_center_size(momentum.start_center + displacement, size);
            if elapsed >= PAN_MOMENTUM_MAX_DURATION {
                self.momentum = None;
            }
        }
    }

    /// Grows `rect` to everything `Scene` shows of it in `outer`, keeping
    /// its center and scale. `Scene` fits `rect` into `outer` by aspect,
    /// so a rect of another shape (a fit to the cards' bounds, a tween
    /// toward one) is shown with more world beside it than it covers,
    /// and `Scene` only writes the full visible rect back after a user pan
    /// or zoom. Until then the grid, card culling, the LOD count and the
    /// minimap, which all read `rect`, skipped that margin: a card dragged
    /// into it vanished.
    ///
    /// When `outer` differs from the last area only in width, the world stays put instead: `rect`
    /// is first fitted to the last area, then keeps that scale and left edge, so a panel on the right covers or shows
    /// a strip rather than zooming everything. A running ease's endpoints are kept the same way, or its next step
    /// would bring back their old shape.
    pub(crate) fn fill(&mut self, outer: egui::Rect) {
        if !self.rect.is_finite() || !self.rect.is_positive() || !outer.is_positive() {
            return; // `Scene` resets a bad rect itself.
        }
        if let (Some(last), Some(tween)) = (self.width_only_change(outer), self.tween.as_mut()) {
            tween.from = keep_world(tween.from, last, outer);
            tween.to = keep_world(tween.to, last, outer);
        }
        self.rect = self.filled(outer);
        self.area = Some(outer);
    }

    /// The last area, when `outer` differs from it only in width.
    fn width_only_change(&self, outer: egui::Rect) -> Option<egui::Rect> {
        self.area.filter(|l| l.min == outer.min && l.height() == outer.height() && l.width() != outer.width())
    }

    /// The rect `fill(outer)` would leave, without filling: `transform` maps through it, so a point converted after
    /// the area changed and before the next frame's `fill` lands where that frame draws it.
    fn filled(&self, outer: egui::Rect) -> egui::Rect {
        if !self.rect.is_finite() || !self.rect.is_positive() || !outer.is_positive() {
            return self.rect;
        }
        match self.width_only_change(outer) {
            Some(last) => keep_world(self.rect, last, outer),
            None => fit(self.rect, outer),
        }
    }

    /// Replicates `egui::Scene`'s own internal `fit_to_rect_in_scene`
    /// (private to egui, not part of its public API) — needed to compute
    /// where a graph node actually lands on screen *outside* the `Scene`
    /// widget's own closure, for the shrink/expand animation's target
    /// rect. The `TSTransform` such that
    /// `screen = translation + scaling * world`, matching `Scene`'s own
    /// "fit the visible scene rect into the available screen area,
    /// preserving aspect ratio, clamped to the configured zoom range"
    /// behavior exactly (using the *same* `rect` `Scene` itself
    /// reads/writes).
    pub(crate) fn transform(&self, outer: egui::Rect) -> egui::emath::TSTransform {
        let rect = self.filled(outer);
        let scale = (outer.size() / rect.size()).min_elem().clamp(GRAPH_ZOOM_MIN, GRAPH_ZOOM_MAX);
        egui::emath::TSTransform::new(outer.center().to_vec2() - scale * rect.center().to_vec2(), scale)
    }

    /// A frame's camera work before its `Scene`: advance any tween or glide, keep repainting while one runs, fill
    /// `rect` to `outer`'s shape (`fill`) and set the zoom readout. Returns `transform(outer)`.
    pub(crate) fn begin_frame(&mut self, ctx: &egui::Context, outer: egui::Rect) -> egui::emath::TSTransform {
        self.advance(ctx.time());
        if self.tween.is_some() || self.momentum.is_some() {
            ctx.request_repaint();
        }
        self.fill(outer);
        let transform = self.transform(outer);
        self.zoom_pct = transform.scaling * 100.0;
        transform
    }

    /// Eases the camera so `card` is in view, centred on it when it won't be fully visible where the camera is headed,
    /// from frame time `now`.
    pub(crate) fn pan_to(&mut self, card: egui::Rect, now: f64) {
        let view = self.target();
        if !view.contains_rect(card) {
            self.ease_to(egui::Rect::from_center_size(card.center(), view.size()), now);
        }
    }
}

/// `rect` refitted to `outer`'s shape about its centre, at the scale `Scene` shows it with.
fn fit(rect: egui::Rect, outer: egui::Rect) -> egui::Rect {
    let scale = (outer.size() / rect.size()).min_elem().clamp(GRAPH_ZOOM_MIN, GRAPH_ZOOM_MAX);
    egui::Rect::from_center_size(rect.center(), outer.size() / scale)
}

/// `rect` as shown in `last`, resized to `outer` (which differs from it only in width) at the same scale and left
/// edge.
fn keep_world(rect: egui::Rect, last: egui::Rect, outer: egui::Rect) -> egui::Rect {
    let shown = fit(rect, last);
    egui::Rect::from_min_size(shown.min, outer.size() * (shown.width() / last.width()))
}

/// The graph's `Scene`: its zoom range, and the primary button pans unless `drag_pan` is off (while a link retargets).
pub(crate) fn show_scene<R>(
    ui: &mut egui::Ui,
    rect: &mut egui::Rect,
    drag_pan: bool,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Scene::new()
        .zoom_range(GRAPH_ZOOM_MIN..=GRAPH_ZOOM_MAX)
        .drag_pan_buttons(if drag_pan { egui::DragPanButtons::PRIMARY } else { egui::DragPanButtons::empty() })
        .show(ui, rect, body)
}

/// Initial visible world-space rect for the graph's `egui::Scene`, before
/// any user panning/zooming — generous enough to show a handful of settled
/// nodes around `GRAPH_WORLD_CENTER` at 1:1 zoom.
const GRAPH_SCENE_DEFAULT_SIZE: egui::Vec2 = egui::vec2(900.0, 620.0);

pub(crate) fn default_graph_scene_rect() -> egui::Rect {
    egui::Rect::from_center_size(egui::Pos2::new(0.0, 0.0), GRAPH_SCENE_DEFAULT_SIZE)
}

impl App {
    /// Where a world-space rect lands on screen in Graph view right now --
    /// the same projection `Scene` applies, computed outside it (see
    /// `GraphCamera::transform`).
    pub(crate) fn graph_world_rect_to_screen(&self, world: egui::Rect) -> egui::Rect {
        self.camera.transform(self.graph_scene_outer_rect()) * world
    }

    /// Inverse of `graph_world_rect_to_screen`: where a screen point
    /// (window points, Graph view) lands in world space right now: the
    /// inverse of the projection `graph_world_rect_to_screen` uses. Used to
    /// place a file dropped on the window (`drop_file`).
    pub(crate) fn graph_screen_point_to_world(&self, point: egui::Pos2) -> egui::Vec2 {
        (self.camera.transform(self.graph_scene_outer_rect()).inverse() * point).to_vec2()
    }

    /// The Graph view's scene area in window points: below the toolbar,
    /// minus the right panel (`App::right_panel_width_shown`). The one
    /// definition both screen<->world conversions use; `build_graph_ui`
    /// reads the live layout rect instead, which this mirrors for code
    /// outside the frame.
    pub(crate) fn graph_scene_outer_rect(&self) -> egui::Rect {
        let screen = self.screen_size_points();
        let panel = self.right_panel_width_shown();
        egui::Rect::from_min_size(
            egui::pos2(0.0, GRAPH_TOOLBAR_HEIGHT_POINTS),
            egui::vec2((screen.x - panel).max(0.0), (screen.y - GRAPH_TOOLBAR_HEIGHT_POINTS).max(0.0)),
        )
    }

    /// Flips `GraphUi::detail` with hysteresis from how many of `items` are in view.
    pub(super) fn update_graph_lod(&mut self, items: &[CardEntry]) {
        // Level-of-detail: count how many nodes at this level actually
        // intersect the viewport, then step `GraphUi::detail` with `Detail::next`'s
        // hysteresis gap (see `LOD_SIMPLIFY_COUNT`'s doc comment). Uses this frame's not-yet-updated `camera.rect`, the
        // same one-frame-stale viewport the render loops' own cull check
        // already accepts.
        let lod_visible_count: usize =
            items.iter().filter(|item| item.caps().framed && item.rect.intersects(self.camera.rect)).count();
        self.graph.detail = self.graph.detail.next(lod_visible_count);
    }

    /// Frames every card of the level: the toolbar's Fit, headless `FITVIEW`.
    pub(crate) fn fit_view(&mut self) {
        self.camera.jump_to(self.fit_all_nodes_scene_rect());
        self.interaction.pending_new_node = None;
    }

    /// Applies a pending frame-restore and the toolbar's Fit request to the camera.
    pub(crate) fn apply_camera_requests(&mut self, reset_view: bool) {
        // See `GraphCamera::frame_restored`.
        if self.camera.frame_restored && self.spawns.tab_spawns_in_flight == 0 {
            self.camera.frame_restored = false;
            // Settled first, as in `enter_level`: fitting the
            // pre-settle positions would leave spread-out nodes off screen.
            self.layout_current_level();
            self.graph.settled_key = Some(self.current_level_settle_key());
            self.camera.jump_to(self.fit_all_nodes_scene_rect());
        }
        if reset_view {
            self.fit_view();
        }
        self.frame_new_strip();
        // A card with no rect yet is waited for. One that has a rect is done with either way: an ease would override
        // a pan with the button down (any press fills `drag_history`), and a card on another level isn't drawn here.
        if let Some((id, rect)) = self.camera.reveal.and_then(|id| Some((id, self.card_rect(id)?))) {
            self.camera.reveal = None;
            if self.in_level(id) && self.camera.drag_history.is_empty() {
                self.camera.pan_to(rect, crate::frame_time::now(&self.egui_ctx));
            }
        }
        // An ease would move the world under a dragged card, so a drag ends any (a press-drag can follow
        // the click that started one) and refuses new ones.
        if self.interaction.dragging.is_some() {
            self.camera.tween = None;
        }
    }

    /// Re-lays-out the level when its node set or a card's size changed, unless a drag is in progress.
    pub(super) fn settle_level_if_changed(&mut self, key: crate::level::SettleKey) {
        if self.interaction.dragging.is_none() {
            // Same formula `current_level_settle_key()` computes, just
            // built from this frame's already-cached `items` instead of
            // redoing the level scan a second time.
            let current_key = (self.current_group, key);
            if self.graph.settled_key.as_ref() != Some(&current_key) {
                self.layout_current_level();
                self.graph.settled_key = Some(current_key);
            }
        }
    }

    /// Applies the zoom chip's 100% and step requests to the camera rect.
    pub(super) fn apply_zoom_requests(
        &mut self,
        scene_outer_rect: egui::Rect,
        reset_zoom: bool,
        graph_zoom_step: Option<f32>,
    ) {
        if reset_zoom {
            // Keeps the current pan (unlike "Reset View", which re-fits
            // everything) -- `GraphCamera::transform` derives
            // `zoom_scale` as `screen_size / camera.rect.size()`
            // (`.min_elem()` of the two axis ratios), so matching the world
            // rect's size to the screen's own size on both axes makes that
            // ratio exactly 1.0, the definition of "100%" this readout uses.
            self.camera.zoom(|r| egui::Rect::from_center_size(r.center(), scene_outer_rect.size()));
        }
        if let Some(scale) = self.graph.pending_zoom.take() {
            let scale = scale.clamp(GRAPH_ZOOM_MIN, GRAPH_ZOOM_MAX);
            self.camera.zoom(|r| egui::Rect::from_center_size(r.center(), scene_outer_rect.size() / scale));
        }
        if let Some(factor) = graph_zoom_step {
            let screen = scene_outer_rect.size();
            self.camera.zoom(|r| step_scene_rect(r, factor, screen, GRAPH_ZOOM_MIN, GRAPH_ZOOM_MAX));
        }
    }

    /// Minimap: a small fixed overview in the graph panel's bottom-right
    /// corner, screen-space (drawn via `overlay_painter`, so it's
    /// unaffected by Scene's own pan/zoom the same way node labels are)
    /// showing every current-level node as a dot and the main view's
    /// current viewport as an outlined rect. World bounds reuse
    /// `fit_all_nodes_scene_rect()` -- the same extent "Reset View" and
    /// entering/leaving a group already frame to, so the minimap and the
    /// main view always agree on "the whole graph". Clicking anywhere in
    /// it recenters the main viewport there without changing zoom.
    /// Returns the minimap's screen rect, the world bounds it shows and
    /// its world-to-minimap scale, for `handle_minimap_click`. Not drawn
    /// (`None`) while every card at this level is in view: there's nowhere
    /// off screen to navigate to, and it would only cover the cards in
    /// its corner.
    pub(crate) fn draw_graph_minimap(
        &self,
        ui: &egui::Ui,
        overlay_painter: &egui::Painter,
        scene_outer_rect: egui::Rect,
        items: &[CardEntry],
    ) -> Option<(egui::Rect, egui::Rect, f32)> {
        if items.is_empty() {
            return None;
        }
        let world_bounds = self.bounds_for_rects(items.iter().map(|item| item.rect));
        if self.camera.rect.contains_rect(world_bounds.shrink(GRAPH_FIT_MARGIN)) {
            return None;
        }
        let minimap_size = egui::vec2(160.0, 110.0);
        let minimap_rect = egui::Rect::from_min_size(
            scene_outer_rect.right_bottom() - minimap_size - egui::Vec2::splat(12.0),
            minimap_size,
        );
        let minimap_scale = (minimap_rect.width() / world_bounds.width().max(1.0))
            .min(minimap_rect.height() / world_bounds.height().max(1.0));
        let world_to_minimap =
            |p: egui::Pos2| -> egui::Pos2 { minimap_rect.center() + (p - world_bounds.center()) * minimap_scale };
        overlay_painter.rect_filled(minimap_rect, 4.0, with_alpha(palette(ui.visuals()).canvas, 200));
        for item in items {
            let (radius, color) = match item.kind.ty {
                ty if is_container(ty) => (3.0, accent(ui.visuals())),
                TYPE_TAB => (2.0, ui.visuals().text_color()),
                TYPE_DOWNLOAD => (2.0, ui.visuals().weak_text_color()),
                TYPE_NOTE => (2.0, NOTE_CARD_COLOR),
                // Image, PDF and JSON cards, a JSON level's cards and the virtual ones; a type this build doesn't
                // know draws as one of them.
                _ => (2.0, accent(ui.visuals())),
            };
            let failed = item.id.node().and_then(|id| self.nodes.get(&id)).is_some_and(|n| n.tab_failed());
            let color = if failed { danger(ui.visuals()) } else { color };
            overlay_painter.circle_filled(world_to_minimap(item.rect.center()), radius, color);
        }
        let viewport_rect =
            egui::Rect::from_two_pos(world_to_minimap(self.camera.rect.min), world_to_minimap(self.camera.rect.max))
                .intersect(minimap_rect);
        overlay_painter.rect_stroke(
            viewport_rect,
            0.0,
            egui::Stroke::new(1.5, accent(ui.visuals())),
            egui::StrokeKind::Inside,
        );
        overlay_painter.rect_stroke(
            minimap_rect,
            4.0,
            egui::Stroke::new(1.0, ui.visuals().weak_text_color()),
            egui::StrokeKind::Inside,
        );
        Some((minimap_rect, world_bounds, minimap_scale))
    }

    /// Pan momentum bookkeeping -- see `PanMomentum`'s own doc
    /// comment. `actively_panning` requires the pointer to still be
    /// held down (ruling out a single-frame minimap-click jump, which
    /// never has "held down across multiple frames" to sample a
    /// velocity from), no node currently grabbed (a node drag moves
    /// the node, not the camera, so it'd contribute a bogus near-zero
    /// sample anyway, but this is the explicit, intended guard), no
    /// connect-drag (the camera stays put, but a wheel zoom mid-drag moves
    /// its centre, which would start a glide on release; the press's
    /// "grab it to stop it" is `start_connect_drag`'s), and
    /// no `GraphCameraTween` in progress (that already owns
    /// `camera.rect` this frame).
    pub(crate) fn track_pan_momentum(&mut self, ui: &egui::Ui, scene_rect: egui::Rect) {
        let pointer_down = ui.input(|i| i.pointer.primary_down());
        let actively_panning = pointer_down
            && self.interaction.dragging.is_none()
            && self.link.connect_drag.is_none()
            && self.camera.tween.is_none();
        if actively_panning {
            // A fresh grab of the background cancels any momentum still
            // gliding from an earlier release -- "grab it to stop it".
            self.camera.momentum = None;
            self.camera.drag_history.push_back((ui.ctx().time(), scene_rect.center()));
            while self.camera.drag_history.len() > PAN_HISTORY_LEN {
                self.camera.drag_history.pop_front();
            }
        } else {
            if self.camera.momentum.is_none() && ui.input(|i| i.pointer.primary_released()) {
                if let (Some(&(t0, p0)), Some(&(t1, p1))) =
                    (self.camera.drag_history.front(), self.camera.drag_history.back())
                {
                    let dt = (t1 - t0) as f32;
                    if dt > 0.01 {
                        let velocity = (p1 - p0) / dt;
                        if velocity.length() >= PAN_MOMENTUM_MIN_SPEED {
                            self.camera.momentum = Some(PanMomentum {
                                initial_velocity: velocity,
                                start: ui.ctx().time(),
                                start_center: scene_rect.center(),
                            });
                        }
                    }
                }
            }
            // Not actively panning this frame for any reason (released,
            // never pressed, grabbed a node, mid-tween) -- clear so a
            // stale sample from an unrelated earlier gesture can never
            // leak into a later release's velocity estimate.
            self.camera.drag_history.clear();
        }
    }

    /// Minimap click-to-recenter: deliberately registered *after*
    /// `build_graph_ui`'s `Scene::show` (not alongside the minimap's own drawing,
    /// which runs before it) -- egui resolves overlapping hit-testing in
    /// the same layer by allocation order, last-registered on top, so an
    /// `interact()` added before Scene's own background pan sense would
    /// lose the minimap's screen area to it. `world_bounds`/
    /// `minimap_rect`/`minimap_scale` are what `draw_graph_minimap`
    /// returned.
    /// Read raw pointer state rather than `ui.interact()`: Scene's own
    /// background pan sense already covers this whole panel (it's
    /// allocated over `scene_outer_rect`, which the minimap sits inside)
    /// and wins egui's hit-testing for any widget added here, so a
    /// normal `interact()`-based click never sees the pointer, not even a
    /// hover. The rectangle-select marquee reads `ui.input` directly and
    /// ignores widget hit-testing for the same reason.
    pub(crate) fn handle_minimap_click(
        &mut self,
        ui: &egui::Ui,
        minimap_rect: egui::Rect,
        world_bounds: egui::Rect,
        minimap_scale: f32,
    ) {
        let minimap_clicked = ui.input(|i| {
            i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|p| minimap_rect.contains(p))
        });
        if minimap_clicked {
            if let Some(click_pos) = ui.input(|i| i.pointer.interact_pos()) {
                let world_click = world_bounds.center() + (click_pos - minimap_rect.center()) / minimap_scale;
                self.camera.jump_to(egui::Rect::from_center_size(world_click, self.camera.rect.size()));
                self.interaction.pending_new_node = None;
            }
        }
    }
}

#[cfg(test)]
mod tests;
