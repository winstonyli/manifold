//! The `launch` row of `gate asks` (spec 2026-12-24-menu-print-design, section 3): a page's link to another program is
//! cancelled by the host and judged by the app, which in `--headless` records what it would open (`EXPORTSTATE`'s
//! `opened`) instead of opening it, so no program starts here. Rows, on `kinds`' `/launch` pages: a clicked `mailto:`
//! is recorded once, with no toast after it; Enter on a focused one does the same; a `target=_blank` one is recorded
//! and opens no tab; `ms-msdt:` is never recorded and toasts; a `mailto:` a page loads into shows the box, and Block
//! records nothing; one from a tab left in the background shows nothing and records nothing, then or when the tab
//! returns.

use std::io;

use crate::check::check;
use crate::instance::Instance;
use crate::state::State;

use super::kinds::{items, navigate, page_at, press, title, Kinds};
use super::{cleared, click, kind_of, quit, shown, Run};

/// The links' tops on `/launch`.
const MAIL_TOP: f64 = 10.0;
const BLANK_TOP: f64 = 50.0;
const MSDT_TOP: f64 = 90.0;
/// Where the frame of `/launch-outer` sits: its links' middle (`x`), and how far down it starts.
const FRAME_X: f64 = 270.0;
const FRAME_TOP: f64 = 10.0;
const NONE_TOP: f64 = 130.0;
const REDIR_TOP: f64 = 170.0;
const NO_PROGRAM_TOAST: &str = "No program is set up for nothing-handles-this: links";
/// The toast for a link a page may never open.
const REFUSED_TOAST: &str = "Links that start with ms-msdt: can't be opened";

/// What the app has recorded as opened, oldest first.
fn recorded(inst: &mut Instance, name: &str) -> io::Result<Vec<String>> {
    Ok(inst.export_state(name)?.opened().into_iter().map(str::to_owned).collect())
}

/// Exports until more than `before` links are recorded.
fn grew(inst: &mut Instance, name: &str, before: usize) -> io::Result<State> {
    inst.export_until(name, |s| s.opened().len() > before)
}

impl Run<'_> {
    /// A new tab, focused, on `kinds`' `path`. (A new tab opens in the background; `NEXTTAB` focuses it.)
    fn new_tab_on(&self, inst: &mut Instance, kinds: &Kinds, path: &str) -> io::Result<()> {
        for line in ["NEWTAB", "WAITTABS", "NEXTTAB"] {
            inst.send(line)?;
        }
        navigate(inst, &kinds.url(path))
    }

    /// The rows in the file's header.
    pub(super) fn launch(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("launch", &kinds, "/launch", false)?;
        let inst = &mut inst;
        check(&format!("asks {v} launch: the page draws"), kinds.wait_count("ready", 1, 30));
        inst.send("WAITIDLE")?;

        // A click on a mail link opens it once, with no second ask behind it (a second would find the turn spent and
        // toast).
        let before = recorded(inst, "launch-start")?.len();
        click(inst, page_at(70.0, MAIL_TOP))?;
        let s = grew(inst, "launch-clicked", before)?;
        let last = s.opened().last().copied().unwrap_or_default().to_owned();
        check(
            &format!("asks {v} launch: a clicked mailto: link is opened (got {last:?})"),
            last.starts_with("link:mailto:gate@"),
        );
        inst.send("WAITIDLE")?;
        let s = inst.export_state("launch-settled")?;
        check(
            &format!(
                "asks {v} launch: once, with no toast or box after it (opened {:?}, toast {:?}, ask {:?})",
                s.opened(),
                s.toast(),
                s.page_ask()
            ),
            s.opened().len() == before + 1 && s.toast().is_none() && s.page_ask().is_none(),
        );

        // Enter on a link the keyboard focused: the page is loaded afresh so nothing was clicked.
        inst.send("RELOAD")?;
        check(&format!("asks {v} launch: the page reloads"), kinds.wait_count("ready", 2, 30));
        inst.send("WAITIDLE")?;
        let before = recorded(inst, "launch-reloaded")?.len();
        inst.send("KEYPAGE Tab")?;
        inst.send("KEYPAGE Enter")?;
        let s = grew(inst, "launch-enter", before)?;
        let last = s.opened().last().copied().unwrap_or_default().to_owned();
        check(
            &format!("asks {v} launch: Enter on a focused mailto: link opens it (got {last:?})"),
            s.opened().len() == before + 1 && last.starts_with("link:mailto:gate@"),
        );

        // A link that asks for a new tab opens the program, not a tab.
        let (before, cards) = (s.opened().len(), s.cards().len());
        click(inst, page_at(70.0, BLANK_TOP))?;
        let s = grew(inst, "launch-blank", before)?;
        inst.send("WAITIDLE")?;
        let after = inst.export_state("launch-blank-settled")?;
        check(
            &format!("asks {v} launch: a target=_blank mailto: link is opened (got {:?})", s.opened().last()),
            s.opened().last().is_some_and(|l| l.starts_with("link:mailto:blank@")),
        );
        check(
            &format!("asks {v} launch: and opens no tab (cards {cards} -> {})", after.cards().len()),
            after.cards().len() == cards && after.opened().len() == before + 1,
        );

        // A link no page may open: a toast, nothing recorded.
        let before = after.opened().len();
        click(inst, page_at(70.0, MSDT_TOP))?;
        let s = inst.export_until("launch-msdt", |s| s.toast().is_some())?;
        check(&format!("asks {v} launch: ms-msdt: toasts (got {:?})", s.toast()), s.toast() == Some(REFUSED_TOAST));
        inst.send("WAITIDLE")?;
        let s = inst.export_state("launch-msdt-settled")?;
        check(
            &format!("asks {v} launch: and is never opened (opened {:?})", s.opened()),
            s.opened().len() == before && !s.opened().iter().any(|l| l.contains("ms-msdt")),
        );
        // The next row's toast waits behind this one, whose 4 s pass only on the frame clock: 1/60 s per export, unless
        // slept.
        inst.send("SLEEP 4")?;
        let s = inst.export_until("launch-msdt-gone", |s| s.toast().is_none())?;

        // A scheme with no program: WebView2 raises only a navigation for it, so the host raises it at its completion.
        let base = s.opened().len();
        click(inst, page_at(70.0, NONE_TOP))?;
        let s = inst.export_until("launch-none", |s| s.toast() == Some(NO_PROGRAM_TOAST))?;
        check(
            &format!("asks {v} launch: a scheme with no program toasts (got {:?})", s.toast()),
            s.toast() == Some(NO_PROGRAM_TOAST),
        );
        check(&format!("asks {v} launch: and opens nothing (opened {:?})", s.opened()), s.opened().len() == base);

        // A mail link from a tab left in the background shows nothing, then or when the tab returns. (Before the next
        // row, whose Block is remembered for the page and would drop it all the same.)
        let before = s.opened().len();
        self.new_tab_on(inst, &kinds, "/launch-later")?;
        check(&format!("asks {v} launch: the later page loads"), kinds.wait_line("later loaded @localhost", 30));
        inst.send("PREVTAB")?;
        inst.send("WAITIDLE")?;
        check(
            &format!("asks {v} launch: and its page goes to the link while hidden"),
            kinds.wait_line("later fired @localhost", 30),
        );
        inst.send("WAITIDLE")?;
        let s = inst.export_state("launch-hidden")?;
        check(
            &format!(
                "asks {v} launch: a background tab's link shows no box and opens nothing (ask {}, opened {:?}, toast {:?})",
                kind_of(&s),
                s.opened(),
                s.toast()
            ),
            kind_of(&s) == "none" && s.opened().len() == before,
        );
        inst.send("NEXTTAB")?;
        inst.send("WAITIDLE")?;
        let s = inst.export_state("launch-returned")?;
        check(
            &format!(
                "asks {v} launch: nor does it wait for the tab's return (ask {}, opened {:?}, toast {:?})",
                kind_of(&s),
                s.opened(),
                s.toast()
            ),
            kind_of(&s) == "none" && s.opened().len() == before,
        );
        // A mail link a page loads into is no click's: the box, and Block opens nothing.
        let before = s.opened().len();
        self.new_tab_on(inst, &kinds, "/launch-load")?;
        let s = shown(inst, "launch-box", "launch")?;
        check(
            &format!("asks {v} launch: a mailto: the page loads into shows the box (got {:?})", s.page_ask()),
            title(&s) == "localhost wants to open Test Program" && items(&s) == ["Block", "Allow"],
        );
        press(inst, "Block")?;
        let s = cleared(inst, "launch-blocked")?;
        inst.send("WAITIDLE")?;
        let s = if s.page_ask().is_none() { inst.export_state("launch-blocked-settled")? } else { s };
        check(
            &format!(
                "asks {v} launch: Block opens nothing (ask {}, opened {:?}, toast {:?})",
                kind_of(&s),
                s.opened(),
                s.toast()
            ),
            kind_of(&s) == "none" && s.opened().len() == before,
        );

        quit(inst, &format!("asks {v} launch"));
        self.launch_redirect()?;
        self.launch_srcdoc()?;
        self.launch_frames()
    }

    /// A link, then an address-bar load, that the server answers with a redirect to a `mailto:` link: the tab ends not
    /// loading, on the page it was on, and the redirect is judged once.
    fn launch_redirect(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("launch-redirect", &kinds, "/launch", false)?;
        let inst = &mut inst;
        check(&format!("asks {v} launch-redirect: the page draws"), kinds.wait_count("ready", 1, 30));
        inst.send("WAITIDLE")?;
        let (id, page) = {
            let s = inst.export_state("launch-redirect-id")?;
            (s.focused_id().to_owned(), s.focused_url().to_owned())
        };
        for (how, base) in [("a clicked link", 0usize), ("an address-bar load", 1)] {
            let known = recorded(inst, "launch-redirect-before")?.len();
            if base == 0 {
                click(inst, page_at(70.0, REDIR_TOP))?;
            } else {
                navigate(inst, &kinds.url("/redir"))?;
            }
            let s =
                inst.export_until("launch-redirect-judged", |s| s.opened().len() > known || s.page_ask().is_some())?;
            inst.send("WAITIDLE")?;
            let s = inst.export_until("launch-redirect-idle", |s| !s.loading(&id)).unwrap_or(s);
            check(&format!("asks {v} launch-redirect: {how} leaves the tab not loading"), !s.loading(&id));
            if base == 0 {
                check(
                    &format!("asks {v} launch-redirect: and on its page (at {})", s.focused_url()),
                    s.focused_url() == page,
                );
                // The redirect is the page's own click: judged once, with the page's origin, so it opens.
                check(
                    &format!("asks {v} launch-redirect: the link is opened once, no box (opened {:?})", s.opened()),
                    s.opened().len() == known + 1 && s.page_ask().is_none() && s.toast().is_none(),
                );
            } else {
                // Typed, so nothing names an asker: judged once, as another origin, so the box.
                check(
                    &format!(
                        "asks {v} launch-redirect: a typed one asks once, no remember tick (ask {:?})",
                        s.page_ask()
                    ),
                    s.opened().len() == known
                        && kind_of(&s) == "launch"
                        && s.page_ask().is_some_and(|a| a["remember"].is_null()),
                );
            }
        }
        quit(inst, &format!("asks {v} launch-redirect"));
        Ok(())
    }

    /// A sandboxed `srcdoc` frame has no origin of its own and is not the page: each of its mail links (own,
    /// `target=_top`, `target=_blank`) shows the box with no remember tick and opens nothing. On both engines the
    /// engine names no initiating origin for the first two and `about:srcdoc` as the opener of the third.
    fn launch_srcdoc(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("launch-srcdoc", &kinds, "/launch-srcdoc", false)?;
        let inst = &mut inst;
        check(&format!("asks {v} launch-srcdoc: the page draws"), kinds.wait_count("ready", 1, 30));
        inst.send("WAITIDLE")?;
        for (what, top) in [("own", MAIL_TOP), ("target=_top", MAIL_TOP + 40.0), ("target=_blank", MAIL_TOP + 80.0)] {
            click(inst, page_at(FRAME_X, top + FRAME_TOP))?;
            let s = shown(inst, "launch-srcdoc-box", "launch")?;
            let ask = s.page_ask().cloned().unwrap_or_default();
            check(
                &format!("asks {v} launch-srcdoc: the frame's {what} link shows the box, no remember tick (got {ask})"),
                ask["remember"].is_null() && s.opened().is_empty(),
            );
            // The frame has no origin of its own: the box does not say the page itself asks.
            check(
                &format!("asks {v} launch-srcdoc: and does not name the page as the asker (title {:?})", title(&s)),
                title(&s) == "Something on localhost wants to open Test Program",
            );
            press(inst, "Block")?;
            cleared(inst, "launch-srcdoc-blocked")?;
        }
        quit(inst, &format!("asks {v} launch-srcdoc"));
        Ok(())
    }

    /// A frame of another site is not the page: the page's own link opens at once, and the frame's `target=_top` link,
    /// its `top.location` and its `target=_blank` link each show the box, never open, and have no remember tick (an
    /// Allow given to the page is not the frame's). A box is answered Block between them.
    fn launch_frames(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("launch-frame", &kinds, "/launch-outer", false)?;
        let inst = &mut inst;
        check(&format!("asks {v} launch-frame: the page and its frame draw"), kinds.wait_count("ready", 2, 30));
        inst.send("WAITIDLE")?;

        click(inst, page_at(70.0, MAIL_TOP))?;
        let s = grew(inst, "launch-frame-own", 0)?;
        inst.send("WAITIDLE")?;
        let s = if s.page_ask().is_none() { inst.export_state("launch-frame-own-settled")? } else { s };
        check(
            &format!(
                "asks {v} launch-frame: the page's own link opens, no box (opened {:?}, ask {:?})",
                s.opened(),
                s.page_ask()
            ),
            s.opened().len() == 1 && s.page_ask().is_none(),
        );
        for (what, top) in
            [("target=_top", MAIL_TOP), ("top.location", MSDT_TOP - 40.0), ("target=_blank", BLANK_TOP + 40.0)]
        {
            click(inst, page_at(FRAME_X, top + FRAME_TOP))?;
            let s = shown(inst, "launch-frame-box", "launch")?;
            let ask = s.page_ask().cloned().unwrap_or_default();
            check(
                &format!("asks {v} launch-frame: the frame's {what} link shows the box, no remember tick (got {ask})"),
                title(&s).starts_with("An embedded page at 127.0.0.1") && ask["remember"].is_null(),
            );
            check(
                &format!("asks {v} launch-frame: and opens nothing (opened {:?})", s.opened()),
                s.opened().len() == 1,
            );
            press(inst, "Block")?;
            cleared(inst, "launch-frame-blocked")?;
        }
        quit(inst, &format!("asks {v} launch-frame"));
        Ok(())
    }
}
