//! `gate asks`: a page's script dialogs and its `beforeunload` guard, end to end (spec
//! docs/superpowers/specs/2026-11-15-page-asks-design.md, "Gate"). The tabs open `/asks` on the local site
//! (`probes::asks_page`: a button per dialog that beacons what it returned to `/m`, and a `beforeunload` guard); the
//! stage drives each dialog with the keys and the button the app draws, reading the shown ask from `EXPORTSTATE`'s
//! `page_ask`. Four instances per engine: `dialogs` (the three dialogs, a click on a dialog's button, the app
//! navigating away from a guarded page, a close with an alert showing), `close` (a guarded page that was clicked),
//! `unclicked` (the same page never clicked) and `hidden` (a hidden tab's alert, its close, a page with no guard);
//! `select` adds four for the `<select>` rows (`asks/select.rs`, with `frame-nav`: an iframe navigating itself leaves
//! the list open); `frame-dialog` has a cross-origin iframe call `alert` and reads the title (`EXPECT`'s
//! `frame-title`); `nav-dialog` has the page send itself to another site whose inline script alerts as it loads, and
//! reads which page the dialog names. Where `EXPECT`'s `part-b` is true, eight more (`asks/{file,permission,signin}.rs`
//! on `asks/kinds.rs`' site): `file`, `file-nav`, `permission`, `permission-nav`, `capture`, `signin`, `signin-nav`,
//! `signin-pagenav`. Where `EXPECT`'s `scale` is true, `scale` (`asks/scale.rs`) sets `SCALE 1.25` and checks the
//! page's pixel ratio, a click on a small target and a select list. Where `EXPECT`'s `print` is true, `print`
//! (`asks/print.rs`) runs `PRINT` and reads the PDF card's file for the page's word. Where `EXPECT`'s `launch` is true,
//! `launch` (`asks/launch.rs`) clicks, types and loads links to other programs and reads what the app recorded as
//! opened. Where `EXPECT`'s `menu` is true, `menu` (`asks/menu.rs`) right-clicks a link, a text box and a page that
//! cancels `contextmenu`, reads the menu the app draws and what the page sees of the command picked, and on CEF saves
//! an image and a link from it.
//! The rows that differ by engine are in `EXPECT`. `VIEWS=<engine>` picks the engine (WebKit also needs
//! `SITE_HOST=<ip>`, README "Engine setup for the gate"). Build first: `cargo build -p manifold -p
//! manifold-view-webview2` (plus the engine's host).

mod file;
mod kinds;
mod launch;
mod menu;
mod permission;
mod print;
mod scale;
mod select;
mod signin;

use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::check::{check, Section};
use crate::cursor::wait_line;
use crate::instance::Instance;
use crate::probes::{guarded, quit, seed, tab_node, views, Site, ASKS_BUTTONS};
use crate::state::{State, CHROME_HEIGHT, H, TAB, W};
use crate::windows_main::Ctx;

/// The engines, in `EXPECT`'s column order.
const ENGINES: [&str; 4] = ["webview2", "cef", "servo", "webkit"];

/// What differs by engine, per row (`ENGINES`); `true` is "it asks".
/// - `activation`: a guarded page never clicked asks when its tab is closed. `navigator.userActivation.hasBeenActive`
///   is true at load on WebView2 and WebKit and false on CEF and Servo, and the close probe declines where it is false
///   (spec Risks P7, runs `asks-p7-*`).
/// - `nav-leave`: the app navigating a clicked, guarded page away raises the page's `beforeunload` as a `Leave` ask
///   (spec Risks P6). False on Servo only: `webview.load` never calls `request_unload` (it came for a close alone: run
///   `t12-asks-servo1`), so the new page loads at once.
/// - `frame-offset`: a list over a cross-origin iframe's `<select>` sits under the element in the window. Servo's
///   `SelectElement::position` is the element's place in its own frame, so the frame's offset is missing there
///   (`PARKED.md`, "Servo select in an iframe").
/// - `frame-title`: a dialog from a cross-origin iframe is titled "An embedded page at <its host> says" (the host sends
///   the calling frame's origin). False on Servo and WebKitGTK, whose hosts send none (spec "Dialog" says why), so the
///   tab's host is named.
/// - `folder-asks`: a folder input raises a folder ask. False on CEF, whose host refuses it with the `Picker` toast
///   (spec r1); the other hosts are not run on the new rows.
/// - `capture-badge`: the camera's `getUserMedia` on a fake device sets the card's `capture` state. False on WebView2,
///   which has no camera signal. The `capture` instance's stream checks run wherever `part-b` does.
/// - `revoke-ends-capture`: forgetting a remembered microphone grant ends the page's live capture. CEF only: its host
///   sets its engine copy back to ask (`media_grant::revoke`) and Chromium stops the stream. WebView2 keeps no copy, so
///   a forgotten grant only makes the next request ask.
/// - `part-b`: the file, permission, capture and sign-in instances run at all (the engines with the app's asks of phase
///   3: WebView2 and CEF).
/// - `signin-page-runs`: the page under a sign-in ask still runs, so its own move away can come while the ask is up
///   (`signin-pagenav`). False on WebView2, where the old page neither beacons nor moves until the challenge ends (run
///   `2026-12-18-a1z1-asks3`): the row then checks the page stays still and the ask stays up.
/// - `scale`: the page's `devicePixelRatio` follows a `SCALE n`, a click lands on a 20-pixel target and a select list
///   opens under its element (`asks/scale.rs`). WebView2 and CEF; Servo and WebKitGTK are pinned to scale 1.
/// - `print`: `PRINT` writes the page as a PDF card (`Tag::Print`: WebView2 and CEF; Servo and WebKitGTK have no PDF
///   call and toast).
/// - `launch`: a page's link to another program is cancelled in the host and raised as an `Ask::Launch`
///   (`asks/launch.rs`): WebView2 and CEF. Servo and WebKitGTK have no such hook.
/// - `menu`: a right-click on the page is held by the engine and raised as an `Ask::Menu` (`asks/menu.rs`): WebView2
///   and CEF. Servo and WebKitGTK raise one for a link only, with no commands.
/// - `page-script`: the `<select>` is the page script's (`SELECT_SCRIPT`), so a framed select's open asks its parent
///   `where` and the embedding page's `message` listener sees that. Servo and WebKitGTK take selects from their
///   engines.
const EXPECT: &[(&str, [bool; 4])] = &[
    ("activation", [true, false, false, true]),
    ("nav-leave", [true, true, false, true]),
    ("frame-offset", [true, true, false, true]),
    ("page-script", [true, true, false, false]),
    ("frame-title", [true, true, false, false]),
    ("folder-asks", [true, false, false, false]),
    ("capture-badge", [false, true, false, false]),
    ("part-b", [true, true, false, false]),
    ("revoke-ends-capture", [false, true, false, false]),
    ("signin-page-runs", [false, true, false, false]),
    ("scale", [true, true, false, false]),
    ("print", [true, true, false, false]),
    ("launch", [true, true, false, false]),
    ("menu", [true, true, false, false]),
];

fn expects(row: &str, view: &str) -> bool {
    let column = ENGINES.iter().position(|e| *e == view).unwrap_or_else(|| panic!("no engine column for {view}"));
    EXPECT.iter().find(|(id, _)| *id == row).unwrap_or_else(|| panic!("no EXPECT row {row}")).1[column]
}

/// The host of `url` (`http://127.0.0.1:5000/x` is `127.0.0.1`).
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', ':', '?']).next().unwrap_or(rest)
}

/// The window point of the middle of button `id` (the page is zoomed so a CSS pixel is a window pixel).
fn button(id: &str) -> (f64, f64) {
    let top = ASKS_BUTTONS.iter().find(|(b, _)| *b == id).unwrap_or_else(|| panic!("no button {id}")).1;
    (70.0, CHROME_HEIGHT + f64::from(top) + 15.0)
}

/// A point on the page no button covers.
const BLANK: (f64, f64) = (400.0, CHROME_HEIGHT + 300.0);

fn click(inst: &mut Instance, at: (f64, f64)) -> io::Result<()> {
    inst.send(&format!("CLICK {:.0} {:.0}", at.0, at.1))
}

/// Exports until the shown ask is a `kind` and has been drawn (its title and items are empty before that); the last
/// export either way.
pub(crate) fn shown(inst: &mut Instance, name: &str, kind: &str) -> io::Result<State> {
    inst.export_until(name, |s| s.page_ask().is_some_and(|a| a["kind"] == kind && a["drawn"] == true))
}

/// Exports until no ask is shown.
pub(crate) fn cleared(inst: &mut Instance, name: &str) -> io::Result<State> {
    inst.export_until(name, |s| s.page_ask().is_none())
}

pub(crate) fn kind_of(s: &State) -> &str {
    s.page_ask().and_then(|a| a["kind"].as_str()).unwrap_or("none")
}

/// Cycles the focus until the focused tab's url ends with `suffix`; its id.
pub(crate) fn focus(inst: &mut Instance, name: &str, suffix: &str) -> io::Result<String> {
    for _ in 0..4 {
        let s = inst.export_state(name)?;
        if s.focused_url().ends_with(suffix) {
            return Ok(s.focused_id().to_owned());
        }
        inst.send("NEXTTAB")?;
        inst.send("WAITIDLE")?;
    }
    Err(io::Error::other(format!("no tab ending {suffix} took the focus")))
}

/// Seeds a fresh profile `appdata-{name}-{view}` with a tab per `(url, jar id)` (ids `t1`, `t2`, ..., a card each 300
/// to the right) and `extra_nodes` (say `default_jar_node()`), and launches an instance on it with `envs`, its log
/// `{name}-{view}.log`; the profile comes back so a restart can reuse it. `bring_up` finishes the start.
pub(crate) fn launch_seeded(
    exe: &Path,
    work: &Path,
    view: &str,
    name: &str,
    tabs: &[(String, Option<&str>)],
    extra_nodes: &[Value],
    envs: &[(&str, &str)],
) -> io::Result<(Instance, PathBuf)> {
    let mut nodes: Vec<Value> = tabs
        .iter()
        .enumerate()
        .map(|(i, (url, jar))| {
            let mut node = tab_node(Some(url), view);
            node["id"] = format!("t{}", i + 1).into();
            node["pos"] = serde_json::json!([i as f64 * 300.0, 0.0]);
            if let Some(jar) = jar {
                node["jar"] = (*jar).into();
            }
            node
        })
        .collect();
    nodes.extend_from_slice(extra_nodes);
    let profile = work.join(format!("appdata-{name}-{view}"));
    seed(exe, &profile, view, &nodes)?;
    let inst = Instance::launch_env(exe, &profile, work, &format!("{name}-{view}.log"), envs)?;
    Ok((inst, profile))
}

/// A launched instance in Tab view at the stage's window size, the opened tab's page loaded (`loaded` says so; the
/// other tabs load when they are first shown).
pub(crate) fn bring_up(inst: &mut Instance, loaded: impl FnMut() -> bool) -> io::Result<()> {
    inst.settle()?;
    inst.step(&["GRAPHDOWN", "GRAPHOPEN"], "the pages to load", loaded)?;
    inst.export_until("tabview", State::tab_view)?;
    inst.send(&format!("RESIZE {W:.0} {H:.0}"))?;
    inst.send("WAITIDLE")?;
    let window = inst.export_until("window", |s| s.window() == Some([W, H]))?.window();
    if window != Some([W, H]) {
        return Err(io::Error::other(format!("the window is {window:?}, not {W} x {H} after RESIZE")));
    }
    Ok(())
}

struct Run<'a> {
    exe: &'a Path,
    work: &'a Path,
    view: &'a str,
}

impl Run<'_> {
    /// A fresh site and an instance on it with a tab per path, in Tab view at the stage's window size, the opened tab's
    /// page loaded (the others load when they are first shown).
    fn start(&self, name: &str, paths: &[&str]) -> io::Result<(Instance, Site)> {
        let site = Site::start()?;
        let tabs: Vec<(String, Option<&str>)> = paths.iter().map(|path| (site.url(path), None)).collect();
        let (mut inst, _) = launch_seeded(self.exe, self.work, self.view, &format!("asks-{name}"), &tabs, &[], &[])?;
        bring_up(&mut inst, || paths.iter().any(|p| site.hits(p) > 0))?;
        Ok((inst, site))
    }

    /// Types `path` into the focused tab's address bar and goes there.
    fn go(&self, inst: &mut Instance, site: &Site, path: &str) -> io::Result<()> {
        inst.send(&format!("ADDRESSBAR {}", site.url(path)))?;
        inst.send("WAITIDLE")?;
        inst.send("ENTER")
    }

    /// The three dialogs, a click on a dialog's button, the app navigating a guarded page away (Stay, then Leave), and
    /// a close while an alert shows.
    fn dialogs(&self) -> io::Result<()> {
        let (v, (mut inst, site)) = (self.view, self.start("dialogs", &["/asks"])?);
        let inst = &mut inst;

        click(inst, button("alert"))?;
        let s = shown(inst, "alert", "alert")?;
        check(
            &format!("asks {v}: an alert shows its message (got {:?})", s.page_ask()),
            s.page_ask().is_some_and(|a| a["kind"] == "alert" && a["message"] == "hello"),
        );
        let title = s.page_ask().and_then(|a| a["title"].as_str()).unwrap_or_default().to_owned();
        check(
            &format!("asks {v}: the page's own alert is titled with its host (got {title:?})"),
            title == format!("{} says", host_of(&site.url(""))),
        );
        inst.send("ENTER")?;
        check(
            &format!("asks {v}: Enter answers the alert and the page goes on"),
            wait_line(&site, "alert done", 1, 10),
        );
        check(&format!("asks {v}: and the ask is gone"), kind_of(&cleared(inst, "alert-gone")?) == "none");

        click(inst, button("confirm"))?;
        let s = shown(inst, "confirm", "confirm")?;
        check(&format!("asks {v}: a confirm shows (got {})", kind_of(&s)), kind_of(&s) == "confirm");
        inst.send("ESCAPE")?;
        check(&format!("asks {v}: Escape answers a confirm false"), wait_line(&site, "confirm false", 1, 10));
        cleared(inst, "confirm-gone")?;

        click(inst, button("prompt"))?;
        let s = shown(inst, "prompt", "prompt")?;
        check(&format!("asks {v}: a prompt shows (got {})", kind_of(&s)), kind_of(&s) == "prompt");
        // The field takes the text on the first frame the dialog is drawn.
        inst.send("WAITIDLE")?;
        inst.send("EGUITEXT probe")?;
        inst.send("ENTER")?;
        check(&format!("asks {v}: a prompt answers its typed text"), wait_line(&site, "prompt probe", 1, 10));
        cleared(inst, "prompt-gone")?;

        click(inst, button("alert"))?;
        shown(inst, "alert-again", "alert")?;
        inst.click_control("OK")?;
        check(&format!("asks {v}: a click on the dialog's OK answers it"), wait_line(&site, "alert done", 2, 10));
        cleared(inst, "ok-gone")?;

        // The page was clicked, so its guard may ask (Chromium and WebKit decline for a page nobody touched).
        let at = |s: &State| s.focused_url().to_owned();
        self.go(inst, &site, "/asks?2")?;
        if expects("nav-leave", v) {
            let s = shown(inst, "nav-leave", "leave")?;
            check(
                &format!("asks {v}: an app navigation away from a guarded page asks (got {})", kind_of(&s)),
                kind_of(&s) == "leave",
            );
            inst.send("ESCAPE")?;
            let s = cleared(inst, "nav-stay")?;
            check(&format!("asks {v}: Stay never loads the new page (at {})", at(&s)), site.hits("/asks?2") == 0);
            let s = inst.export_until("nav-stay-url", |s| s.focused_url().ends_with("/asks"))?;
            check(&format!("asks {v}: and shows its own url again (at {})", at(&s)), at(&s).ends_with("/asks"));
            self.go(inst, &site, "/asks?2")?;
            let s = shown(inst, "nav-leave2", "leave")?;
            check(&format!("asks {v}: the next navigation asks again (got {})", kind_of(&s)), kind_of(&s) == "leave");
            inst.send("ENTER")?;
        }
        let s = inst.export_until("nav-left", |s| s.focused_url().ends_with("/asks?2"))?;
        check(&format!("asks {v}: Leave goes on to the new page (at {})", at(&s)), at(&s).ends_with("/asks?2"));
        check(&format!("asks {v}: which loads"), wait_line(&site, "load 2", 1, 10));

        // Back on the guarded page (the one it left has no guard), a close with an alert showing closes at once.
        self.go(inst, &site, "/asks")?;
        inst.export_until("back-on-guard", |s| s.focused_url().ends_with("/asks"))?;
        inst.send("WAITIDLE")?;
        click(inst, button("alert"))?;
        let id = shown(inst, "alert-close", "alert")?.focused_id().to_owned();
        inst.send("CLOSETAB")?;
        let s = inst.export_until("closed-with-alert", |s| s.card(&id).is_none() || kind_of(s) == "leave")?;
        check(
            &format!("asks {v}: a tab showing an alert closes at once (ask {}, card {})", kind_of(&s), s.label(&id)),
            s.card(&id).is_none() && kind_of(&s) == "none",
        );
        quit(inst, &format!("asks {v} dialogs"));
        Ok(())
    }

    /// A guarded page that was clicked: Stay keeps the tab and its page, the next close and Leave closes it.
    fn close(&self) -> io::Result<()> {
        let (v, (mut inst, _site)) = (self.view, self.start("close", &["/asks"])?);
        let inst = &mut inst;
        click(inst, BLANK)?;
        inst.send("WAITIDLE")?;
        let id = inst.export_state("close-id")?.focused_id().to_owned();
        let live = format!("{TAB};loaded");

        inst.send("CLOSETAB")?;
        let s = shown(inst, "close-ask", "leave")?;
        check(&format!("asks {v}: closing a clicked, guarded tab asks (got {})", kind_of(&s)), kind_of(&s) == "leave");
        inst.send("ESCAPE")?;
        inst.send("WAITIDLE")?;
        let s = cleared(inst, "close-stay")?;
        check(
            &format!(
                "asks {v}: Stay keeps the tab, loaded, on its page (card {}, at {})",
                s.label(&id),
                s.focused_url()
            ),
            s.label(&id) == live && s.focused_url().ends_with("/asks"),
        );

        inst.send("CLOSETAB")?;
        let s = shown(inst, "close-ask2", "leave")?;
        check(&format!("asks {v}: closing again asks again (got {})", kind_of(&s)), kind_of(&s) == "leave");
        inst.send("ENTER")?;
        let s = inst.export_until("close-leave", |s| s.card(&id).is_none())?;
        check(&format!("asks {v}: Leave closes the tab (card {})", s.label(&id)), s.card(&id).is_none());
        quit(inst, &format!("asks {v} close"));
        Ok(())
    }

    /// The same page never clicked: it asks where the engine's activation says it was touched, else closes at once.
    fn unclicked(&self) -> io::Result<()> {
        let (v, (mut inst, _site)) = (self.view, self.start("unclicked", &["/asks"])?);
        let inst = &mut inst;
        let id = inst.export_state("unclicked-id")?.focused_id().to_owned();
        inst.send("CLOSETAB")?;
        let s = inst.export_until("unclicked-close", |s| s.card(&id).is_none() || kind_of(s) == "leave")?;
        if expects("activation", v) {
            check(&format!("asks {v}: a page never clicked still asks (got {})", kind_of(&s)), kind_of(&s) == "leave");
            inst.send("ENTER")?;
            let s = inst.export_until("unclicked-leave", |s| s.card(&id).is_none())?;
            check(&format!("asks {v}: and Leave closes it (card {})", s.label(&id)), s.card(&id).is_none());
        } else {
            check(
                &format!("asks {v}: a page never clicked closes at once (ask {}, card {})", kind_of(&s), s.label(&id)),
                s.card(&id).is_none() && kind_of(&s) == "none",
            );
        }
        quit(inst, &format!("asks {v} unclicked"));
        Ok(())
    }

    /// Two tabs, the guarded one clicked: its alert fired while it is hidden waits for it, idle sleep leaves it awake,
    /// and it shows when the tab does; closing it by id from the other tab opens it to ask; the unguarded tab closes at
    /// once.
    fn hidden(&self) -> io::Result<()> {
        let (v, (mut inst, site)) = (self.view, self.start("hidden", &["/asks", "/asks?plain"])?);
        let inst = &mut inst;
        let live = format!("{TAB};loaded");
        let guarded_id = focus(inst, "hidden-guarded", "/asks")?;
        crate::instance::poll("the guarded page to load", crate::instance::STEP_TIMEOUT, || site.hits("/asks") > 0)?;
        inst.send("WAITIDLE")?;

        click(inst, button("later"))?;
        inst.send("NEXTTAB")?;
        inst.send("WAITIDLE")?;
        check(&format!("asks {v}: the hidden tab's alert fires"), wait_line(&site, "later start", 1, 15));
        // The 3 s is the app's own idle clock (the first sweep starts it, the threshold is 2 s); the last wait is the
        // time a sleeping tab needs to show it did sleep (sleep.rs).
        for line in ["IDLESWEEP 9999", "SLEEP 3", "IDLESWEEP 2", "SLEEP 4"] {
            inst.send(line)?;
        }
        let s = inst.export_state("hidden-sweep")?;
        check(
            &format!("asks {v}: idle sleep leaves the tab with an alert awake (card {})", s.label(&guarded_id)),
            s.label(&guarded_id) == live,
        );
        inst.send("PREVTAB")?;
        let s = shown(inst, "hidden-alert", "alert")?;
        check(
            &format!("asks {v}: the alert shows when its tab is shown (got {:?})", s.page_ask()),
            s.page_ask().is_some_and(|a| a["message"] == "later" && a["tab"] == guarded_id.as_str()),
        );
        inst.send("ENTER")?;
        check(&format!("asks {v}: and answering it lets the page go on"), wait_line(&site, "later done", 1, 10));
        cleared(inst, "hidden-alert-gone")?;

        // The guarded page is clicked and hidden behind the other tab: closing it by id opens it to ask.
        inst.send("NEXTTAB")?;
        inst.send("WAITIDLE")?;
        inst.send(&format!("CLOSENODE {guarded_id}"))?;
        let s = shown(inst, "hidden-close", "leave")?;
        check(
            &format!(
                "asks {v}: closing a hidden tab opens it to ask (got {}, focused {})",
                kind_of(&s),
                s.focused_id()
            ),
            kind_of(&s) == "leave" && s.focused_id() == guarded_id,
        );
        inst.send("ESCAPE")?;
        let s = cleared(inst, "hidden-stay")?;
        check(&format!("asks {v}: Stay keeps it (card {})", s.label(&guarded_id)), s.label(&guarded_id) == live);

        let plain_id = focus(inst, "hidden-plain", "/asks?plain")?;
        inst.send("CLOSETAB")?;
        let s = inst.export_until("plain-close", |s| s.card(&plain_id).is_none() || kind_of(s) == "leave")?;
        check(
            &format!("asks {v}: a tab with no guard closes at once (ask {}, card {})", kind_of(&s), s.label(&plain_id)),
            s.card(&plain_id).is_none() && kind_of(&s) == "none",
        );
        quit(inst, &format!("asks {v} hidden"));
        Ok(())
    }
}

impl Run<'_> {
    /// A cross-origin iframe (another site, so another port) shows `/asks?plain` and its alert button is clicked: the
    /// title the app draws names the frame's host where the engine tells it (`EXPECT`'s `frame-title`), else the tab's.
    fn frame_dialog(&self) -> io::Result<()> {
        let (v, work, exe) = (self.view, self.work, self.exe);
        let (outer, inner) = (Site::start()?, Site::start()?);
        let url = format!("{}?src={}", outer.url("/outer"), inner.url("/asks?plain"));
        let profile = work.join(format!("appdata-asks-frame-dialog-{v}"));
        seed(exe, &profile, v, &[tab_node(Some(&url), v)])?;
        let mut inst = Instance::launch(exe, &profile, work, &format!("asks-frame-dialog-{v}.log"))?;
        let inst = &mut inst;
        inst.settle()?;
        inst.step(&["GRAPHDOWN", "GRAPHOPEN"], "the frame to load", || inner.hits("/asks?plain") > 0)?;
        inst.export_until("frame-dialog-tabview", State::tab_view)?;
        inst.send(&format!("RESIZE {W:.0} {H:.0}"))?;
        inst.send("WAITIDLE")?;
        // The frame is not always hit-testable the moment it has loaded: click again until the alert shows.
        let mut s = inst.export_state("frame-dialog-idle")?;
        for _ in 0..3 {
            click(inst, button("alert"))?;
            s = shown(inst, "frame-dialog", "alert")?;
            if kind_of(&s) == "alert" {
                break;
            }
        }
        let title = s.page_ask().and_then(|a| a["title"].as_str()).unwrap_or_default().to_owned();
        let want = if expects("frame-title", v) {
            format!("An embedded page at {} says", host_of(&inner.url("")))
        } else {
            format!("{} says", host_of(&outer.url("")))
        };
        check(&format!("asks {v} frame-dialog: the frame's alert is titled {want:?} (got {title:?})"), title == want);
        inst.send("ENTER")?;
        check(
            &format!("asks {v} frame-dialog: and answering it lets the frame go on"),
            wait_line(&inner, "alert done", 1, 10),
        );
        quit(inst, &format!("asks {v} frame-dialog"));
        Ok(())
    }

    /// The page sends itself to another site (another port) whose inline script alerts as it loads: the dialog names
    /// the page it came from, the new one (`page_ask`'s `page`, what the title is made from), on every engine. A host
    /// that reports the new page's dialog before its commit would name the page left behind (Servo, whose host holds
    /// the dialog until the commit is in: `ask::drain`).
    fn nav_dialog(&self) -> io::Result<()> {
        let (v, work, exe) = (self.view, self.work, self.exe);
        let (from, to) = (Site::start()?, Site::start()?);
        let target = to.url("/arrive");
        let url = format!("{}?to={target}", from.url("/jump"));
        let profile = work.join(format!("appdata-asks-nav-dialog-{v}"));
        seed(exe, &profile, v, &[tab_node(Some(&url), v)])?;
        let mut inst = Instance::launch(exe, &profile, work, &format!("asks-nav-dialog-{v}.log"))?;
        let inst = &mut inst;
        // No `settle` or `step`: their `WAITIDLE` would wait out the load the alert holds open.
        inst.send("WAITTABS")?;
        inst.send("GRAPHDOWN")?;
        inst.send("GRAPHOPEN")?;
        let s = shown(inst, "nav-dialog", "alert")?;
        let page = s.page_ask().and_then(|a| a["page"].as_str()).unwrap_or_default().to_owned();
        check(
            &format!("asks {v} nav-dialog: the new page's alert names it, {target:?} (got {page:?})"),
            page == target,
        );
        inst.send("ENTER")?;
        check(
            &format!("asks {v} nav-dialog: and answering it lets the page go on"),
            wait_line(&to, "arrive done", 1, 10),
        );
        quit(inst, &format!("asks {v} nav-dialog"));
        Ok(())
    }
}

/// An error naming the first of `views` with no `EXPECT` column, so the stage stops before any instance runs.
fn known_views(views: &[String]) -> io::Result<()> {
    match views.iter().find(|v| !ENGINES.contains(&v.as_str())) {
        Some(v) => Err(io::Error::other(format!("VIEWS has {v}, which has no EXPECT column ({})", ENGINES.join(" ")))),
        None => Ok(()),
    }
}

pub(crate) fn asks(ctx: &mut Ctx) -> io::Result<()> {
    let (exe, work) = (ctx.exe.as_path(), ctx.work.as_path());
    let views = views();
    known_views(&views)?;
    for view in views {
        let _t = Section::start(&format!("asks-{view}"));
        let run = Run { exe, work, view: &view };
        guarded(&format!("{view} asks dialogs"), || run.dialogs());
        guarded(&format!("{view} asks close"), || run.close());
        guarded(&format!("{view} asks unclicked"), || run.unclicked());
        guarded(&format!("{view} asks hidden"), || run.hidden());
        guarded(&format!("{view} asks select"), || run.select());
        if expects("scale", &view) {
            guarded(&format!("{view} asks scale"), || run.scale());
        }
        if expects("print", &view) {
            guarded(&format!("{view} asks print"), || run.print());
        }
        if expects("launch", &view) {
            guarded(&format!("{view} asks launch"), || run.launch());
        }
        if expects("menu", &view) {
            guarded(&format!("{view} asks menu"), || run.menu());
        }
        guarded(&format!("{view} asks frame-nav"), || run.frame_nav());
        guarded(&format!("{view} asks switch"), || run.switch());
        guarded(&format!("{view} asks frame"), || run.frame());
        guarded(&format!("{view} asks frame-nested"), || run.frame_nested());
        guarded(&format!("{view} asks frame-dialog"), || run.frame_dialog());
        guarded(&format!("{view} asks nav-dialog"), || run.nav_dialog());
        if expects("part-b", &view) {
            guarded(&format!("{view} asks file"), || run.file());
            guarded(&format!("{view} asks file-nav"), || run.file_nav());
            guarded(&format!("{view} asks permission"), || run.permission());
            guarded(&format!("{view} asks permission-nav"), || run.permission_nav());
            guarded(&format!("{view} asks capture"), || run.capture());
            guarded(&format!("{view} asks signin"), || run.signin());
            guarded(&format!("{view} asks signin-nav"), || run.signin_nav());
            guarded(&format!("{view} asks signin-pagenav"), || run.signin_pagenav());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every row has a column per engine, and each button's point is inside its box (left 10, 120 x 30, below the
    /// chrome).
    #[test]
    fn expect_has_a_column_per_engine_and_the_buttons_are_where_the_page_puts_them() {
        for view in ENGINES {
            for (row, _) in EXPECT {
                expects(row, view);
            }
        }
        assert!(expects("activation", "webview2") && !expects("activation", "cef"));
        assert!(expects("scale", "webview2") && expects("scale", "cef") && !expects("scale", "servo"));
        assert!(expects("print", "webview2") && expects("print", "cef") && !expects("print", "servo"));
        assert!(!expects("print", "webkit"));
        assert!(expects("launch", "webview2") && expects("launch", "cef") && !expects("launch", "servo"));
        assert!(!expects("launch", "webkit"));
        assert!(expects("menu", "webview2") && expects("menu", "cef") && !expects("menu", "servo"));
        assert!(!expects("menu", "webkit"));
        assert!(expects("part-b", "webview2") && expects("part-b", "cef") && !expects("part-b", "servo"));
        assert!(
            !expects("part-b", "webkit") && !expects("folder-asks", "cef") && !expects("capture-badge", "webview2")
        );
        for (id, top) in ASKS_BUTTONS {
            let (x, y) = button(id);
            assert!(
                (10.0..130.0).contains(&x)
                    && (CHROME_HEIGHT + f64::from(top)..CHROME_HEIGHT + f64::from(top) + 30.0).contains(&y)
            );
        }
    }

    #[test]
    fn an_engine_without_a_column_is_named_before_anything_runs() {
        assert!(known_views(&["webview2".to_owned(), "cef".to_owned()]).is_ok());
        let e = known_views(&["cef".to_owned(), "bogus".to_owned()]).expect_err("bogus has no column");
        assert_eq!(e.to_string(), "VIEWS has bogus, which has no EXPECT column (webview2 cef servo webkit)");
    }
}
