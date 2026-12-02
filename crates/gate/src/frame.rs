//! `gate frame`: the app's custom window frame (custom decorations spec, "The hit test", "The caption buttons", "The
//! border") checked from outside, by window messages. The app runs as a visible window (`Instance::launch_visible`)
//! on the gate's own desktop, which takes no screen and no input: `WM_NCHITTEST` is sent to the window (it works
//! across desktops of one window station) and the non-client button messages are posted to it, so no `SendInput`,
//! foreground or desktop switch is involved. Points come from `EXPORTSTATE`'s `controls` (points, times
//! `native.ppp`, from the client origin) and the window's client rect, so they follow the real layout.
//!
//! - Restored: each resize edge and corner answers its `HT*` code (1 px inside the client edge; the top edge at a
//!   caption-band point clear of every control), the band answers `HTCAPTION`, a toolbar control and the minimize and
//!   close buttons `HTCLIENT`, the maximize button `HTMAXBUTTON`; a point well inside the client edge `HTCLIENT`, and
//!   the top edge over a toolbar control `HTCLIENT` (it gives way to an interactive rect).
//! - A posted `WM_NCLBUTTONDOWN` and `WM_NCLBUTTONUP` on the maximize button maximize the window, and close the
//!   shortcuts popup opened just before (a press the frame takes is a click outside every popup).
//! - Maximized: no resize edges (the top edge is `HTCAPTION`, the left edge `HTCLIENT`).
//! - A posted `WM_NCLBUTTONDBLCLK` and `WM_NCLBUTTONUP` on the maximize button restore it, and close the shortcuts
//!   popup the same way.
//!
//! - The DWM border is removed: the export's `native.border_none`, the result of the app's own `DWMWA_BORDER_COLOR`
//!   set call (`DwmGetWindowAttribute` answers `E_INVALIDARG` for that attribute on every window, 2026-11-29, so it
//!   cannot be read back). It needs Windows 11, so this check fails on Windows 10. How the edge looks stays a check
//!   by hand.
//!
//! Button rects are the export's `controls` entries "Minimize window", "Maximize window" (named "Restore window"
//! while maximized) and "Close window".

use std::io;
use std::path::Path;
use std::time::Duration;

use crate::check::{check, check_eq, Section};
use crate::instance::Instance;
use crate::native_win as win;
use crate::probes::{guarded, quit, seed};
use crate::state::State;
use crate::windows_main::Ctx;

const HTCLIENT: u32 = 1;
const HTCAPTION: u32 = 2;
const HTMAXBUTTON: u32 = 9;
const HTLEFT: u32 = 10;
const HTRIGHT: u32 = 11;
const HTTOP: u32 = 12;
const HTTOPLEFT: u32 = 13;
const HTBOTTOM: u32 = 15;
const HTBOTTOMLEFT: u32 = 16;
const HTBOTTOMRIGHT: u32 = 17;
const WM_NCLBUTTONDOWN: u32 = 0x00A1;
const WM_NCLBUTTONUP: u32 = 0x00A2;
const WM_NCLBUTTONDBLCLK: u32 = 0x00A3;
/// How long the window may take to maximize or restore after the posted button messages.
const REACT: Duration = Duration::from_secs(5);
/// Gaps between controls narrower than this (px) hold no band point.
const MIN_GAP: f64 = 6.0;

/// A rect `[left, top, right, bottom]` in px.
type Px = [f64; 4];

/// The band point's x: the middle of the widest gap in `[lo, hi)` between the `occupied` x-spans (each padded by
/// `pad`), `None` when no gap is `MIN_GAP` wide.
fn band_gap_x(occupied: &[[f64; 2]], lo: f64, hi: f64, pad: f64) -> Option<f64> {
    let mut spans: Vec<[f64; 2]> = occupied.iter().map(|s| [s[0] - pad, s[1] + pad]).collect();
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut best: Option<(f64, f64)> = None;
    let mut consider = |from: f64, to: f64| {
        let (from, to) = (from.max(lo), to.min(hi));
        if to - from >= MIN_GAP && best.is_none_or(|(width, _)| to - from > width) {
            best = Some((to - from, (from + to) / 2.0));
        }
    };
    let mut cursor = lo;
    for s in &spans {
        consider(cursor, s[0]);
        cursor = cursor.max(s[1]);
    }
    consider(cursor, hi);
    best.map(|(_, at)| at)
}

/// The frame's points for one export, screen px.
pub(crate) struct Geometry {
    /// The client rect `[left, top, right, bottom]`.
    pub(crate) client: [i32; 4],
    /// A caption-band point clear of every control and of the caption buttons.
    pub(crate) band: [i32; 2],
    /// The middle of a toolbar control, and of the three caption buttons.
    pub(crate) toolbar: [i32; 2],
    /// One px below the top of that control, inside the top resize strip the control's rect still claims.
    pub(crate) toolbar_top: [i32; 2],
    pub(crate) minimize: [i32; 2],
    pub(crate) maximize: [i32; 2],
    pub(crate) close: [i32; 2],
}

impl Geometry {
    /// `app`'s points from the export `s` (`gate native` reuses them for its real input).
    pub(crate) fn of(app: u64, s: &State) -> io::Result<Geometry> {
        let bad = |what: &str| io::Error::other(format!("frame: {what}"));
        let ppp = s.native()["ppp"].as_f64().filter(|p| *p > 0.0).ok_or_else(|| bad("the export has no ppp"))?;
        let client = win::client_rect_on_screen(app).ok_or_else(|| bad("the app window has no client rect"))?;
        let controls: Vec<(String, bool, Px)> =
            s.controls().into_iter().map(|c| (c.name, c.focusable, c.rect.map(|v| v * ppp))).collect();
        let named = |name: &str| controls.iter().find(|c| c.0 == name).map(|c| c.2).ok_or_else(|| bad(name));
        let [min, max, close] = [
            named("Minimize window")?,
            named("Maximize window").or_else(|_| named("Restore window"))?,
            named("Close window")?,
        ];
        let (origin_x, origin_y) = (f64::from(client[0]), f64::from(client[1]));
        let centre =
            |r: Px| [(origin_x + (r[0] + r[2]) / 2.0).round() as i32, (origin_y + (r[1] + r[3]) / 2.0).round() as i32];
        let bar = min[3];
        let toolbar = controls
            .iter()
            .find(|c| c.1 && c.2[3] <= bar && c.2[2] <= min[0] && !c.0.ends_with(" window"))
            .map(|c| c.2)
            .ok_or_else(|| bad("no focusable toolbar control in the band"))?;
        // `controls` (EXPORTSTATE) is assumed to cover what the app's `interactive()` senses: a sensing widget missing
        // from it could land on the chosen point.
        let occupied: Vec<[f64; 2]> =
            controls.iter().filter(|c| c.2[1] < bar && c.2[3] > 0.0).map(|c| [c.2[0], c.2[2]]).collect();
        let x = band_gap_x(&occupied, 0.0, f64::from(client[2] - client[0]), 4.0)
            .ok_or_else(|| bad("no gap between the toolbar controls for a band point"))?;
        let band = [(origin_x + x).round() as i32, (origin_y + bar / 2.0).round() as i32];
        Ok(Geometry {
            client,
            band,
            toolbar: centre(toolbar),
            toolbar_top: [centre(toolbar)[0], (origin_y + toolbar[1]).round() as i32 + 1],
            minimize: centre(min),
            maximize: centre(max),
            close: centre(close),
        })
    }
}

/// A fresh visible app (an empty graph) on its own profile; its window and the first usable export.
fn start(exe: &Path, work: &Path) -> io::Result<(Instance, u64)> {
    let profile = work.join("appdata-frame");
    seed(exe, &profile, "webview2", &[])?;
    let mut inst = Instance::launch_visible(exe, &profile, work, "frame.log")?;
    let ready = |s: &State| {
        s.native()["app_hwnd"].as_u64().is_some_and(|h| h != 0)
            && s.controls().iter().any(|c| c.name == "Maximize window")
    };
    let s = inst.export_until("frame-start", ready)?;
    if !ready(&s) {
        quit(&mut inst, "frame");
        return Err(io::Error::other(format!("no app window or caption buttons in the export: {}", s.native())));
    }
    let app = s.native()["app_hwnd"].as_u64().unwrap_or(0);
    Ok((inst, app))
}

/// A fresh export once the app has drawn the frame after the last command.
fn fresh(inst: &mut Instance, name: &str) -> io::Result<State> {
    inst.send("WAITIDLE")?;
    inst.export_state(name)
}

/// The ids of the popups `s` shows (`EXPORTSTATE`'s `popups`).
fn popup_ids(s: &State) -> Vec<String> {
    s.0["popups"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str().map(str::to_owned)).collect()
}

/// Opens the shortcuts popup and checks it shows; the popups showing before it, for `closed_by_press`.
fn open_popup(inst: &mut Instance, label: &str) -> io::Result<Vec<String>> {
    let before = popup_ids(&fresh(inst, "frame-popup-before")?);
    inst.send("TOGGLESHORTCUTSHELP")?;
    let shown = popup_ids(&fresh(inst, "frame-popup-open")?);
    check(&format!("frame: {label}: the shortcuts popup opens"), shown.len() > before.len());
    Ok(before)
}

/// Checks the press closed the popup `open_popup` opened: only the popups from before it still show. Whether it did.
fn closed_by_press(label: &str, before: &[String], after: &State) -> bool {
    let left: Vec<String> = popup_ids(after).into_iter().filter(|id| !before.contains(id)).collect();
    let closed = check(&format!("frame: {label} closes the open popup"), left.is_empty());
    if !closed {
        println!("  still showing: {left:?}");
    }
    closed
}

fn hit(app: u64, label: &str, want: u32, at: [i32; 2]) -> io::Result<()> {
    check_eq(&format!("frame: {label}"), want, win::nc_hit_test(app, at[0], at[1])?);
    Ok(())
}

pub(crate) fn frame(ctx: &mut Ctx) -> io::Result<()> {
    win::per_monitor_aware()?;
    let _t = Section::start("frame");
    guarded("frame", || {
        let (mut inst, app) = start(&ctx.exe, &ctx.work)?;
        let result = run(&mut inst, app);
        quit(&mut inst, "frame");
        result
    });
    Ok(())
}

fn run(inst: &mut Instance, app: u64) -> io::Result<()> {
    let restored = fresh(inst, "frame-restored")?;
    let border = restored.native()["border_none"].as_bool();
    if !check("frame: the DWM border is removed (native.border_none)", border == Some(true)) {
        println!("INFO frame: native.border_none is {border:?} (false on Windows 10, which lacks the attribute)");
    }
    let g = Geometry::of(app, &restored)?;
    let [l, t, r, b] = g.client;
    let (mid_x, mid_y) = ((l + r) / 2, (t + b) / 2);
    println!(
        "frame: client {:?} band {:?} toolbar {:?} buttons {:?}",
        g.client,
        g.band,
        g.toolbar,
        [g.minimize, g.maximize, g.close]
    );
    check("frame: the window is restored", !win::is_zoomed(app));
    hit(app, "left edge is HTLEFT", HTLEFT, [l + 1, mid_y])?;
    hit(app, "right edge is HTRIGHT", HTRIGHT, [r - 2, mid_y])?;
    hit(app, "bottom edge is HTBOTTOM", HTBOTTOM, [mid_x, b - 2])?;
    hit(app, "bottom-left corner is HTBOTTOMLEFT", HTBOTTOMLEFT, [l + 1, b - 2])?;
    hit(app, "bottom-right corner is HTBOTTOMRIGHT", HTBOTTOMRIGHT, [r - 2, b - 2])?;
    hit(app, "top edge at a band point is HTTOP", HTTOP, [g.band[0], t + 1])?;
    hit(app, "top-left corner is HTTOPLEFT", HTTOPLEFT, [l + 1, t + 1])?;
    hit(app, "a point 12 px inside the left edge is HTCLIENT", HTCLIENT, [l + 12, mid_y])?;
    hit(app, "the top edge over a toolbar control is HTCLIENT, not HTTOP", HTCLIENT, g.toolbar_top)?;
    hit(app, "band point is HTCAPTION", HTCAPTION, g.band)?;
    hit(app, "toolbar control is HTCLIENT", HTCLIENT, g.toolbar)?;
    hit(app, "maximize button is HTMAXBUTTON", HTMAXBUTTON, g.maximize)?;
    hit(app, "minimize button is HTCLIENT", HTCLIENT, g.minimize)?;
    hit(app, "close button is HTCLIENT", HTCLIENT, g.close)?;

    let before = open_popup(inst, "restored")?;
    let [x, y] = g.maximize;
    win::post_nc_button(app, WM_NCLBUTTONDOWN, HTMAXBUTTON, x, y)?;
    win::post_nc_button(app, WM_NCLBUTTONUP, HTMAXBUTTON, x, y)?;
    let zoomed = win::within(REACT, || win::is_zoomed(app));
    if !check("frame: a press and release on the maximize button maximize the window", zoomed) {
        println!("INFO frame: the maximized and restore checks were skipped (the window did not maximize)");
        return Ok(());
    }

    let maximized = fresh(inst, "frame-maximized")?;
    let closed = closed_by_press("a press on the maximize button", &before, &maximized);
    let g = Geometry::of(app, &maximized)?;
    let [l, t, _, b] = g.client;
    hit(app, "maximized: the top edge at a band point is HTCAPTION", HTCAPTION, [g.band[0], t + 1])?;
    hit(app, "maximized: the left edge is HTCLIENT, no resize edge", HTCLIENT, [l + 1, (t + b) / 2])?;

    // A popup the first press left open is still the one to close (toggling it would close it, and pass vacuously).
    let before = if closed { open_popup(inst, "maximized")? } else { before };
    let [x, y] = g.maximize;
    win::post_nc_button(app, WM_NCLBUTTONDBLCLK, HTMAXBUTTON, x, y)?;
    win::post_nc_button(app, WM_NCLBUTTONUP, HTMAXBUTTON, x, y)?;
    let restored = win::within(REACT, || !win::is_zoomed(app));
    check("frame: a double click and release on the maximize button restore the window", restored);
    closed_by_press("a double click on the maximize button", &before, &fresh(inst, "frame-restored-again")?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_band_point_is_the_middle_of_the_widest_gap() {
        // Controls at 0-100 and 300-320, padding 10: gaps 110..290 and 330..1000 (the widest).
        let occupied = [[300.0, 320.0], [0.0, 100.0]];
        assert_eq!(band_gap_x(&occupied, 0.0, 1000.0, 10.0), Some(665.0));
        assert_eq!(band_gap_x(&[[0.0, 1000.0]], 0.0, 1000.0, 0.0), None);
        assert_eq!(band_gap_x(&[[0.0, 100.0], [104.0, 200.0]], 0.0, 200.0, 0.0), None, "a 4 px gap is too narrow");
    }

    #[test]
    fn a_gap_before_the_first_control_counts() {
        assert_eq!(band_gap_x(&[[100.0, 200.0]], 0.0, 400.0, 0.0), Some(300.0));
        assert_eq!(band_gap_x(&[[100.0, 400.0]], 0.0, 500.0, 0.0), Some(50.0));
    }
}
