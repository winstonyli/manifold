//! `gate jar` (was scripts/jar-probe.sh and scripts/cookie_server.py): an end-to-end probe of the cookie jar. A
//! WebView2 tab logs in, the 30 s pull writes the jar file, and a fresh run's CEF tab, then WebView2 tab, must be
//! authenticated on their first request. The host is a name (`jar.localhost`, which Chromium resolves to loopback;
//! `JAR_PROBE_HOST=127.0.0.1` uses an IP instead), not an IP, so a host-only cookie can be told apart from a domain
//! cookie: after the CEF round trip the jar's sid must still be host-only (no dotted copy).
//!
//! `RUNS` (space separated; default all) picks from the list below, and `SKIP_RUNS` drops from what `RUNS` picked
//! (`gate all` skips `cef`, so its `jar` step needs no CEF host: a run that needs CEF goes in `SKIP_RUNS` there, and a
//! run added here joins it unasked). `VIEWS` (default `webview2`; the first word) picks the engine of the runs marked
//! "engine" below: the `jar` step pins it to `webview2`, `jar-cef` to `cef`.
//!
//! - `login` `fresh` `cef` `webview2`: the login run and the three that follow it (they share state, so a subset of
//!   them is not meaningful, except that `cef` can be left out)
//! - `twotab` (engine): two tabs on the default jar share its generation's folder, so share a login: tab A logs in, tab
//!   B asks `/whoami?b`, A (the folder's first host) closes, and B asks `/whoami?b2`; both must be signed in. On CEF
//!   the two tabs also share one process, and a second run kills it with both open: both tabs crash, restart into one
//!   new process and read a session cookie (`/login?session`) through the seed; ending one tab then leaves the other
//!   live.
//! - `reuse`, `ten`: on an ephemeral jar, WebView2 hosts take turns with a pool of InPrivate profile names
//!   (manifold_0..7). `reuse`: a tab closed and replaced while another keeps the browser alive (the replacement may
//!   reuse its slot); the reused profile must start empty. `ten`: ten tabs opened and closed in turn; WebView2's Local
//!   State must gain no profile names outside the pool.
//! - `perjar`: per-tab jars (spec 2026-10-03-per-tab-jars-design.md): two tabs on the named jars Alice and Bob sign in
//!   as two probe users, and each login must land in its own jar's file with the default jar untouched
//! - `jarswitch`: restarts on perjar's profile (so it needs `perjar` first), moves Alice's tab to Bob with SETJAR and
//!   SWITCHJARNOW, and its next request must be Bob's
//! - `switchnow`: (then `switchclear` on its profile) the replacing host of Switch Jar Now and Clear Site Data must not
//!   start with the old jar's sign-ins (it opens another jar's folder, or the cleared jar's new generation), and no
//!   pull may write them into a jar.
//! - `reopen` (`profiles.rs`, engine): a tab's site data (a cookie, `localStorage`) survives closing and reopening it,
//!   alone and beside a sibling on the same jar; `ROUNDS` (default 1) repeats the single-tab round.
//! - `restore` (`profiles.rs`, engine): the jar's folder is deleted between two runs, and the restored tab must still
//!   be signed in (seeded from the jar file alone); two tabs opened back to back then join it, signed in, as joiners.
//! - `synced` (`profiles.rs`): a first host replaces its folder's cookies with the jar's only after a clean end left
//!   the folder marked in sync; after a kill it merges, so a login the jar file lacks survives.
//! - `sleepls` (`profiles.rs`, engine): a tab's `localStorage` and `sessionStorage` survive a sleep and wake (on CEF
//!   the sleep ends the folder's only process, so it also checks that the host's exit flushes `localStorage` to the
//!   folder; `sessionStorage` rides the wake's seed).
//! - `swapls` (`profiles.rs`, WebView2 and CEF whatever `VIEWS` says, so it needs a CEF host): a tab's storage rides
//!   each engine swap through the jar's seed, and only into the first document, of its own origin (plan D4, D5).
//! - `renew` (`profiles.rs`, engine): a hidden iframe on a second local site renews with the first site's
//!   `SameSite=None` session cookie.
//! - `clear` (`profiles.rs`, engine): Clear Site Data with a tab just closed signs the jar's other tab out and empties
//!   its `localStorage` and `sessionStorage` when it switches, drops the sid from the jar file, and removes the old
//!   generation's folder.
//! - `privatetwo` (`profiles.rs`): two InPrivate tabs share the app's InPrivate folder's browser; once the first host
//!   has closed and exited, the second must not crash and must still load.
//! - `second` (`profiles.rs`): a second app on the same profile runs throwaway: the notice, InPrivate hosts, and the
//!   `site-data` folders untouched.
//! - `respawn50` (`profiles.rs`, explicit only: `gate all` skips it): fifty restarts of one tab on a persistent folder,
//!   with sleeps, each landing live, and no ended host's frame file left after quit.
//! - `memory` (`profiles.rs`, explicit only): the app tree's settled memory with three jars of one tab each against one
//!   jar of three tabs; writes `headline.txt` in `RUN_DIR`.
//!
//! The cookie server prints and logs probe usernames and counts only, never cookie values. Uses a throwaway profile
//! (never the real one). Build first (`cargo build`); this runs the existing target/debug exes, the app at below-normal
//! priority.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use manifold_hosts::CEF_RUNTIME_DIR;
use serde_json::{json, Value};

use crate::check::{check, check_eq, check_is, note_failure, Section};
use crate::http::{self, response};
use crate::instance::{poll, seed_settings, wait_file, Instance};
use crate::probes::{self, default_jar_id, default_jar_node, guarded, import_session};
use crate::procs;
use crate::sleep::kill_hosts;
use crate::state::{JAR, TAB};
use crate::suggest::{query_param, url_query};
use crate::windows_main::Ctx;

mod profiles;
mod support;
use support::*;

/// How long QUIT and an export may wait behind the commands still queued in the app (a `SLEEP 30`).
const RUN_TIMEOUT: Duration = Duration::from_secs(300);
/// How long the app's 30 s pull may take to write a jar file, with room for a loaded machine.
const PULL_TIMEOUT: Duration = Duration::from_secs(120);

struct Probe {
    exe: PathBuf,
    work: PathBuf,
    profile: PathBuf,
    base: String,
    host: String,
    log: Log,
    runs: Vec<String>,
    skip: Vec<String>,
}

impl Probe {
    fn wanted(&self, run: &str) -> bool {
        (self.runs.is_empty() || self.runs.iter().any(|r| r == run)) && !self.skip.iter().any(|r| r == run)
    }

    fn seen(&self) -> usize {
        self.log.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// The requests after the first `n0`.
    fn since(&self, n0: usize) -> Vec<Req> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner).iter().skip(n0).cloned().collect()
    }

    fn jars_dir(&self) -> PathBuf {
        self.profile.join("jars")
    }

    fn rm_jars(&self) {
        let _ = fs::remove_dir_all(self.jars_dir());
    }

    /// The requests the probe server has seen for `path` (the request target, query included).
    fn hits(&self, path: &str) -> usize {
        self.log.lock().unwrap_or_else(PoisonError::into_inner).iter().filter(|r| r.path == path).count()
    }

    /// One headless app run on the profile's session as it stands: `drive` talks to the live app, then QUIT. Returns
    /// the hosts' `jar:` log lines, printed as it goes, and what `drive` returned.
    fn start<T>(
        &self,
        name: &str,
        drive: impl FnOnce(&mut Instance) -> io::Result<T>,
    ) -> io::Result<(Vec<(usize, String)>, T)> {
        let mark = SystemTime::now();
        let mut inst = Instance::launch(&self.exe, &self.profile, &self.work, &format!("log-{name}.log"))?;
        println!("    app pid {}, log {}", inst.pid(), inst.log.display());
        let out = drive(&mut inst)?;
        inst.quit(RUN_TIMEOUT)?;
        let lines = host_jar_lines(mark);
        lines.iter().for_each(|(n, l)| println!("    {n:>5} {l}"));
        Ok((lines, out))
    }

    /// Sends `cmds`, waits for the probe server to see one more request for `path`, then for the app to be idle (typed
    /// input landed, the focused tab loaded: its response and cookies are in).
    fn step(&self, inst: &mut Instance, cmds: &[&str], path: &str) -> io::Result<()> {
        let before = self.hits(path);
        inst.step(cmds, &format!("a request for {path}"), || self.hits(path) > before)
    }

    /// Types `path` (on the probe host) into the focused tab's address bar and goes there.
    fn navigate(&self, inst: &mut Instance, path: &str) -> io::Result<()> {
        let typed = format!("ADDRESSBAR {}{path}", self.base);
        self.step(inst, &[&typed, "WAITIDLE", "ENTER"], path)
    }

    /// One headless app run with a single tab, opened and loaded before `then` (which gets the Default jar's file)
    /// runs.
    fn run(
        &self,
        name: &str,
        engine: &str,
        path: &str,
        then: impl FnOnce(&mut Instance, &Path) -> io::Result<()>,
    ) -> io::Result<Vec<(usize, String)>> {
        self.run_on(name, engine, path, false, then)
    }

    /// `run`, with every jar ephemeral when asked, so every host gets an InPrivate profile instead of a jar's
    /// persistent folder: the first tab on its own jar "Keeper", the tabs NEWTAB opens on the Default (they take
    /// their group's jar, not the opener's), which a run can then clear without touching the first tab.
    fn run_on(
        &self,
        name: &str,
        engine: &str,
        path: &str,
        ephemeral: bool,
        then: impl FnOnce(&mut Instance, &Path) -> io::Result<()>,
    ) -> io::Result<Vec<(usize, String)>> {
        let tab = json!({"id": "t", "type": TAB, "url": format!("{}{path}", self.base), "view_kind": engine, "pos": [0.0, 0.0]});
        if ephemeral {
            let (mut jar, mut keeper, mut tab) = (default_jar_node(), Self::jar_node("jk", "Keeper"), tab);
            jar["ephemeral"] = true.into();
            keeper["ephemeral"] = true.into();
            tab["jar"] = "jk".into();
            self.import(&[jar, keeper, tab])?;
        } else {
            self.import(&[default_jar_node(), tab])?;
        }
        let jar = self.default_jar()?;
        println!("--- run {name} ({engine} {path})");
        let (lines, ()) = self.start(name, |inst| {
            self.step(inst, &["WAITTABS", "GRAPHRIGHT", "GRAPHOPEN"], path)?;
            then(inst, &jar)
        })?;
        Ok(lines)
    }

    fn export_session(&self, inst: &mut Instance, name: &str) -> io::Result<Value> {
        let path = self.work.join(format!("{name}.json"));
        let _ = fs::remove_file(&path);
        inst.send(&format!("EXPORTSESSION {}", path.display()))?;
        wait_file(&path, RUN_TIMEOUT)?;
        serde_json::from_slice(&fs::read(&path)?).map_err(io::Error::other)
    }

    /// Waits for the 30 s pull (the app's own timer) to write a sign-in into each of the jars Alice and Bob, whichever
    /// user it holds (the checks judge that). Returns the session exported to read the jar ids from.
    fn wait_jars(&self, inst: &mut Instance) -> io::Result<Value> {
        let doc = self.export_session(inst, "ids")?;
        poll("the pull to write the jars Alice and Bob", PULL_TIMEOUT, || {
            let line = self.jars_line(&doc);
            !line.contains("=none") && !line.contains("unreadable")
        })?;
        Ok(doc)
    }

    /// Prints the jar's summary and checks it holds one HttpOnly sid, host-only on the probe host.
    fn jar_summary(&self, path: &Path) {
        let cookies = match load_jar(path) {
            Ok(c) => c,
            Err(e) => {
                println!("jar file: missing or unreadable: {e}");
                check("jar lacks one HttpOnly sid", false);
                return;
            }
        };
        let sid: Vec<&Value> = cookies.iter().filter(|c| c["name"] == "sid").collect();
        let hp: Vec<&Value> = cookies.iter().filter(|c| c["name"] == "__Host-hp").collect();
        let domains =
            |v: &[&Value]| v.iter().map(|c| c["domain"].as_str().unwrap_or("?").to_owned()).collect::<Vec<_>>();
        println!(
            "jar file: protected (MJR1); {} cookies; sid present={} sid domains={:?} __Host-hp domains={:?}",
            cookies.len(),
            !sid.is_empty(),
            domains(&sid),
            domains(&hp)
        );
        check("jar holds one HttpOnly sid", sid.len() == 1 && sid[0]["http_only"].as_bool() == Some(true));
        check_is("sid is exactly one host-only cookie on the probe host", vec![self.host.clone()], domains(&sid));
    }

    /// The Default jar's cookie file in this profile: `<id>.json`, the id read from the session (`default_jar_id`).
    fn default_jar(&self) -> io::Result<PathBuf> {
        let id = default_jar_id(&self.exe, &self.profile.join("session.mnf"))?;
        Ok(self.jars_dir().join(format!("{id}.json")))
    }

    /// `import_session` of `nodes`, which must carry the Default card (`default_jar_node`). Each import makes a new
    /// Default id, so the login a run left in the previous Default's file is carried over: if the new Default has no
    /// file yet, the newest `<node id>.json` in the jars dir is copied to it. (A node id's name has a `-`, so an old
    /// `default.json` is never picked, and asides and temp files do not end in `.json`.)
    fn import(&self, nodes: &[Value]) -> io::Result<()> {
        import_session(&self.exe, &self.profile, nodes)?;
        let file = self.default_jar()?;
        if file.exists() {
            return Ok(());
        }
        let newest = fs::read_dir(self.jars_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                name.strip_suffix(".json").is_some_and(|stem| stem.contains('-') && !stem.contains('.'))
            })
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .max();
        if let Some((_, from)) = newest {
            fs::copy(from, file)?;
        }
        Ok(())
    }

    /// login, fresh, cef, webview2: the sign-in reaches the jar file and the next runs start authenticated.
    fn login_runs(&self) -> io::Result<()> {
        // The 30 s pull is the app's own timer: wait until it has put the sign-in in the Default jar's file.
        self.run("login", "webview2", "/login", |_, jar| {
            poll("the pull to write the sign-in", PULL_TIMEOUT, || jar_user(jar) == "default")
        })?;
        self.jar_summary(&self.default_jar()?);
        // Fresh jar: no file, so no sign-in to seed. Each import mints a new Default id, so the tab opens a new
        // generation folder; over an existing one the first host's replace seed would clear its cookies the
        // same way.
        let kept = self.profile.join("jars.kept");
        fs::rename(self.jars_dir(), &kept)?;
        let n0 = self.seen();
        self.run("fresh", "webview2", "/whoami?fresh", |_, _| Ok(()))?;
        let f = self.since(n0).into_iter().find(|r| r.engine == "webview2" && r.path == "/whoami?fresh");
        println!(
            "fresh jar: /whoami?fresh {}",
            f.as_ref().map_or("no request".to_owned(), |r| format!("auth={}", r.auth))
        );
        check_is("a fresh jar started signed out (no cookies carried across runs)", Some(false), f.map(|r| r.auth));
        self.rm_jars();
        fs::rename(&kept, self.jars_dir())?;
        let engines: &[&str] = if self.wanted("cef") { &["cef", "webview2"] } else { &["webview2"] };
        if self.wanted("cef") {
            self.run("cef", "cef", "/whoami", |_, _| Ok(()))?;
            self.jar_summary(&self.default_jar()?);
        }
        self.run("webview2", "webview2", "/whoami", |_, _| Ok(()))?;
        println!("=== requests (engine path auth user cookie-names)");
        for r in self.since(0) {
            println!("{} {} auth={} {} names={}", r.engine, r.path, r.auth, r.user_field(), r.names);
        }
        for &engine in engines {
            let first = self.since(0).into_iter().find(|r| r.engine == engine && r.path == "/whoami");
            println!("{engine}: {}", first.as_ref().map_or("no request".to_owned(), |r| format!("auth={}", r.auth)));
            check_is(&format!("{engine}'s first /whoami was authenticated"), Some(true), first.map(|r| r.auth));
        }
        self.jar_summary(&self.default_jar()?);
        Ok(())
    }

    /// Two tabs on the default jar, from an empty jar file: A logs in, then B (NEWTAB opens the home page in a
    /// second host on the same generation folder, a joiner seeded with no cookies) asks /whoami?b. Nothing pulls in
    /// between (the first 30 s pull ran before A existed), so B is signed in only through the shared folder. Then A,
    /// the folder's first host, closes (NEWTAB leaves focus on A) and B (NEXTTAB from nothing lands on it) asks
    /// /whoami?b2: the browser the two hosts share must outlive its first host.
    fn twotab(&self) -> io::Result<()> {
        let engine = probes::engine();
        self.rm_jars();
        let n0 = self.seen();
        self.run("twotab", &engine, "/login", |inst, _| {
            self.step(inst, &["NEWTAB", "WAITTABS"], "/whoami?b")?;
            inst.send("CLOSETAB")?;
            inst.send("NEXTTAB")?;
            self.navigate(inst, "/whoami?b2")
        })?;
        let log = self.since(n0);
        println!("=== two-tab requests");
        for r in &log {
            println!("{} {} auth={} {} names={}", r.engine, r.path, r.auth, r.user_field(), r.names);
        }
        let (b, b2) = (Self::nth_user(&log, "/whoami?b", 1), Self::nth_user(&log, "/whoami?b2", 1));
        println!("two-tab: B before A closed {b}; after {b2}");
        check_is(
            "tab B shared tab A's login, before and after A closed",
            ("user=default".to_owned(), "user=default".to_owned()),
            (b, b2),
        );
        if engine == "cef" {
            self.twotab_crash()?;
        }
        Ok(())
    }

    /// `twotab`'s CEF crash leg: tab A (on `/whoami?ca`) and tab B (the home page) share one process. Once a pull has
    /// put A's session cookie (`/login?session`: no `Max-Age`, so no disk copy of the root holds it) in the jar file,
    /// the process and its tree are killed. Both tabs must report the crash, restart into one new process, and ask
    /// their pages signed in (the new process's seed carries the cookie); then `ENDVIEW` on one tab must leave the
    /// other live in the same process.
    fn twotab_crash(&self) -> io::Result<()> {
        self.rm_jars();
        let n0 = self.seen();
        let live = format!("{TAB};loaded");
        let mut got = Default::default();
        self.run("twotab-crash", "cef", "/login?session", |inst, jar| {
            let app = inst.pid();
            let hosts = || -> Vec<u32> {
                let mut pids: Vec<u32> = procs::snapshot()
                    .iter()
                    .filter(|p| p.ppid == app && p.name.starts_with("manifold-view-cef"))
                    .map(|p| p.pid)
                    .collect();
                pids.sort_unstable();
                pids
            };
            self.navigate(inst, "/whoami?ca")?;
            self.step(inst, &["NEWTAB", "WAITTABS"], "/whoami?b")?;
            poll("the pull to write the session cookie", PULL_TIMEOUT, || jar_user(jar) == "default")?;
            let before = hosts();
            let tabs = inst.export_state("twotab-crash-pre")?.tabs();
            let (a_hits, b_hits) = (self.hits("/whoami?ca"), self.hits("/whoami?b"));
            kill_hosts(&self.work, app, "cef")?;
            poll("both tabs to restart", RUN_TIMEOUT, || {
                self.hits("/whoami?ca") > a_hits && self.hits("/whoami?b") > b_hits
            })?;
            let after = hosts();
            let crashes = fs::read_to_string(&inst.log)?.matches("view-host crashed").count();
            let [ended, kept] = <[String; 2]>::try_from(tabs).map_err(|t| io::Error::other(format!("tabs: {t:?}")))?;
            inst.send(&format!("ENDVIEW {ended}"))?;
            let s = inst.export_until("twotab-crash-end", |s| s.label(&ended) != live)?;
            let left = (s.label(&ended) != live, s.label(&kept) == live, hosts() == after);
            got = (before, after, crashes, left);
            Ok(())
        })?;
        let (before, after, crashes, left) = got;
        let log = self.since(n0);
        let (a, b) = (Self::nth_user(&log, "/whoami?ca", 2), Self::nth_user(&log, "/whoami?b", 2));
        println!(
            "twotab-crash: processes {before:?} then {after:?}; crashed tabs {crashes}; restarted A {a}, B {b}; \
             after ENDVIEW (ended, other live, same process) {left:?}"
        );
        check_eq("both tabs shared one process", 1, before.len());
        check("the restart made one new process", after.len() == 1 && !before.contains(&after[0]));
        check_eq("both tabs reported the crash", 2, crashes);
        check_is(
            "both restarted tabs read the session cookie",
            ("user=default".to_owned(), "user=default".to_owned()),
            (a, b),
        );
        check_is("ENDVIEW ended one tab only, and the process stayed", (true, true, true), left);
        Ok(())
    }

    /// Slot reuse while the browser lives: tab C (started alone first, so its live browser keeps A's folder busy)
    /// stays open; tab A logs in and closes; tab B then takes the lowest free profile name, A's if its folder could be
    /// deleted. A's last pull carries its login into the Default jar, so the jar is cleared (CLEARJAR) before B opens:
    /// B is then seeded with nothing, and a sign-in can only come from the reused profile. NEWTAB leaves focus on C,
    /// so NEXTTAB (tabs cycle in creation order) moves it to the new tab before ADDRESSBAR and CLOSETAB. A's slot is
    /// freed only after `remove_cache_dir` gives up on its folder, which C's live browser holds: 50 tries, measured
    /// 5.1 to 9.6 s (2026-10-04), so B waits 14 s: the one fixed sleep left here, since nothing outside the app
    /// shows the slot freed.
    fn reuse(&self) -> io::Result<()> {
        self.rm_jars();
        let n0 = self.seen();
        let jar_log = self.run_on("reuse", "webview2", "/whoami?c", true, |inst, _| {
            self.step(inst, &["NEWTAB", "WAITTABS"], "/whoami?b")?;
            inst.send("NEXTTAB")?;
            self.navigate(inst, "/login")?;
            self.navigate(inst, "/whoami?a")?;
            inst.send("CLOSETAB")?;
            inst.send("SLEEP 14")?;
            self.step(inst, &["CLEARJAR default", "NEWTAB", "WAITTABS"], "/whoami?b")
        })?;
        let log = self.since(n0);
        let on =
            |p: &str| log.iter().filter(|r| r.engine == "webview2" && r.path == p).map(|r| r.auth).collect::<Vec<_>>();
        let a = on("/whoami?a").first().copied();
        let r = on("/whoami?b").get(1).copied();
        println!("reuse: tab A after its login: {a:?}; tab B's /whoami?b: {r:?}");
        check_is("tab A logged in, so the reuse check proves something", Some(true), a);
        check_is("tab B carried no cookies (a reused profile was empty)", Some(false), r);
        // A and B must share a profile name (C keeps manifold_0, so both get manifold_1), or B's check proves nothing.
        check(
            "tab B reused tab A's profile name manifold_1",
            jar_log.iter().any(|(n, l)| *n == 2 && l == "jar: InPrivate profile manifold_1"),
        );
        Ok(())
    }

    /// Ten WebView2 tabs opened and closed in turn: Local State may gain no profile names outside the pool.
    fn ten(&self) -> io::Result<()> {
        self.rm_jars();
        let pid = std::cell::Cell::new(0);
        let jar_log = self.run_on("ten", "webview2", "/whoami?c", true, |inst, _| {
            pid.set(inst.pid());
            // Focus is on C at first and on nothing after a close; NEXTTAB from nothing lands on C (the first tab), so
            // later rounds need two to reach the new tab. The 6 s after a close lets the slot be freed (see `reuse`).
            for i in 1..=10 {
                self.step(inst, &["NEWTAB", "WAITTABS"], "/whoami?b")?;
                inst.send("NEXTTAB")?;
                if i != 1 {
                    inst.send("NEXTTAB")?;
                }
                self.navigate(inst, &format!("/whoami?t{i}"))?;
                inst.send("CLOSETAB")?;
                inst.send("SLEEP 6")?;
            }
            Ok(())
        })?;
        // The app's own user-data folder (`process_manager::webview2_user_data`), new this run: every name is added.
        let local_state = self.profile.join("webview2").join(pid.get().to_string()).join("EBWebView/Local State");
        let after = profile_names(&local_state);
        // Without it every check below passes on nothing: a wrong folder would read as no names added.
        check(
            &format!("Local State lists this run's profiles ({})", local_state.display()),
            after.as_ref().is_some_and(|names| !names.is_empty()),
        );
        let after = after.unwrap_or_default();
        let added: Vec<&String> = after.iter().collect();
        let pool =
            after.iter().filter(|n| n.strip_prefix("manifold_").is_some_and(|d| d.len() == 1 && d < "8")).count();
        println!("ten tabs: Local State profile names added this run: {added:?}; pool names present: {pool} of 8");
        let names = jar_log.iter().filter(|(_, l)| l.contains("InPrivate profile")).count();
        let tn = self
            .since(0)
            .iter()
            .filter(|r| {
                r.engine == "webview2"
                    && r.path
                        .strip_prefix("/whoami?t")
                        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
            })
            .count();
        println!("ten tabs: {names} distinct profile names used; {tn} of 10 tabs navigated");
        check_eq("every tab was opened and closed as meant (10 navigated)", 10, tn);
        for p in added {
            check(
                &format!("Local State gained {p} inside the pool"),
                p.strip_prefix("manifold_").is_some_and(|d| d.len() == 1 && d < "8"),
            );
        }
        Ok(())
    }

    fn jar_ids(doc: &Value) -> BTreeMap<String, String> {
        doc["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|n| n["type"] == JAR)
            .filter_map(|n| Some((n["name"].as_str()?.to_owned(), n["id"].as_str()?.to_owned())))
            .collect()
    }

    /// "perjar: alice jar=<..> bob jar=<..> default=<..>" from the exported session and the jar files.
    fn perjar_line(&self, doc: &Value) -> io::Result<String> {
        Ok(format!("perjar: {} default={}", self.jars_line(doc), jar_user(&self.default_jar()?)))
    }

    /// "alice jar=<..> bob jar=<..>": the users the named jars Alice and Bob hold (no app is asked, so this is cheap to
    /// poll).
    fn jars_line(&self, doc: &Value) -> String {
        let ids = Self::jar_ids(doc);
        let user = |name: &str| {
            ids.get(name).map_or("no-jar-node".to_owned(), |id| jar_user(&self.jars_dir().join(format!("{id}.json"))))
        };
        format!("alice jar={} bob jar={}", user("Alice"), user("Bob"))
    }

    fn jar_node(id: &str, name: &str) -> Value {
        json!({"id": id, "type": JAR, "name": name})
    }

    fn jar_tab(&self, id: &str, path: &str, jar: Option<&str>, x: f64) -> Value {
        let mut n = json!({"id": id, "type": TAB, "url": format!("{}{path}", self.base), "view_kind": "webview2", "pos": [x, 0.0]});
        if let Some(j) = jar {
            n["jar"] = j.into();
        }
        n
    }

    /// Per-tab jars: named jars Alice and Bob, a WebView2 tab on each signing in as its own probe user. A 30 s pull
    /// (waited for, not slept) and the quit pull carry each login into its tab's jar file; the default jar must get
    /// none. GRAPHOPEN opens the first tab and NEXTTAB the second, so both are live and both log in.
    fn perjar(&self) -> io::Result<bool> {
        self.rm_jars();
        self.import(&[
            default_jar_node(),
            Self::jar_node("ja", "Alice"),
            Self::jar_node("jb", "Bob"),
            self.jar_tab("a", "/login?u=alice", Some("ja"), 0.0),
            self.jar_tab("b", "/login?u=bob", Some("jb"), 400.0),
        ])?;
        println!("--- run perjar (two WebView2 tabs on jars Alice and Bob)");
        let (_, doc) = self.start("perjar", |inst| {
            for c in ["WAITTABS", "GRAPHRIGHT", "GRAPHOPEN", "NEXTTAB"] {
                inst.send(c)?;
            }
            self.wait_jars(inst)
        })?;
        for r in self.since(0).iter().filter(|r| r.path.starts_with("/login?u=")) {
            println!("    {} {} auth={} {}", r.engine, r.path, r.auth, r.user_field());
        }
        let line = self.perjar_line(&doc)?;
        println!("{line}");
        let ok = line == "perjar: alice jar=alice bob jar=bob default=none"
            || line == "perjar: alice jar=alice bob jar=bob default=none(no file)";
        check("each login landed in its own tab's jar, and none in the default jar", ok);
        Ok(ok)
    }

    /// Jar switch on a live tab: restart on perjar's profile (both tabs restored, each seeded from its own jar), focus
    /// Alice's tab explicitly (the quick switcher, by its url; restored focus is not relied on), ask /whoami?switch,
    /// then SETJAR Bob and SWITCHJARNOW: the host is replaced by one seeded from Bob's jar, so /whoami?switch2 must
    /// be Bob's.
    fn jarswitch(&self) -> io::Result<()> {
        let n0 = self.seen();
        println!("--- run jarswitch (Alice's tab moves to jar Bob)");
        let (_, doc) = self.start("jarswitch", |inst| {
            self.quick_switch(inst, "u=alice", "/login?u=alice")?;
            self.navigate(inst, "/whoami?switch")?;
            // The switched host reloads the page: a second /whoami?switch.
            self.step(inst, &["SETJAR Bob", "SWITCHJARNOW", "WAITTABS"], "/whoami?switch")?;
            self.navigate(inst, "/whoami?switch2")?;
            self.export_session(inst, "s2")
        })?;
        let log = self.since(n0);
        println!("=== jarswitch requests (engine path auth user)");
        log.iter().for_each(|r| println!("    {} {} auth={} {}", r.engine, r.path, r.auth, r.user_field()));
        let users = |p: &str| log.iter().filter(|r| r.path == p).map(Req::user_field).collect::<Vec<_>>();
        let (u1, u2) = (users("/whoami?switch").first().cloned(), users("/whoami?switch2").first().cloned());
        // The switched host reloads /whoami?switch, now as Bob: the tab that asked it as Alice is the one that
        // switched.
        let reload = users("/whoami?switch").get(1).cloned();
        // And the session agrees: Alice's tab (the one not on /login?u=bob) now names jar Bob; Bob's tab still does
        // too.
        let names: BTreeMap<String, String> = Self::jar_ids(&doc).into_iter().map(|(n, i)| (i, n)).collect();
        let tabs: Vec<&Value> = doc["nodes"].as_array().into_iter().flatten().filter(|n| n["type"] == TAB).collect();
        let jar_of = |bob: bool| {
            let v: Vec<String> = tabs
                .iter()
                .filter(|n| n["url"].as_str().unwrap_or("").contains("u=bob") == bob)
                .map(|n| n["jar"].as_str().and_then(|j| names.get(j)).cloned().unwrap_or_else(|| "Default".to_owned()))
                .collect();
            if v.is_empty() {
                "no-tab".to_owned()
            } else {
                v.join(",")
            }
        };
        let jars = format!("alice-tab jar={} bob-tab jar={}", jar_of(false), jar_of(true));
        println!("jarswitch: reload after the switch: {reload:?}; session: {jars}");
        check_is("the switched tab's reload was Bob's", Some("user=bob".to_owned()), reload);
        check_eq("Alice's tab names jar Bob in the session", "alice-tab jar=Bob bob-tab jar=Bob".to_owned(), jars);
        check_is("whoami went alice -> bob", (Some("user=alice".to_owned()), Some("user=bob".to_owned())), (u1, u2));
        Ok(())
    }

    /// The user on the n-th (1-based) request for `path` in `log`, "no request" if there is none.
    fn nth_user(log: &[Req], path: &str, n: usize) -> String {
        log.iter().filter(|r| r.path == path).nth(n - 1).map_or("no request".to_owned(), Req::user_field)
    }

    /// Focuses (opening it if need be) the tab whose card matches `text` in the quick switcher; its page then loads and
    /// asks the probe server for `path`.
    fn quick_switch(&self, inst: &mut Instance, text: &str, path: &str) -> io::Result<()> {
        let typed = format!("QUICKSWITCHTEXT {text}");
        self.step(inst, &["WAITTABS", "QUICKSWITCHOPEN", &typed, "QUICKSWITCHENTER", "WAITTABS"], path)
    }

    /// Switch Jar Now and Clear Site Data on a live WebView2 tab: the replacing host must not start with the old jar's
    /// sign-ins (each jar generation has its own folder, so no keeper tab is needed), and no pull may write them into a
    /// jar. switchnow: a tab on jar Alice signs in as alice and moves to the
    /// empty jar Bob with SWITCHJARNOW; its reload (at once) and its next /whoami must be signed out. It then signs in
    /// as bob and stays past a 30 s pull. switchclear restarts on that profile (the tab seeded from Bob's jar, so
    /// signed in as bob), clears Bob (CLEARJAR) and switches now: its reload and next /whoami must be signed out,
    /// and after another pull and the quit pull Bob's jar must hold no sid, Alice's still hers.
    fn switchnow(&self) -> io::Result<()> {
        self.rm_jars();
        self.import(&[
            default_jar_node(),
            Self::jar_node("ja", "Alice"),
            Self::jar_node("jb", "Bob"),
            self.jar_tab("a", "/login?u=alice", Some("ja"), 0.0),
        ])?;
        let n0 = self.seen();
        println!("--- run switchnow (alice's tab moves to the empty jar Bob)");
        let (_, doc) = self.start("switchnow", |inst| {
            self.quick_switch(inst, "u=alice", "/login?u=alice")?;
            self.navigate(inst, "/whoami?sn1")?;
            // The replacing host reloads the page: a second /whoami?sn1, at once.
            self.step(inst, &["SETJAR Bob", "SWITCHJARNOW", "WAITTABS"], "/whoami?sn1")?;
            self.navigate(inst, "/whoami?sn2")?;
            self.navigate(inst, "/login?u=bob")?;
            self.navigate(inst, "/whoami?sn3")?;
            // A pull after bob's login must have run (it would also have carried any leaked sign-in into a jar).
            self.wait_jars(inst)
        })?;
        let log = self.since(n0);
        let (before, reload, next, bob) = (
            Self::nth_user(&log, "/whoami?sn1", 1),
            Self::nth_user(&log, "/whoami?sn1", 2),
            Self::nth_user(&log, "/whoami?sn2", 1),
            Self::nth_user(&log, "/whoami?sn3", 1),
        );
        let jars = self.perjar_line(&doc)?;
        println!("switchnow: before {before}; reload after the switch {reload}; next {next}; after bob's login {bob}; {jars}");
        check_eq("signed in as alice, so the switch proves something", "user=alice".to_owned(), before);
        check_is(
            "the tab moved to the empty jar Bob had no sign-in (reload, next)",
            ("user=-".to_owned(), "user=-".to_owned()),
            (reload, next),
        );
        check_eq("the tab signed in as bob", "user=bob".to_owned(), bob);
        check(
            "each jar holds only its own user's login",
            jars.starts_with("perjar: alice jar=alice bob jar=bob default=none"),
        );

        let n0 = self.seen();
        println!("--- run switchclear (bob's tab, its jar cleared, switches now)");
        let (_, doc) = self.start("switchclear", |inst| {
            self.quick_switch(inst, "sn3", "/whoami?sn3")?;
            self.navigate(inst, "/whoami?sc1")?;
            self.step(inst, &["CLEARJAR Bob", "SWITCHJARNOW", "WAITTABS"], "/whoami?sc1")?;
            self.navigate(inst, "/whoami?sc2")?;
            // Negative expectation (Bob's jar gets no sid): a real wait, one full pull of the app's 30 s timer.
            inst.send("SLEEP 30")?;
            self.export_session(inst, "sc")
        })?;
        let log = self.since(n0);
        let (before, reload, next) = (
            Self::nth_user(&log, "/whoami?sc1", 1),
            Self::nth_user(&log, "/whoami?sc1", 2),
            Self::nth_user(&log, "/whoami?sc2", 1),
        );
        let jars = self.perjar_line(&doc)?;
        println!("switchclear: before {before}; reload after the clear {reload}; next {next}; {jars}");
        check_eq("signed in as bob, so the clear proves something", "user=bob".to_owned(), before);
        check_is(
            "the tab whose jar was cleared lost its sign-in on the new generation's folder (reload, next)",
            ("user=-".to_owned(), "user=-".to_owned()),
            (reload, next),
        );
        check(
            "Bob's cleared jar got no sign-in back, and Alice's is unchanged",
            jars.starts_with("perjar: alice jar=alice bob jar=none"),
        );
        Ok(())
    }
}

pub(crate) fn jar(ctx: &mut Ctx) -> io::Result<()> {
    let (exe, work) = (ctx.exe.as_path(), ctx.work.as_path());
    let log: Log = Arc::default();
    let server = cookie_server(log.clone()).map_err(|e| io::Error::other(format!("cookie server: {e}")))?;
    let host = std::env::var("JAR_PROBE_HOST").unwrap_or_else(|_| "jar.localhost".into());
    let base = format!("http://{host}:{}", server.port());
    let profile = work.join("appdata");
    let cef = exe.with_file_name(CEF_RUNTIME_DIR).display().to_string().replace('\\', "/");
    // The home page is what NEWTAB opens: tab B of the two-tab run.
    let more = format!(", \"home_page\": \"{base}/whoami?b\", \"cef_directory\": \"{cef}\"");
    seed_settings(&profile, &probes::engine(), &more).map_err(|e| io::Error::other(format!("settings: {e}")))?;
    let words = |name| std::env::var(name).unwrap_or_default().split_whitespace().map(str::to_owned).collect();
    let (runs, skip) = (words("RUNS"), words("SKIP_RUNS"));
    let p = Probe { exe: exe.to_path_buf(), work: work.to_path_buf(), profile, base, host, log, runs, skip };
    let section = |name: &str| Section::start(name);
    if p.wanted("login") || p.wanted("fresh") || p.wanted("cef") || p.wanted("webview2") {
        let _t = section("jar-login");
        guarded("login runs", || p.login_runs());
    }
    if p.wanted("twotab") {
        let _t = section("jar-twotab");
        guarded("twotab", || p.twotab());
    }
    if p.wanted("reuse") {
        let _t = section("jar-reuse");
        guarded("reuse", || p.reuse());
    }
    if p.wanted("ten") {
        let _t = section("jar-ten");
        guarded("ten", || p.ten());
    }
    let mut perjar_ok = false;
    if p.wanted("perjar") {
        let _t = section("jar-perjar");
        guarded("perjar", || {
            perjar_ok = p.perjar()?;
            Ok(())
        });
    }
    if p.wanted("jarswitch") {
        let _t = section("jar-jarswitch");
        if perjar_ok {
            guarded("jarswitch", || p.jarswitch());
        } else {
            println!("FAIL: jarswitch needs a passing perjar run on this profile (RUNS=\"perjar jarswitch\")");
            note_failure();
        }
    }
    if p.wanted("switchnow") {
        let _t = section("jar-switchnow");
        guarded("switchnow", || p.switchnow());
    }
    if p.wanted("reopen") {
        let _t = section("jar-reopen");
        guarded("reopen", || p.reopen());
    }
    type Run = fn(&Probe) -> io::Result<()>;
    let runs: [(&str, Run); 10] = [
        ("privatetwo", Probe::privatetwo),
        ("restore", Probe::restore),
        ("synced", Probe::synced),
        ("sleepls", Probe::sleepls),
        ("renew", Probe::renew),
        ("clear", Probe::clear),
        ("swapls", Probe::swapls),
        ("second", Probe::second),
        ("respawn50", Probe::respawn50),
        ("memory", Probe::memory),
    ];
    for (name, run) in runs.into_iter().filter(|(name, _)| p.wanted(name)) {
        let _t = section(&format!("jar-{name}"));
        guarded(name, || run(&p));
    }
    Ok(())
}
