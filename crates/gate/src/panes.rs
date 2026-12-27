//! `gate panes`: three pages side by side in Tab view, each with its own pointer, keys and scroll (spec
//! `docs/superpowers/specs/2026-12-26-panes-design.md`, "Testing"). The tab splits right, the new pane splits down, and
//! each pane loads its own `/pane?n=N`, which reports its clicks, text and scrolls. Every row also checks that the
//! other pages reported nothing. Headless, so typing takes the app's own path to the page, not a lifted window's
//! (`gate native`'s `panes` case covers that).

use std::io;
use std::time::Duration;

use crate::check::check;
use crate::instance::Instance;
use crate::probes::{for_each_view, quit, tab_node, Site};
use crate::state::{Pane, State};
use crate::windows_main::Ctx;

const LIMIT: Duration = Duration::from_secs(20);
/// How far row 4 drags the gap, window px.
const DRAG: i64 = 100;
/// How far a pane edge may be off, window px: sizes are kept as shares and rounded.
const SLACK: i64 = 2;

/// Page `n`: a text area over the whole viewport that lets the wheel through, on a page taller than any window.
/// Reports `pN load`, `pN click`, `pN text <all of it>` and `pN scroll <y>` once a scroll settles, one at a time, so
/// they are logged in order.
pub(crate) fn page(n: &str) -> String {
    let n: u32 = n.parse().unwrap_or(0);
    format!(
        "<!doctype html><title>pane {n}</title><body style=\"margin:0\"><div style=\"height:6000px\"></div>\
         <textarea id=t style=\"position:fixed;inset:0;width:100%;height:100%;box-sizing:border-box;resize:none\"></textarea>\
         <script>let sent = Promise.resolve(), t;\
         const m = c => {{ sent = sent.then(() => fetch('/m?t=p{n}&c=' + encodeURIComponent(c))).catch(() => {{}}); }};\
         const a = document.getElementById('t');\
         addEventListener('click', () => m('click'));\
         a.addEventListener('input', () => m('text ' + a.value));\
         addEventListener('scroll', () => {{ clearTimeout(t); t = setTimeout(() => m('scroll ' + Math.round(scrollY)), 200); }});\
         m('load');</script>"
    )
}

/// How many lines each page has reported.
fn counts(site: &Site) -> [usize; 3] {
    let lines = site.lines();
    [1, 2, 3].map(|n| lines.iter().filter(|l| l.starts_with(&format!("p{n} "))).count())
}

/// Whether only page `n` (1 to 3; 0 for none) has reported anything since `before`.
fn only(site: &Site, before: [usize; 3], n: usize) -> bool {
    let after = counts(site);
    (0..3).all(|i| i + 1 == n || after[i] == before[i])
}

fn center(p: &Pane) -> String {
    let [x, y, w, h] = p.rect;
    format!("{} {}", x + w / 2, y + h / 2)
}

fn rects(state: &State) -> Vec<[i64; 4]> {
    state.panes().iter().map(|p| p.rect).collect()
}

/// Row 1: the two splits, each new pane then sent to its own page.
fn split(view: &str, inst: &mut Instance, site: &Site) -> io::Result<State> {
    for (side, n) in [("right", 2), ("down", 3)] {
        inst.send(&format!("SPLIT {side} {view}"))?;
        inst.export_until(&format!("split-{n}-{view}"), |s| s.panes().len() == n)?;
        inst.send("WAITTABS")?;
        inst.send("WAITIDLE")?;
        let url = site.url(&format!("/pane?n={n}"));
        inst.send(&format!("ADDRESSBAR {url}"))?;
        inst.send("WAITIDLE")?;
        inst.step(&["ENTER"], &format!("page {n} to load"), || site.lines().contains(&format!("p{n} load")))?;
    }
    let state = inst.export_state(&format!("three-{view}"))?;
    let r = rects(&state);
    let near = |a: i64, b: i64| (a - b).abs() <= SLACK;
    let laid_out = match r[..] {
        [a, b, c] => {
            near(a[3], c[1] + c[3] - b[1]) && a[1] == b[1] && a[0] + a[2] <= b[0] && b[0] == c[0] && b[1] + b[3] <= c[1]
        }
        _ => false,
    };
    check(&format!("{view}: one full-height pane and two stacked beside it ({r:?})"), laid_out);
    Ok(state)
}

/// Rows 2 and 3: a click and text, then a wheel turn, over each pane reach that pane's page alone.
fn point_and_type(view: &str, inst: &mut Instance, site: &Site, panes: &[Pane]) -> io::Result<()> {
    for (i, pane) in panes.iter().enumerate() {
        let (n, at, before) = (i + 1, center(pane), counts(site));
        // No wait between the two: the text must follow the click to its page.
        inst.send(&format!("CLICK {at}"))?;
        inst.send(&format!("TYPE pane{n}"))?;
        inst.barrier()?;
        let clicked = site.wait_for(&format!("p{n} click"), 1, LIMIT);
        let typed = site.wait_for(&format!("p{n} text pane{n}"), 1, LIMIT);
        let alone = only(site, before, n);
        if !check(&format!("{view}: pane {n} takes a click and the text typed at once"), clicked && typed && alone) {
            println!("  clicked {clicked}, typed {typed}, alone {alone}: {:?}", site.lines());
        }
    }
    let focused = inst.export_state(&format!("typed-{view}"))?.focused_id().to_owned();
    check(&format!("{view}: the last pane clicked has the focus"), panes.last().is_some_and(|p| p.id == focused));
    for (i, pane) in panes.iter().enumerate() {
        let (n, before) = (i + 1, counts(site));
        inst.send(&format!("WHEEL {} 0 -3", center(pane)))?;
        inst.barrier()?;
        let scrolled = site.wait_for(&format!("p{n} scroll"), 1, LIMIT);
        let alone = only(site, before, n);
        let kept = inst.export_state(&format!("wheel-{n}-{view}"))?.focused_id() == focused;
        if !check(&format!("{view}: the wheel over pane {n} scrolls it alone"), scrolled && alone && kept) {
            println!("  scrolled {scrolled}, alone {alone}, focus kept {kept}: {:?}", site.lines());
        }
    }
    Ok(())
}

/// Row 4: the gap between the left pane and the stacked ones follows the pointer, and no page sees the press.
fn drag(view: &str, inst: &mut Instance, site: &Site, panes: &[Pane]) -> io::Result<()> {
    let ([x, y, w, h], before) = (panes[0].rect, counts(site));
    let (from, y) = ((x + w + panes[1].rect[0]) / 2, y + h / 4);
    inst.send(&format!("MOUSEMOVE {from} {y}"))?;
    inst.send("WAITIDLE")?;
    inst.send(&format!("MOUSEDOWN {from} {y}"))?;
    inst.send("WAITIDLE")?;
    for step in 1..=4 {
        inst.send(&format!("MOUSEMOVE {} {y}", from + DRAG * step / 4))?;
        inst.send("WAITIDLE")?;
    }
    inst.send(&format!("MOUSEUP {} {y}", from + DRAG))?;
    inst.send("WAITIDLE")?;
    let wider = |s: &State| s.panes().first().map_or(0, |p| p.rect[2] - w);
    let state = inst.export_until(&format!("dragged-{view}"), |s| (wider(s) - DRAG).abs() <= SLACK)?;
    let got = wider(&state);
    // Resized pages may scroll by themselves; only a click would mean the press reached one.
    let clicks = |lines: Vec<String>| lines.iter().filter(|l| l.ends_with(" click")).count();
    let unclicked = clicks(site.lines()) == 3;
    if !check(
        &format!("{view}: dragging the gap {DRAG} px widens the left pane by {got} px"),
        (got - DRAG).abs() <= SLACK && unclicked,
    ) {
        println!("  panes {:?}, lines before {before:?}: {:?}", rects(&state), site.lines());
    }
    Ok(())
}

pub(crate) fn panes(ctx: &mut Ctx) -> io::Result<()> {
    let (exe, work) = (ctx.exe.as_path(), ctx.work.as_path());
    for_each_view(
        "panes",
        exe,
        work,
        |view| {
            let site = Site::start()?;
            let nodes = vec![tab_node(Some(&site.url("/pane?n=1")), view)];
            Ok((site, nodes))
        },
        |view, inst, site| {
            inst.settle()?;
            inst.step(&["GRAPHDOWN", "GRAPHOPEN"], "page 1 to load", || site.lines().contains(&"p1 load".into()))?;
            inst.export_until(&format!("tabview-{view}"), State::tab_view)?;
            let three = split(view, inst, site)?.panes();
            if three.len() != 3 {
                quit(inst, view);
                return Ok(());
            }
            point_and_type(view, inst, site, &three)?;
            drag(view, inst, site, &three)?;

            // Row 5: the focused pane, the last one clicked, leaves the layout and its tab stays.
            inst.send("CLOSEPANE")?;
            let two = inst.export_until(&format!("closed-{view}"), |s| s.panes().len() == 2)?;
            let left: Vec<String> = two.panes().into_iter().map(|p| p.id).collect();
            check(
                &format!("{view}: closing a pane leaves two, its card, and the focus on a pane"),
                left == [three[0].id.clone(), three[1].id.clone()]
                    && two.card(&three[2].id).is_some()
                    && left.iter().any(|id| id == two.focused_id()),
            );
            inst.send("WAITIDLE")?;
            let want = rects(&inst.export_state(&format!("two-{view}"))?);
            quit(inst, view);

            // Row 6: the layout comes back with the session.
            let loads = |n: usize| site.lines().iter().filter(|l| **l == format!("p{n} load")).count();
            let before = [loads(1), loads(2)];
            let profile = work.join(format!("appdata-{view}"));
            let mut again = Instance::launch(exe, &profile, work, &format!("panes-again-{view}.log"))?;
            again.settle()?;
            again.send("TABVIEW")?;
            let back = again.export_until(&format!("back-{view}"), |s| rects(s) == want)?;
            let loaded =
                site.wait_for("p1 load", before[0] + 1, LIMIT) && site.wait_for("p2 load", before[1] + 1, LIMIT);
            quit(&mut again, view);
            check(
                &format!("{view}: a restart brings the two panes back ({:?}, want {want:?})", rects(&back)),
                rects(&back) == want && want.len() == 2,
            );
            check(&format!("{view}: both pages load again"), loaded);
            Ok(())
        },
    );
    Ok(())
}
