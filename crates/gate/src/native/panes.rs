//! `gate native`'s cases for two WebView2 panes. Only the focused pane's page is lifted.
//!
//! - `panes`: the two are clicked in turn and typed into at once: each click changes which host window is in front, and
//!   the keys sent right after it must follow.
//! - `gap-drag`: the gap between them is dragged both ways while the screen is read: neither page, the lifted one or
//!   the one the app draws, shows black where its pane has just grown.

use std::io;

use super::{Native, Rig, REACT};
use crate::check::check;
use crate::instance::poll;
use crate::native_win as win;
use crate::state::{Pane, State};

/// Clicks each pane this many times, alternating.
const ROUNDS: usize = 10;

/// The id the page of the `n`-th `load` line gave itself (`PAGE`).
fn page_id(rig: &Rig, n: usize) -> Option<String> {
    rig.log.all().iter().filter(|l| l.starts_with("load ")).nth(n).map(|l| l["load ".len()..].to_owned())
}

/// Splits the page's pane, waits for the new page to be lifted in the right one, and returns the two panes.
fn split(rig: &mut Rig, case: &str) -> io::Result<Option<[Pane; 2]>> {
    rig.inst.send("SPLIT right webview2")?;
    poll("the second pane's page to load", crate::instance::STEP_TIMEOUT, || page_id(rig, 1).is_some())?;
    rig.inst.send("WAITIDLE")?;
    // The split focused the new pane, so its page is the one lifted.
    let first = rig.host;
    let state = rig.wait_state(REACT, |s| Native::of(s).is_ok_and(|n| n.lifted && n.hwnd != first))?;
    let panes = state.panes();
    let shown = format!("{panes:?}");
    let two: Option<[Pane; 2]> = panes.try_into().ok();
    check(&format!("{case}: two panes are on screen ({shown})"), two.is_some());
    rig.host = Native::of(&state)?.hwnd;
    Ok(two)
}

/// How far the gap is dragged each way, and how far at a time (px).
const TRAVEL: i32 = 200;
const STEP: i32 = 4;

pub(super) fn gap_drag(rig: &mut Rig) -> io::Result<()> {
    let Some([one, two]) = split(rig, "gap-drag")? else { return Ok(()) };
    let [x, y, w, h] = one.rect.map(|v| v as i32);
    let [left, top, right, _] =
        win::client_rect_on_screen(rig.app).ok_or_else(|| io::Error::other("the app has no client rectangle"))?;
    let (gap, middle) = ((x + w + two.rect[0] as i32) / 2, top + y + h / 2);
    rig.aimed()?;
    let _back = win::PointerBack::save();
    let mut down = win::left_down(left + gap, middle, rig.app)?;
    let legs = [(0, -TRAVEL), (-TRAVEL, TRAVEL), (TRAVEL, 0)];
    let (mut reads, mut black) = (0, Vec::new());
    for (from, to) in legs {
        for i in 1..=(to - from).abs() / STEP {
            let at = from + (to - from).signum() * STEP * i;
            win::pointer_to(left + gap + at, middle)?;
            // Clear of the text caret in the page's first line. The page is white and the app's own colours are not
            // black in either theme.
            let row = win::screen_pixels(left, middle, right - left, 1)?;
            reads += 1;
            let dark = row.iter().filter(|p| p[..3].iter().all(|c| *c < 8)).count();
            if dark > 0 {
                black.push((at, dark));
            }
        }
    }
    down.release()?;
    check(&format!("gap-drag: no black in either page in {reads} reads of the screen"), black.is_empty());
    if !black.is_empty() {
        println!("INFO gap-drag: {} reads with black, as (pointer travel, black px): {black:?}", black.len());
    }
    let after = rig.wait_state(REACT, |s| s.panes().first().is_some_and(|p| p.rect == one.rect))?;
    check("gap-drag: the gap followed the pointer back to where it was", after.panes()[0].rect == one.rect);
    let filled = |s: &State| {
        let size = &s.native()["size_px"];
        s.panes().get(1).is_some_and(|p| size[0].as_i64() == Some(p.rect[2]) && size[1].as_i64() == Some(p.rect[3]))
    };
    let after = rig.wait_state(REACT, filled)?;
    check("gap-drag: the lifted page fills its pane again", filled(&after));
    Ok(())
}

pub(super) fn panes(rig: &mut Rig) -> io::Result<()> {
    let Some(panes) = split(rig, "panes")? else { return Ok(()) };
    let ids = [0, 1].map(|n| page_id(rig, n).unwrap_or_default());
    let mut bad = Vec::new();
    for turn in 0..2 * ROUNDS {
        // The left pane first: the right one has the focus.
        let side = turn % 2;
        let [x, y, w, h] = panes[side].rect.map(|v| v as i32);
        let [left, top, ..] =
            win::client_rect_on_screen(rig.app).ok_or_else(|| io::Error::other("the app has no client rectangle"))?;
        rig.aimed()?;
        let mark = rig.log.len();
        win::click(left + x + w / 2, top + y + h / 2, rig.app)?;
        // No `aimed` in between: the case is about keys sent before the hand-over ends, and either window in front is
        // the app's own.
        win::type_text("a")?;
        let arrived = win::within(REACT, || rig.log.saw(mark, "D KeyA") && rig.log.saw(mark, "U KeyA"));
        // The next turn needs the new host's window, for `aimed`.
        let pane = &panes[side].id;
        let was = rig.host;
        rig.wait_state(REACT, |s| s.focused_id() == pane && Native::of(s).is_ok_and(|n| n.lifted && n.hwnd != was))?;
        rig.native()?;
        let got = rig.log.since(mark);
        let count = |prefix: &str| got.iter().filter(|l| l.starts_with(prefix)).count();
        let own = got.iter().all(|l| l.ends_with(&ids[side]));
        if !(arrived && own && count("M ") == 1 && count("D KeyA") == 1) {
            bad.push(format!("turn {turn}, pane {side}: {got:?}"));
        }
    }
    check(&format!("panes: each of {} clicks and the key after it reach the pane clicked, once", 2 * ROUNDS), {
        bad.is_empty()
    });
    for line in bad {
        println!("INFO panes: {line}");
    }
    Ok(())
}
