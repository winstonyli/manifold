//! `gate native`: native hosting (spec 2026-11-22-native-hosting) on the real desktop. The app runs as a real window
//! (`Instance::launch_visible`) with one WebView2 tab, which lifts over the page pane as an owned top-level window
//! (`native_host`); the gate drives it with real input (`SendInput`) and reads the foreground, the host's rect and
//! its clip region from Windows, and the app's side from `EXPORTSTATE`'s `native` key. The page logs its key and
//! mouse events to a local server, so "the page saw it" is a line there. Cases (`CASES="ctrl-k ..."` for some):
//!
//! - `page-click`: a click on the page gives the host the foreground and the page logs it.
//! - `ctrl-k`: the palette's popup rects lie in holes of the host's real region, the foreground is the app's and typed
//!   characters land in the palette; a Ctrl held through a second Ctrl+K's hand-back reaches the page as a key-up, not
//!   as a Ctrl on the next click, and not on the app's next keystroke.
//! - `minimize-restore`: no host rect strays outside the pane; after the restore the host has the foreground again and
//!   a typed character reaches the page.
//! - `ctrl-l-type`: Ctrl+L and at once typed characters land in the address bar, not the page.
//! - `kill-host`: a killed host is unlifted, its window gone, the app has the foreground and the address bar works.
//! - `suspend-minimize`: a frozen host cannot hold the app's minimize longer than the watchdog (spec §1), and the tab
//!   is restarted behind a toast.
//!
//! WARNING: takes the OS foreground and types and clicks for real, a minute or two. It runs on the user's desktop
//! (`on_input_desktop`; the gate's own has no foreground and refuses input), is not in `gate all`, and runs on request:
//! don't touch the keyboard or mouse meanwhile. It uses WebView2 whatever `VIEWS` says.

use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::check::{check, check_eq, skip, Section};
use crate::http::{response, Server};
use crate::instance::Instance;
use crate::native_win::{self as win, CTRL};
use crate::probes::{guarded, quit, seed, tab_node};
use crate::procs;
use crate::state::State;
use crate::windows_main::Ctx;

/// The watchdog's silence limit in seconds, a copy of `process_manager::view_io::UNRESPONSIVE_AFTER` (the gate cannot
/// import the app); `limits::the_gate_unresponsive_after_is_the_apps` keeps the two equal.
pub(crate) const UNRESPONSIVE_AFTER_SECS: u64 = 2;

const CASES: &str = "page-click ctrl-k minimize-restore ctrl-l-type kill-host suspend-minimize";
/// How long a reaction to input may take (the hand-over's own waits are a fraction of it).
const REACT: Duration = Duration::from_secs(2);

/// A page that reports every key and mouse press to `/e` as `D|U <code> c<ctrl>` or `M c<ctrl>`; the one text area
/// holds the focus so typed characters have somewhere to go.
const PAGE: &str = "<!doctype html><title>native</title><body style=\"margin:0\">\
    <textarea id=t autofocus style=\"width:100%;height:100vh\"></textarea><script>\n\
    const L = (l) => fetch('/e?l=' + encodeURIComponent(l)).catch(() => {});\n\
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

/// `EXPORTSTATE`'s `native` key.
struct Native {
    lifted: bool,
    hwnd: u64,
    origin_px: [i32; 2],
    ppp: f64,
    app: u64,
}

impl Native {
    fn of(s: &State) -> Native {
        let n = s.native();
        let origin = |i: usize| n["origin_px"][i].as_i64().unwrap_or(0) as i32;
        Native {
            lifted: n["lifted"].as_bool().unwrap_or(false),
            hwnd: n["hwnd"].as_u64().unwrap_or(0),
            origin_px: [origin(0), origin(1)],
            ppp: n["ppp"].as_f64().unwrap_or(1.0),
            app: n["app_hwnd"].as_u64().unwrap_or(0),
        }
    }
}

/// One visible app with a lifted page, and the page's log.
struct Rig {
    inst: Instance,
    log: PageLog,
    exports: u32,
}

impl Rig {
    /// Launches the app on a fresh profile with the page open and lifted, and gives the app the foreground. `None`
    /// (after a skip) when Windows refuses the foreground.
    fn start(exe: &Path, work: &Path, case: &str) -> io::Result<Option<Rig>> {
        let log = PageLog::start()?;
        let profile = work.join(format!("appdata-{case}"));
        seed(exe, &profile, "webview2", &[tab_node(Some(&log.server.base()), "webview2")])?;
        let inst = Instance::launch_visible(exe, &profile, work, &format!("native-{case}.log"))?;
        let mut rig = Rig { inst, log, exports: 0 };
        let log = &rig.log;
        rig.inst.step(&["WAITTABS", "GRAPHDOWN", "GRAPHOPEN"], "the page to load", || log.saw(0, "load"))?;
        let lifted = rig.inst.export_until("lifted", |s| Native::of(s).lifted && Native::of(s).app != 0)?;
        if !check(&format!("{case}: the page is lifted"), Native::of(&lifted).lifted) {
            return Err(io::Error::other("the page never lifted"));
        }
        if !win::take_foreground(Native::of(&lifted).app) {
            skip(&format!("{case}: could not give the app the foreground"));
            quit(&mut rig.inst, case);
            return Ok(None);
        }
        Ok(Some(rig))
    }

    fn state(&mut self) -> io::Result<State> {
        self.exports += 1;
        self.inst.export_state(&format!("n{}", self.exports))
    }

    fn native(&mut self) -> io::Result<Native> {
        self.state().map(|s| Native::of(&s))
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

    /// The address bar's (and palette's) text once it satisfies `want`, or what it held at `limit`.
    fn text_until(&mut self, limit: Duration, want: impl Fn(&str) -> bool) -> io::Result<String> {
        let text = |s: &State| s.0["address_bar_text"].as_str().unwrap_or("").to_owned();
        self.wait_state(limit, |s| want(&text(s))).map(|s| text(&s))
    }

    /// Clicks the middle of the host window, and returns the host's handle once it has the foreground.
    fn click_page(&mut self, case: &str) -> io::Result<u64> {
        let n = self.native()?;
        win::click_window_centre(n.hwnd).ok_or_else(|| io::Error::other("the host window has no rect"))?;
        check(
            &format!("{case}: the click gave the host the foreground"),
            win::within(REACT, || win::foreground() == n.hwnd),
        );
        Ok(n.hwnd)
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

fn ctrl_k(rig: &mut Rig) -> io::Result<()> {
    let host = rig.click_page("ctrl-k")?;
    let mark = rig.log.len();
    win::ctrl_chord('k');
    let s = rig.wait_state(REACT, |s| !s.popup_rects().is_empty())?;
    let n = Native::of(&s);
    check("ctrl-k: the page stays lifted", n.lifted);
    let rects = s.popup_rects();
    check("ctrl-k: the palette is a popup", !rects.is_empty());
    for rect in rects {
        let px = win::popup_in_host_px(rect, n.ppp, n.origin_px);
        let covered = win::rect_in_window_region(host, px);
        check(&format!("ctrl-k: popup {px:?} lies in a hole of the host's region"), covered == Some(false));
    }
    check("ctrl-k: the foreground is the app's", win::within(REACT, || win::foreground() == n.app));
    win::type_text("abc");
    let typed = rig.text_until(REACT, |t| t == "abc")?;
    check_eq("ctrl-k: typed characters land in the palette", "abc".to_owned(), typed);
    check("ctrl-k: and none reaches the page", !rig.log.saw(mark, "D KeyA") && !rig.log.saw(mark, "D KeyB"));

    // The second Ctrl+K closes the palette and hands the keyboard back with Ctrl still held.
    let held = rig.log.len();
    win::key_down(CTRL);
    win::tap_char('k');
    win::within(REACT, || win::foreground() == host);
    win::key_up(CTRL);
    check("ctrl-k: the page logs Ctrl's key-up", win::within(REACT, || rig.log.saw(held, "U ControlLeft")));
    win::click_window_centre(host);
    check("ctrl-k: the click after it reaches the page", win::within(REACT, || rig.log.saw(held, "M c")));
    check("ctrl-k: and carries no Ctrl", !rig.log.saw(held, "M c1"));
    check("ctrl-k: the app takes the foreground", win::take_foreground(n.app));
    rig.inst.send("FOCUSADDRESS")?;
    win::tap_char('q');
    let after = rig.text_until(REACT, |t| t.ends_with('q'))?;
    check("ctrl-k: the next app keystroke has no Ctrl", after.ends_with('q'));
    Ok(())
}

/// Whether the host window shows somewhere other than the app's client area (a parked or hidden one shows nowhere).
fn host_strays(app: u64, host: u64) -> bool {
    if win::is_iconic(app) || !win::is_visible(host) {
        return false;
    }
    let (Some([hl, ht, hr, hb]), Some([al, at, ar, ab])) = (win::window_rect(host), win::client_rect_on_screen(app))
    else {
        return false;
    };
    const SLACK: i32 = 2;
    hl > win::PARKED_BELOW && (hl < al - SLACK || ht < at - SLACK || hr > ar + SLACK || hb > ab + SLACK)
}

fn minimize_restore(rig: &mut Rig) -> io::Result<()> {
    let host = rig.click_page("minimize-restore")?;
    let app = rig.native()?.app;
    let strays = std::cell::Cell::new(0u32);
    let sample = || {
        if host_strays(app, host) {
            strays.set(strays.get() + 1);
        }
    };
    win::minimize(app);
    check(
        "minimize-restore: the app minimizes",
        win::within(REACT + REACT, || {
            sample();
            win::is_iconic(app)
        }),
    );
    win::within(Duration::from_secs(1), || {
        sample();
        false
    });
    win::restore(app);
    win::within(REACT + REACT, || {
        sample();
        !win::is_iconic(app)
    });
    let host = rig.native()?.hwnd;
    let back = win::within(REACT, || {
        sample();
        win::foreground() == host
    });
    check("minimize-restore: the host has the foreground again", back);
    check_eq("minimize-restore: no host rect strayed outside the pane", 0, strays.get());
    let mark = rig.log.len();
    win::tap_char('z');
    check("minimize-restore: a typed character reaches the page", win::within(REACT, || rig.log.saw(mark, "D KeyZ")));
    check("minimize-restore: with no click", !rig.log.saw(mark, "M"));
    Ok(())
}

fn ctrl_l_type(rig: &mut Rig) -> io::Result<()> {
    rig.click_page("ctrl-l-type")?;
    let mark = rig.log.len();
    // No wait between the chord and the characters: the pending focus request keeps the keyboard with the app.
    win::ctrl_chord('l');
    win::type_text("xy");
    let text = rig.text_until(REACT + REACT, |t| t.ends_with("xy"))?;
    check("ctrl-l-type: the characters land in the address bar", text.ends_with("xy"));
    check("ctrl-l-type: and not in the page", !rig.log.saw(mark, "D KeyX") && !rig.log.saw(mark, "D KeyY"));
    Ok(())
}

fn kill_host(rig: &mut Rig) -> io::Result<()> {
    let host = rig.click_page("kill-host")?;
    let n = rig.native()?;
    let pid = win::pid_of(host).ok_or_else(|| io::Error::other("the host window has no process"))?;
    win::kill(pid);
    let s = rig.wait_state(Duration::from_secs(10), |s| !Native::of(s).lifted)?;
    check("kill-host: the page is no longer lifted", !Native::of(&s).lifted);
    check("kill-host: the host window is gone", win::within(REACT + REACT, || !win::is_window(host)));
    check("kill-host: the foreground is the app's", win::within(REACT + REACT, || win::foreground() == n.app));
    win::ctrl_chord('l');
    win::type_text("x");
    let text = rig.text_until(REACT + REACT, |t| t.ends_with('x'))?;
    check("kill-host: Ctrl+L and a typed character reach the address bar", text.ends_with('x'));
    Ok(())
}

fn suspend_minimize(rig: &mut Rig) -> io::Result<()> {
    let host = rig.click_page("suspend-minimize")?;
    let n = rig.native()?;
    let pid = win::pid_of(host).ok_or_else(|| io::Error::other("the host window has no process"))?;
    let frozen =
        procs::snapshot().into_iter().find(|p| p.pid == pid).ok_or_else(|| io::Error::other("host not found"))?;
    procs::suspend(&frozen);
    win::minimize(n.app);
    let worst = Duration::from_secs(UNRESPONSIVE_AFTER_SECS) + Duration::from_millis(1500);
    let began = Instant::now();
    let iconic = win::within(worst, || win::is_iconic(n.app));
    check(&format!("suspend-minimize: the app is minimized within {worst:?} ({:?})", began.elapsed()), iconic);
    let gone = win::within(REACT + REACT, || procs::creation_time(pid) != Some(frozen.created));
    check("suspend-minimize: the frozen host is gone", gone);
    win::restore(n.app);
    let (mut toast, mut stale, mut fresh) = (false, false, None);
    let deadline = Instant::now() + Duration::from_secs(60);
    while fresh.is_none() && Instant::now() < deadline {
        let s = rig.state()?;
        toast |= s.toast().is_some_and(|t| t.contains("Tab crashed, restarted"));
        let now = Native::of(&s);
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
    win::per_monitor_aware();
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
