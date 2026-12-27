//! `gate native`'s `panes` case: two WebView2 panes, clicked in turn and typed into at once. Only the focused pane's
//! page is lifted, so each click changes which host window is in front, and the keys sent right after it must follow.

use std::io;

use super::{Native, Rig, REACT};
use crate::check::check;
use crate::instance::poll;
use crate::native_win as win;

/// Clicks each pane this many times, alternating.
const ROUNDS: usize = 10;

/// The id the page of the `n`-th `load` line gave itself (`PAGE`).
fn page_id(rig: &Rig, n: usize) -> Option<String> {
    rig.log.all().iter().filter(|l| l.starts_with("load ")).nth(n).map(|l| l["load ".len()..].to_owned())
}

pub(super) fn panes(rig: &mut Rig) -> io::Result<()> {
    rig.inst.send("SPLIT right webview2")?;
    poll("the second pane's page to load", crate::instance::STEP_TIMEOUT, || page_id(rig, 1).is_some())?;
    rig.inst.send("WAITIDLE")?;
    // The split focused the new pane, so its page is the one lifted.
    let first = rig.host;
    let state = rig.wait_state(REACT, |s| Native::of(s).is_ok_and(|n| n.lifted && n.hwnd != first))?;
    let panes = state.panes();
    if !check(&format!("panes: two panes are on screen ({panes:?})"), panes.len() == 2) {
        return Ok(());
    }
    rig.host = Native::of(&state)?.hwnd;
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
