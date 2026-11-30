//! `gate native`'s cases for the app's custom window frame (custom decorations spec, "The hit test", "Behaviour that
//! stays native"): the same points `gate frame` probes by message, here driven with the real pointer and keys. Every
//! input goes out only while the foreground is ours (`Rig::aimed`; `alt-tab` aims at the one window it started), every
//! wait is a deadline on an observable condition, and the pointer and every held key go back on any way out.
//!
//! - `drag`: a press on a caption-band point clear of every control, moved by (+120, +80), moves the window by that.
//! - `edge-resize`: a press just inside the right edge, moved by +120, widens the window by that.
//! - `win-arrows`: Win+Up maximizes, Win+Down restores.
//! - `alt-tab`: with another window (`charmap.exe`) in front the app reports inactive; Alt+Tab brings the app back
//!   and it reports active.
//! - `snap-flyout`: the pointer resting on the maximize button makes the shell show a window (Windows 11's
//!   snap-layouts flyout), whose class and owner are printed.

use std::collections::{HashMap, HashSet};
use std::io;
use std::process::{Child, Command};
use std::time::Duration;

use super::{host_strays, Rig, REACT};
use crate::check::{check, skip};
use crate::frame::Geometry;
use crate::native_win::{self as win, Held};
use crate::procs;

/// How far the window may be from where the pointer's travel puts it (px).
const TOLERANCE: i32 = 4;
/// The pointer's travel is this many equal steps.
const STEPS: i32 = 10;
/// How long the window may take to follow one step of the pointer (not a verdict: the end state is checked).
const FOLLOW: Duration = Duration::from_millis(500);
/// How long the shell may take to show the snap-layouts flyout.
const FLYOUT: Duration = Duration::from_secs(3);
/// How far from the maximize button the flyout's rect may lie (px).
const FLYOUT_REACH: i32 = 400;
/// The processes the flyout may belong to (lower case image names).
const SHELL: [&str; 4] = ["explorer.exe", "shellexperiencehost.exe", "startmenuexperiencehost.exe", "shellhost.exe"];

/// The `n` points from `from` to `from + by`, each one step along.
fn path(from: [i32; 2], by: [i32; 2], n: i32) -> Vec<[i32; 2]> {
    (1..=n).map(|i| [from[0] + by[0] * i / n, from[1] + by[1] * i / n]).collect()
}

fn near(got: i32, want: i32) -> bool {
    (got - want).abs() <= TOLERANCE
}

fn is_shell(image: &str) -> bool {
    SHELL.contains(&image)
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

/// Win+`vk`, with the Win key let go again on every way out.
fn win_chord(rig: &Rig, vk: u16) -> io::Result<()> {
    rig.aimed()?;
    let mut key = Held::press(win::WIN)?;
    win::tap(vk)?;
    key.release()
}

pub(super) fn win_arrows(rig: &mut Rig) -> io::Result<()> {
    let app = rig.app;
    win_chord(rig, win::UP)?;
    let zoomed = check("win-arrows: Win+Up maximizes", win::within(REACT, || win::is_zoomed(app)));
    if zoomed {
        win_chord(rig, win::DOWN)?;
        check("win-arrows: Win+Down restores", win::within(REACT, || !win::is_zoomed(app)));
    }
    Ok(())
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

pub(super) fn alt_tab(rig: &mut Rig) -> io::Result<()> {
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
        skip("alt-tab: charmap.exe showed no window");
        return Ok(());
    }
    rig.aimed()?;
    if !win::take_foreground(window)? {
        skip("alt-tab: could not give charmap.exe the foreground");
        return Ok(());
    }
    check(
        "alt-tab: the app reports inactive while charmap is in front (first half: app_active stayed true)",
        app_active(rig, false)?,
    );
    // Input goes out only while the one window in front is the one this case started.
    if !win::is_foreground(window) {
        let fg = win::foreground();
        return Err(io::Error::other(format!("foreground is {fg:#x}, not charmap {window:#x}: input withheld")));
    }
    let mut alt = Held::press(win::ALT)?;
    win::tap(win::TAB)?;
    alt.release()?;
    let host = rig.native()?.hwnd;
    let app = rig.app;
    check(
        "alt-tab: the app (or its host) is the foreground again after Alt+Tab (second half)",
        win::within(REACT, || win::is_foreground(app) || win::is_foreground(host)),
    );
    check(
        "alt-tab: the app reports active again after Alt+Tab (second half: app_active stayed false)",
        app_active(rig, true)?,
    );
    drop(other);
    Ok(())
}

/// Whether a window at `rect` lies near `point`: within `FLYOUT_REACH` px of it on every side.
fn near_point(rect: [i32; 4], point: [i32; 2]) -> bool {
    rect[0] - FLYOUT_REACH <= point[0]
        && point[0] <= rect[2] + FLYOUT_REACH
        && rect[1] - FLYOUT_REACH <= point[1]
        && point[1] <= rect[3] + FLYOUT_REACH
}

/// Waits up to `FLYOUT` for a window that was not in `before`, owned by the shell and lying near `button`; prints
/// every new window's class, owner and rect.
fn shell_window_near(before: &HashSet<u64>, button: [i32; 2]) -> bool {
    let mut seen: Vec<u64> = Vec::new();
    let mut images: HashMap<u32, String> = HashMap::new();
    let mut owner = |pid: u32| {
        if !images.contains_key(&pid) {
            images.extend(procs::snapshot().into_iter().map(|p| (p.pid, p.name)));
        }
        images.get(&pid).cloned().unwrap_or_default()
    };
    let found = win::within(FLYOUT, || {
        for h in win::visible_top_levels() {
            if !before.contains(&h) && !seen.contains(&h) {
                seen.push(h);
            }
        }
        seen.iter().any(|h| {
            let near = win::window_rect(*h).is_some_and(|r| near_point(r, button));
            near && win::pid_of(*h).is_some_and(|pid| is_shell(&owner(pid)))
        })
    });
    for h in &seen {
        let image = win::pid_of(*h).map(&mut owner);
        println!(
            "INFO snap-flyout: new window {h:#x} class {:?} owner {image:?} rect {:?}",
            win::class_name(*h),
            win::window_rect(*h)
        );
    }
    found
}

pub(super) fn snap_flyout(rig: &mut Rig) -> io::Result<()> {
    rig.aimed()?;
    let g = Geometry::of(rig.app, &rig.state()?)?;
    let _back = win::PointerBack::save();
    // The control arm: resting on a band point away from the buttons must show no such window, else a shell window
    // near the button proves nothing about the hover.
    let before: HashSet<u64> = win::visible_top_levels().into_iter().collect();
    win::pointer_onto(g.band[0], g.band[1], rig.app)?;
    if shell_window_near(&before, g.maximize) {
        skip("snap-flyout: shell windows appear without the hover");
        return Ok(());
    }
    rig.aimed()?;
    let before: HashSet<u64> = win::visible_top_levels().into_iter().collect();
    win::pointer_onto(g.maximize[0], g.maximize[1], rig.app)?;
    let shown = shell_window_near(&before, g.maximize);
    check("snap-flyout: a shell window appears near the maximize button within 3 s of resting on it", shown);
    Ok(())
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

    #[test]
    fn a_window_is_near_a_point_within_the_reach() {
        assert!(near_point([900, 300, 1200, 500], [1000, 280]));
        assert!(near_point([0, 0, 10, 10], [409, 5]) && !near_point([0, 0, 10, 10], [411, 5]));
    }

    #[test]
    fn only_the_shell_owns_the_flyout() {
        assert!(is_shell("explorer.exe") && !is_shell("charmap.exe"));
    }
}
