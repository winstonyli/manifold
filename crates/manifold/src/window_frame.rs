//! The custom window frame's geometry: where the caption buttons sit and what a point in the window means (client,
//! caption, the maximize button, or a resize edge). Pure and platform-neutral, so the Windows `WM_NCHITTEST` subclass
//! and the Linux drag code call the same `hit`. See the custom decorations spec, "Home" and "The hit test".

#![allow(dead_code, reason = "the Windows subclass, the drawing and the Linux drag code use these in later tasks")]

use std::sync::Mutex;

use egui::{pos2, vec2, Pos2, Rect, Vec2};
use winit::window::ResizeDirection;

use crate::theme::CHROME_HEIGHT_POINTS;

/// Windows 11's caption button width.
pub(crate) const BUTTON_WIDTH_POINTS: f32 = 46.0;

/// What a point in the window means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hit {
    Client,
    Caption,
    Maximize,
    Edge(ResizeDirection),
}

/// Minimize, maximize and close, left to right, flush with the window's right edge (physical px).
pub(crate) fn button_rects(size: Vec2, scale: f32) -> [Rect; 3] {
    let (w, h) = (BUTTON_WIDTH_POINTS * scale, CHROME_HEIGHT_POINTS * scale);
    std::array::from_fn(|i| Rect::from_min_size(pos2(size.x - w * (3 - i) as f32, 0.0), vec2(w, h)))
}

/// The resize border's thickness in physical px: the system's sizing frame at the window's DPI on Windows, a fixed
/// 6 pt elsewhere.
pub(crate) fn resize_border(scale: f32) -> f32 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::HiDpi::GetSystemMetricsForDpi;
        use windows_sys::Win32::UI::WindowsAndMessaging::{SM_CXPADDEDBORDER, SM_CXSIZEFRAME};
        let dpi = (96.0 * scale).round() as u32;
        // SAFETY: a plain metrics query with no pointers.
        let metric = |index| unsafe { GetSystemMetricsForDpi(index, dpi) };
        (metric(SM_CXSIZEFRAME) + metric(SM_CXPADDEDBORDER)) as f32
    }
    #[cfg(not(windows))]
    {
        6.0 * scale
    }
}

/// What `point` (physical px, client coordinates; y < 0 is the top edge) is. In order: a resize edge (not maximized;
/// the top edge alone gives way to an `interactive` rect), the buttons, the caption band, else client.
pub(crate) fn hit(size: Vec2, scale: f32, maximized: bool, interactive: &[Rect], point: Pos2) -> Hit {
    if !maximized {
        let border = resize_border(scale);
        let west = point.x < border;
        let east = point.x >= size.x - border;
        let south = point.y >= size.y - border;
        let north = point.y < border && !interactive.iter().any(|r| r.contains(point));
        use ResizeDirection::*;
        let edge = match (north, south, west, east) {
            (true, _, true, _) => Some(NorthWest),
            (true, _, _, true) => Some(NorthEast),
            (_, true, true, _) => Some(SouthWest),
            (_, true, _, true) => Some(SouthEast),
            (true, ..) => Some(North),
            (_, true, ..) => Some(South),
            (_, _, true, _) => Some(West),
            (_, _, _, true) => Some(East),
            _ => None,
        };
        if let Some(direction) = edge {
            return Hit::Edge(direction);
        }
    }
    let [minimize, maximize, close] = button_rects(size, scale);
    if maximize.contains(point) {
        return Hit::Maximize;
    }
    if minimize.contains(point) || close.contains(point) {
        return Hit::Client;
    }
    let in_band = point.y >= 0.0 && point.y < CHROME_HEIGHT_POINTS * scale;
    if in_band && !interactive.iter().any(|r| r.contains(point)) {
        Hit::Caption
    } else {
        Hit::Client
    }
}

/// The last pass's widgets that sense a click or a drag and reach into the caption band, in physical px: where a
/// press must not drag the window. After `run_ui`, `prev_pass` is the pass just finished. `interact_rect` is already
/// clipped to its layer's visible area.
pub(crate) fn interactive_rects(ctx: &egui::Context) -> Vec<Rect> {
    let band = Rect::from_min_max(pos2(f32::MIN, 0.0), pos2(f32::MAX, CHROME_HEIGHT_POINTS));
    let scale = ctx.pixels_per_point();
    crate::identity::widget_rects(ctx)
        .into_iter()
        .filter(|w| w.sense.senses_click() || w.sense.senses_drag())
        .map(|w| crate::identity::to_global(ctx, w.layer_id, w.interact_rect))
        .filter(|r| r.intersects(band))
        .map(|r| Rect::from_min_max(r.min * scale, r.max * scale))
        .collect()
}

static INTERACTIVE: Mutex<Vec<Rect>> = Mutex::new(Vec::new());

/// Stores the finished pass's `interactive_rects` for the hit test, which runs on the window's own message path.
pub(crate) fn update_interactive(ctx: &egui::Context) {
    *INTERACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = interactive_rects(ctx);
}

/// The rects `update_interactive` last stored.
pub(crate) fn interactive() -> Vec<Rect> {
    INTERACTIVE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[cfg(test)]
mod tests;
