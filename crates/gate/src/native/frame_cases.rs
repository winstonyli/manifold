//! `gate native`'s cases for the app's custom window frame (custom decorations spec, "The hit test", "Behaviour that
//! stays native"): the same points `gate frame` probes by message, here driven with the real pointer. Every input goes
//! out only while the foreground is ours (`Rig::aimed`; `switch-away` also counts the one window it started), every
//! wait is a deadline on an observable condition, and the pointer and the button go back on any way out.
//!
//! - `drag`: a press on a caption-band point clear of every control, moved by (+120, +80), moves the window by that.
//! - `edge-resize`: a press just inside the right edge, moved by +120, widens the window by that.
//! - `switch-away`: with another window (`charmap.exe`) given the foreground the app reports inactive (`app_active`,
//!   which the caption draws from); given the foreground back, the app or its host is in front, the app reports
//!   active, and the page is still lifted in its pane.
//!
//! Not here: Win+arrows, Alt+Tab and the snap-layouts flyout are handled by the shell (Explorer), which does not run on
//! the desktop the gate creates, so they stay checks by hand (run `2026-11-29-decorations-x1-gate-native`: Win+Up did
//! nothing and no flyout appeared).

use std::io;
use std::process::{Child, Command};
use std::time::Duration;

use super::{host_strays, skip_no_foreground, Rig, REACT};
use crate::check::{check, skip};
use crate::frame::Geometry;
use crate::native_win as win;

/// How far the window may be from where the pointer's travel puts it (px).
const TOLERANCE: i32 = 4;
/// The pointer's travel is this many equal steps.
const STEPS: i32 = 10;
/// How long the window may take to follow one step of the pointer (not a verdict: the end state is checked).
const FOLLOW: Duration = Duration::from_millis(500);

/// The `n` points from `from` to `from + by`, each one step along.
fn path(from: [i32; 2], by: [i32; 2], n: i32) -> Vec<[i32; 2]> {
    (1..=n).map(|i| [from[0] + by[0] * i / n, from[1] + by[1] * i / n]).collect()
}

fn near(got: i32, want: i32) -> bool {
    (got - want).abs() <= TOLERANCE
}

fn rect_of(h: u64) -> io::Result<[i32; 4]> {
    win::window_rect(h).ok_or_else(|| io::Error::other(format!("window {h:#x} has no rect")))
}

/// Presses the left button at `from` (a point of the app), moves the pointer to `from + by` in `STEPS` steps, waiting
/// after each for `followed(travel so far)` (up to `FOLLOW`), and releases. The pointer goes back where it was.
fn drag_pointer(rig: &Rig, from: [i32; 2], by: [i32; 2], followed: impl Fn([i32; 2]) -> bool) -> io::Result<()> {
    rig.aimed()?;
    let _back = win::PointerBack::save();
    let mut down = win::left_down(from[0], from[1], rig.app)?;
    for at in path(from, by, STEPS) {
        win::pointer_to(at[0], at[1])?;
        let travel = [at[0] - from[0], at[1] - from[1]];
        win::within(FOLLOW, || followed(travel));
    }
    down.release()
}

/// Whether the host is shown inside the app's pane (not hidden, parked or outside it, `host_strays`).
fn host_in_pane(app: u64, host: u64) -> bool {
    win::is_visible(host) && win::window_rect(host).is_some_and(|r| r[0] > win::PARKED_BELOW) && !host_strays(app, host)
}

/// Checks the lifted host sits inside the pane once the window has settled.
fn host_fits(rig: &mut Rig, case: &str) -> io::Result<()> {
    let n = rig.native()?;
    let (app, host) = (rig.app, n.hwnd);
    check(&format!("{case}: the page is still lifted"), n.lifted);
    check(&format!("{case}: the host sits inside the app's pane"), win::within(REACT, || host_in_pane(app, host)));
    Ok(())
}

pub(super) fn drag(rig: &mut Rig) -> io::Result<()> {
    rig.aimed()?;
    let g = Geometry::of(rig.app, &rig.state()?)?;
    let (app, by) = (rig.app, [120, 80]);
    let before = rect_of(app)?;
    let moved = |travel: [i32; 2]| {
        win::window_rect(app).is_some_and(|r| near(r[0], before[0] + travel[0]) && near(r[1], before[1] + travel[1]))
    };
    drag_pointer(rig, g.band, by, moved)?;
    let ok = win::within(REACT, || moved(by));
    check(&format!("drag: the window moved by {by:?} (+-{TOLERANCE} px)"), ok);
    if !ok {
        println!(
            "INFO drag: the window rect went from {before:?} to {:?}; work area {:?}",
            win::window_rect(app),
            win::work_area_of(app)
        );
    }
    host_fits(rig, "drag")
}

pub(super) fn edge_resize(rig: &mut Rig) -> io::Result<()> {
    rig.aimed()?;
    let [_, t, r, b] = win::client_rect_on_screen(rig.app).ok_or_else(|| io::Error::other("the app has no client"))?;
    let (app, by) = (rig.app, [120, 0]);
    let from = [r - 2, (t + b) / 2];
    let root = win::root_at(from[0], from[1]);
    if root != app {
        let found = format!("window {root:#x} class {:?}", win::class_name(root));
        skip(&format!("edge-resize: the window under the press point {from:?} is {found}, not the app"));
        return Ok(());
    }
    let before = rect_of(app)?;
    let wider =
        |travel: [i32; 2]| win::window_rect(app).is_some_and(|w| near(w[2] - w[0], before[2] - before[0] + travel[0]));
    drag_pointer(rig, from, by, wider)?;
    let ok = win::within(REACT, || wider(by));
    check(&format!("edge-resize: the window grew by {} px (+-{TOLERANCE} px)", by[0]), ok);
    if !ok {
        println!(
            "INFO edge-resize: the window rect went from {before:?} to {:?}; work area {:?}",
            win::window_rect(app),
            win::work_area_of(app)
        );
    }
    host_fits(rig, "edge-resize")
}

/// A process the case started, killed and reaped when dropped.
struct Spawned(Child);

impl Drop for Spawned {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Whether the export's `app_active` becomes `want` within `REACT`.
fn app_active(rig: &mut Rig, want: bool) -> io::Result<bool> {
    let s = rig.wait_state(REACT, |s| s.native()["app_active"].as_bool() == Some(want))?;
    Ok(s.native()["app_active"].as_bool() == Some(want))
}

/// Fails unless the foreground is one of the case's windows: the app, its host or `other` (which takes the foreground
/// when it starts). `take_foreground`'s key tap goes to whichever is in front.
fn aimed_or(rig: &Rig, other: u64) -> io::Result<()> {
    if win::is_foreground(other) {
        return Ok(());
    }
    rig.aimed()
}

pub(super) fn switch_away(rig: &mut Rig) -> io::Result<()> {
    let windir = std::env::var_os("WINDIR").ok_or_else(|| io::Error::other("WINDIR is not set"))?;
    rig.aimed()?;
    let other = Spawned(Command::new(std::path::Path::new(&windir).join("System32").join("charmap.exe")).spawn()?);
    let pid = other.0.id();
    let mut window = 0;
    win::within(Duration::from_secs(10), || {
        window = win::visible_top_levels().into_iter().find(|h| win::pid_of(*h) == Some(pid)).unwrap_or(0);
        window != 0
    });
    if window == 0 {
        skip("switch-away: charmap.exe showed no window");
        return Ok(());
    }
    aimed_or(rig, window)?;
    if !win::take_foreground(window)? {
        skip_no_foreground("switch-away: charmap.exe");
        return Ok(());
    }
    check("switch-away: the app reports inactive while charmap is in front", app_active(rig, false)?);
    aimed_or(rig, window)?;
    // The page is not lifted while the app is inactive (the export has no hwnd then), so the host is the one the rig
    // last saw lifted (run `2026-11-30-decorations-e1-full-6` read 0x0 here).
    let (app, host) = (rig.app, rig.host);
    // The app may hand the foreground straight on to its host (the keyboard hand-over), so either counts.
    win::take_foreground(app)?;
    let back = check(
        "switch-away: the app (or its host) is the foreground again",
        win::within(REACT, || win::is_foreground(app) || win::is_foreground(host)),
    );
    if !back {
        println!(
            "INFO switch-away: in front is {}; the app is {app:#x}, its host {host:#x}",
            win::describe(win::foreground())
        );
    }
    check("switch-away: the app reports active again", app_active(rig, true)?);
    drop(other);
    host_fits(rig, "switch-away")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_path_ends_at_the_target_in_equal_steps() {
        let p = path([100, 50], [120, 80], 10);
        assert_eq!((p.len(), p[0], p[9]), (10, [112, 58], [220, 130]));
        assert_eq!(path([0, 0], [-30, 0], 3), [[-10, 0], [-20, 0], [-30, 0]]);
    }

    #[test]
    fn near_allows_the_tolerance_and_no_more() {
        assert!(near(124, 120) && near(116, 120) && !near(125, 120) && !near(115, 120));
    }
}
