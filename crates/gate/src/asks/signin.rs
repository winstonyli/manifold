//! The sign-in rows of `gate asks`, on `kinds`' `/auth` (401 with `Basic realm="gate"` until `Authorization` is `u:p`).
//! `signin`: the app opens `/auth` from a plain page, the ask names the host, Cancel shows the 401 body (its script
//! beacons), and a second visit types the user and password and presses Sign in after the guard's rest: the page loads
//! and the server saw the right `Authorization`. `signin-nav`: a move to the other site while the ask is up withdraws
//! it and the next 401 asks again; then a close with a sign-in ask up. `signin-pagenav`: the page goes to `/auth`
//! itself and its own timer moves the tab while the ask is up; the move lands and withdraws the ask. The detail line
//! (the realm) is not in `EXPORTSTATE`, so no gate check asserts the realm (the server sends `gate`);
//! `page_asks/signin/tests.rs` covers it.

use std::io;

use crate::check::check;
use crate::instance::Instance;

use super::kinds::{arrived, click_named, closed, navigate, press, title, Kinds, OFF_DIALOG, PASSWORD, USER};
use super::{cleared, expects, kind_of, shown, Run};

/// Types the sign-in into the shown ask, clicking each field first (no field takes the keyboard by itself).
fn type_in(inst: &mut Instance) -> io::Result<()> {
    inst.barrier()?;
    click_named(inst, "user")?;
    inst.send(&format!("EGUITEXT {USER}"))?;
    click_named(inst, "password")?;
    inst.send(&format!("EGUITEXT {PASSWORD}"))?;
    inst.barrier()
}

impl Run<'_> {
    /// Cancel leaves the 401 page, Sign in with `u:p` loads the page.
    pub(super) fn signin(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("signin", &kinds, "/plain", false)?;
        let inst = &mut inst;
        inst.send(&format!("MOUSEMOVE {:.0} {:.0}", OFF_DIALOG.0, OFF_DIALOG.1))?;

        navigate(inst, &kinds.url("/auth"))?;
        let s = shown(inst, "signin-ask", "signin")?;
        check(
            &format!("asks {v} signin: the 401 asks, naming the host (got {:?})", s.page_ask()),
            title(&s) == "Sign in to localhost",
        );
        press(inst, "Cancel")?;
        check(&format!("asks {v} signin: Cancel answers it"), cleared(inst, "signin-cancelled")?.page_ask().is_none());
        check(&format!("asks {v} signin: Cancel shows the 401 body"), kinds.wait_line("denied shown", 20));
        check(&format!("asks {v} signin: and the page never loaded"), kinds.count("authpage") == 0);

        navigate(inst, &kinds.url("/auth?again"))?;
        let s = shown(inst, "signin-ask2", "signin")?;
        check(&format!("asks {v} signin: the next visit asks again (got {:?})", s.page_ask()), kind_of(&s) == "signin");
        type_in(inst)?;
        press(inst, "Sign in")?;
        check(&format!("asks {v} signin: the server saw u:p"), kinds.wait_count("auth valid=true", 1, 30));
        check(&format!("asks {v} signin: and the page loads"), kinds.wait_line("authpage loaded @localhost", 30));
        check(&format!("asks {v} signin: and the ask is gone"), cleared(inst, "signin-done")?.page_ask().is_none());
        super::quit(inst, &format!("asks {v} signin"));
        Ok(())
    }

    /// A move the page starts while the ask is up withdraws the ask and lands: the cancelled challenge does not undo
    /// the move. The page itself goes to `/auth` and, still shown while the 401 waits, moves on by its own timer.
    pub(super) fn signin_pagenav(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("signin-pagenav", &kinds, "/plain", false)?;
        let inst = &mut inst;
        inst.send(&format!("MOUSEMOVE {:.0} {:.0}", OFF_DIALOG.0, OFF_DIALOG.1))?;

        let (first, to) = (kinds.url("/auth"), kinds.ip_url("/plain?moved"));
        navigate(inst, &kinds.url(&format!("/leave?first={first}&ms=5000&to={to}")))?;
        let s = shown(inst, "signin-pagenav-ask", "signin")?;
        check(&format!("asks {v} signin-pagenav: the 401 asks (got {:?})", s.page_ask()), kind_of(&s) == "signin");
        if !expects("signin-page-runs", v) {
            // The page is still until the challenge ends: its timer never fires, and the ask stays up.
            let ran = kinds.wait_count("leave moving", 1, 10);
            check(&format!("asks {v} signin-pagenav: the old page's timer waits (saw {:?})", kinds.lines()), !ran);
            let s = shown(inst, "signin-pagenav-still", "signin")?;
            check(&format!("asks {v} signin-pagenav: and the ask stays up"), kind_of(&s) == "signin");
            super::quit(inst, &format!("asks {v} signin-pagenav"));
            return Ok(());
        }
        check(
            &format!("asks {v} signin-pagenav: the old page's timer runs under the ask (saw {:?})", kinds.lines()),
            kinds.wait_count("leave moving", 1, 20),
        );
        let s = arrived(inst, "signin-pagenav-arrived", &to)?;
        check(
            &format!("asks {v} signin-pagenav: the page moves the tab (at {})", s.focused_url()),
            s.focused_url() == to,
        );
        check(&format!("asks {v} signin-pagenav: the other site loads"), kinds.wait_count("load 127.0.0.1", 1, 30));
        let s = cleared(inst, "signin-pagenav-withdrawn")?;
        check(&format!("asks {v} signin-pagenav: the move withdraws the ask"), s.page_ask().is_none());
        check(
            &format!("asks {v} signin-pagenav: and the tab stays moved (at {})", s.focused_url()),
            s.focused_url() == to,
        );
        super::quit(inst, &format!("asks {v} signin-pagenav"));
        Ok(())
    }

    /// A move while the ask is up withdraws it, the next 401 asks again, and a close under it exits cleanly.
    pub(super) fn signin_nav(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("signin-nav", &kinds, "/plain", false)?;
        let inst = &mut inst;
        inst.send(&format!("MOUSEMOVE {:.0} {:.0}", OFF_DIALOG.0, OFF_DIALOG.1))?;

        navigate(inst, &kinds.url("/auth"))?;
        let s = shown(inst, "signin-nav-first", "signin")?;
        check(&format!("asks {v} signin-nav: the 401 asks (got {:?})", s.page_ask()), kind_of(&s) == "signin");
        navigate(inst, &kinds.ip_url("/plain"))?;
        let s = arrived(inst, "signin-nav-arrived", &kinds.ip_url(""))?;
        check(
            &format!("asks {v} signin-nav: the tab moves (at {})", s.focused_url()),
            s.focused_url().starts_with(&kinds.ip_url("")),
        );
        check(&format!("asks {v} signin-nav: the other site loads"), kinds.wait_count("load 127.0.0.1", 1, 30));
        check(
            &format!("asks {v} signin-nav: the move withdraws the ask"),
            cleared(inst, "signin-nav-withdrawn")?.page_ask().is_none(),
        );

        inst.send(&format!("MOUSEMOVE {:.0} {:.0}", OFF_DIALOG.0, OFF_DIALOG.1))?;
        navigate(inst, &kinds.url("/auth?next"))?;
        let s = shown(inst, "signin-nav-second", "signin")?;
        check(
            &format!("asks {v} signin-nav: the next 401 asks again (got {:?})", s.page_ask()),
            s.page_ask().is_some(),
        );
        check(
            &format!("asks {v} signin-nav: a close with a sign-in ask up closes the tab"),
            closed(inst, "signin-nav-closed")?,
        );
        super::quit(inst, &format!("asks {v} signin-nav"));
        Ok(())
    }
}
