//! The permission-ask rows of `gate asks`, on `kinds`' `/perm` and `/capture` pages. The tabs of `permission` and
//! `capture` sit on the Default jar, so "remember" applies. `permission`: a notification request asks, Allow with
//! remember answers `granted`, a reload's request is answered from the grant with no ask, and `getDisplayMedia` is
//! refused with the toast. `permission-nav`: an ask left up, a move to the other site, and its request asks afresh.
//! `capture` (`EXPECT`'s `capture-badge`, CEF's fake camera): `getUserMedia` asks, Allow sets the card's
//! `capture.video` and `track.stop()` clears it; where `revoke-ends-capture` holds, a remembered microphone grant is
//! forgotten (`FORGETGRANT`, as Site Permissions does) while the page captures, and the capture ends.

use std::io;

use crate::check::check;

use super::kinds::{arrived, items, navigate, page_at, press, title, Kinds, OFF_DIALOG, SCREEN_TOAST};
use super::{cleared, click, shown, Run};

/// The request button's middle (`/perm`'s `notif`, `/capture`'s `gum`).
const FIRST: (f64, f64) = (70.0, 10.0);
/// The second button's top.
const SECOND_TOP: f64 = 50.0;
/// The third button's top (`/capture`'s `mic`).
const THIRD_TOP: f64 = 90.0;
/// The fourth button's top (`/capture`'s `both`).
const FOURTH_TOP: f64 = 130.0;

impl Run<'_> {
    /// Notifications ask and remember, a reload asks nothing, and a screen share is refused.
    pub(super) fn permission(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("permission", &kinds, "/perm", true)?;
        let inst = &mut inst;
        inst.send(&format!("MOUSEMOVE {:.0} {:.0}", OFF_DIALOG.0, OFF_DIALOG.1))?;

        click(inst, page_at(FIRST.0, FIRST.1))?;
        let s = shown(inst, "perm-ask", "permission")?;
        let ask = s.page_ask().cloned().unwrap_or_default();
        check(
            &format!("asks {v} permission: a notification request asks (got {ask})"),
            title(&s) == "localhost wants to show notifications" && items(&s) == ["Block", "Allow"],
        );
        check(
            &format!("asks {v} permission: with the jar's remember box on (got {})", ask["remember"]),
            ask["remember"] == true && s.control("Remember for this jar").is_some(),
        );
        press(inst, "Allow")?;
        check(
            &format!("asks {v} permission: Allow answers the page granted"),
            kinds.wait_line("notif granted @localhost", 20),
        );
        check(
            &format!("asks {v} permission: and the ask is gone"),
            cleared(inst, "perm-answered")?.page_ask().is_none(),
        );

        inst.send("RELOAD")?;
        check(&format!("asks {v} permission: the page reloads"), kinds.wait_count("ready localhost", 2, 30));
        inst.send("WAITIDLE")?;
        click(inst, page_at(FIRST.0, FIRST.1))?;
        check(
            &format!("asks {v} permission: the remembered grant answers the next request with no ask"),
            kinds.wait_count("notif granted", 2, 20),
        );
        let s = inst.export_state("perm-remembered")?;
        check(&format!("asks {v} permission: and none shows (got {:?})", s.page_ask()), s.page_ask().is_none());

        click(inst, page_at(FIRST.0, SECOND_TOP))?;
        check(
            &format!("asks {v} permission: getDisplayMedia is refused"),
            kinds.wait_line("display err NotAllowedError @localhost", 20),
        );
        let s = inst.export_until("perm-screen-toast", |s| s.toast() == Some(SCREEN_TOAST))?;
        check(&format!("asks {v} permission: with the toast (got {:?})", s.toast()), s.toast() == Some(SCREEN_TOAST));
        super::quit(inst, &format!("asks {v} permission"));
        Ok(())
    }

    /// An ask left up, the tab moves to the other site, the ask goes, and the new page's request asks for itself.
    pub(super) fn permission_nav(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("permission-nav", &kinds, "/perm", false)?;
        let inst = &mut inst;
        inst.send(&format!("MOUSEMOVE {:.0} {:.0}", OFF_DIALOG.0, OFF_DIALOG.1))?;

        click(inst, page_at(FIRST.0, FIRST.1))?;
        let s = shown(inst, "perm-nav-first", "permission")?;
        check(
            &format!("asks {v} permission-nav: the first request asks (got {:?})", s.page_ask()),
            s.page_ask().is_some(),
        );
        navigate(inst, &kinds.ip_url("/perm"))?;
        let s = arrived(inst, "perm-nav-arrived", &kinds.ip_url(""))?;
        check(
            &format!("asks {v} permission-nav: the tab moves (at {})", s.focused_url()),
            s.focused_url().starts_with(&kinds.ip_url("")),
        );
        check(&format!("asks {v} permission-nav: the other site loads"), kinds.wait_count("ready 127.0.0.1", 1, 30));
        check(
            &format!("asks {v} permission-nav: the move withdraws the first ask"),
            cleared(inst, "perm-nav-withdrawn")?.page_ask().is_none(),
        );
        inst.send(&format!("MOUSEMOVE {:.0} {:.0}", OFF_DIALOG.0, OFF_DIALOG.1))?;

        click(inst, page_at(FIRST.0, FIRST.1))?;
        let s = shown(inst, "perm-nav-second", "permission")?;
        check(
            &format!("asks {v} permission-nav: the new page's request asks for itself (got {:?})", s.page_ask()),
            title(&s) == "127.0.0.1 wants to show notifications",
        );
        press(inst, "Block")?;
        check(
            &format!("asks {v} permission-nav: Block answers the page denied"),
            kinds.wait_line("notif denied @127.0.0.1", 20),
        );
        super::quit(inst, &format!("asks {v} permission-nav"));
        Ok(())
    }

    /// `getUserMedia({video:true})` on the fake camera: Allow gives the page a stream on its first call; where
    /// `EXPECT`'s `capture-badge` holds, the card's capture state follows the stream, and stopping the track clears it.
    /// Then one call for the camera and the microphone asks once for both.
    pub(super) fn capture(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("capture", &kinds, "/capture", true)?;
        let inst = &mut inst;
        inst.send(&format!("MOUSEMOVE {:.0} {:.0}", OFF_DIALOG.0, OFF_DIALOG.1))?;
        let id = inst.export_state("capture-id")?.focused_id().to_owned();
        let video = |s: &crate::state::State| s.card(&id).is_some_and(|c| c["capture"]["video"] == true);

        click(inst, page_at(FIRST.0, FIRST.1))?;
        let s = shown(inst, "capture-ask", "permission")?;
        check(
            &format!("asks {v} capture: getUserMedia asks for the camera (got {:?})", s.page_ask()),
            title(&s) == "localhost wants to use your camera",
        );
        press(inst, "Allow")?;
        let got = kinds.wait_count("gum ", 1, 30);
        let outcome = kinds.lines().into_iter().find(|l| l.starts_with("gum ")).unwrap_or_default();
        // "gum ok @<host>" with nothing between: the page retries an `AbortError` once and writes ", first call: ..."
        // after "ok" when the first call failed (CEF's first-capture cancel, `manifold-view-cef` `media_grant`).
        check(
            &format!("asks {v} capture: Allow gives the page a stream on the first call (got {outcome:?})"),
            got && outcome.starts_with("gum ok @"),
        );
        let badge = super::expects("capture-badge", v);
        if badge {
            let s = inst.export_until("capture-on", &video)?;
            check(
                &format!(
                    "asks {v} capture: the card shows the camera on (got {})",
                    s.card(&id).map_or_else(Default::default, |c| c["capture"].clone())
                ),
                video(&s),
            );
        }
        click(inst, page_at(FIRST.0, SECOND_TOP))?;
        check(&format!("asks {v} capture: the page stops its track"), kinds.wait_line("stop stopped @localhost", 20));
        if badge {
            let s = inst.export_until("capture-off", |s| !video(s))?;
            check(&format!("asks {v} capture: and the card's camera badge clears"), !video(&s));
        }
        if super::expects("revoke-ends-capture", v) {
            click(inst, page_at(FIRST.0, THIRD_TOP))?;
            let s = shown(inst, "capture-mic-ask", "permission")?;
            check(
                &format!("asks {v} capture: getUserMedia asks for the microphone (got {:?})", s.page_ask()),
                title(&s) == "localhost wants to use your microphone",
            );
            press(inst, "Allow")?;
            check(
                &format!("asks {v} capture: Allow gives the page a microphone"),
                kinds.wait_line("mic ok @localhost", 30),
            );
            inst.send("FORGETGRANT Microphone")?;
            check(
                &format!("asks {v} capture: forgetting the grant ends the live microphone"),
                kinds.wait_line("mic ended @localhost", 20),
            );
        }
        // The camera is remembered and the microphone is not, so one call for both asks once for both: CEF sends one
        // request, WebView2 raises them as two requests, which its host files as one ask.
        click(inst, page_at(FIRST.0, FOURTH_TOP))?;
        let s = shown(inst, "capture-both-ask", "permission")?;
        check(
            &format!(
                "asks {v} capture: one getUserMedia for both asks once for both (got {:?}; page said {:?})",
                s.page_ask(),
                kinds.lines().into_iter().filter(|l| l.starts_with("both ")).collect::<Vec<_>>()
            ),
            title(&s) == "localhost wants to use your camera and use your microphone",
        );
        press(inst, "Allow")?;
        let got = kinds.wait_count("both ", 1, 30);
        let outcome = kinds.lines().into_iter().find(|l| l.starts_with("both ")).unwrap_or_default();
        check(
            &format!("asks {v} capture: Allow gives the page both (got {outcome:?})"),
            got && outcome == "both ok @localhost",
        );
        super::quit(inst, &format!("asks {v} capture"));
        Ok(())
    }
}
