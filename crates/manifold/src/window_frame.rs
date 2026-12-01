//! The custom window frame's geometry: where the caption buttons sit and what a point in the window means (client,
//! caption, the maximize button, or a resize edge). Pure and platform-neutral, so the Windows `WM_NCHITTEST` subclass
//! and the Linux drag code call the same `hit`. See the custom decorations spec, "Home" and "The hit test".

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use egui::{pos2, vec2, Pos2, Rect, Vec2};
use winit::window::ResizeDirection;

use crate::theme::CHROME_HEIGHT_POINTS;

#[cfg(windows)]
pub(crate) mod win32;

/// The caption buttons' indices in `button_rects`.
const MINIMIZE: usize = 0;
const MAXIMIZE: usize = 1;
const CLOSE: usize = 2;

/// Windows 11's caption button width.
pub(crate) const BUTTON_WIDTH_POINTS: f32 = 46.0;

/// Empty band every toolbar row leaves before the caption buttons, so the window can be dragged from any view
/// (`theme::toolbar_panel`; a field that takes the free width, like Tab view's address bar, stops short of it).
pub(crate) const CAPTION_GAP_POINTS: f32 = 48.0;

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

/// Whether the app window's DWM border was removed (`win32::border_none`); false off Windows, which has none.
pub(crate) fn border_none() -> bool {
    #[cfg(windows)]
    return win32::border_none();
    #[cfg(not(windows))]
    false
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

/// The caption buttons' area id: one owner, for the drawing and for `EXPORTSTATE`, which must not list it as a popup.
pub(crate) fn caption_id() -> egui::Id {
    egui::Id::new("caption_buttons")
}

/// The temp bool the close button sets; `App::take_close_request` reads it.
const CLOSE_ID: &str = "close_window";

/// Minimize, maximize (restore when maximized) and close, drawn at the window's top-right on every view: an
/// `egui::Area` above the foreground layers, so no popup or scrim covers them. Clicks (pointer, keyboard or accesskit)
/// minimize or maximize the window directly; close sets the `close_window` temp bool for the event loop.
pub(crate) fn caption_buttons(ctx: &egui::Context, window: Option<&winit::window::Window>) {
    use egui_phosphor::light as icon;
    let screen = ctx.content_rect().size();
    let rects = button_rects(screen, 1.0);
    let maximized = window.is_some_and(|w| w.is_maximized());
    let maximize_name = if maximized { "Restore window" } else { "Maximize window" };
    let mut glyphs = [icon::MINUS; 3];
    glyphs[MAXIMIZE] = if maximized { icon::COPY } else { icon::SQUARE };
    glyphs[CLOSE] = icon::X;
    let mut names = ["Minimize window"; 3];
    names[MAXIMIZE] = maximize_name;
    names[CLOSE] = "Close window";
    // Exactly the buttons' span: egui sizes a new Area at `default_area_size` (600 pt) and `constrain` shifts it left
    // to fit, which would widen it over the toolbar and swallow its pointer.
    let span = rects[MINIMIZE].union(rects[CLOSE]);
    let area = egui::Area::new(caption_id()).order(egui::Order::Tooltip).fixed_pos(span.min);
    area.default_size(span.size()).constrain(false).show(ctx, |ui| {
        for (i, rect) in rects.into_iter().enumerate() {
            // Not focusable: Tab must not land on buttons that show no focus ring.
            let response = ui.allocate_rect(rect, egui::Sense::CLICK);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, names[i]));
            // On Windows the maximize button is also hovered through the native snap-layout hit test, which egui
            // never sees.
            #[cfg(windows)]
            let hovered = response.hovered() || (i == MAXIMIZE && win32::max_hovered());
            #[cfg(not(windows))]
            let hovered = response.hovered();
            let visuals = ui.visuals();
            let mut color = visuals.text_color();
            if hovered {
                let fill = if i == CLOSE { CLOSE_RED } else { visuals.widgets.hovered.weak_bg_fill };
                ui.painter().rect_filled(rect, 0.0, fill);
                if i == CLOSE {
                    color = egui::Color32::WHITE;
                }
            }
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                glyphs[i],
                egui::FontId::proportional(16.0),
                color,
            );
            if response.clicked() {
                match (i, window) {
                    (MINIMIZE, Some(w)) => w.set_minimized(true),
                    (MAXIMIZE, Some(w)) => w.set_maximized(!w.is_maximized()),
                    (CLOSE, _) => ctx.data_mut(|d| {
                        d.insert_temp(egui::Id::new(CLOSE_ID), true);
                    }),
                    _ => {}
                }
            }
        }
    });
}

/// Windows 11's close-button hover red.
const CLOSE_RED: egui::Color32 = egui::Color32::from_rgb(196, 43, 28);

impl crate::App {
    /// Whether the close button was clicked since the last call.
    pub(crate) fn take_close_request(&self) -> bool {
        self.egui_ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new(CLOSE_ID))).unwrap_or(false)
    }
}

/// A release of the maximize button's native press: whether it is a click. Clears `pressed` either way, so a press
/// ends with its first release; a leave clears it first (`store(false)`) and cancels the click.
#[cfg_attr(not(windows), allow(dead_code, reason = "only the Windows frame subclass calls it"))]
fn take_press(pressed: &AtomicBool, over_max: bool) -> bool {
    pressed.swap(false, Ordering::Relaxed) && over_max
}

/// Whether the frame took a press (a drag, a resize, the maximize button, the system menu) since the last
/// `take_frame_press`: egui never saw it, so `outside_click` hands it to egui as a click outside everything.
static FRAME_PRESSED: AtomicBool = AtomicBool::new(false);

/// Notes a press the frame took, for the next frame. Called on the window's message path.
pub(crate) fn note_frame_press() {
    FRAME_PRESSED.store(true, Ordering::Relaxed);
}

/// Whether `note_frame_press` was called since the last call.
pub(crate) fn take_frame_press() -> bool {
    FRAME_PRESSED.swap(false, Ordering::Relaxed)
}

/// Where `outside_click` clicks: far outside the window, past egui's hit-test radius, so no widget is under it (the
/// press itself may have been over one, as the maximize button or a view drawn under a resize edge), and outside every
/// popup.
const OUTSIDE: Pos2 = pos2(-10_000.0, -10_000.0);

/// The egui events that stand for a press the frame took: a primary click at `OUTSIDE`, then the pointer gone (it
/// is the frame's or the window manager's until the next move). Every "click outside" check (popups, menus) closes its
/// popup, as a native frame's press dismisses an open menu, and nothing else acts on it. Run its pass in `hold_focus`.
pub(crate) fn outside_click(modifiers: egui::Modifiers) -> Vec<egui::Event> {
    let button =
        |pressed| egui::Event::PointerButton { pos: OUTSIDE, button: egui::PointerButton::Primary, pressed, modifiers };
    vec![egui::Event::PointerMoved(OUTSIDE), button(true), button(false), egui::Event::PointerGone]
}

/// Runs `pass` with egui's click-elsewhere focus loss off when `hold` (a pass carrying `outside_click`): a press on
/// the frame dismisses menus but, as on a native title bar, leaves keyboard focus (the address bar) where it was.
pub(crate) fn hold_focus<R>(ctx: &egui::Context, hold: bool, pass: impl FnOnce() -> R) -> R {
    if !hold {
        return pass();
    }
    let was = ctx.options(|o| o.input_options.surrender_focus_on);
    ctx.options_mut(|o| o.input_options.surrender_focus_on = egui::SurrenderFocusOn::Never);
    let result = pass();
    ctx.options_mut(|o| o.input_options.surrender_focus_on = was);
    result
}

/// What a press on the frame starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(windows, allow(dead_code, reason = "only the Linux press path acts on it"))]
pub(crate) enum FrameAction {
    Drag,
    Resize(ResizeDirection),
    ToggleMaximize,
}

/// What a left press at `pos_px` (physical px) does to the frame, `None` when it belongs to the client or the maximize
/// button. A caption press drags; a second within the double-click time and slop of the last one toggles maximized
/// (the window manager's drag grab swallows the release, so egui's own double click never fires). `last` holds the
/// previous caption press.
#[cfg_attr(windows, allow(dead_code, reason = "only the Linux press path calls it outside tests"))]
pub(crate) fn frame_press(
    size_px: Vec2,
    scale: f32,
    maximized: bool,
    interactive: &[Rect],
    pos_px: Pos2,
    now: std::time::Instant,
    last: &mut Option<(std::time::Instant, Pos2)>,
) -> Option<FrameAction> {
    use crate::click_count::{MULTI_CLICK_SLOP, MULTI_CLICK_TIME};
    match hit(size_px, scale, maximized, interactive, pos_px) {
        Hit::Caption => {
            let again = last.take().is_some_and(|(t, p)| {
                now.duration_since(t) <= MULTI_CLICK_TIME
                    && (p.x - pos_px.x).abs() as f64 <= MULTI_CLICK_SLOP
                    && (p.y - pos_px.y).abs() as f64 <= MULTI_CLICK_SLOP
            });
            if again {
                Some(FrameAction::ToggleMaximize)
            } else {
                *last = Some((now, pos_px));
                Some(FrameAction::Drag)
            }
        }
        Hit::Edge(d) => Some(FrameAction::Resize(d)),
        Hit::Client | Hit::Maximize => None,
    }
}

/// The last caption press, for `frame_press`'s double-click detection.
#[cfg(not(windows))]
static LAST_CAPTION_PRESS: Mutex<Option<(std::time::Instant, Pos2)>> = Mutex::new(None);

/// Linux: a left press at `pos_px` on the band or an edge starts the window manager's drag or resize; whether it took
/// the press. Called before egui or the page sees the event, so neither also acts on it.
#[cfg(not(windows))]
pub(crate) fn linux_press(window: &winit::window::Window, pos_px: Pos2) -> bool {
    let size = window.inner_size();
    let mut last = LAST_CAPTION_PRESS.lock().unwrap_or_else(|e| e.into_inner());
    let action = frame_press(
        vec2(size.width as f32, size.height as f32),
        window.scale_factor() as f32,
        window.is_maximized(),
        &interactive(),
        pos_px,
        std::time::Instant::now(),
        &mut last,
    );
    match action {
        Some(FrameAction::Drag) => {
            let _ = window.drag_window();
        }
        Some(FrameAction::Resize(d)) => {
            let _ = window.drag_resize_window(d);
        }
        Some(FrameAction::ToggleMaximize) => window.set_maximized(!window.is_maximized()),
        None => return false,
    }
    note_frame_press();
    window.request_redraw();
    true
}

/// Linux: the resize cursor on an edge. After the page's pointer sync, so it wins over the page's cursor.
#[cfg(not(windows))]
pub(crate) fn linux_cursor(ctx: &egui::Context, window: &winit::window::Window, out: &mut egui::PlatformOutput) {
    let scale = ctx.pixels_per_point();
    let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) else { return };
    let size = window.inner_size();
    let size = vec2(size.width as f32, size.height as f32);
    if let Hit::Edge(d) = hit(size, scale, window.is_maximized(), &interactive(), pos * scale) {
        out.cursor_icon = resize_cursor(d);
    }
}

#[cfg(not(windows))]
fn resize_cursor(d: ResizeDirection) -> egui::CursorIcon {
    use egui::CursorIcon::*;
    match d {
        ResizeDirection::North => ResizeNorth,
        ResizeDirection::NorthEast => ResizeNorthEast,
        ResizeDirection::East => ResizeEast,
        ResizeDirection::SouthEast => ResizeSouthEast,
        ResizeDirection::South => ResizeSouth,
        ResizeDirection::SouthWest => ResizeSouthWest,
        ResizeDirection::West => ResizeWest,
        ResizeDirection::NorthWest => ResizeNorthWest,
    }
}

#[cfg(test)]
mod tests;
