//! The capture badge on a loaded tab card: a camera and/or microphone glyph while its page is capturing them.

use super::*;

/// What `view` shows: a camera glyph for video, then a microphone glyph for audio. None on an unloaded card (it has
/// no engine to capture with) or when nothing is captured.
pub(super) fn capture_glyphs(view: &CardView) -> Vec<&'static str> {
    if !view.kind.loaded() {
        return Vec::new();
    }
    [(view.capture.video, egui_phosphor::light::VIDEO_CAMERA), (view.capture.audio, egui_phosphor::light::MICROPHONE)]
        .into_iter()
        .filter_map(|(on, glyph)| on.then_some(glyph))
        .collect()
}

/// Paints the badge left of the audio control, in the danger colour so a live capture is never missed. Not a
/// control: it takes no click.
pub(super) fn paint_capture_badge(
    ui: &egui::Ui,
    deferred_overlays: &mut DeferredOverlays,
    card_rect: egui::Rect,
    view: &CardView,
    inv_zoom: f32,
    detail: crate::graph_ui::Detail,
) {
    if !detail.content() {
        return;
    }
    let color = danger(ui.visuals());
    for (i, glyph) in capture_glyphs(view).into_iter().enumerate() {
        let center = card_rect.right_top() + egui::vec2(-26.0 - 14.0 * i as f32, 8.0) * inv_zoom;
        push_centered_text(deferred_overlays, center, glyph, 12.0, color);
    }
}
