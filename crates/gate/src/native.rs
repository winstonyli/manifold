//! `gate native`: native hosting (spec 2026-11-22-native-hosting) with real input. The app runs as a real window
//! (`Instance::launch_visible`) with one WebView2 tab, which lifts over the page pane as an owned top-level window
//! (`native_host`); the gate drives it with real input (`SendInput`) and reads the foreground, the host's rect and
//! its clip region from Windows, and the app's side from `EXPORTSTATE`'s `native` and `palette_text` keys. The page
//! logs its key and mouse events to a local server, so "the page saw it" is a line there. Cases (`CASES="ctrl-k ..."`
//! for some):
//!
//! - `page-click`: a click on the page gives the host the foreground and the page logs it.
//! - `ctrl-k`: the palette's popup rects lie in holes of the host's real region, the foreground is the app's and typed
//!   characters land in the palette; a Ctrl held through the hand-over to the app stays held on neither side: not on
//!   the page's next click, and not on the app's next keystroke.
//! - `minimize-restore`: no host rect strays outside the pane; after the restore the host has the foreground again and
//!   a typed character reaches the page.
//! - `ctrl-l-type`: Ctrl+L and, once the hand-over to the app has completed (foreground, keyboard owner, egui focus),
//!   typed characters land in the address bar, not the page.
//! - `kill-host`: a killed host is unlifted, its window gone, the app has the foreground and the address bar works.
//! - `suspend-minimize`: a frozen host cannot hold the app's minimize longer than the watchdog (spec §1), and the tab
//!   is restarted behind a toast.
//! - `drag`, `edge-resize`, `switch-away`: the custom window frame with the real pointer (`native/frame_cases.rs`): a
//!   press on the caption band moves the window, a press on the right edge widens it, and the app reports inactive
//!   while another window is in front and active again once it is back. Win+arrows, Alt+Tab and the snap-layouts flyout
//!   are the shell's, which the gate's desktop does not run; they stay checks by hand.
//! - `panes`: two panes, clicked in turn: the click and the key sent right after it reach the clicked page alone
//!   (`native/panes.rs`).
//! - `gap-drag`: the gap between two panes is dragged and no black shows in a page (`native/panes.rs`).
//!
//! WARNING: takes the screen and the OS foreground and types and clicks for real, a minute or two. It runs on a desktop
//! switched to the screen (`on_input_desktop`, `desktop::switched`; the gate's own has no foreground and refuses
//! input), is not in `gate all`, and runs on request: real input meanwhile voids the run. It uses WebView2 whatever
//! `VIEWS` says. Input goes out only while the foreground is the app or its host (`Rig::aimed`); otherwise the case
//! stops with a failure.

use std::cell::Cell;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::check::{check, check_eq, skip, Section};
use crate::http::{response, Server};
use crate::instance::Instance;
use crate::native_win::{self as win, Held, CTRL, ESCAPE};
use crate::probes::{guarded, quit, seed, tab_node};
use crate::procs;
use crate::state::State;
use crate::windows_main::Ctx;

mod frame_cases;
mod panes;

/// The watchdog's silence limit in seconds, a copy of `process_manager::view_io::UNRESPONSIVE_AFTER` (the gate cannot
/// import the app); `limits::the_gate_unresponsive_after_is_the_apps` keeps the two equal.
pub(crate) const UNRESPONSIVE_AFTER_SECS: u64 = 2;

const CASES: &str =
    "page-click ctrl-k minimize-restore ctrl-l-type kill-host suspend-minimize drag edge-resize switch-away panes gap-drag";
/// How long a reaction to input may take (the hand-over's own waits are a fraction of it).
const REACT: Duration = Duration::from_secs(2);

/// A page that reports its load, every key and every mouse press to `/e` as `load`, `D|U <code> c<ctrl>` or `M
/// c<ctrl>`, each ending in an id the page picks at load; the one text area holds the focus so typed characters have
/// somewhere to go.
const PAGE: &str = "<!doctype html><title>native</title><body style=\"margin:0\">\
    <textarea id=t autofocus style=\"width:100%;height:100vh\"></textarea><script>\n\
    const I = 'p' + Math.random().toString(36).slice(2, 8);\n\
    const L = (l) => fetch('/e?l=' + encodeURIComponent(l + ' ' + I)).catch(() => {});\n\
    const c = (e) => ' c' + (e.ctrlKey ? 1 : 0);\n\
    addEventListener('keydown', (e) => L('D ' + e.code + c(e)), true);\n\
    addEventListener('keyup', (e) => L('U ' + e.code + c(e)), true);\n\
    addEventListener('mousedown', (e) => L('M' + c(e)), true);\n\
    L('load');\n\
    </script>";

/// The page and what it reports, in order.
struct PageLog {
    server: Server,
    lines: Arc<Mutex<Vec<String>>>,
}

impl PageLog {
    fn start() -> io::Result<PageLog> {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let log = lines.clone();
        let server = Server::start(Arc::new(move |request_line: &str| {
            let target = request_line.split(' ').nth(1).unwrap_or("");
            match target.strip_prefix("/e?l=") {
                Some(line) => {
                    log.lock().unwrap_or_else(PoisonError::into_inner).push(line.replace("%20", " "));
                    response("204 No Content", &[], "text/plain", b"")
                }
                None => response("200 OK", &[], "text/html", PAGE.as_bytes()),
            }
        }))?;
        Ok(PageLog { server, lines })
    }

    fn all(&self) -> Vec<String> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The lines after the first `mark` (a `len` taken earlier).
    fn since(&self, mark: usize) -> Vec<String> {
        let mut all = self.all();
        all.split_off(mark.min(all.len()))
    }

    fn len(&self) -> usize {
        self.all().len()
    }

    /// Whether a line after `mark` starts with `prefix`.
    fn saw(&self, mark: usize, prefix: &str) -> bool {
        self.since(mark).iter().any(|l| l.starts_with(prefix))
    }
}

/// `EXPORTSTATE`'s `native` key; a missing or malformed field is an error, never a default.
struct Native {
    lifted: bool,
    hwnd: u64,
    origin_px: [i32; 2],
    ppp: f64,
    app: u64,
    host_to_app_edges: u64,
}

impl Native {
    fn of(s: &State) -> io::Result<Native> {
        let n = s.native();
        let bad = |what: &str| io::Error::other(format!("the export's native key has no usable {what}: {n}"));
        let lifted = n["lifted"].as_bool().ok_or_else(|| bad("lifted"))?;
        let ppp = n["ppp"].as_f64().filter(|p| *p > 0.0).ok_or_else(|| bad("ppp"))?;
        let app = n["app_hwnd"].as_u64().unwrap_or(0);
        let host_to_app_edges = n["host_to_app_edges"].as_u64().ok_or_else(|| bad("host_to_app_edges"))?;
        let (mut hwnd, mut origin_px) = (0, [0, 0]);
        if lifted {
            hwnd = n["hwnd"].as_u64().ok_or_else(|| bad("hwnd"))?;
            let origin = |i: usize| n["origin_px"][i].as_i64().map(|v| v as i32).ok_or_else(|| bad("origin_px"));
            origin_px = [origin(0)?, origin(1)?];
        }
        Ok(Native { lifted, hwnd, origin_px, ppp, app, host_to_app_edges })
    }
}

/// One visible app with a lifted page, and the page's log.
struct Rig {
    inst: Instance,
    log: PageLog,
    exports: u32,
    /// The case's name: its exports are `<case>-n<N>.json`, so a failing case's files survive the next case.
    case: String,
    /// The app window, and the lifted host's (0 once there is none).
    app: u64,
    host: u64,
}

impl Rig {
    /// Launches the app on a fresh profile with the page open and lifted, and gives the app (or its host) the
    /// foreground. `None` (after a skip) when Windows refuses the foreground.
    fn start(exe: &Path, work: &Path, case: &str) -> io::Result<Option<Rig>> {
        let log = PageLog::start()?;
        let profile = work.join(format!("appdata-{case}"));
        seed(exe, &profile, "webview2", &[tab_node(Some(&log.server.base()), "webview2")])?;
        let inst = Instance::launch_visible(exe, &profile, work, &format!("native-{case}.log"))?;
        let mut rig = Rig { inst, log, exports: 0, case: case.to_owned(), app: 0, host: 0 };
        let log = &rig.log;
        rig.inst.step(&["WAITTABS", "GRAPHDOWN", "GRAPHOPEN"], "the page to load", || log.saw(0, "load"))?;
        let s = rig.inst.export_until("lifted", |s| Native::of(s).is_ok_and(|n| n.lifted && n.app != 0))?;
        let n = Native::of(&s)?;
        if !check(&format!("{case}: the page is lifted"), n.lifted && n.app != 0) {
            return Err(io::Error::other("the page never lifted"));
        }
        (rig.app, rig.host) = (n.app, n.hwnd);
        // The app hands the foreground straight on to its lifted host (spec §3, the proactive hand-over), so either
        // counts; asking for the app alone skipped every case when the hand-over beat the poll (runs
        // `2026-11-30-decorations-b2-gate-native`, `-e1-ctrlk-2`).
        let (app, host) = (rig.app, rig.host);
        win::take_foreground(app)?;
        if !win::within(REACT, || win::is_foreground(app) || win::is_foreground(host)) {
            skip_no_foreground(&format!("{case}: the app"));
            quit(&mut rig.inst, case);
            return Ok(None);
        }
        Ok(Some(rig))
    }

    /// Fails unless the foreground is the app or its host: input goes only to our own windows, never the user's.
    fn aimed(&self) -> io::Result<()> {
        if win::is_foreground(self.app) || win::is_foreground(self.host) {
            return Ok(());
        }
        Err(io::Error::other(format!(
            "foreground is {}, not the app {:#x} or its host {:#x}; input withheld",
            win::describe(win::foreground()),
            self.app,
            self.host
        )))
    }

    fn chord(&self, c: char) -> io::Result<()> {
        self.aimed()?;
        win::ctrl_chord(c)
    }

    fn tap(&self, vk: u16) -> io::Result<()> {
        self.aimed()?;
        win::tap(vk)
    }

    fn type_text(&self, text: &str) -> io::Result<()> {
        self.aimed()?;
        win::type_text(text)
    }

    fn state(&mut self) -> io::Result<State> {
        self.exports += 1;
        self.inst.export_state(&format!("{}-n{}", self.case, self.exports))
    }

    fn native(&mut self) -> io::Result<Native> {
        let n = Native::of(&self.state()?)?;
        if n.lifted {
            self.host = n.hwnd;
        }
        Ok(n)
    }

    /// Exports until `want` holds of the state or `limit` passes; the last state either way.
    fn wait_state(&mut self, limit: Duration, mut want: impl FnMut(&State) -> bool) -> io::Result<State> {
        let deadline = Instant::now() + limit;
        loop {
            let s = self.state()?;
            if want(&s) || Instant::now() >= deadline {
                return Ok(s);
            }
        }
    }

    /// The export's text field `key` (`address_bar_text`, `palette_text`) once it satisfies `want`, or what it held at
    /// `limit` (empty when null).
    fn text_until(&mut self, key: &str, limit: Duration, want: impl Fn(&str) -> bool) -> io::Result<String> {
        let text = |s: &State| s.0[key].as_str().unwrap_or("").to_owned();
        self.wait_state(limit, |s| want(&text(s))).map(|s| text(&s))
    }

    /// Waits up to `REACT` until the app is ready for typed keys: it is the foreground, the export's keyboard owner is
    /// the app and egui has a focused widget. An error naming what never held (SendInput's burst takes ~1 ms, the
    /// hand-over and egui's focus take frames). The last state read on success.
    fn ready_to_type_in_app(&mut self, case: &str) -> io::Result<State> {
        let app = self.app;
        let deadline = Instant::now() + REACT;
        let (held, s) = loop {
            let s = self.state()?;
            let held = [win::is_foreground(app), s.native()["keyboard_owner"] == "app", !s.0["focus"].is_null()];
            if held.iter().all(|h| *h) || Instant::now() >= deadline {
                break (held, s);
            }
        };
        let what = [
            "the app never became the foreground",
            "the export's keyboard_owner never became \"app\"",
            "egui never had a focused widget",
        ];
        let missing: Vec<&str> = what.into_iter().zip(held).filter(|(_, ok)| !ok).map(|(w, _)| w).collect();
        if missing.is_empty() {
            Ok(s)
        } else {
            Err(io::Error::other(format!(
                "{case}: not ready to type within {REACT:?}: {}; {}",
                missing.join(", "),
                win::keyboard_report()
            )))
        }
    }

    /// Clicks the middle of the host window; an error unless the host then has the foreground. Returns its handle.
    /// Clicks the page's centre and waits for the host to hold the foreground. When it already did, checks the click
    /// never took it away: activating the app mid-click splits the next keys between app and host
    /// (`click_stays_with_host`). The count before is read once the app has seen the host in front, so an earlier
    /// edge still in its queue is not taken for the click's; once the page logged the click the app has handled it, so
    /// a bounce has counted.
    fn click_page(&mut self, case: &str) -> io::Result<u64> {
        self.aimed()?;
        let host = self.native()?.hwnd;
        let host_in_front = win::is_foreground(host);
        let seen = |s: &State| s.native()["foreground"].as_u64() == Some(host);
        let before = Native::of(&self.wait_state(REACT, |s| !host_in_front || seen(s))?)?;
        let mark = self.log.len();
        win::click_window_centre(host, self.app)?;
        if !win::within(REACT, || win::is_foreground(host)) {
            return Err(io::Error::other(format!("{case}: the click did not give the host the foreground")));
        }
        if host_in_front {
            let logged = win::within(REACT, || self.log.saw(mark, "M c"));
            let edges = self.native()?.host_to_app_edges;
            check(&format!("{case}: the page click left the foreground on the host"), {
                logged && edges == before.host_to_app_edges
            });
        }
        Ok(host)
    }

    fn finish(mut self, case: &str) {
        quit(&mut self.inst, case);
    }
}

fn page_click(rig: &mut Rig) -> io::Result<()> {
    let mark = rig.log.len();
    rig.click_page("page-click")?;
    check("page-click: the page logged the click", win::within(REACT, || rig.log.saw(mark, "M c0")));
    Ok(())
}

/// Whether the palette's popup rects are cut out of the host's real region, with positive controls: each rect meets
/// the host's window (so the mapping is right) and a pane corner, where nothing is drawn, is still in the region.
fn popups_in_holes(host: u64, s: &State, n: &Native) -> io::Result<()> {
    let [l, t, r, b] = win::window_rect(host).ok_or_else(|| io::Error::other("the host window has no rect"))?;
    let (width, height) = (r - l, b - t);
    let rects = s.popup_rects();
    check("ctrl-k: the palette is a popup", !rects.is_empty());
    for rect in rects {
        let px = win::popup_in_host_px(rect, n.ppp, n.origin_px);
        check(&format!("ctrl-k: popup {px:?} lies on the host window ({width}x{height})"), {
            win::rects_meet(px, [0, 0, width, height])
        });
        // The region is cut a composition after the lift, so poll for it.
        let cut = win::within(REACT, || win::rect_in_window_region(host, px) == Some(false));
        check(&format!("ctrl-k: popup {px:?} lies in a hole of the host's region"), cut);
        if !cut {
            println!("INFO ctrl-k: popup {px:?}: {}", win::region_report(host, px));
            println!("INFO ctrl-k: the export's holes_px (pane-relative): {}", s.native()["holes_px"]);
        }
    }
    let corner = [width - 3, height - 3, width - 2, height - 2];
    check(
        "ctrl-k: a pane corner is still in the host's region",
        win::rect_in_window_region(host, corner) == Some(true),
    );
    Ok(())
}

fn ctrl_k(rig: &mut Rig) -> io::Result<()> {
    let host = rig.click_page("ctrl-k")?;
    let mark = rig.log.len();
    let at_chord = win::keyboard_report();
    rig.chord('k')?;
    let s = rig.wait_state(REACT, |s| !s.0["palette_text"].is_null() && !s.popup_rects().is_empty())?;
    let n = Native::of(&s)?;
    if !check("ctrl-k: the palette opened", !s.0["palette_text"].is_null()) {
        println!("INFO ctrl-k: at the chord, {at_chord}; page log {:?}", rig.log.since(mark));
    }
    check("ctrl-k: the page stays lifted", n.lifted);
    popups_in_holes(host, &s, &n)?;
    check("ctrl-k: the foreground is the app's", win::within(REACT, || win::is_foreground(n.app)));
    let before = win::keyboard_report();
    rig.type_text("abc")?;
    let typed = rig.text_until("palette_text", REACT, |t| t == "abc")?;
    if !check_eq("ctrl-k: typed characters land in the palette (palette_text)", "abc".to_owned(), typed) {
        println!("INFO ctrl-k: before typing, {before}; app modifiers at the palette {}", s.0["modifiers"]);
        println!("INFO ctrl-k: after, {}; page log {:?}", win::keyboard_report(), rig.log.since(mark));
    }
    check("ctrl-k: and none reaches the page", !rig.log.saw(mark, "D KeyA") && !rig.log.saw(mark, "D KeyB"));

    // The first Escape clears the text (`omni_escape`), the second closes the palette and hands the keyboard back.
    rig.tap(ESCAPE)?;
    let cleared = rig.wait_state(REACT, |s| s.0["palette_text"].as_str() == Some(""))?;
    check_eq("ctrl-k: Escape clears the text (palette_text)", json!(""), cleared.0["palette_text"].clone());
    rig.tap(ESCAPE)?;
    let closed = rig.wait_state(REACT, |s| s.0["palette_text"].is_null())?;
    check_eq(
        "ctrl-k: a second Escape closes the palette (palette_text)",
        json!(null),
        closed.0["palette_text"].clone(),
    );
    check("ctrl-k: the host has the foreground again", win::within(REACT, || win::is_foreground(host)));

    // Ctrl pressed at the host and held through the chord's hand-over to the app: its key-up arrives at the app, not
    // the page (spec §3, decided t1). What must hold is that no Ctrl stays held on either side (spec's stop check 3):
    // the page's next click carries none (Chromium drops held modifiers when its host loses the foreground) and
    // neither does the app's next keystroke.
    let held = rig.log.len();
    rig.aimed()?;
    let mut ctrl = Held::press(CTRL)?;
    win::tap_char('k')?;
    check("ctrl-k: the chord handed the foreground to the app", win::within(REACT, || win::is_foreground(n.app)));
    ctrl.release()?;
    rig.tap(ESCAPE)?;
    rig.click_page("ctrl-k")?;
    check("ctrl-k: the click after it reaches the page", win::within(REACT, || rig.log.saw(held, "M c")));
    check("ctrl-k: and carries no Ctrl", !rig.log.saw(held, "M c1"));
    rig.inst.send("FOCUSADDRESS")?;
    rig.ready_to_type_in_app("ctrl-k")?;
    rig.type_text("q")?;
    let after = rig.text_until("address_bar_text", REACT, |t| t.ends_with('q'))?;
    check(&format!("ctrl-k: the next app keystroke has no Ctrl (address_bar_text {after:?})"), after.ends_with('q'));
    Ok(())
}

/// Skips `what` for want of the foreground, saying what held it and which desktop the screen showed, so a refusal
/// explains itself (run `2026-11-30-decorations-b2-gate-native` skipped every case with no clue why).
fn skip_no_foreground(what: &str) {
    skip(&format!("{what}: could not get the foreground"));
    println!(
        "INFO {what}: in front is {}; the screen shows desktop {:?}, the gate runs on {:?}",
        win::describe(win::foreground()),
        crate::desktop::switched::input_name(),
        crate::desktop::current().unwrap_or_else(|e| format!("({e})"))
    );
}

/// Whether the host window shows where it should not: it is visible (not hidden, not parked) while the app is
/// minimized (Windows hides owned windows with their owner, synchronously: the watchdog's doc, `native_host`), or it
/// lies outside the app's client area.
fn host_strays(app: u64, host: u64) -> bool {
    let Some([hl, ht, hr, hb]) = win::window_rect(host) else { return false };
    if !win::is_visible(host) || hl <= win::PARKED_BELOW {
        return false;
    }
    if win::is_iconic(app) {
        return true;
    }
    let Some([al, at, ar, ab]) = win::client_rect_on_screen(app) else { return false };
    const SLACK: i32 = 2;
    hl < al - SLACK || ht < at - SLACK || hr > ar + SLACK || hb > ab + SLACK
}

fn minimize_restore(rig: &mut Rig) -> io::Result<()> {
    let first = rig.click_page("minimize-restore")?;
    let app = rig.app;
    let host = Cell::new(first);
    let strays = Cell::new(0u32);
    let sample = || {
        if host_strays(app, host.get()) {
            strays.set(strays.get() + 1);
        }
    };
    win::minimize(app);
    let iconic = win::within(REACT + REACT, || {
        sample();
        win::is_iconic(app)
    });
    check("minimize-restore: the app minimizes", iconic);
    win::within(Duration::from_secs(1), || {
        sample();
        false
    });
    println!("INFO minimize-restore: the foreground after the minimize is {}", win::describe(win::foreground()));
    if !win::restore_and_activate(app)? {
        skip("minimize-restore: could not restore and activate the app");
        return Ok(());
    }
    let restored_at = Instant::now();
    let up = win::within(REACT + REACT, || {
        sample();
        !win::is_iconic(app)
    });
    check("minimize-restore: the app restores", up);
    // The host may be another window by now: sample the current one.
    host.set(rig.native()?.hwnd);
    let left = REACT.saturating_sub(restored_at.elapsed());
    let back = win::within(left, || {
        sample();
        win::is_foreground(host.get())
    });
    check("minimize-restore: the host has the foreground within 2 s of the restore", back);
    check_eq("minimize-restore: no host rect strayed outside the pane", 0, strays.get());
    let mark = rig.log.len();
    rig.type_text("z")?;
    check("minimize-restore: a typed character reaches the page", win::within(REACT, || rig.log.saw(mark, "D KeyZ")));
    check("minimize-restore: with no click", !rig.log.saw(mark, "M"));
    Ok(())
}

fn ctrl_l_type(rig: &mut Rig) -> io::Result<()> {
    rig.click_page("ctrl-l-type")?;
    let mark = rig.log.len();
    // The characters go out once the hand-over to the app is complete (foreground, keyboard owner, egui focus), so
    // "not in the page" asserts that the hand-over finishes before any key is sent.
    rig.chord('l')?;
    let ready = rig.ready_to_type_in_app("ctrl-l-type").inspect_err(|_| {
        println!("INFO ctrl-l-type: page log {:?}", rig.log.since(mark));
    })?;
    let before = win::keyboard_report();
    rig.type_text("xy")?;
    let text = rig.text_until("address_bar_text", REACT + REACT, |t| t.ends_with("xy"))?;
    if !check(
        &format!("ctrl-l-type: the characters land in the address bar (address_bar_text {text:?})"),
        text.ends_with("xy"),
    ) {
        println!("INFO ctrl-l-type: before typing, {before}; app modifiers {}", ready.0["modifiers"]);
        println!("INFO ctrl-l-type: after, {}; page log {:?}", win::keyboard_report(), rig.log.since(mark));
    }
    check("ctrl-l-type: and not in the page", !rig.log.saw(mark, "D KeyX") && !rig.log.saw(mark, "D KeyY"));
    Ok(())
}

/// The process that owns the lifted host window, as a snapshot saw it.
fn host_process(host: u64) -> io::Result<procs::Proc> {
    let pid = win::pid_of(host).ok_or_else(|| io::Error::other("the host window has no process"))?;
    procs::snapshot().into_iter().find(|p| p.pid == pid).ok_or_else(|| io::Error::other("the host process is gone"))
}

fn kill_host(rig: &mut Rig) -> io::Result<()> {
    let host = rig.click_page("kill-host")?;
    procs::terminate(&host_process(host)?);
    rig.host = 0;
    let s = rig.wait_state(Duration::from_secs(10), |s| !s.native()["lifted"].as_bool().unwrap_or(true))?;
    check("kill-host: the page is no longer lifted", !Native::of(&s)?.lifted);
    check("kill-host: the host window is gone", win::within(REACT + REACT, || !win::is_window(host)));
    check("kill-host: the foreground is the app's", win::within(REACT + REACT, || win::is_foreground(rig.app)));
    rig.chord('l')?;
    rig.ready_to_type_in_app("kill-host")?;
    rig.type_text("x")?;
    let text = rig.text_until("address_bar_text", REACT + REACT, |t| t.ends_with('x'))?;
    check(
        &format!("kill-host: Ctrl+L and a typed character reach the address bar (address_bar_text {text:?})"),
        text.ends_with('x'),
    );
    Ok(())
}

fn suspend_minimize(rig: &mut Rig) -> io::Result<()> {
    let host = rig.click_page("suspend-minimize")?;
    let frozen = host_process(host)?;
    let pid = frozen.pid;
    procs::suspend(&frozen);
    let app = rig.app;
    win::minimize(app);
    let worst = Duration::from_secs(UNRESPONSIVE_AFTER_SECS) + Duration::from_millis(1500);
    let began = Instant::now();
    let iconic = win::within(worst, || win::is_iconic(app));
    check(&format!("suspend-minimize: the app is minimized within {worst:?} ({:?})", began.elapsed()), iconic);
    println!("INFO suspend-minimize: the foreground after the minimize is {}", win::describe(win::foreground()));
    let gone = win::within(REACT + REACT, || procs::creation_time(pid) != Some(frozen.created));
    check("suspend-minimize: the frozen host is gone", gone);
    if !win::restore_and_activate(app)? {
        skip("suspend-minimize: could not restore and activate the app");
        return Ok(());
    }
    let (mut toast, mut stale, mut fresh) = (false, false, None);
    let deadline = Instant::now() + Duration::from_secs(15);
    while fresh.is_none() && Instant::now() < deadline {
        let s = rig.state()?;
        toast |= s.toast().is_some_and(|t| t.contains("Tab crashed, restarted"));
        let now = Native::of(&s)?;
        match (now.lifted, now.hwnd == host) {
            (true, true) => stale = true,
            (true, false) => fresh = Some(now.hwnd),
            _ => {}
        }
    }
    check("suspend-minimize: not lifted until the restarted host's first frame", !stale && fresh.is_some());
    let new_pid = fresh.and_then(win::pid_of);
    check("suspend-minimize: the restarted host is a new process", new_pid.is_some_and(|p| p != pid));
    check("suspend-minimize: the restart was announced by a toast", toast);
    Ok(())
}

pub(crate) fn native(ctx: &mut Ctx) -> io::Result<()> {
    win::per_monitor_aware()?;
    let (exe, work) = (ctx.exe.as_path(), ctx.work.as_path());
    let cases = std::env::var("CASES").unwrap_or_else(|_| CASES.into());
    for case in cases.split_whitespace() {
        let _t = Section::start(&format!("native-{case}"));
        guarded(case, || {
            let body: fn(&mut Rig) -> io::Result<()> = match case {
                "page-click" => page_click,
                "ctrl-k" => ctrl_k,
                "minimize-restore" => minimize_restore,
                "ctrl-l-type" => ctrl_l_type,
                "kill-host" => kill_host,
                "suspend-minimize" => suspend_minimize,
                "drag" => frame_cases::drag,
                "edge-resize" => frame_cases::edge_resize,
                "switch-away" => frame_cases::switch_away,
                "panes" => panes::panes,
                "gap-drag" => panes::gap_drag,
                other => return Err(io::Error::other(format!("unknown case {other}"))),
            };
            let Some(mut rig) = Rig::start(exe, work, case)? else { return Ok(()) };
            let result = body(&mut rig);
            rig.finish(case);
            result
        });
    }
    Ok(())
}
