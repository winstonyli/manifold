//! The `<select>` rows of `gate asks`, on `probes::select_page`: a click opens the list the app draws, a pick sets the
//! value, and the page's own geometry (its select's `getBoundingClientRect()` times `devicePixelRatio`, logged to `/m`)
//! says where the list must sit. Three instances per engine: `select` (open, pick, a click outside, a page zoom, a
//! reload and the page's own navigation each withdraw it), `switch` (a tab switch cancels it) and `frame` (a select in
//! a cross-origin iframe, posted by the frame's own script). A window point is a physical pixel here, as in the cursor
//! stage's pages.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::check::check;
use crate::cursor::wait_line;
use crate::instance::{poll, Instance, STEP_TIMEOUT};
use crate::probes::{quit, seed, tab_node, Site};
use crate::state::{Control, State, CHROME_HEIGHT, H, W};

use super::{cleared, click, expects, focus, kind_of, shown, Run, BLANK};

/// The items of the select page's list, in order.
const ITEMS: [&str; 5] = ["Group", "alpha", "bravo", "charlie", "echo"];

/// The page's own pixels of an iframe's content box, as the frame page's outer document lays it out (CSS pixels).
const FRAME_BOX: (f64, f64) = (35.0, 45.0);

/// How many lines the page has logged starting with `tag `, and the numbers of the last.
fn logged(site: &Site, tag: &str) -> (usize, Vec<f64>) {
    let prefix = format!("{tag} ");
    let lines = site.lines();
    let mine: Vec<&String> = lines.iter().filter(|l| l.starts_with(&prefix)).collect();
    let last = mine.last().map(|l| l[prefix.len()..].split(' ').filter_map(|n| n.parse().ok()).collect());
    (mine.len(), last.unwrap_or_default())
}

/// Waits until the page has logged at least `n` lines under `tag`.
fn wait_logged(site: &Site, tag: &str, n: usize) -> io::Result<()> {
    poll(tag, STEP_TIMEOUT, || logged(site, tag).0 >= n)
}

/// The window point of the middle of a select the page reports at `at` (`[x, y, w, h]`), its page starting `offset`
/// in from the tab's corner.
fn middle(at: &[f64], offset: (f64, f64)) -> (f64, f64) {
    (offset.0 + at[0] + at[2] / 2.0, CHROME_HEIGHT + offset.1 + at[1] + at[3] / 2.0)
}

/// The labels of the shown list.
fn items(s: &State) -> Vec<&str> {
    s.page_ask().and_then(|a| a["items"].as_array()).map_or(vec![], |a| a.iter().filter_map(|i| i.as_str()).collect())
}

/// Whether the drawn list sits under the select at `at` (`[x, y, w, h]`, window points): its first row's control is at
/// the element's left edge and about a row per item above it below the element's bottom. A group header may or may not
/// be a named control, so the topmost item that is one gives its own offset.
pub(super) fn list_under(s: &State, at: [f64; 4]) -> Result<(), String> {
    let controls = s.controls();
    let named: Vec<(usize, &Control)> =
        ITEMS.iter().enumerate().filter_map(|(i, n)| controls.iter().find(|c| c.name == *n).map(|c| (i, c))).collect();
    let Some((i, row)) = named.first() else {
        return Err(format!("no row of the list is a control ({:?})", s.page_ask()));
    };
    let want = at[1] + at[3] + *i as f64 * 26.0;
    if (row.rect[0] - at[0]).abs() <= 8.0 && (row.rect[1] - want).abs() <= 12.0 {
        Ok(())
    } else {
        Err(format!(
            "row {i} is at ({:.0}, {:.0}), the list should start near ({:.0}, {want:.0})",
            row.rect[0], row.rect[1], at[0]
        ))
    }
}

impl Run<'_> {
    /// The page's mousedown reported the select's place (`rect`); the list's first row sits under it. Exports (as
    /// `name`) until a row is drawn: the ask is app state at once, but the frame that draws the list lags, and a new
    /// `Area` measures itself over a few frames (a CEF list once exported with no row drawn, run
    /// `2026-12-15-u1-framenav-loading-log-x10`).
    fn under(&self, inst: &mut Instance, name: &str, site: &Site, offset: (f64, f64), what: &str) -> io::Result<()> {
        let s = inst.export_until(name, |s| s.controls().iter().any(|c| ITEMS.contains(&c.name.as_str())))?;
        let verdict = match logged(site, "rect").1[..] {
            [x, y, w, h] => list_under(&s, [offset.0 + x, CHROME_HEIGHT + offset.1 + y, w, h]),
            _ => Err("the page logged no rect".to_owned()),
        };
        let why = verdict.as_ref().err().map_or("", |e| e.as_str());
        check(&format!("asks {}: {what} opens under the element ({why})", self.view), verdict.is_ok());
        Ok(())
    }

    /// Waits for the page's first geometry; the window point of its select.
    fn select_at(&self, site: &Site) -> io::Result<(f64, f64)> {
        wait_logged(site, "geom", 1)?;
        Ok(middle(&logged(site, "geom").1, (0.0, 0.0)))
    }

    /// A click opens the list (the labels, the selected row), ARROWDOWN and ENTER pick (`input` and `change` with the
    /// value), a click outside leaves the value, a page zoom moves the list with the element, a reload and the page
    /// navigating itself each withdraw it.
    pub(super) fn select(&self) -> io::Result<()> {
        let (v, (mut inst, site)) = (self.view, self.start("select", &["/select"])?);
        let inst = &mut inst;
        let at = self.select_at(&site)?;
        let geom = logged(&site, "geom").1;
        // The script's bindings are out of the page's reach: CEF deletes its native post global (WebView2's
        // `chrome.webview` is the page's own, so the host drops a line without its secret: `sel-forged` below), and
        // the answer hook holds.
        check(&format!("asks {v}: the page sees no __manifoldPost"), wait_line(&site, "post undefined", 1, 10));
        if expects("page-script", v) {
            check(&format!("asks {v}: and cannot replace __mfSelectAnswer"), wait_line(&site, "answer kept", 1, 10));
        }
        click(inst, at)?;
        let s = shown(inst, "sel-open", "select")?;
        check(
            &format!("asks {v}: a click on a select opens a list of its items (got {:?})", s.page_ask()),
            items(&s) == ITEMS,
        );
        let row = s.page_ask().map(|a| a["row"].clone());
        check(
            &format!("asks {v}: with the selected option highlighted (row {row:?})"),
            s.page_ask().is_some_and(|a| a["row"] == 1),
        );
        wait_logged(&site, "rect", 1)?;
        self.under(inst, "sel-open", &site, (0.0, 0.0), "the list")?;
        inst.send("ARROWDOWN")?;
        inst.send("ENTER")?;
        check(&format!("asks {v}: a pick sets the value and fires change"), wait_line(&site, "change b", 1, 10));
        check(&format!("asks {v}: and input"), wait_line(&site, "input b", 1, 10));
        check(&format!("asks {v}: and the list is gone"), kind_of(&cleared(inst, "sel-picked")?) == "none");

        click(inst, at)?;
        let s = shown(inst, "sel-reopen", "select")?;
        let row = s.page_ask().map(|a| a["row"].clone());
        check(
            &format!("asks {v}: the list reopens on the picked option (row {row:?})"),
            s.page_ask().is_some_and(|a| a["row"] == 2),
        );
        click(inst, BLANK)?;
        let s = cleared(inst, "sel-outside")?;
        inst.send("WAITIDLE")?;
        inst.barrier()?;
        check(
            &format!("asks {v}: a click outside closes it and the value stays (ask {})", kind_of(&s)),
            kind_of(&s) == "none" && logged(&site, "change").0 == 1,
        );

        // A page zoom: the page reports the new place on its next mousedown, and the list follows it.
        inst.send("ZOOMIN")?;
        inst.send("WAITIDLE")?;
        let n = logged(&site, "rect").0;
        click(inst, at)?;
        shown(inst, "sel-zoom", "select")?;
        wait_logged(&site, "rect", n + 1)?;
        let zoomed = logged(&site, "rect").1;
        check(
            &format!("asks {v}: a page zoom makes the select bigger ({zoomed:?} against {geom:?})"),
            zoomed.get(2) > geom.get(2),
        );
        self.under(inst, "sel-zoom", &site, (0.0, 0.0), "the list at a page zoom")?;
        inst.send("ESCAPE")?;
        cleared(inst, "sel-zoom-gone")?;
        inst.send("ZOOMRESET")?;
        inst.send("WAITIDLE")?;

        // Space on the focused select opens the list, but one right after a typed character is part of the type-ahead
        // search ("united s") and stays the page's.
        inst.send("KEYPAGE Space")?;
        shown(inst, "sel-space", "select")?;
        check(&format!("asks {v}: Space on the select opens the list"), wait_line(&site, "key space true", 1, 10));
        inst.send("ESCAPE")?;
        cleared(inst, "sel-space-gone")?;
        // A typed c is a key and its character, as the app sends a real key press: the select's type-ahead picks
        // charlie. The Space follows at once: it must land inside the script's type-ahead window (`TYPE_MS`).
        inst.send("KEYPAGE c")?;
        inst.send("TYPE c")?;
        inst.send("KEYPAGE Space")?;
        check(&format!("asks {v}: a typed c picks charlie"), wait_line(&site, "change c", 1, 10));
        check(
            &format!("asks {v}: a Space after a typed c is left to the page"),
            wait_line(&site, "key space false", 1, 10),
        );
        let s = inst.export_state("sel-typed")?;
        check(&format!("asks {v}: and opens no list (ask {})", kind_of(&s)), kind_of(&s) == "none");

        // The app reloads the page while the list is open.
        click(inst, at)?;
        shown(inst, "sel-reload", "select")?;
        let loads = logged(&site, "load").0;
        inst.send("RELOAD")?;
        let s = cleared(inst, "sel-reload-gone")?;
        check(&format!("asks {v}: a reload withdraws the list (ask {})", kind_of(&s)), kind_of(&s) == "none");
        check(&format!("asks {v}: and the page loads again"), wait_logged(&site, "load", loads + 1).is_ok());
        // At each load the page posts an open through its own `chrome.webview` (WebView2). Only the script's posts
        // carry the host's secret, so it shows no list. The first load's forge is not checked: it comes while the app
        // is still in Graph view, so `sweep_page_asks` cancels it whatever the host does (run
        // `2026-12-16-b2b3-probe`).
        wait_logged(&site, "forge", 2)?;
        inst.send("WAITIDLE")?;
        inst.barrier()?;
        let s = inst.export_state("sel-forged")?;
        check(&format!("asks {v}: a page's forged open shows no list (ask {})", kind_of(&s)), kind_of(&s) == "none");

        // The page navigates itself while the list is open.
        let seen = logged(&site, "geom").0;
        self.go(inst, &site, "/select?go")?;
        let s = inst.export_until("sel-go", |s| s.focused_url().ends_with("/select?go"))?;
        check(
            &format!("asks {v}: the app goes to the self-navigating page (at {})", s.focused_url()),
            s.focused_url().ends_with("/select?go"),
        );
        inst.send("WAITIDLE")?;
        wait_logged(&site, "geom", seen + 1)?;
        click(inst, middle(&logged(&site, "geom").1, (0.0, 0.0)))?;
        shown(inst, "sel-self", "select")?;
        let s = cleared(inst, "sel-self-gone")?;
        check(
            &format!("asks {v}: the page navigating itself withdraws the list (ask {})", kind_of(&s)),
            kind_of(&s) == "none",
        );
        check(&format!("asks {v}: and the new page loads"), wait_line(&site, "load 2", 1, 15));
        quit(inst, &format!("asks {v} select"));
        Ok(())
    }

    /// A list open when the user switches tab is cancelled: the value stays and no list is there on return.
    pub(super) fn switch(&self) -> io::Result<()> {
        let (v, (mut inst, site)) = (self.view, self.start("switch", &["/select", "/asks?plain"])?);
        let inst = &mut inst;
        focus(inst, "switch-select", "/select")?;
        let at = self.select_at(&site)?;
        inst.send("WAITIDLE")?;
        click(inst, at)?;
        shown(inst, "switch-open", "select")?;
        inst.send("NEXTTAB")?;
        inst.send("WAITIDLE")?;
        inst.send("PREVTAB")?;
        inst.send("WAITIDLE")?;
        let s = cleared(inst, "switch-back")?;
        inst.barrier()?;
        check(
            &format!(
                "asks {v}: a tab switch cancels the list: none on return, the value unchanged (ask {})",
                kind_of(&s)
            ),
            kind_of(&s) == "none" && logged(&site, "change").0 == 0,
        );
        quit(inst, &format!("asks {v} switch"));
        Ok(())
    }

    /// The main page's list is open while its cross-origin iframe keeps navigating itself (`location.href`): a frame's
    /// navigation is not the page's, so the list stays, and a pick still reaches the select (spec "Ending"). It
    /// pins the engines whose top-level signal is not told apart from a frame's.
    pub(super) fn frame_nav(&self) -> io::Result<()> {
        let (v, work, exe) = (self.view, self.work, self.exe);
        let (outer, inner) = (Site::start()?, Site::start()?);
        let url = format!("{}?src={}", outer.url("/askframe"), inner.url("/frgo?1"));
        let profile = work.join(format!("appdata-asks-framenav-{v}"));
        seed(exe, &profile, v, &[tab_node(Some(&url), v)])?;
        let (mut inst, tmp) = launch_with_temp(exe, &profile, work, "framenav", v)?;
        let inst = &mut inst;
        inst.settle()?;
        inst.step(&["GRAPHDOWN", "GRAPHOPEN"], "the page to load", || logged(&outer, "geom").0 > 0)?;
        // A tab short of its first frame times this out (devlog "A frame that came while the page loaded settles"):
        // the view host's lines say whether the engine painted.
        if let Err(e) = inst.export_until("framenav-tabview", State::tab_view) {
            print_host_lines(&tmp)?;
            return Err(e);
        }
        inst.send(&format!("RESIZE {W:.0} {H:.0}"))?;
        inst.send("WAITIDLE")?;
        let at = self.select_at(&outer)?;
        click(inst, at)?;
        shown(inst, "framenav-open", "select")?;
        let seen = inner.lines().iter().filter(|l| l.starts_with("fr ")).count();
        let moved = poll("the iframe to navigate twice", STEP_TIMEOUT, || {
            inner.lines().iter().filter(|l| l.starts_with("fr ")).count() >= seen + 2
        });
        let s = inst.export_state("framenav-after")?;
        check(&format!("asks {v}: the iframe navigated itself while the list was open ({moved:?})"), moved.is_ok());
        check(
            &format!("asks {v}: and the main page's list is still open (got {})", kind_of(&s)),
            kind_of(&s) == "select",
        );
        inst.send("ARROWDOWN")?;
        inst.send("ENTER")?;
        check(&format!("asks {v}: a pick still reaches the select"), wait_line(&outer, "change b", 1, 10));
        quit(inst, &format!("asks {v} frame-nav"));
        Ok(())
    }

    /// A select in an iframe from another origin (another port): the frame's own script posts it to the host, offset by
    /// the frame's content box (`FRAME_BOX`) its parent reports; the pick runs in that frame, and the embedding page's
    /// `message` listener sees no label.
    pub(super) fn frame(&self) -> io::Result<()> {
        self.framed("frame", 1)
    }

    /// The same two levels down: outer, a middle page and the select's page, each on its own origin. The list sits at
    /// the sum of both content boxes, so the `where` chain and the host's registration of a nested frame both work.
    pub(super) fn frame_nested(&self) -> io::Result<()> {
        self.framed("frame-nested", 2)
    }

    /// `depth` iframes down (each page `probes::select_outer`'s, the last frame `/select?frame`), a click on the
    /// select, a pick, and every embedding page's `message` listener checked.
    fn framed(&self, name: &str, depth: usize) -> io::Result<()> {
        let (v, work, exe) = (self.view, self.work, self.exe);
        let sites = (0..=depth).map(|_| Site::start()).collect::<io::Result<Vec<_>>>()?;
        let (embedders, inner) = (&sites[..depth], &sites[depth]);
        let mut url = inner.url("/select?frame");
        for site in embedders.iter().rev() {
            url = format!("{}?src={url}", site.url("/selouter"));
        }
        let profile = work.join(format!("appdata-asks-{name}-{v}"));
        seed(exe, &profile, v, &[tab_node(Some(&url), v)])?;
        let (mut inst, tmp) = launch_with_temp(exe, &profile, work, name, v)?;
        let inst = &mut inst;
        inst.settle()?;
        inst.step(&["GRAPHDOWN", "GRAPHOPEN"], "the frame to load", || inner.hits("/select?frame") > 0)?;
        inst.export_until(&format!("{name}-tabview"), State::tab_view)?;
        inst.send(&format!("RESIZE {W:.0} {H:.0}"))?;
        inst.send("WAITIDLE")?;
        wait_logged(inner, "geom", 1)?;
        wait_logged(inner, "dpr", 1)?;
        let d = logged(inner, "dpr").1.first().copied().unwrap_or(1.0);
        let n = depth as f64;
        let offset = (FRAME_BOX.0 * d * n, FRAME_BOX.1 * d * n);
        // A deep cross-origin frame is not always hit-testable the moment it has logged (CEF missed once, `t14`), and a
        // click that misses it reaches no `mousedown`: click again until the page's own `rect` beacon says one landed,
        // as the cursor stage re-sends its move until the cursor reports.
        let at = middle(&logged(inner, "geom").1, offset);
        let landed = (0..5).any(|_| {
            click(inst, at).is_ok()
                && poll("the select's mousedown", Duration::from_secs(2), || logged(inner, "rect").0 >= 1).is_ok()
        });
        if !landed {
            // Which way it was lost (it was the CEF host's input gate, `manifold-view-cef/src/input_gate.rs`): a
            // click held for a paint at the new size lands once another resize paints; one the engine
            // dropped does not. The shot shows whether the page painted at all.
            println!("    clicked at {at:?}; the select's page logged {:?}", inner.lines());
            inst.send(&format!("RESIZE {:.0} {H:.0}", W + 1.0))?;
            inst.send("WAITIDLE")?;
            let late = poll("a late mousedown", Duration::from_secs(5), || logged(inner, "rect").0 >= 1).is_ok();
            println!("    after another resize the held click {}", if late { "landed" } else { "still did not land" });
            // A move first, as a real pointer always gives one: whether the engine routes a click into the frame only
            // once it has hit-tested a move there.
            inst.send(&format!("MOUSEMOVE {:.0} {:.0}", at.0, at.1))?;
            inst.send("WAITIDLE")?;
            click(inst, at)?;
            let moved =
                poll("a mousedown after a move", Duration::from_secs(5), || logged(inner, "rect").0 >= 1).is_ok();
            println!("    a click after a move {}", if moved { "landed" } else { "did not land either" });
            // Which document each of the three clicks reached (each page beacons `down x y target visibility focus`
            // for every mousedown): the outer page's body means the click missed the first iframe, the middle page's
            // the second, none at all that the engine never gave the click to a page. The top page's `size` from the
            // resize above tells a dropped click from a renderer that had stopped running script or sending beacons.
            for (i, site) in embedders.iter().enumerate() {
                let seen: Vec<String> =
                    site.lines().into_iter().filter(|l| l.starts_with("down ") || l.starts_with("size ")).collect();
                println!("    embedder {i} saw {seen:?}");
            }
            // The view host's side: a press that arrived but was never sent was held, one sent that no page saw the
            // engine lost.
            print_host_lines(&tmp)?;
            let renderers = std::process::Command::new("powershell")
                .args(["-NoProfile", "-Command", "(Get-CimInstance Win32_Process -Filter \"Name='manifold-view-cef.exe'\" | ? CommandLine -like '*--type=renderer*').Count"])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .unwrap_or_default();
            println!("    CEF renderer processes running: {renderers}");
            inst.send(&format!("SCREENSHOT {}", work.join(format!("{name}-{v}-lost-click.png")).display()))?;
        }
        let downs: Vec<String> = inner.lines().into_iter().filter(|l| l.starts_with("down ")).collect();
        check(&format!("asks {v} {name}: the click reached the select's mousedown (the page saw {downs:?})"), landed);
        let s = shown(inst, &format!("{name}-open"), "select")?;
        check(
            &format!("asks {v} {name}: a select in a cross-origin iframe opens a list (got {:?})", s.page_ask()),
            items(&s) == ITEMS,
        );
        // Where the engine reports the element in its own frame, the list is checked against that.
        let listed = if expects("frame-offset", v) { offset } else { (0.0, 0.0) };
        self.under(
            inst,
            &format!("{name}-open"),
            inner,
            listed,
            &format!("the list over a select {depth} iframe(s) down"),
        )?;
        inst.send("ARROWDOWN")?;
        inst.send("ENTER")?;
        check(&format!("asks {v} {name}: a pick reaches the iframe's select"), wait_line(inner, "change b", 1, 10));
        let gone = kind_of(&cleared(inst, &format!("{name}-picked"))?) == "none";
        check(&format!("asks {v} {name}: and the list is gone"), gone);
        // Each embedding page listened to every `message` through all of it: none held a label, and where the select is
        // the page script's each saw the `where` of the frame below it (so the listener was live).
        inst.barrier()?;
        for (i, site) in embedders.iter().enumerate() {
            let leaked: Vec<String> = site.lines().into_iter().filter(|l| l.starts_with("leak ")).collect();
            check(
                &format!("asks {v} {name}: embedder {i}'s message listener saw no option label (saw {leaked:?})"),
                leaked.is_empty(),
            );
            if expects("page-script", v) {
                check(
                    &format!("asks {v} {name}: and embedder {i} saw the child's `where` (the listener works)"),
                    wait_logged(site, "msg", 1).is_ok(),
                );
            }
        }
        quit(inst, &format!("asks {v} {name}"));
        Ok(())
    }
}

/// Launches with its own `TEMP`, so a failing case can quote the view host's log (`%TEMP%\manifold-<tab>-<pid>.log`).
fn launch_with_temp(exe: &Path, profile: &Path, work: &Path, name: &str, v: &str) -> io::Result<(Instance, PathBuf)> {
    let tmp = work.join(format!("tmp-asks-{name}-{v}"));
    std::fs::create_dir_all(&tmp)?;
    let tmp_s = tmp.display().to_string();
    let log = format!("asks-{name}-{v}.log");
    let inst = Instance::launch_env(exe, profile, work, &log, &[("TEMP", &tmp_s), ("TMP", &tmp_s)])?;
    Ok((inst, tmp))
}

/// Prints the `input:` lines of each view host log in `tmp`: a debug CEF host logs each resize, each paint its closed
/// input gate sees, and each press it is given and hands its engine (`manifold-view-cef/src/browser.rs`); WebView2
/// logs none.
fn print_host_lines(tmp: &Path) -> io::Result<()> {
    for entry in std::fs::read_dir(tmp)?.flatten() {
        let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
        let lines: Vec<&str> = text.lines().filter(|l| l.starts_with("input: ")).collect();
        println!("    {} logged {lines:?}", entry.file_name().to_string_lossy());
    }
    Ok(())
}
