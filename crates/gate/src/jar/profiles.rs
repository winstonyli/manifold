//! `gate jar` runs on a jar generation's persistent folder (specs 2026-12-04 and 2026-12-06): `reopen`, `restore`,
//! `sleepls`, `renew` and `clear` run on the engine `VIEWS` names (`probes::engine`, WebView2 by default, CEF in
//! `jar-cef`) and look under `site-data/<engine>`; `swapls` moves between both engines; `synced`, `second`,
//! `privatetwo` and the explicit-only `respawn50` and `memory` are WebView2's own (seating is engine-independent). The
//! module doc of `jar.rs` lists what each checks.

use std::time::Instant;

use super::*;
use crate::probes;
use crate::state::State;
use crate::stress::{powershell, MEMORY};

/// The notice a Manifold that could not lock its profile's site data logs and shows (Task 5's toast).
const NOT_SAVED: &str = "Sign-ins are not saved in this window";

impl Probe {
    /// The `/lsr?{key}=` reports (`support::cookie_server`) the probe server has seen.
    fn ls_reports(&self, key: &str) -> Vec<Req> {
        let prefix = format!("/lsr?{key}=");
        self.since(0).into_iter().filter(|r| r.path.starts_with(&prefix)).collect()
    }

    /// The `/ssr?{key}=` reports (`support::SS_PAGE`) the probe server has seen: the `sessionStorage` value, the
    /// `localStorage` value, and whether the report was signed in.
    fn ss_reports(&self, key: &str) -> Vec<(String, String, bool)> {
        let prefix = format!("/ssr?{key}=");
        let parse = |r: Req| {
            let (s, l) = r.path.strip_prefix(&prefix)?.split_once('&')?;
            Some((s.to_owned(), l.split_once('=').map_or("", |(_, v)| v).to_owned(), r.auth))
        };
        self.since(0).into_iter().filter_map(parse).collect()
    }

    /// Sends `cmds` and returns the next `/ss` report of `key` (`ss_reports`).
    fn read_ss(&self, inst: &mut Instance, key: &str, cmds: &[&str]) -> io::Result<(String, String, bool)> {
        let before = self.ss_reports(key).len();
        inst.step(cmds, &format!("an /ss report of {key}"), || self.ss_reports(key).len() > before)?;
        Ok(self.ss_reports(key).pop().unwrap_or_default())
    }

    /// Types `{base}{path}` (an `/ss` page) into the focused tab's address bar, goes there and returns its report.
    fn visit_ss(&self, inst: &mut Instance, base: &str, path: &str, key: &str) -> io::Result<(String, String, bool)> {
        let typed = format!("ADDRESSBAR {base}{path}");
        self.read_ss(inst, key, &[&typed, "WAITIDLE", "ENTER"])
    }

    /// Sends `cmds`, waits for one more `/ls` report of `key` than `before`, and returns the newest: the value, and
    /// whether the report was signed in.
    fn read_ls(&self, inst: &mut Instance, key: &str, before: usize, cmds: &[&str]) -> io::Result<(String, bool)> {
        inst.step(cmds, &format!("a report of {key}"), || self.ls_reports(key).len() > before)?;
        let last = self.ls_reports(key).pop();
        let value = last.as_ref().and_then(|r| r.path.split_once('=').map(|(_, v)| v.to_owned()));
        Ok((value.unwrap_or("no report".into()), last.is_some_and(|r| r.auth)))
    }

    /// The command that opens card `id` by a double-click on its middle, inside the window and below its 36 px top
    /// bar (`shots::aim`), once the card has a rect (a card can come back partly off-screen).
    fn open_card(inst: &mut Instance, id: &str) -> io::Result<String> {
        let s = inst.export_until(&format!("card-{id}"), |s| s.rect(id).is_some())?;
        let r = s.rect(id).ok_or_else(|| io::Error::other(format!("no card {id} to open")))?;
        let [w, h] = s.window().unwrap_or([800.0, 600.0]);
        let (x, y) = ((r[0].max(0.0) + r[2].min(w)) / 2.0, (r[1].max(36.0) + r[3].min(h)) / 2.0);
        Ok(format!("DOUBLECLICK {} {}", x as i64, y as i64))
    }

    /// Reopens the newest closed tab, `id` (REOPENTAB, once Recently Closed lists it: a close reaches the document a
    /// frame later, and a reopen before that finds nothing), and opens it: with `next`, by NEXTTAB from the focused tab
    /// in Tab view; otherwise by a double-click on its card (a reopened card is not focused, and may come back
    /// asleep). Then returns what its `/ls` page reports for `key` (`read_ls`). Reports are counted from before the
    /// reopen, so one from a tab that came back live counts too.
    fn reopen_read(&self, inst: &mut Instance, id: &str, key: &str, next: bool) -> io::Result<(String, bool)> {
        let before = self.ls_reports(key).len();
        let listed =
            |s: &State| s.0["closed"].as_array().is_some_and(|c| c.first().and_then(|f| f.as_str()) == Some(id));
        inst.export_until(&format!("closed-{key}"), listed)?;
        inst.send("REOPENTAB")?;
        inst.send("WAITIDLE")?;
        let open = if next { "NEXTTAB".into() } else { Self::open_card(inst, id)? };
        self.read_ls(inst, key, before, &[&open, "WAITTABS"])
    }

    /// Writes `key=value` into the focused tab's `localStorage`, leaves it on the read-only `/ls?key` (the url its
    /// reopened card loads) and returns the tab's id.
    fn store(&self, inst: &mut Instance, key: &str, value: &str) -> io::Result<String> {
        self.navigate(inst, &format!("/ls?{key}={value}"))?;
        self.navigate(inst, &format!("/ls?{key}"))?;
        Ok(inst.export_state(&format!("stored-{key}"))?.focused_id().to_owned())
    }

    /// `ROUNDS` (default 1) rounds of one tab on the default jar's folder: it stores `k = i`, closes and is
    /// reopened, and its page must read `i` back, signed in since `/login`. Then a sibling round: two tabs on the jar
    /// store `a` and `b`, B closes and then A (the folder's last host, whose browser exit flushes both), and each
    /// reopened page reads its key back.
    pub(super) fn reopen(&self) -> io::Result<()> {
        let rounds: usize = std::env::var("ROUNDS").ok().and_then(|r| r.parse().ok()).unwrap_or(1);
        self.rm_jars();
        let mut got = Vec::new();
        self.run("reopen", &probes::engine(), "/login", |inst, _| {
            for i in 1..=rounds {
                let id = self.store(inst, "k", &i.to_string())?;
                inst.send("CLOSETAB")?;
                got.push((format!("round {i}"), i.to_string(), self.reopen_read(inst, &id, "k", false)?));
            }
            let a = self.store(inst, "a", "1")?;
            self.step(inst, &["NEWTAB", "WAITTABS"], "/whoami?b")?;
            // NEWTAB leaves focus on A; tabs cycle in creation order, so NEXTTAB reaches B.
            inst.send("NEXTTAB")?;
            let b = self.store(inst, "b", "1")?;
            // B (focused) first, then A: NEXTTAB from nothing lands on the one tab left. A is reopened first.
            for c in ["CLOSETAB", "NEXTTAB", "CLOSETAB"] {
                inst.send(c)?;
            }
            got.push(("sibling a".into(), "1".into(), self.reopen_read(inst, &a, "a", false)?));
            // A is open in Tab view: NEXTTAB reaches B, the other tab.
            got.push(("sibling b".into(), "1".into(), self.reopen_read(inst, &b, "b", true)?));
            Ok(())
        })?;
        for (round, want, (read, auth)) in got {
            println!("reopen: {round}: stored {want}, read back {read}, signed in {auth}");
            check_is(&format!("reopen {round}: localStorage and the sign-in survived"), (want, true), (read, auth));
        }
        Ok(())
    }

    /// One WebView2 tab on the default jar's folder restarted fifty times (RESTARTVIEW, waiting for the new host's
    /// request), slept and woken before every tenth: each restart must land live, and after QUIT no frame file of this
    /// app's hosts may be left in the temp folder.
    pub(super) fn respawn50(&self) -> io::Result<()> {
        self.rm_jars();
        self.import(&[default_jar_node(), self.jar_tab("t", "/whoami?r", None, 0.0)])?;
        println!("--- run respawn50 (fifty restarts of one tab on its jar's folder)");
        let live = format!("{TAB};loaded");
        let is_live = |s: &State, id: &str| s.label(id) == live;
        let (_, (pid, landed)) = self.start("respawn50", |inst| {
            inst.send("WAITTABS")?;
            let first = |s: &State| s.cards().first().and_then(|c| c["id"].as_str()).map(str::to_owned);
            let s = inst.export_until("r50-live", |s| first(s).is_some_and(|id| is_live(s, &id)))?;
            let id = first(&s).ok_or_else(|| io::Error::other("respawn50: no tab card"))?;
            let mut landed = 0;
            for i in 1..=50 {
                if i % 10 == 0 {
                    inst.send(&format!("SLEEPNODE {id}"))?;
                    inst.export_until(&format!("r50-asleep{i}"), |s| s.label(&id) == TAB)?;
                    self.step(inst, &["GRAPHOPEN", "WAITTABS"], "/whoami?r")?;
                    inst.send("ESCAPE")?;
                    inst.send("WAITIDLE")?;
                }
                self.step(inst, &[&format!("RESTARTVIEW {id}"), "WAITTABS"], "/whoami?r")?;
                let s = inst.export_until(&format!("r50-{i}"), |s| is_live(s, &id))?;
                if is_live(&s, &id) {
                    landed += 1;
                } else {
                    println!("    restart {i}: card {}", s.label(&id));
                }
            }
            Ok((inst.pid(), landed))
        })?;
        check_eq("every restart landed live", 50, landed);
        let mark = format!("-{pid}-");
        let left: Vec<String> = fs::read_dir(std::env::temp_dir())
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|f| f.starts_with("manifold-frame-") && f.contains(&mark))
            .collect();
        check_is("no ended host's frame file was left after quit", Vec::<String>::new(), left);
        Ok(())
    }

    /// `restore`: a real restart whose only source of the sign-in is the jar file. A tab signs in and is left on
    /// `/whoami?r0`; after QUIT the default jar's folders are deleted, and the app started again on the same profile
    /// restores the tab, which must ask `/whoami?r0` signed in (the first host's seed). Then two NEWTABs sent back to
    /// back must both ask `/whoami?b` signed in, and the app log must show at least two joiner seeds (`jar: seed
    /// Join`). Before quitting the tab stores `sessionStorage.r`, which no engine keeps across a restart: the restored
    /// tab must read it back from the carry its quit left in the jar file (plan D4, w1), and the file must not hold it
    /// in plain text.
    pub(super) fn restore(&self) -> io::Result<()> {
        const SESSION: &str = "rq7v";
        self.rm_jars();
        self.run("restore-login", &probes::engine(), "/login", |inst, _| {
            self.visit_ss(inst, &self.base, &format!("/ss?r={SESSION}&rl"), "r")?;
            self.navigate(inst, "/whoami?r0")
        })?;
        let jar = self.default_jar()?;
        check_eq("the quit wrote the sign-in into the default jar's file", "default".to_owned(), jar_user(&jar));
        let plain = fs::read(&jar).unwrap_or_default().windows(SESSION.len()).any(|w| w == SESSION.as_bytes());
        check("the jar file holds no plain-text copy of the session value", !plain);
        let folders = self.jar_folders(&probes::engine(), &jar);
        for dir in &folders {
            fs::remove_dir_all(dir)?;
        }
        check("the default jar had a folder to delete", !folders.is_empty());
        let n0 = self.seen();
        let count = |path: &str| self.since(n0).iter().filter(|r| r.path == path).count();
        println!("--- run restore (the jar's folder deleted, the tab restored from the jar file)");
        let mut session = Default::default();
        let (_, log) = self.start("restore", |inst| {
            inst.step(&["WAITTABS"], "the restored tab's /whoami?r0", || count("/whoami?r0") > 0)?;
            session = self.visit_ss(inst, &self.base, "/ss?r&rl", "r")?;
            inst.step(&["NEWTAB", "NEWTAB", "WAITTABS"], "two requests for /whoami?b", || count("/whoami?b") >= 2)?;
            Ok(inst.log.clone())
        })?;
        let reqs = self.since(n0);
        let (r0, b1, b2) = (
            Self::nth_user(&reqs, "/whoami?r0", 1),
            Self::nth_user(&reqs, "/whoami?b", 1),
            Self::nth_user(&reqs, "/whoami?b", 2),
        );
        let joiners = fs::read_to_string(&log).unwrap_or_default().matches("jar: seed Join").count();
        println!("restore: restored tab {r0}; new tabs {b1}, {b2}; joiner seeds {joiners}");
        check_eq("the restored tab was signed in from the jar file alone", "user=default".to_owned(), r0);
        check_is("both new tabs were signed in", ("user=default".to_owned(), "user=default".to_owned()), (b1, b2));
        check("both new tabs were seeded as joiners", joiners >= 2);
        check_is(
            "the restored tab's sessionStorage came back from the jar file",
            (SESSION.to_owned(), "none".to_owned(), true),
            session,
        );
        Ok(())
    }

    /// The `engine`'s folders of the jar whose cookie file is `jar` (`<id>-<generation>` under `site-data/<engine>`).
    fn jar_folders(&self, engine: &str, jar: &Path) -> Vec<PathBuf> {
        let prefix = format!("{}-", jar.file_stem().unwrap_or_default().to_string_lossy());
        let listing = fs::read_dir(self.profile.join("site-data").join(engine)).into_iter().flatten().flatten();
        listing.filter(|e| e.file_name().to_string_lossy().starts_with(&prefix)).map(|e| e.path()).collect()
    }

    /// Whether a `Cookies` database under `dir` was written after `since` (Chromium commits its cookie store about
    /// every 30 s, so a login reaches the folder's disk some time after the page saw it).
    fn cookies_written(dir: &Path, since: SystemTime) -> bool {
        let Ok(entries) = fs::read_dir(dir) else { return false };
        entries.flatten().any(|e| {
            let path = e.path();
            if path.is_dir() {
                return Self::cookies_written(&path, since);
            }
            e.file_name() == "Cookies" && e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t > since)
        })
    }

    /// `synced`: a first host replaces its folder's cookies with the jar's only when the folder's last host ended with
    /// its last pull in the saved jar, which leaves the mark `manifold-synced` in the folder; otherwise it merges, so
    /// the folder's own logins survive. Leg A: a tab signs in and the app quits cleanly, so the folder is marked; with
    /// the jar file deleted, the restored tab must be signed out (replaced: the jar is the truth). Leg B: on a fresh
    /// jar a tab signs in, its folder's cookie store reaches disk, and the app is killed, so no last pull and no mark;
    /// with the jar file deleted, the restored tab must still be signed in (merged).
    pub(super) fn synced(&self) -> io::Result<()> {
        const MARK: &str = "manifold-synced";
        let restored = |name: &str, path: &str| -> io::Result<String> {
            let n0 = self.seen();
            let count = || self.since(n0).iter().filter(|r| r.path == path).count();
            println!("--- run {name} (the jar file deleted, the tab restored)");
            self.start(name, |inst| inst.step(&["WAITTABS"], &format!("the restored tab's {path}"), || count() > 0))?;
            Ok(Self::nth_user(&self.since(n0), path, 1))
        };

        self.rm_jars();
        self.run("synced-quit", "webview2", "/login", |inst, _| self.navigate(inst, "/whoami?ya"))?;
        let jar = self.default_jar()?;
        let marked = self.jar_folders("webview2", &jar).iter().any(|d| d.join(MARK).exists());
        fs::remove_file(&jar)?;
        let replaced = restored("synced-replace", "/whoami?ya")?;

        self.rm_jars();
        self.import(&[default_jar_node(), self.jar_tab("t", "/login", None, 0.0)])?;
        let jar = self.default_jar()?;
        println!("--- run synced-kill (sign in, the cookie store on disk, then killed)");
        let mut inst = Instance::launch(&self.exe, &self.profile, &self.work, "log-synced-kill.log")?;
        self.step(&mut inst, &["WAITTABS", "GRAPHRIGHT", "GRAPHOPEN"], "/login")?;
        let signed_in = SystemTime::now();
        self.navigate(&mut inst, "/whoami?yb")?;
        let flushed = poll("the folder's cookie store to reach disk", PULL_TIMEOUT, || {
            self.jar_folders("webview2", &jar).iter().any(|d| Self::cookies_written(d, signed_in))
        });
        inst.kill();
        flushed?;
        let unmarked = !self.jar_folders("webview2", &jar).iter().any(|d| d.join(MARK).exists());
        match fs::remove_file(&jar) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let merged = restored("synced-merge", "/whoami?yb")?;

        println!("synced: marked after quit {marked}, then {replaced}; unmarked after kill {unmarked}, then {merged}");
        check("a clean quit marked the jar's folder synced", marked);
        check_eq("a marked folder took the jar's cookies (none): signed out", "user=-".to_owned(), replaced);
        check("a killed app left no mark", unmarked);
        check_eq("an unmarked folder kept its own login (merged)", "user=default".to_owned(), merged);
        Ok(())
    }

    /// `sleepls`: a tab stores `s = 1` in `sessionStorage` and `t = 1` in `localStorage`, sleeps (SLEEPNODE, waited
    /// for) and is woken (GRAPHOPEN); its reloaded page must read both back: `t` from the jar's folder, `s` from the
    /// wake's seed (plan D4).
    pub(super) fn sleepls(&self) -> io::Result<()> {
        self.rm_jars();
        let mut got = (String::new(), Default::default());
        self.run("sleepls", &probes::engine(), "/whoami?s", |inst, _| {
            self.visit_ss(inst, &self.base, "/ss?s=1&t=1", "s")?;
            self.visit_ss(inst, &self.base, "/ss?s&t", "s")?;
            let id = inst.export_state("sleepls-stored")?.focused_id().to_owned();
            // Out of Tab view first: a tab open there refuses to sleep (`request_sleep`).
            inst.send("ESCAPE")?;
            inst.send("WAITIDLE")?;
            inst.send(&format!("SLEEPNODE {id}"))?;
            let slept = inst.export_until("sleepls-asleep", |s| s.label(&id) == TAB)?.label(&id);
            got = (slept, self.read_ss(inst, "s", &["GRAPHOPEN", "WAITTABS"])?);
            Ok(())
        })?;
        let (slept, (session, local, _)) = got;
        println!("sleepls: card before the wake {slept}; read back session {session} local {local}");
        check_eq("the tab slept, so the wake proves something", TAB.to_owned(), slept);
        check_is(
            "localStorage and sessionStorage survived a sleep and wake",
            ("1".to_owned(), "1".to_owned()),
            (session, local),
        );
        Ok(())
    }

    /// `renew`: a tab signs in with a `SameSite=None` session cookie, as an identity provider sets one, then loads a
    /// page of a second local site (`jar2.localhost`) that renews in a hidden iframe on the first (`/rp`); the
    /// iframe's `/renew` request must carry the cookie (InPrivate blocked it: spec "Silent renew").
    pub(super) fn renew(&self) -> io::Result<()> {
        self.rm_jars();
        let port = self.base.rsplit(':').next().unwrap_or_default();
        let typed = format!("ADDRESSBAR http://jar2.localhost:{port}/rp?h={}", self.host);
        let n0 = self.seen();
        self.run("renew", &probes::engine(), "/login?samesite=none", |inst, _| {
            self.navigate(inst, "/whoami?rn")?;
            self.step(inst, &[&typed, "WAITIDLE", "ENTER"], "/renew")
        })?;
        let reqs = self.since(n0);
        let (before, renew) = (Self::nth_user(&reqs, "/whoami?rn", 1), Self::nth_user(&reqs, "/renew", 1));
        println!("renew: signed in {before}; the cross-site iframe's renew {renew}");
        check_eq("signed in, so the renew proves something", "user=default".to_owned(), before);
        check_eq("the hidden cross-site iframe's renew carried the session cookie", "user=default".to_owned(), renew);
        Ok(())
    }

    /// `clear`: tabs A and B of the default jar are signed in (they share its folder) and B stores `g = 1` in
    /// `sessionStorage` and `c = 1` in `localStorage`. A closes
    /// and CLEARJAR follows at once. B, out of sight, switches to the new generation (it sleeps, and wakes into
    /// it): opened, its `/ss?g&c` report must be signed out and read `none` for both. The jar file must lose its sid by
    /// the next pull, and the old generation's folder must go once its hosts have ended (both polled with a
    /// deadline).
    pub(super) fn clear(&self) -> io::Result<()> {
        self.rm_jars();
        let mut got = Default::default();
        self.run("clear", &probes::engine(), "/login", |inst, jar| {
            self.step(inst, &["NEWTAB", "WAITTABS"], "/whoami?b")?;
            inst.send("NEXTTAB")?;
            self.visit_ss(inst, &self.base, "/ss?g=1&c=1", "g")?;
            let (.., signed) = self.visit_ss(inst, &self.base, "/ss?g&c", "g")?;
            let b = inst.export_state("clear-stored")?.focused_id().to_owned();
            // Back to A, closed (Graph view, nothing focused, so B is out of sight), then the clear.
            for c in ["NEXTTAB", "CLOSETAB", "CLEARJAR default"] {
                inst.send(c)?;
            }
            let slept = inst.export_until("clear-asleep", |s| s.label(&b) == TAB)?.label(&b);
            // Opened from the quick switcher: its card may be off-screen, and NEXTTAB needs two tabs.
            let cmds = ["QUICKSWITCHOPEN", "QUICKSWITCHTEXT ss?g", "QUICKSWITCHENTER", "WAITTABS"];
            let read = self.read_ss(inst, "g", &cmds)?;
            let no_sid = poll("the pull to drop the sid", PULL_TIMEOUT, || jar_user(jar) == "none").is_ok();
            let old = self
                .profile
                .join("site-data")
                .join(probes::engine())
                .join(format!("{}-0", jar.file_stem().unwrap_or_default().to_string_lossy()));
            let gone = poll("the old generation's folder to go", PULL_TIMEOUT, || !old.exists()).is_ok();
            got = (signed, slept, read, no_sid, gone);
            Ok(())
        })?;
        let (signed, slept, (session, local, auth), no_sid, gone) = got;
        println!("clear: B signed in before {signed}; B after the clear {slept}, read session {session} local {local} signed in {auth}; jar sid gone {no_sid}; old folder gone {gone}");
        check("B was signed in, so the clear proves something", signed);
        check_eq("B, out of sight, switched (slept) after the clear", TAB.to_owned(), slept);
        check_is(
            "B woke on the new generation: signed out, sessionStorage and localStorage empty",
            ("none".to_owned(), "none".to_owned(), false),
            (session, local, auth),
        );
        check("the jar file lost its sid", no_sid);
        check("the old generation's folder went once its hosts ended", gone);
        Ok(())
    }

    /// `swapls` (plan D4, D5): one signed-in tab moves WebView2 -> CEF -> WebView2 -> CEF -> WebView2 -> CEF ->
    /// WebView2 -> CEF by SWAPTO (it ends on CEF), whatever `VIEWS` says, on a CEF folder that starts empty. Each
    /// landing reloads the tab's read-only `/ss` url, so a value it shows came from the carry: (1) a stored session
    /// and local key both ride to CEF (`replace`: the folder is new), and a session key changed there holds across
    /// a visit to `jar2.localhost` and back (the carry runs in the first document only); (2) a local key removed on
    /// CEF stays removed on WebView2, whose folder still holds it; (3) a landing whose first document is on another
    /// origin (`/hop` redirects once loaded) gets none of the carry; (4) storage a page has hidden from its own
    /// scripts (`&gone`) still rides both ways; (5) a value holding a lone UTF-16 surrogate (`~`, reported escaped
    /// as `Ud800x`) rides both ways, unchanged; the WebView2 -> CEF landing also drops a local key removed on CEF's
    /// side, whose folder still holds it; (6) IndexedDB (`/idb`, `support::IDB_PAGE`) rides CEF -> WebView2 with
    /// every tag and both store kinds, and the ~900 KB `near` rides each way (one landing per engine's apply path),
    /// while the over-budget `big` and the `CryptoKey` `k` stay behind, a record
    /// deleted on WebView2 stays deleted on CEF, whose folder holds a stale `d` (the carry replaces it) and keeps its
    /// own `big` and `k`, and the site's own `?v=5` upgrade then works on the carried database; (7) with a second tab
    /// of the jar (NEWTAB, put on WebView2 whatever the default engine) holding the WebView2 folder, a CEF ->
    /// WebView2 landing joins it (`jar: seed Join`) and still carries the local key with the session one (s1: such
    /// a landing used to drop `local`, which signed out a Discord swapped beside another WebView2 tab).
    pub(super) fn swapls(&self) -> io::Result<()> {
        self.rm_jars();
        let _ = fs::remove_dir_all(self.profile.join("site-data").join("cef"));
        let port = self.base.rsplit(':').next().unwrap_or_default();
        let (jar, jar2) = (self.base.as_str(), format!("http://jar2.localhost:{port}"));
        let mut got = Vec::new();
        let mut joined = false;
        self.run("swapls", "webview2", "/login", |inst, _| {
            let id = inst.export_state("swapls-tab")?.focused_id().to_owned();
            let swap = |kind: &str| [format!("SWAPTO {id} {kind}"), "WAITTABS".into()];
            let swap_read = |inst: &mut Instance, kind: &str, key: &str| {
                let cmds = swap(kind);
                self.read_ss(inst, key, &[&cmds[0], &cmds[1]])
            };
            self.visit_ss(inst, jar, "/ss?a=1&b=1", "a")?;
            self.visit_ss(inst, jar, "/ss?a&b", "a")?;
            got.push(swap_read(inst, "cef", "a")?);
            self.visit_ss(inst, jar, "/ss?a=2&b", "a")?;
            self.visit_ss(inst, &jar2, "/ss?a&b", "a")?;
            got.push(self.visit_ss(inst, jar, "/ss?a&b", "a")?);
            self.visit_ss(inst, jar, "/ss?a&b=-", "a")?;
            self.visit_ss(inst, jar, "/ss?a&b", "a")?;
            got.push(swap_read(inst, "webview2", "a")?);
            self.visit_ss(inst, jar, "/hop?c=3&d", "c")?;
            got.push(swap_read(inst, "cef", "c")?);
            self.visit_ss(inst, jar, "/ss?e=v4&f=w4", "e")?;
            self.visit_ss(inst, jar, "/ss?e&f&gone", "e")?;
            got.push(swap_read(inst, "webview2", "e")?);
            self.visit_ss(inst, jar, "/ss?e=v5&f=w5", "e")?;
            self.visit_ss(inst, jar, "/ss?e&f&gone", "e")?;
            got.push(swap_read(inst, "cef", "e")?);
            self.visit_ss(inst, jar, "/ss?u=~&v=~", "u")?;
            self.visit_ss(inst, jar, "/ss?u&v", "u")?;
            got.push(swap_read(inst, "webview2", "u")?);
            self.visit_ss(inst, jar, "/ss?u&v=-", "u")?;
            self.visit_ss(inst, jar, "/ss?u&v&gone", "u")?;
            got.push(swap_read(inst, "cef", "u")?);
            self.visit_ss(inst, jar, "/idb?seed", "i")?;
            self.visit_ss(inst, jar, "/idb?gone", "i")?;
            got.push(swap_read(inst, "webview2", "i")?);
            self.visit_ss(inst, jar, "/idb?del", "i")?;
            self.visit_ss(inst, jar, "/idb", "i")?;
            got.push(swap_read(inst, "cef", "i")?);
            got.push(self.visit_ss(inst, jar, "/idb?v=5", "i")?);
            // (7) A second tab of the jar holds the WebView2 folder, so the tab's landing there joins it.
            self.step(inst, &["NEWTAB", "WAITTABS"], "/whoami?b")?;
            let state = inst.export_state("swapls-sibling")?;
            let sibling = state.tabs().into_iter().find(|t| *t != id).expect("NEWTAB's tab");
            let sibling_swap = swap("webview2").map(|c| c.replace(&id, &sibling));
            inst.send(&sibling_swap[0])?;
            inst.send(&sibling_swap[1])?;
            self.visit_ss(inst, jar, "/ss?j=7&k=7", "j")?;
            self.visit_ss(inst, jar, "/ss?j&k", "j")?;
            let log = inst.log.clone();
            let joins = || fs::read_to_string(&log).unwrap_or_default().matches("jar: seed Join").count();
            let before = joins();
            got.push(swap_read(inst, "webview2", "j")?);
            joined = joins() > before;
            Ok(())
        })?;
        let s = |v: &str| v.to_owned();
        const R: &str = "ma_s2_b3_nan1_nz1_u1_f1.5_x1_p1_tw_d2z";
        println!("swapls: {got:?}");
        let want = [
            ("WebView2 -> CEF carried both keys, signed in", (s("1"), s("1"), true)),
            ("a session key changed on CEF held across another origin and back", (s("2"), s("1"), true)),
            ("a local key removed on CEF stayed removed on WebView2; the session key rode", (s("2"), s("none"), true)),
            ("a landing on another origin got nothing", (s("none"), s("none"), false)),
            ("storage hidden from the page's scripts rode CEF -> WebView2", (s("v4"), s("w4"), true)),
            ("storage hidden from the page's scripts rode WebView2 -> CEF", (s("v5"), s("w5"), true)),
            ("a lone UTF-16 surrogate rode CEF -> WebView2 unchanged", (s("Ud800x"), s("Ud800x"), true)),
            (
                "a lone UTF-16 surrogate hidden from the page rode WebView2 -> CEF, and a local key removed there stayed removed",
                (s("Ud800x"), s("none"), true),
            ),
            (
                "IndexedDB rode CEF -> WebView2: every tag, both store kinds, the near-budget one; the over-budget and CryptoKey databases stayed behind",
                (s("d5_ab123_bhi_n1_xy"), format!("{R}_near1_big0_k0"), true),
            ),
            (
                "a record deleted on WebView2 stayed deleted on CEF; CEF keeps its own big and k (the u1 Con)",
                (s("none"), format!("{R}_near1_big1_k1"), true),
            ),
            ("the site upgraded its database on CEF after the carry", (s("none"), format!("{R}_near1_big1_k1"), true)),
            ("a CEF -> WebView2 landing beside another WebView2 tab of the jar carried both keys", (s("7"), s("7"), true)),
        ];
        check("that landing joined the other tab's WebView2 folder", joined);
        check_eq("every step reported", want.len(), got.len());
        for ((label, want), got) in want.into_iter().zip(got) {
            check_is(label, want, got);
        }
        Ok(())
    }

    /// `second`: while a first app runs on the profile, a second one on the same `--profile-dir` must log the notice
    /// that sign-ins are not saved, leave the `site-data/webview2` listing unchanged, and give its tab an InPrivate
    /// profile, where the first app's tab has the jar's persistent one.
    pub(super) fn second(&self) -> io::Result<()> {
        self.rm_jars();
        let dir = self.profile.join("site-data").join("webview2");
        let listing = || {
            let mut v: Vec<String> = fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            v.sort();
            v
        };
        let mark = SystemTime::now();
        let mut got = Default::default();
        let lines = self.run("second", "webview2", "/whoami?s1", |_, _| {
            // Read before the second app starts: its host has the same tab id, so may write the same per-tab log.
            let first = host_jar_lines(mark);
            let before = listing();
            let work = self.work.join("second");
            fs::create_dir_all(&work)?;
            let hits = self.hits("/whoami?s1");
            let mut other = Instance::launch(&self.exe, &self.profile, &work, "log-second-b.log")?;
            println!("    second app pid {}, log {}", other.pid(), other.log.display());
            let log = other.log.clone();
            let noticed = poll("the second app's notice", RUN_TIMEOUT, || {
                fs::read_to_string(&log).is_ok_and(|t| t.contains(NOT_SAVED))
            })
            .is_ok();
            other.step(&["WAITTABS"], "the second app's tab", || self.hits("/whoami?s1") > hits)?;
            other.quit(RUN_TIMEOUT)?;
            got = (first, noticed, before, listing());
            Ok(())
        })?;
        let (first, noticed, before, after) = got;
        let has = |lines: &[(usize, String)], what: &str| lines.iter().any(|(_, l)| l.contains(what));
        println!("second: notice {noticed}; site-data before {before:?}, after {after:?}");
        check("the second app logged that sign-ins are not saved", noticed);
        check_is("the second app left the site-data folders alone", before, after);
        check("the first app's tab had the jar's persistent profile", has(&first, "jar: persistent profile"));
        check("the second app's tab had an InPrivate profile", has(&lines, "jar: InPrivate profile"));
        Ok(())
    }

    /// `privatetwo`: two InPrivate WebView2 tabs (ephemeral jars) share the app's one InPrivate folder, so one browser
    /// process, started by the first host. Once that host has closed and exited, the other tab must not have crashed
    /// and must still load a page.
    pub(super) fn privatetwo(&self) -> io::Result<()> {
        self.rm_jars();
        let mut crashes = None;
        self.run_on("privatetwo", "webview2", "/whoami?pa", true, |inst, _| {
            self.step(inst, &["NEWTAB", "WAITTABS"], "/whoami?b")?;
            let pid = inst.pid();
            let hosts = || {
                let all = crate::procs::snapshot();
                all.iter().filter(|p| p.ppid == pid && p.name.starts_with("manifold-view-webview2")).count()
            };
            poll("two WebView2 hosts", RUN_TIMEOUT, || hosts() == 2)?;
            // NEWTAB leaves focus on the first tab.
            inst.send("CLOSETAB")?;
            poll("the first host to exit", RUN_TIMEOUT, || hosts() == 1)?;
            // One tab is listed now, so NEXTTAB would do nothing: the quick switcher opens it.
            for line in ["QUICKSWITCHOPEN", "QUICKSWITCHTEXT whoami?b", "QUICKSWITCHENTER", "WAITTABS"] {
                inst.send(line)?;
            }
            self.navigate(inst, "/whoami?pb2")?;
            crashes = Some(fs::read_to_string(&inst.log)?.matches("view-host crashed").count());
            Ok(())
        })?;
        println!("privatetwo: crash lines after the first host closed: {crashes:?}");
        check_is("the second InPrivate tab outlived the first host", Some(0), crashes);
        Ok(())
    }

    /// The app tree's memory once settled: polled until its working set moves less than 2% over 3 s (60 s deadline).
    /// Returns (working set MB, private MB) and the `stress::MEMORY` lines of the last reading.
    fn settled_memory(&self, pid: u32) -> io::Result<((f64, f64), Vec<String>)> {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut samples: Vec<(Instant, f64)> = Vec::new();
        loop {
            let lines = powershell(&self.work, "memory", MEMORY, &["-Root", &pid.to_string()])?;
            let field = |n: usize| -> f64 {
                lines.first().and_then(|l| l.split_whitespace().nth(n)).and_then(|w| w.parse().ok()).unwrap_or(0.0)
            };
            let (ws, private) = (field(5), field(2));
            let now = Instant::now();
            samples.push((now, ws));
            // The newest sample at least 3 s old, and every sample since within 2% of this one.
            let base = samples.iter().rposition(|(t, _)| now - *t >= Duration::from_secs(3));
            let settled =
                base.is_some_and(|b| ws > 0.0 && samples[b..].iter().all(|(_, w)| (w - ws).abs() / ws < 0.02));
            if settled || now >= deadline {
                if !settled {
                    println!("    memory did not settle within 60 s; the last reading:");
                }
                return Ok(((ws, private), lines));
            }
        }
    }

    /// `memory` (explicit only): arm A is three jars with one WebView2 tab each, arm B one jar with three tabs. Each
    /// arm wakes its tabs, waits for all three live, then reads the settled memory (`settled_memory`), prints it and
    /// writes the headline `3 jars: X MB ws / Y MB private; 1 jar x3: X' / Y'`.
    pub(super) fn memory(&self) -> io::Result<()> {
        let mut arms = Vec::new();
        for (name, jars) in [("3 jars", 3), ("1 jar x3", 1)] {
            self.rm_jars();
            let mut nodes = vec![default_jar_node()];
            for i in 0..3 {
                let jar = (jars == 3 && i > 0).then(|| format!("jm{i}"));
                if let Some(j) = &jar {
                    nodes.push(Self::jar_node(j, &format!("M{i}")));
                }
                nodes.push(self.jar_tab(&format!("m{i}"), &format!("/whoami?m{i}"), jar.as_deref(), 300.0 * i as f64));
            }
            self.import(&nodes)?;
            println!("--- run memory ({name})");
            let live = format!("{TAB};loaded");
            let all_live = |s: &State| {
                let tabs = s.tabs();
                tabs.len() == 3 && tabs.iter().all(|id| s.label(id) == live)
            };
            let (_, reading) = self.start(&format!("memory-{jars}"), |inst| {
                for c in ["WAITTABS", "NEXTTAB", "NEXTTAB", "NEXTTAB", "WAITTABS"] {
                    inst.send(c)?;
                }
                let s = inst.export_until(&format!("memory-live-{jars}"), all_live)?;
                check(&format!("{name}: all three tabs live"), all_live(&s));
                self.settled_memory(inst.pid())
            })?;
            reading.1.iter().for_each(|l| println!("    {l}"));
            arms.push(reading.0);
        }
        let [(ws_a, pr_a), (ws_b, pr_b)] = [arms[0], arms[1]];
        let headline = format!("3 jars: {ws_a} MB ws / {pr_a} MB private; 1 jar x3: {ws_b} / {pr_b}");
        println!("memory: {headline}");
        check("both arms have a reading", ws_a > 0.0 && ws_b > 0.0);
        if let Ok(dir) = std::env::var("RUN_DIR") {
            fs::write(Path::new(&dir).join("headline.txt"), &headline)?;
        }
        Ok(())
    }
}
