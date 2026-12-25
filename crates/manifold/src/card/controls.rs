//! Graph card corner controls: which buttons a card shows, where they sit, what a click does, and how they paint.

use super::*;
use crate::caps::Click;

/// An on-card button of a graph card's frame. `card_controls` lists them
/// in registration order, so where two overlap the later one takes the
/// pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum CardControl {
    Audio,
    /// A PDF card: opens its file in the PDF program, for paper.
    Print,
    Eject,
    Close,
}

impl CardControl {
    /// Revealed on hover, rather than always shown.
    pub(crate) fn hover_only(self) -> bool {
        matches!(self, CardControl::Print | CardControl::Eject | CardControl::Close)
    }

    /// What clicking it does. Close is `Delete` (`App::close_node`) on every kind, a group included: the ✕, Del and
    /// middle-click close a group with its members, restorable from Recently Closed. Dissolving one is the explicit
    /// "Dissolve Group" menu row and the toolbar's Ungroup All.
    pub(crate) fn action(self) -> NodeAction {
        match self {
            CardControl::Audio => NodeAction::ToggleMute,
            CardControl::Print => NodeAction::PrintFile,
            CardControl::Eject => NodeAction::RemoveFromGroup,
            CardControl::Close => NodeAction::Delete,
        }
    }

    /// Its hover text, so an icon-only control says what a click does.
    pub(crate) fn tip(self, view: &CardView) -> &'static str {
        match self {
            CardControl::Audio if view.muted => "Unmute",
            CardControl::Audio => "Mute",
            CardControl::Print => "Print",
            CardControl::Eject => "Remove from group",
            CardControl::Close => match del_verb(view.kind) {
                "close" => "Close",
                "remove" => "Remove",
                _ => "Delete",
            },
        }
    }

    /// Its hit and paint rect, centered on one of the card's corners.
    pub(crate) fn rect(self, card: egui::Rect, inv_zoom: f32) -> egui::Rect {
        let (anchor, size) = match self {
            CardControl::Audio => (card.right_top() + egui::vec2(-8.0, 8.0) * inv_zoom, 16.0),
            CardControl::Print => (card.right_bottom(), 18.0),
            CardControl::Eject => (card.left_top(), 18.0),
            CardControl::Close => (card.right_top(), 18.0),
        };
        egui::Rect::from_center_size(anchor, egui::Vec2::splat(size) * inv_zoom)
    }
}

/// What Del (the card's Close) does to a `kind` of card, for the focused card's key hint: the first word of the
/// node menu's row hinted Del.
pub(crate) fn del_verb(kind: CardKind) -> &'static str {
    kind.caps().delete_verb
}

/// What a double-click (or Enter) on a `kind` of card does, for the kinds whose click is a `NodeAction`
/// (`App::draw_graph_cards`; a card whose file is missing retries it instead):
/// - Tab, Unloaded: opens it into Tab view (an unloaded one wakes, `App::wake_tab`).
/// - Image: maximizes it into Item view, the gesture a tab uses.
/// - Download, Pdf: reveals the file. A PDF has no Item view, so it gets the other file card's click.
///
/// A Note's double-click edits it in place and a Group or Json enters its level, in the caller (`Click::Edit` and
/// `Click::Enter`). A single click only selects (`App::select_only`).
pub(crate) fn click_action(kind: CardKind) -> Option<NodeAction> {
    kind.caps().click.and_then(|click| match click {
        Click::Open => Some(NodeAction::Open),
        Click::Reveal => Some(NodeAction::Reveal),
        Click::Edit | Click::Enter => None,
    })
}

/// The buttons `view`'s card shows, in registration order (see
/// `CardControl`): a live tab's audio indicator while playing or muted, eject on
/// a grouped one, Print on a PDF with a file, and a closable card's ✕ last, so it wins over anything under it.
pub(crate) fn card_controls(view: &CardView) -> Vec<CardControl> {
    // A virtual kind has no node to colour, pin, eject or close.
    if !view.kind.caps().stored_controls {
        return Vec::new();
    }
    let mut controls = Vec::new();
    if view.kind.ty == TYPE_TAB {
        // Also while muted after audio stops, so a mute can always be
        // seen and undone from Graph view. An unloaded card has no engine
        // to be playing or muted, so it never gets this control.
        if view.kind.loaded() && (view.audio_playing || view.muted) {
            controls.push(CardControl::Audio);
        }
    }
    if view.printable {
        controls.push(CardControl::Print);
    }
    if view.in_group {
        controls.push(CardControl::Eject);
    }
    if view.closable {
        controls.push(CardControl::Close);
    }
    controls
}

/// Returns its response: the frame turns a click into
/// `control.action()` and counts its hover as the card's. Icons are
/// painted on the overlay layer (see `DeferredOverlays`), like card text.
#[allow(
    clippy::too_many_arguments,
    reason = "free function: callers hold no CardPass, and a struct for one call site would only rename the arguments"
)]
pub(crate) fn paint_card_control(
    ui: &egui::Ui,
    deferred_overlays: &mut DeferredOverlays,
    control: CardControl,
    card_rect: egui::Rect,
    card: CardId,
    view: &CardView,
    style: &CardStyle,
    inv_zoom: f32,
    detail: crate::graph_ui::Detail,
) -> egui::Response {
    let rect = control.rect(card_rect, inv_zoom);
    let response = ui
        // Not focusable: Tab moves between cards only, and the keyboard reaches these actions
        // through Delete and the node menu.
        .interact(rect, egui::Id::new(("graph_card_control", control, card)), egui::Sense::CLICK)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    match control {
        // Audio-playing/muted indicator: shown while playing so audio
        // isn't a surprise, and kept showing while muted (even after
        // audio stops) so a mute can always be seen and undone from
        // Graph view without first switching to Tab view.
        // `audio_playing` is only ever true for WebView2/WebKit tabs —
        // see `TabPayload::audio_playing`'s doc comment. Muted draws a
        // real `SPEAKER_X` icon; actually playing draws a small
        // painter-drawn waveform instead -- see its own rationale below.
        CardControl::Audio => {
            if view.muted {
                // Muted stays static -- nothing is actually
                // playing to animate. A real `SPEAKER_X` icon
                // rather than a plain red dot (migrated
                // alongside the pin/eject icons): a bare dot
                // only meant "muted" once you'd learned the
                // convention, where the icon states it. Text,
                // so drawn on `overlay_painter` like the pin/
                // eject icons, not `ui.painter()` like the
                // waveform's own vector bars below.
                if detail.content() {
                    push_centered_text(
                        deferred_overlays,
                        rect.center(),
                        egui_phosphor::light::SPEAKER_X,
                        12.0,
                        danger(ui.visuals()),
                    );
                }
            } else {
                // Actually playing: a tiny 3-bar waveform
                // instead of a static dot -- painter-drawn
                // rects, not a speaker/equalizer glyph, same
                // "this app's font can't be trusted with
                // symbol glyphs" reasoning as everywhere else.
                // Three bars on staggered sine phases so they don't all move in lockstep, on frame time
                // (`frame_time`), so a headless shot of them repeats.
                // An idle window draws at a lower rate than the bars need.
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
                let t = ui.ctx().time();
                let bar_w = 2.5 * inv_zoom;
                let gap = 1.5 * inv_zoom;
                let max_h = 10.0 * inv_zoom;
                let min_h = 3.0 * inv_zoom;
                let total_w = bar_w * 3.0 + gap * 2.0;
                let base_x = rect.center().x - total_w / 2.0;
                let base_y = rect.center().y + max_h / 2.0;
                for i in 0..3 {
                    let phase = i as f64 * 1.7;
                    let h = min_h + (max_h - min_h) * 0.5 * (1.0 + (t * 6.0 + phase).sin() as f32);
                    let x = base_x + i as f32 * (bar_w + gap);
                    let bar_rect =
                        egui::Rect::from_min_max(egui::Pos2::new(x, base_y - h), egui::Pos2::new(x + bar_w, base_y));
                    ui.painter().rect_filled(bar_rect, 1.0 * inv_zoom, palette(ui.visuals()).success);
                }
            }
        }
        CardControl::Print => {
            paint_control_square(
                ui,
                deferred_overlays,
                rect,
                response.hovered(),
                accent(ui.visuals()),
                egui_phosphor::light::PRINTER,
                style,
                inv_zoom,
                detail,
            );
        }
        CardControl::Eject => {
            paint_control_square(
                ui,
                deferred_overlays,
                rect,
                response.hovered(),
                accent(ui.visuals()),
                egui_phosphor::light::SIGN_OUT,
                style,
                inv_zoom,
                detail,
            );
        }
        CardControl::Close => {
            paint_control_square(
                ui,
                deferred_overlays,
                rect,
                response.hovered(),
                palette(ui.visuals()).danger_fill,
                egui_phosphor::light::X,
                style,
                inv_zoom,
                detail,
            );
        }
    }
    response
}

/// The ✕ and eject buttons' look: a small square in the card's close
/// colors (`card_style`), filled `hover_fill` while hovered.
#[allow(
    clippy::too_many_arguments,
    reason = "free function: callers hold no CardPass, and a struct for one call site would only rename the arguments"
)]
pub(crate) fn paint_control_square(
    ui: &egui::Ui,
    deferred_overlays: &mut DeferredOverlays,
    rect: egui::Rect,
    hovered: bool,
    hover_fill: egui::Color32,
    icon: &'static str,
    style: &CardStyle,
    inv_zoom: f32,
    detail: crate::graph_ui::Detail,
) {
    let rounding = if detail.content() { 2.0 * inv_zoom } else { 0.0 };
    ui.painter().rect_filled(rect, rounding, if hovered { hover_fill } else { style.close_fill });
    ui.painter().rect_stroke(
        rect,
        rounding,
        egui::Stroke::new(1.0 * inv_zoom, style.close_border),
        egui::StrokeKind::Inside,
    );
    if detail.content() {
        push_centered_text(deferred_overlays, rect.center(), icon, 14.0, style.close_icon);
    }
}

impl App {
    /// The pinned mark, label chips and controls; returns the clicked control's action (`close` already counts) and
    /// whether the pointer is on a control.
    pub(super) fn draw_card_controls(
        &mut self,
        ui: &mut egui::Ui,
        pass: &mut CardPass,
        c: &CardCtx,
        style: &CardStyle,
        is_hovered: bool,
        close: Option<NodeAction>,
    ) -> (Option<NodeAction>, bool) {
        let (rect, view, inv_zoom) = (c.rect, c.view, pass.inv_zoom);
        let deferred_overlays = &mut *pass.deferred_overlays;
        let mut control = close;
        let mut control_hovered = false;
        paint_pinned_mark(ui, deferred_overlays, rect, view, inv_zoom, self.graph.detail);
        capture::paint_capture_badge(ui, deferred_overlays, rect, view, inv_zoom, self.graph.detail);
        paint_label_chips(deferred_overlays, rect, view, inv_zoom, self.graph.detail, ui.visuals().dark_mode);
        for card_control in card_controls(view) {
            if card_control.hover_only() && !is_hovered {
                continue;
            }
            let control_response = paint_card_control(
                ui,
                deferred_overlays,
                card_control,
                rect,
                c.entry.id,
                view,
                style,
                inv_zoom,
                self.graph.detail,
            );
            let control_response = control_response.on_hover_text(card_control.tip(view));
            control_hovered |= control_response.hovered();
            if control_response.clicked() && control.is_none() {
                control = Some(card_control.action());
            }
        }
        (control, control_hovered)
    }
}
