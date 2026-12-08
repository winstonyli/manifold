//! `gate cursor`: each engine shows the cursor the page asks for. The tab opens `/cursor` on the local site (a grid of
//! cells, `probes::cursor_page`); the stage moves to each cell and polls `EXPORTSTATE`'s `page_cursor` until it is what
//! `EXPECT` says for that engine, then drives the parts that need more than a hover (a wheel notch, a navigation, a
//! drag, a tab switch). `VIEWS=<engine>` picks the engine, as for `wheel`. Build first: `cargo build -p manifold
//! -p manifold-view-webview2` (plus the engine's host).

use std::io;
use std::thread::sleep;
use std::time::{Duration, Instant};

use manifold_view_protocol::PageCursor as P;

use crate::check::check;
use crate::instance::{poll, Instance};
use crate::probes::{cursor_cells, for_each_view, quit, tab_node, Site, CURSOR_CELL, CURSOR_COLS};
use crate::state::{State, CHROME_HEIGHT, H, W};
use crate::windows_main::Ctx;

/// What an engine must show over a cell: any one of these kinds, or `None` for not asserted.
type Want = Option<&'static [P]>;

/// Not asserted: WebKitGTK's hit test sees no CSS cursor, only links, editables and the rest.
const BLIND: Want = None;
/// Not asserted: WebView2 reports `grab` and `grabbing` as an unnamed kind (id 0 with a handle, spec h1), which the
/// host folds to the arrow, so the row would only check the fold the `cell` row already does.
const UNNAMED: Want = None;

/// Not asserted: the engine does not do what the cell drives, parked (see the rows that use it).
const UNREACHED: Want = None;

macro_rules! kinds {
    ($($kind:ident),+) => { Some(&[$(P::$kind),+]) };
}

/// The engines, in `EXPECT`'s column order.
const ENGINES: [&str; 4] = ["webview2", "cef", "servo", "webkit"];

/// The kinds each cell must show, per engine (`ENGINES`), from the spec's host sections. WebView2 reports 13 named
/// kinds, folds `all-scroll`, `no-drop` and the eight edge resizes into them, shows its ten unnamed kinds and
/// `context-menu` (the arrow, with a handle) as the arrow and `none` and a transparent `url()` image as no pointer; CEF
/// is 1:1 except `all-scroll` as `Move` and an image cursor as the arrow; Servo is 1:1 (its rows are inferred until its
/// first run); WebKitGTK asserts only what its hit test sees. The extra rows (`switch-hidden`, `nav-next`) are for the
/// parts below.
const EXPECT: &[(&str, [Want; 4])] = &[
    ("none", [kinds!(None), kinds!(None), kinds!(None), BLIND]),
    ("default", [kinds!(Default), kinds!(Default), kinds!(Default), kinds!(Default)]),
    ("pointer", [kinds!(Pointer), kinds!(Pointer), kinds!(Pointer), BLIND]),
    ("context-menu", [kinds!(Default), kinds!(ContextMenu), kinds!(ContextMenu), BLIND]),
    ("help", [kinds!(Help), kinds!(Help), kinds!(Help), BLIND]),
    ("progress", [kinds!(Progress), kinds!(Progress), kinds!(Progress), BLIND]),
    ("wait", [kinds!(Wait), kinds!(Wait), kinds!(Wait), BLIND]),
    ("cell", [kinds!(Default), kinds!(Cell), kinds!(Cell), BLIND]),
    ("crosshair", [kinds!(Crosshair), kinds!(Crosshair), kinds!(Crosshair), BLIND]),
    ("text", [kinds!(Text), kinds!(Text), kinds!(Text), BLIND]),
    ("vertical-text", [kinds!(Default), kinds!(VerticalText), kinds!(VerticalText), BLIND]),
    ("alias", [kinds!(Default), kinds!(Alias), kinds!(Alias), BLIND]),
    ("copy", [kinds!(Default), kinds!(Copy), kinds!(Copy), BLIND]),
    ("move", [kinds!(Move), kinds!(Move), kinds!(Move), BLIND]),
    ("no-drop", [kinds!(NotAllowed), kinds!(NoDrop), kinds!(NoDrop), BLIND]),
    ("not-allowed", [kinds!(NotAllowed), kinds!(NotAllowed), kinds!(NotAllowed), BLIND]),
    ("grab", [UNNAMED, kinds!(Grab), kinds!(Grab), BLIND]),
    ("grabbing", [UNNAMED, kinds!(Grabbing), kinds!(Grabbing), BLIND]),
    ("e-resize", [kinds!(EwResize), kinds!(EResize), kinds!(EResize), BLIND]),
    ("n-resize", [kinds!(NsResize), kinds!(NResize), kinds!(NResize), BLIND]),
    ("ne-resize", [kinds!(NeswResize), kinds!(NeResize), kinds!(NeResize), BLIND]),
    ("nw-resize", [kinds!(NwseResize), kinds!(NwResize), kinds!(NwResize), BLIND]),
    ("s-resize", [kinds!(NsResize), kinds!(SResize), kinds!(SResize), BLIND]),
    ("se-resize", [kinds!(NwseResize), kinds!(SeResize), kinds!(SeResize), BLIND]),
    ("sw-resize", [kinds!(NeswResize), kinds!(SwResize), kinds!(SwResize), BLIND]),
    ("w-resize", [kinds!(EwResize), kinds!(WResize), kinds!(WResize), BLIND]),
    ("ew-resize", [kinds!(EwResize), kinds!(EwResize), kinds!(EwResize), BLIND]),
    ("ns-resize", [kinds!(NsResize), kinds!(NsResize), kinds!(NsResize), BLIND]),
    ("nesw-resize", [kinds!(NeswResize), kinds!(NeswResize), kinds!(NeswResize), BLIND]),
    ("nwse-resize", [kinds!(NwseResize), kinds!(NwseResize), kinds!(NwseResize), BLIND]),
    ("col-resize", [kinds!(Default), kinds!(ColResize), kinds!(ColResize), BLIND]),
    ("row-resize", [kinds!(Default), kinds!(RowResize), kinds!(RowResize), BLIND]),
    ("all-scroll", [kinds!(Move), kinds!(Move), kinds!(AllScroll), BLIND]),
    ("zoom-in", [kinds!(Default), kinds!(ZoomIn), kinds!(ZoomIn), BLIND]),
    ("zoom-out", [kinds!(Default), kinds!(ZoomOut), kinds!(ZoomOut), BLIND]),
    // The image is a transparent 1x1 gif: WebView2 reports it as a null handle, no pointer (run
    // 2026-11-12-pc-cursor-webview2-8, the cell's centre); CEF gives the image, not the fallback; Servo and WebKitGTK
    // give the fallback or nothing.
    ("url-crosshair", [kinds!(None), kinds!(Default), kinds!(Crosshair), BLIND]),
    ("link", [kinds!(Pointer), kinds!(Pointer), kinds!(Pointer), kinds!(Pointer)]),
    ("input", [kinds!(Text), kinds!(Text), kinds!(Text), kinds!(Text)]),
    ("scroll", [kinds!(Default), kinds!(Default), kinds!(Default), kinds!(Default)]),
    ("switch", [kinds!(Default), kinds!(Default), kinds!(Default), kinds!(Default)]),
    // After the focus returns the page shows `wait` and gets a `move` line, and after a navigation the new page gets a
    // `move` line, with no move sent from here: the app's re-entry move, which WebView2 and Servo precede with a leave
    // (`InputEvent::ReenterMove`); WebView2 shows the `wait` only at its host's later same-point move (`flush.rs`).
    // Servo's page never sees its tab hidden, so `wait` is not set there (PARKED.md "Servo's hidden pages stay
    // visible"). `reentry-moved` and `nav-moved` have no kinds; only whether each is asserted matters.
    ("switch-hidden", [kinds!(Wait), kinds!(Wait), UNREACHED, BLIND]),
    ("reentry-moved", [kinds!(Default), kinds!(Default), kinds!(Default), kinds!(Default)]),
    ("nav-moved", [kinds!(Default), kinds!(Default), kinds!(Default), kinds!(Default)]),
    // One wheel notch, no move: WebView2 shows the link at its host's later same-point move (`flush.rs`); WebKitGTK
    // reports no change (PARKED.md "WebKitGTK shows no cursor change after a wheel scroll").
    ("scroll-link", [kinds!(Pointer), kinds!(Pointer), kinds!(Pointer), UNREACHED]),
    // The second page's `wait` area: WebKitGTK sees no CSS cursor, so it shows `Default`, which still differs from the
    // link's `Pointer` the pointer was on.
    ("nav-next", [kinds!(Wait), kinds!(Wait), kinds!(Wait), kinds!(Default)]),
];

/// The cells the stage drives by hand, not as plain hovers.
/// In the order the stage runs them: `switch` before `drag`, whose part 3 hides the page and so turns `switch` to
/// `wait`; `nav` last, it leaves the page.
const PARTS: [&str; 5] = ["scroll", "switch", "drag", "drag-grab", "nav"];

/// How far a re-sent move alternates from the cell point: WebView2 floors a point to CSS px (a scale of 1.25 here), so
/// one window px can be the same point to the engine and the move is dropped.
const RETRY_STEP: f64 = 3.0;

/// Longest a report is awaited: the host sends it asynchronously (and WebKitGTK from WSL).
const REPORT_TIMEOUT: Duration = Duration::from_secs(8);

fn want(cell: &str, view: &str) -> Want {
    let column = ENGINES.iter().position(|e| *e == view)?;
    EXPECT.iter().find(|(id, _)| *id == cell).and_then(|(_, row)| row[column])
}

/// The window point of `cell`'s centre.
fn centre(cell: &str) -> (f64, f64) {
    let index = cursor_cells().iter().position(|id| *id == cell).unwrap_or_else(|| panic!("no cell {cell}"));
    let (w, h) = (f64::from(CURSOR_CELL.0), f64::from(CURSOR_CELL.1));
    ((index % CURSOR_COLS) as f64 * w + w / 2.0, CHROME_HEIGHT + (index / CURSOR_COLS) as f64 * h + h / 2.0)
}

/// A point on the `drag` cell's link, which fills its left 60 px.
fn drag_link() -> (f64, f64) {
    let (x, y) = centre("drag");
    (x - 20.0, y)
}

fn names(kinds: &[P]) -> String {
    kinds.iter().map(|k| k.css_name()).collect::<Vec<_>>().join(" or ")
}

/// The page's own url without its fragment.
fn page_of(url: &str) -> &str {
    url.split('#').next().unwrap_or("")
}

/// Which `#hitN` the focused url is at (0 for none).
fn hits(url: &str) -> u32 {
    url.split_once("#hit").and_then(|(_, n)| n.parse().ok()).unwrap_or(0)
}

/// How many times the page has logged exactly `line`.
pub(crate) fn count(site: &Site, line: &str) -> usize {
    site.lines().iter().filter(|l| *l == line).count()
}

/// Whether the page has logged `line` at least `n` times within `secs`.
pub(crate) fn wait_line(site: &Site, line: &str, n: usize, secs: u64) -> bool {
    poll(line, Duration::from_secs(secs), || count(site, line) >= n).is_ok()
}

struct Run<'a> {
    inst: &'a mut Instance,
    site: &'a Site,
    view: &'a str,
    /// Whether the last cell visited showed `none`.
    hidden: bool,
}

impl Run<'_> {
    /// Polls `page_cursor` until it is one of `want` or `REPORT_TIMEOUT` passes, re-sending a move at `again` each
    /// time when given (a dropped move is retried; the point alternates by `RETRY_STEP` so it is always a move).
    /// Returns whether it matched and the last cursor seen.
    fn poll(&mut self, again: Option<(f64, f64)>, want: &[P]) -> io::Result<(bool, String)> {
        let deadline = Instant::now() + REPORT_TIMEOUT;
        let mut flip = 0.0;
        loop {
            if let Some((x, y)) = again {
                self.inst.send(&format!("MOUSEMOVE {:.0} {:.0}", x + flip, y))?;
                flip = RETRY_STEP - flip;
            }
            let state = self.inst.export_state("cursor")?;
            let got = state.page_cursor().unwrap_or("null").to_owned();
            if want.iter().any(|k| k.css_name() == got) {
                return Ok((true, got));
            }
            if Instant::now() >= deadline {
                return Ok((false, got));
            }
            sleep(Duration::from_millis(100));
        }
    }

    /// Moves to `at` and checks the cursor becomes one of `want`.
    fn visit(&mut self, at: (f64, f64), label: &str, want: &[P]) -> io::Result<bool> {
        self.inst.send(&format!("MOUSEMOVE {:.0} {:.0}", at.0, at.1))?;
        let (ok, got) = self.poll(Some(at), want)?;
        self.hidden = got == P::None.css_name();
        Ok(check(&format!("cursor {}: {label} shows {} (got {got})", self.view, names(want)), ok))
    }

    /// Engines report only changes, so before a cell the pointer visits one that differs: the link (`Pointer`), or the
    /// input (`Text`) when the cell itself expects `Pointer`. Keyed on the table, not on CSS names, so it holds where
    /// an engine folds a keyword.
    fn separate(&mut self, next_is_pointer: bool) -> io::Result<bool> {
        if self.hidden {
            self.leave_hidden()?;
        }
        let cell = if next_is_pointer { "input" } else { "link" };
        let kinds = want(cell, self.view).expect("the separators are asserted on every engine");
        self.visit(centre(cell), &format!("the separator {cell}"), kinds)
    }

    /// WebView2 reports nothing for the first cell the pointer enters after one that hid it (run
    /// 2026-11-12-pc-cursor-webview2-8: the link after `none`, the input after `url-crosshair`, with 26 moves in the
    /// cell and no event; the next cell reports at once). So the pointer visits the `default` cell first, unchecked,
    /// and the separator after it is the first change that counts. PARKED.md "WebView2 reports no cursor after a hidden
    /// one".
    fn leave_hidden(&mut self) -> io::Result<()> {
        let at = centre("default");
        let moves = count(self.site, "move default");
        self.inst.send(&format!("MOUSEMOVE {:.0} {:.0}", at.0, at.1))?;
        wait_line(self.site, "move default", moves + 1, 10);
        self.hidden = false;
        Ok(())
    }

    /// Opens a second tab, waits until it is focused (so a frame runs while it is), then cycles back to the page's.
    fn away_and_back(&mut self) -> io::Result<()> {
        let page = self.site.url("/cursor");
        // A new tab opens in the background; `NEXTTAB` focuses it (the first tab other than the page is next).
        for line in ["NEWTAB", "WAITTABS", "NEXTTAB"] {
            self.inst.send(line)?;
        }
        let away = self.inst.export_until("away", |s| page_of(s.focused_url()) != page)?;
        let went = page_of(away.focused_url()) != page;
        check(&format!("cursor {}: a new tab takes the focus (at {})", self.view, away.focused_url()), went);
        let mut back = away;
        for _ in 0..4 {
            self.inst.send("PREVTAB")?;
            back = self.inst.export_until("back", |s| page_of(s.focused_url()) == page)?;
            if page_of(back.focused_url()) == page {
                break;
            }
        }
        let returned = page_of(back.focused_url()) == page;
        check(&format!("cursor {}: the focus returns to the page (at {})", self.view, back.focused_url()), returned);
        self.inst.send("WAITIDLE")?;
        if went && returned {
            Ok(())
        } else {
            Err(io::Error::other("the focus change the checks rest on did not happen"))
        }
    }

    fn url(&mut self) -> io::Result<String> {
        Ok(self.inst.export_state("url")?.focused_url().to_owned())
    }

    /// Plain hovers: every cell with a row, after its separator.
    fn hovers(&mut self) -> io::Result<()> {
        for id in cursor_cells().into_iter().filter(|id| !PARTS.contains(id)) {
            let Some(kinds) = want(id, self.view) else { continue };
            self.separate(kinds.contains(&P::Pointer))?;
            self.visit(centre(id), id, kinds)?;
        }
        Ok(())
    }

    /// With the pointer resting on the plain area one wheel notch scrolls the cell and brings the link under it, with
    /// no further move.
    fn scroll(&mut self) -> io::Result<()> {
        let (at, plain, link) = (centre("scroll"), want("scroll", self.view), want("scroll-link", self.view));
        let Some(plain) = plain else { return Ok(()) };
        self.separate(false)?;
        if self.visit(at, "scroll's plain area", plain)? {
            let scrolls = count(self.site, "scroll scroll");
            self.inst.send(&format!("WHEEL {:.0} {:.0} 0 -1", at.0, at.1))?;
            let scrolled = wait_line(self.site, "scroll scroll", scrolls + 1, 10);
            check(&format!("cursor {}: one wheel notch scrolls the cell", self.view), scrolled);
            if let Some(link) = link {
                let (ok, got) = self.poll(None, link)?;
                check(&format!("cursor {}: and brings the link under the pointer (got {got})", self.view,), ok);
            }
        }
        Ok(())
    }

    /// Three parts: a drag released outside the window reaches the page and clicks nothing; the grab area; a drag
    /// cancelled by a focus change leaves the press ended, not held.
    fn drag(&mut self) -> io::Result<()> {
        let (view, link, pointer) = (self.view, drag_link(), want("link", self.view).expect("asserted"));
        let release = |inst: &mut Instance, at: (f64, f64)| inst.send(&format!("MOUSEUP {:.0} {:.0}", at.0, at.1));
        // 1: down on the link, moves over the chrome and past the window's edge, release there.
        self.separate(true)?;
        self.visit(link, "the drag link", pointer)?;
        let (outside, ups) = ((W + 80.0, 300.0), count(self.site, "mouseup drag"));
        self.inst.send(&format!("MOUSEDOWN {:.0} {:.0}", link.0, link.1))?;
        self.inst.send("MOUSEMOVE 300 10")?;
        self.inst.send(&format!("MOUSEMOVE {:.0} {:.0}", outside.0, outside.1))?;
        release(self.inst, outside)?;
        self.inst.barrier()?;
        check(
            &format!("cursor {view}: a release outside the window reaches the page"),
            wait_line(self.site, "mouseup drag", ups + 1, 10),
        );
        check(&format!("cursor {view}: and clicks nothing"), hits(&self.url()?) == 0);
        let (downs, ups) = (count(self.site, "mousedown drag"), count(self.site, "mouseup drag"));
        self.inst.send(&format!("CLICK {:.0} {:.0}", link.0, link.1))?;
        self.inst.barrier()?;
        let logged =
            wait_line(self.site, "mousedown drag", downs + 1, 10) && wait_line(self.site, "mouseup drag", ups + 1, 10);
        check(&format!("cursor {view}: a click on the link reaches the page"), logged);
        let state = self.inst.export_until("hit1", |s| hits(s.focused_url()) == 1)?;
        check(&format!("cursor {view}: and follows it (at {})", state.focused_url()), hits(state.focused_url()) == 1);

        // 2: the grab area, `grabbing` while pressed.
        let (grab, grabbing) = (want("grab", view), want("grabbing", view));
        let at = centre("drag-grab");
        self.separate(false)?;
        if let Some(kinds) = grab {
            self.visit(at, "the grab area", kinds)?;
        } else {
            self.inst.send(&format!("MOUSEMOVE {:.0} {:.0}", at.0, at.1))?;
        }
        let ups = count(self.site, "mouseup drag-grab");
        self.inst.send(&format!("MOUSEDOWN {:.0} {:.0}", at.0, at.1))?;
        if let Some(kinds) = grabbing {
            let (ok, got) = self.poll(Some(at), kinds)?;
            check(&format!("cursor {view}: pressed on the grab area shows {} (got {got})", names(kinds)), ok);
        }
        release(self.inst, at)?;
        self.inst.barrier()?;
        check(
            &format!("cursor {view}: the grab area's release reaches the page"),
            wait_line(self.site, "mouseup drag-grab", ups + 1, 10),
        );
        if let Some(kinds) = grab {
            let (ok, got) = self.poll(Some(at), kinds)?;
            check(&format!("cursor {view}: released it shows {} (got {got})", names(kinds)), ok);
        }

        // 3: down on the link, another tab opened and focused, back, release.
        self.separate(true)?;
        self.visit(link, "the drag link again", pointer)?;
        let (ups, before) = (count(self.site, "mouseup drag"), hits(&self.url()?));
        self.inst.send(&format!("MOUSEDOWN {:.0} {:.0}", link.0, link.1))?;
        self.away_and_back()?;
        release(self.inst, link)?;
        self.inst.barrier()?;
        // The cancel's contract (spec "InputEvent::PointerCancel"): no click and no context menu. Servo and WebKitGTK
        // close the press with a release at the view's corner, which the page sees as a `mouseup`; WebView2 and CEF
        // show the page nothing.
        let sees_release = matches!(view, "servo" | "webkit");
        check(
            &format!(
                "cursor {view}: a press cancelled by a focus change {} (the cancel is a PointerCancel)",
                if sees_release { "reaches the page as a release and clicks nothing" } else { "gets no release" }
            ),
            wait_line(self.site, "mouseup drag", ups + 1, 2) == sees_release && hits(&self.url()?) == before,
        );
        self.inst.send(&format!("CLICK {:.0} {:.0}", link.0, link.1))?;
        self.inst.barrier()?;
        let state = self.inst.export_until("hit2", |s| hits(s.focused_url()) == before + 1)?;
        check(
            &format!("cursor {view}: and the next click on the link follows it (at {})", state.focused_url()),
            hits(state.focused_url()) == before + 1,
        );
        Ok(())
    }

    /// With the pointer resting on `switch` the page turns it `wait` when hidden: a second tab focused and back, the
    /// cursor changes and the page gets a move, with no move sent from here.
    fn switch(&mut self) -> io::Result<()> {
        let (at, rest, hidden) = (centre("switch"), want("switch", self.view), want("switch-hidden", self.view));
        let moved = want("reentry-moved", self.view).is_some();
        let Some(rest) = rest else { return Ok(()) };
        self.separate(false)?;
        if !self.visit(at, "the switch cell", rest)? {
            return Ok(());
        }
        // The polls' last re-sent move may still be on its way to the page: take the baseline once the count holds
        // still across round trips to the app.
        let mut moves = count(self.site, "move switch");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            self.inst.barrier()?;
            let now = count(self.site, "move switch");
            if now == moves || Instant::now() >= deadline {
                break;
            }
            moves = now;
        }
        self.away_and_back()?;
        if let Some(kinds) = hidden {
            let (ok, got) = self.poll(None, kinds)?;
            check(
                &format!(
                    "cursor {}: after a tab switch the hidden page's cursor shows {} (got {got})",
                    self.view,
                    names(kinds)
                ),
                ok,
            );
        }
        if moved {
            check(
                &format!("cursor {}: the page gets a move after the focus returns", self.view),
                wait_line(self.site, "move switch", moves + 1, 10),
            );
        }
        Ok(())
    }

    /// Clicks the link to the second page: its `wait` area shows at the same point with no further move, and the page
    /// gets a move.
    fn nav(&mut self) -> io::Result<()> {
        let (at, link, next) = (centre("nav"), want("link", self.view), want("nav-next", self.view));
        let (Some(link), Some(next)) = (link, next) else { return Ok(()) };
        self.separate(true)?;
        if self.visit(at, "the nav link", link)? {
            self.inst.send(&format!("CLICK {:.0} {:.0}", at.0, at.1))?;
            let (ok, got) = self.poll(None, next)?;
            check(
                &format!("cursor {}: after the navigation the new page shows {} (got {got})", self.view, names(next)),
                ok,
            );
            if want("nav-moved", self.view).is_some() {
                check(
                    &format!("cursor {}: and gets a move without one being sent", self.view),
                    wait_line(self.site, "move next", 1, 10),
                );
            }
            let url = self.url()?;
            check(
                &format!("cursor {}: the tab is on the second page (at {url})", self.view),
                url.ends_with("/cursor-next"),
            );
        }
        Ok(())
    }
}

pub(crate) fn cursor(ctx: &mut Ctx) -> io::Result<()> {
    let (exe, work) = (ctx.exe.as_path(), ctx.work.as_path());
    for_each_view(
        "cursor",
        exe,
        work,
        |view| {
            let site = Site::start()?;
            let nodes = vec![tab_node(Some(&site.url("/cursor")), view)];
            Ok((site, nodes))
        },
        |view, inst, site| {
            inst.settle()?;
            inst.step(&["GRAPHDOWN", "GRAPHOPEN"], "the /cursor page to load", || site.hits("/cursor") > 0)?;
            // Input sent before Tab view is drawn goes nowhere.
            inst.export_until(&format!("tabview-{view}"), State::tab_view)?;
            // The cells' window points and the point outside the window assume this size; the page's zoom makes a
            // CSS pixel a window pixel (`probes::cursor_page`).
            inst.send(&format!("RESIZE {W:.0} {H:.0}"))?;
            // CEF drops input sent before the view's first frame at Tab view's size.
            inst.send("WAITIDLE")?;
            let window = inst.export_until(&format!("window-{view}"), |s| s.window() == Some([W, H]))?.window();
            if !check(
                &format!("cursor {view}: the window is {W} x {H} points (got {window:?})"),
                window == Some([W, H]),
            ) {
                return Err(io::Error::other(
                    "the window is not 816 x 639 after RESIZE, so the cell points and the point outside the window would be wrong",
                ));
            }
            let failed_before = crate::check::failures();
            let mut run = Run { inst: &mut *inst, site, view, hidden: false };
            let done = (|| {
                run.hovers()?;
                run.scroll()?;
                run.switch()?;
                run.drag()?;
                run.nav()
            })();
            // A failed check as well as an error: the page's own lines tell lost input from a cursor not reported.
            if done.is_err() || crate::check::failures() > failed_before {
                for l in site.lines().iter().rev().take(40).rev() {
                    println!("    page: {l}");
                }
            }
            quit(inst, view);
            done
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every keyword and extra row has a column per engine, WebKitGTK asserts its three CSS-visible cells, and every
    /// cell the stage hovers has a row (so a new cell cannot be silently skipped).
    #[test]
    fn expect_has_a_row_per_hovered_cell() {
        for id in cursor_cells().into_iter().filter(|id| !PARTS.contains(id)) {
            assert!(EXPECT.iter().any(|(row, _)| *row == id), "no EXPECT row for {id}");
        }
        for k in P::ALL {
            assert_eq!(EXPECT.iter().filter(|(row, _)| *row == k.css_name()).count(), 1, "{}", k.css_name());
        }
        let webkit: Vec<&str> = EXPECT.iter().filter(|(_, kinds)| kinds[3].is_some()).map(|(row, _)| *row).collect();
        assert_eq!(webkit, ["default", "link", "input", "scroll", "switch", "reentry-moved", "nav-moved", "nav-next"]);
        assert_eq!(centre("none"), (50.0, 38.0 + 35.0));
    }
}
