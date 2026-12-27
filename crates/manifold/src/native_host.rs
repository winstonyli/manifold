//! What the app knows of its own window for the hosts it owns: the handle a WebView2 host window is created owned by
//! (`process_manager::spawn_tab`'s `owner_hwnd`), the one `cursor_point` reads the pointer against, and the keys a
//! foreground host sends back (`ViewToHost::AppKey`) until the next frame replays them.
//!
//! It also decides where the focused tab's host window goes: `lift` says whether it covers the pane (and where, with
//! which `holes` cut for egui popups), `place_native` posts that as a `Desired` to the window-call thread (`calls`),
//! which makes the Win32 calls so the UI thread never waits on a host, and `watchdog` kills a host that stopped
//! pumping messages.

mod active;
mod calls;
mod keyboard;
pub(crate) mod watchdog;

#[cfg(test)]
use active::foreground_edge;
pub(crate) use active::Foreground;
#[cfg(windows)]
pub(crate) use active::{click_stays_with_host, install};

use crate::shortcuts::{egui_key, egui_modifiers};
use crate::store::model::NodeId;
use crate::App;
use manifold_view_protocol::KeyCode;

/// A rectangle in physical pixels of the app window: a pane, a gap between panes, a hole in a lifted page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RectPx {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) w: i32,
    pub(crate) h: i32,
}

impl RectPx {
    pub(crate) fn contains(self, x: f64, y: f64) -> bool {
        let within = |at: f64, start: i32, size: i32| at >= f64::from(start) && at < f64::from(start + size);
        within(x, self.x, self.w) && within(y, self.y, self.h)
    }

    /// In egui's points, at `ppp` pixels each.
    pub(crate) fn points(self, ppp: f32) -> egui::Rect {
        let min = egui::pos2(self.x as f32, self.y as f32) / ppp;
        egui::Rect::from_min_size(min, egui::vec2(self.w as f32, self.h as f32) / ppp)
    }
}

/// Where the focused tab's host window goes (`lift`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Lift {
    pub(crate) hwnd: u64,
    /// The pane's top-left in the app window's client area.
    pub(crate) origin_client_px: (i32, i32),
    /// How much of the pane shows the host window: what the page has painted (`ViewTab::painted`), at most the pane.
    /// The app's own copy of the page, stretched over the pane, shows in the rest.
    pub(crate) size_px: (u32, u32),
    /// Pane-relative cut-outs where egui draws over the pane.
    pub(crate) holes_px: Vec<RectPx>,
}

/// Who holds the keyboard (spec §3): the rule in `keyboard`, written each frame by `place_native`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Owner {
    #[default]
    App,
    Host(u64),
}

/// What the app wants of the host windows now, as `place_native` posts it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Desired {
    pub(crate) lift: Option<Lift>,
    /// `lift`'s origin in screen pixels (`ClientToScreen`), where the host window goes.
    pub(crate) origin_screen_px: (i32, i32),
    /// `Some(h)` while the keyboard rule wants host `h` in front.
    pub(crate) host_foreground: Option<u64>,
}

/// Held by `PageInput`: input-forwarding state, not a field of `App` (at its field cap). Plain data on every
/// platform; the Win32 bodies that use it are `cfg(windows)`.
pub(crate) struct NativeHost {
    /// The app window's `HWND` (`resumed` sets it beside `App::window`, headless included; tests set it). `None` with
    /// no window.
    pub(crate) app_hwnd: Option<u64>,
    /// Chords a host sent that the app claims (`ViewToHost::AppKey`), as egui events for the next frame
    /// (`drain_app_keys`).
    pub(crate) app_keys: Vec<egui::Event>,
    /// The window that was in the foreground at the last `note_foreground`.
    pub(crate) last_foreground: u64,
    /// Whether the app window is the active one; true until a foreground change says otherwise.
    pub(crate) app_active: bool,
    /// Who holds the keyboard.
    pub(crate) owner: Owner,
    /// The host the next `Desired` asks to be in front: written only by `apply_handover` (`Host(h)` sets it, `App`
    /// clears it) and kept while `owner` is still `Host(h)`, since the window-call thread acts on every post that
    /// carries it. `place_native` clears it the frame `owner` is anything else.
    pub(crate) host_foreground: Option<u64>,
    /// The host this app asked to give the foreground back (`ForegroundToApp`), once per step and per host in front:
    /// cleared on the host-to-app edge, or the frame a hand-over to the app is no longer wanted.
    pub(crate) requested_app: Option<u64>,
    /// Host-to-app foreground edges seen (`host_to_app_edge`), for `EXPORTSTATE`: the gate checks a page click adds
    /// none (`click_stays_with_host`).
    pub(crate) host_to_app_edges: u32,
    /// The newest `Desired` posted (`last_desired`).
    last: Option<Desired>,
    /// The window-call thread's mailbox, started by the first post that has something to do; dropping it ends the
    /// thread. Never started with no app window (tests, `App::default()`).
    mailbox: Option<calls::Mailbox>,
}

impl Default for NativeHost {
    fn default() -> Self {
        Self {
            app_hwnd: None,
            app_keys: Vec::new(),
            last_foreground: 0,
            app_active: true,
            owner: Owner::App,
            host_foreground: None,
            requested_app: None,
            host_to_app_edges: 0,
            last: None,
            mailbox: None,
        }
    }
}

impl NativeHost {
    /// The handle a host window is owned by: `None` headless, where the window is off-screen and unlifted.
    pub(crate) fn owner_hwnd(&self, headless: bool) -> Option<u64> {
        self.app_hwnd.filter(|_| !headless)
    }

    /// Moves the keys hosts sent into this frame's input. Only the foreground host sends chords, and the event loop
    /// runs no arm mid-frame, so by the next arm the frame that took these has run.
    pub(crate) fn drain_app_keys(&mut self, raw: &mut egui::RawInput) {
        // The shortcut runs in this frame, so its `place_native` already sees its text field or modal.
        raw.events.append(&mut self.app_keys);
    }

    /// Hands the window-call thread what the app wants now (a one-slot mailbox: the newest wins), and keeps it for
    /// `last_desired`. The thread starts on the first post with something to do, and only with an app window.
    pub(crate) fn post(&mut self, desired: Desired) {
        if let Some(app) = self.app_hwnd {
            if self.mailbox.is_some() || desired.lift.is_some() || desired.host_foreground.is_some() {
                self.mailbox.get_or_insert_with(|| calls::Mailbox::start(app)).post(desired.clone());
            }
        }
        self.last = Some(desired);
    }

    /// The newest `Desired` posted, `None` before the first.
    pub(crate) fn last_desired(&self) -> Option<&Desired> {
        self.last.as_ref()
    }
}

/// The egui event for a key a host sent (`ViewToHost::AppKey`); `None` for a modifier key, which no host sends.
/// `key` is already the key egui reads (`chord_key`), so the event's physical key is unknown.
pub(crate) fn app_key_event(key: KeyCode, modifiers: u8, pressed: bool, repeat: bool) -> Option<egui::Event> {
    Some(egui::Event::Key {
        key: egui_key(key)?,
        physical_key: None,
        pressed,
        repeat,
        modifiers: egui_modifiers(modifiers),
    })
}

impl App {
    /// The tab whose host window is `hwnd` (`ViewToHost::Window`).
    pub(crate) fn tab_of_hwnd(&self, hwnd: u64) -> Option<NodeId> {
        self.nodes.iter().find(|(_, n)| n.as_tab().is_some_and(|t| t.tab.hwnd == Some(hwnd))).map(|(id, _)| *id)
    }
}

/// `window`'s `HWND` as a number; `None` off Windows or when it has none.
pub(crate) fn hwnd_of(window: &winit::window::Window) -> Option<u64> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as u64),
        _ => None,
    }
}

/// Where the focused tab's host window goes: `Some` exactly when a view tab is focused and framed, the app is
/// active and not headless, the tab's host has reported its window, and the pane (`App::pane_px`) has an area. Pure:
/// it reads `app` and `ctx` and calls nothing.
pub(crate) fn lift(app: &App, ctx: &egui::Context) -> Option<Lift> {
    if app.headless || !app.page_input.native.app_active {
        return None;
    }
    let id = app.focused_view_tab().filter(|&id| !app.pane_waits_for_frame(id))?;
    let tab = &app.nodes.get(&id)?.as_tab()?.tab;
    let hwnd = tab.hwnd?;
    let pane = app.pane_px(id)?;
    let (w, h) = (pane.w as u32, pane.h as u32);
    let (painted_w, painted_h) = tab.painted.unwrap_or((w, h));
    Some(Lift {
        hwnd,
        origin_client_px: (pane.x, pane.y),
        size_px: (w.min(painted_w), h.min(painted_h)),
        holes_px: holes(ctx, pane, app.ppp() as f32),
    })
}

/// The visible egui layers whose order `keep` accepts, each with its area rect (points): what covers the page
/// (`holes`) and what `EXPORTSTATE` reports (`popups`), one enumeration for both. A layer with no area (painter-only)
/// is not listed. The caption buttons (`window_frame::caption_id`) are permanent chrome, neither a hole nor a popup,
/// and are left out.
pub(crate) fn visible_areas(
    ctx: &egui::Context,
    keep: impl Fn(egui::Order) -> bool,
) -> Vec<(egui::LayerId, egui::Rect)> {
    ctx.memory(|m| {
        let layers = m.areas().visible_layer_ids();
        layers
            .into_iter()
            .filter(|layer| keep(layer.order) && layer.id != crate::window_frame::caption_id())
            .filter_map(|l| m.area_rect(l.id).map(|r| (l, r)))
            .collect()
    })
}

/// The cut-outs, relative to the pane at `pane_px` (window pixels), where an egui layer above the background draws
/// over it: each area's rect joined with its popup shadow (the margin's positive sides), scaled by `ppp`, rounded
/// outward and clipped to the pane. Sorted, so an unchanged set compares equal frame to frame.
pub(crate) fn holes(ctx: &egui::Context, pane_px: RectPx, ppp: f32) -> Vec<RectPx> {
    let margin = ctx.global_style().visuals.popup_shadow.margin();
    let pane = egui::Rect::from_min_size(
        egui::pos2(pane_px.x as f32, pane_px.y as f32),
        egui::vec2(pane_px.w as f32, pane_px.h as f32),
    );
    let mut found: Vec<RectPx> = visible_areas(ctx, |order| order != egui::Order::Background)
        .into_iter()
        .filter_map(|(_, rect)| {
            // The shadow's offset makes its margin negative on some sides; the popup itself is never shrunk.
            let grown = egui::Rect::from_min_max(
                rect.min - egui::vec2(margin.left.max(0.0), margin.top.max(0.0)),
                rect.max + egui::vec2(margin.right.max(0.0), margin.bottom.max(0.0)),
            );
            let clipped = (grown * ppp).intersect(pane);
            clipped.is_positive().then(|| RectPx {
                x: clipped.min.x.floor() as i32 - pane_px.x,
                y: clipped.min.y.floor() as i32 - pane_px.y,
                w: clipped.max.x.ceil() as i32 - clipped.min.x.floor() as i32,
                h: clipped.max.y.ceil() as i32 - clipped.min.y.floor() as i32,
            })
        })
        .collect();
    found.sort_by_key(|h| (h.y, h.x, h.h, h.w));
    found
}

/// `point` (client pixels of the window `hwnd`) in screen pixels; `None` when the call fails or off Windows.
fn client_to_screen(hwnd: u64, point: (i32, i32)) -> Option<(i32, i32)> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::ClientToScreen};
        let mut p = POINT { x: point.0, y: point.1 };
        // SAFETY: a plain Win32 call on a window handle and a local POINT that outlives it.
        let ok = unsafe { ClientToScreen(hwnd as _, &mut p) != 0 };
        ok.then_some((p.x, p.y))
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, point);
        None
    }
}

impl App {
    /// Posts where the host windows should be now (`lift`, with its origin in screen pixels) to the window-call
    /// thread, with the keyboard owner and the hand-over it implies (`keyboard`). The Win32 calls here are
    /// `ClientToScreen`, while lifted, and the reads of the buttons, keys and modal loops; the window calls are the
    /// thread's. The event loop's `Moved`, `Resized` and `ScaleFactorChanged` arms and
    /// `render_frame` call it, so every disturbance re-places the window.
    pub(crate) fn place_native(&mut self) {
        self.place(true);
    }

    /// `place_native` from the foreground hook's edge (`note_foreground`): places and parks, and asks a host for the
    /// foreground back, but moves nothing to a host. That waits for a frame, which has seen the press or key that
    /// caused the edge (spec §3, "Only a rendered frame moves the foreground to a host").
    pub(crate) fn place_native_on_edge(&mut self) {
        self.place(false);
    }

    fn place(&mut self, host_ward: bool) {
        let lift = lift(self, &self.egui_ctx);
        let client = lift.as_ref().map_or((0, 0), |l| l.origin_client_px);
        let origin_screen_px = match (&lift, self.page_input.native.app_hwnd) {
            (Some(_), Some(app)) => client_to_screen(app, client).unwrap_or(client),
            _ => client,
        };
        let owner = keyboard::keyboard_owner(lift.as_ref(), self.app_wants_keyboard());
        let native = &mut self.page_input.native;
        native.owner = owner;
        native.host_foreground = native.host_foreground.filter(|&h| owner == Owner::Host(h));
        let (to, blocked) = self.plan_handover(owner);
        let to = to.filter(|t| host_ward || *t == Owner::App);
        let blocked = blocked || !host_ward;
        if to != Some(Owner::App) {
            self.page_input.native.requested_app = None;
        }
        if let Some(to) = to {
            self.apply_handover(to);
        }
        // A blocked guard posts no level, or the window-call thread would take the foreground mid-click; it resumes
        // when the guard lifts.
        let host_foreground = self.page_input.native.host_foreground.filter(|_| !blocked);
        self.page_input.native.post(Desired { lift, origin_screen_px, host_foreground });
    }
}

#[cfg(test)]
mod tests;
