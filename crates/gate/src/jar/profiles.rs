//! `gate jar` runs on a jar generation's persistent WebView2 folder (spec 2026-12-04, phase 1): `reopen` (site data
//! survives a close and reopen) and `respawn50` (explicit only: fifty restarts land and leave no frame file).

use super::*;
use crate::state::State;

impl Probe {
    /// Reopens the newest closed tab, `id` (REOPENTAB, once Recently Closed lists it: a close reaches the document a
    /// frame later, and a reopen before that finds nothing), and opens it: with `next`, by NEXTTAB from the focused tab in
    /// Tab view (a card can come back off-screen); otherwise by a double-click on its card, looked up by id (a reopened
    /// card is not focused, and may come back asleep). Then returns what its `/ls` page reports for `key`
    /// (`support::cookie_server`): the value, and whether the report was signed in. Reports are counted from before the
    /// reopen, so one from a tab that came back live counts too.
    fn reopen_read(&self, inst: &mut Instance, id: &str, key: &str, next: bool) -> io::Result<(String, bool)> {
        let prefix = format!("/lsr?{key}=");
        let reports = || self.since(0).into_iter().filter(|r| r.path.starts_with(&prefix)).collect::<Vec<_>>();
        let before = reports().len();
        let listed =
            |s: &State| s.0["closed"].as_array().is_some_and(|c| c.first().and_then(|f| f.as_str()) == Some(id));
        inst.export_until(&format!("closed-{key}"), listed)?;
        inst.send("REOPENTAB")?;
        inst.send("WAITIDLE")?;
        let s = inst.export_until(&format!("reopened-{key}"), |s| s.rect(id).is_some())?;
        let r = s.rect(id).ok_or_else(|| io::Error::other(format!("reopen: no card {id} after REOPENTAB")))?;
        let [w, h] = s.window().unwrap_or([800.0, 600.0]);
        // The card's middle, inside the window and below its 36 px top bar (`shots::aim`).
        let (x, y) = ((r[0].max(0.0) + r[2].min(w)) / 2.0, (r[1].max(36.0) + r[3].min(h)) / 2.0);
        let open = if next { "NEXTTAB".into() } else { format!("DOUBLECLICK {} {}", x as i64, y as i64) };
        inst.step(&[&open, "WAITTABS"], &format!("a report of {key}"), || reports().len() > before)?;
        let last = reports().pop();
        let value = last.as_ref().and_then(|r| r.path.strip_prefix(&prefix).map(str::to_owned));
        Ok((value.unwrap_or("no report".into()), last.is_some_and(|r| r.auth)))
    }

    /// Writes `key=value` into the focused tab's `localStorage`, leaves it on the read-only `/ls?key` (the url its
    /// reopened card loads) and returns the tab's id.
    fn store(&self, inst: &mut Instance, key: &str, value: &str) -> io::Result<String> {
        self.navigate(inst, &format!("/ls?{key}={value}"))?;
        self.navigate(inst, &format!("/ls?{key}"))?;
        Ok(inst.export_state(&format!("stored-{key}"))?.focused_id().to_owned())
    }

    /// `ROUNDS` (default 1) rounds of one WebView2 tab on the default jar's folder: it stores `k = i`, closes and is
    /// reopened, and its page must read `i` back, signed in since `/login`. Then a sibling round: two tabs on the jar
    /// store `a` and `b`, B closes and then A (the folder's last host, whose browser exit flushes both), and each
    /// reopened page reads its key back.
    pub(super) fn reopen(&self) -> io::Result<()> {
        let rounds: usize = std::env::var("ROUNDS").ok().and_then(|r| r.parse().ok()).unwrap_or(1);
        self.rm_jars();
        let mut got = Vec::new();
        self.run("reopen", "webview2", "/login", |inst, _| {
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
}
