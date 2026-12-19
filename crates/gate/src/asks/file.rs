//! The file-ask rows of `gate asks`, on `kinds`' `/file` page (`<input type=file accept="image/*">` and a folder
//! input): `file` (a png card beside the tab is listed and picked, and the page gets its name and size; the folder
//! input is a folder ask with no rows on WebView2 and the `Picker` toast on CEF, `EXPECT`'s `folder-asks`) and
//! `file-nav` (an unanswered chooser, a move to another site, and the next chooser asks again: interception survives
//! the new process; then a close with a file ask up).

use std::io;

use crate::check::check;
use crate::state::State;

use super::kinds::{arrived, closed, items, page_at, press, rest, Kinds, PICKER_TOAST};
use super::{cleared, click, expects, kind_of, shown, Run};

/// The png card's file name; the card's row is named from it.
const PNG: &str = "asks-pick-me.png";

impl Run<'_> {
    /// A 4 x 4 png in the work dir, added as a card (`ADDFILE`, at the level the tab is on); its size.
    fn add_png(&self, inst: &mut crate::instance::Instance) -> io::Result<u64> {
        let path = self.work.join(PNG);
        image::RgbImage::from_pixel(4, 4, image::Rgb([0xd7, 0xa2, 0x4a])).save(&path).map_err(io::Error::other)?;
        inst.send(&format!("ADDFILE {}", path.display()))?;
        inst.send("WAITIDLE")?;
        Ok(std::fs::metadata(&path)?.len())
    }

    /// Picks the png card of the shown file ask as a user would: a click on its row only selects it, then Upload is
    /// pressed once the guard has rested on it (`kinds::press`); the row's label.
    fn pick_png(&self, inst: &mut crate::instance::Instance, s: &State) -> io::Result<String> {
        let label = items(s)
            .into_iter()
            .find(|l| l.contains("pick-me"))
            .ok_or_else(|| io::Error::other(format!("no row names the png card (ask {:?})", s.page_ask())))?;
        inst.click_control(&label)?;
        press(inst, "Upload")?;
        Ok(label)
    }

    /// A file ask lists the png card, picking it gives the page its name and size, and the folder input is refused by
    /// the engine's own limit (`EXPECT`'s `folder-asks`).
    pub(super) fn file(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("file", &kinds, "/file", false)?;
        let inst = &mut inst;
        let size = self.add_png(inst)?;

        click(inst, page_at(40.0, 10.0))?;
        let s = shown(inst, "file-ask", "file")?;
        let ask = s.page_ask().cloned().unwrap_or_default();
        check(
            &format!("asks {v} file: the input raises a single-file ask listing the png card (got {ask})"),
            ask["kind"] == "file"
                && ask["multiple"] == false
                && ask["folder"] == false
                && items(&s).iter().any(|l| l.contains("pick-me")),
        );
        self.pick_png(inst, &s)?;
        check(
            &format!("asks {v} file: picking the card gives the page its name and size ({PNG}:{size})"),
            kinds.wait_line(&format!("change f1 {PNG}:{size} @localhost"), 20),
        );
        check(&format!("asks {v} file: and the ask is gone"), cleared(inst, "file-picked")?.page_ask().is_none());

        click(inst, page_at(40.0, 50.0))?;
        if expects("folder-asks", v) {
            let s = shown(inst, "folder-ask", "file")?;
            let ask = s.page_ask().cloned().unwrap_or_default();
            check(
                &format!("asks {v} file: the folder input raises a folder ask with no rows (got {ask})"),
                ask["kind"] == "file" && ask["folder"] == true && items(&s).is_empty(),
            );
            rest(inst, 0.6)?;
            inst.send("ESCAPE")?;
            check(
                &format!("asks {v} file: Escape cancels it"),
                cleared(inst, "folder-cancelled")?.page_ask().is_none(),
            );
            // Whether the engine tells the page of a cancelled chooser is its own (WebView2 does not, recorded here);
            // the chooser must still work after one.
            let cancelled = kinds.wait_line("cancel f3 @localhost", 5);
            println!("    asks {v} file: the page saw the folder input cancel: {cancelled}");
            click(inst, page_at(40.0, 10.0))?;
            let s = shown(inst, "folder-then-file", "file")?;
            check(
                &format!("asks {v} file: a file chooser asks again after the folder one was cancelled"),
                items(&s).iter().any(|l| l.contains("pick-me")),
            );
            rest(inst, 0.6)?;
            inst.send("ESCAPE")?;
            check(
                &format!("asks {v} file: and Escape cancels that"),
                cleared(inst, "folder-then-file-cancelled")?.page_ask().is_none(),
            );
        } else {
            let s = inst.export_until("folder-toast", |s| s.toast() == Some(PICKER_TOAST))?;
            check(
                &format!("asks {v} file: the folder input is refused with a toast (toast {:?})", s.toast()),
                s.toast() == Some(PICKER_TOAST) && s.page_ask().is_none(),
            );
            check(
                &format!("asks {v} file: and the page sees the folder input cancel"),
                kinds.wait_line("cancel f3 @localhost", 20),
            );
        }
        super::quit(inst, &format!("asks {v} file"));
        Ok(())
    }

    /// A chooser left open, the app moves the tab to the other site, and its chooser asks again and answers; then a
    /// third chooser is up when the tab closes, and the app still exits cleanly.
    pub(super) fn file_nav(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("file-nav", &kinds, "/file", false)?;
        let inst = &mut inst;
        let size = self.add_png(inst)?;

        click(inst, page_at(40.0, 10.0))?;
        let s = shown(inst, "file-nav-first", "file")?;
        check(&format!("asks {v} file-nav: the first chooser asks (got {:?})", s.page_ask()), kind_of(&s) == "file");
        super::kinds::navigate(inst, &kinds.ip_url("/file"))?;
        let s = arrived(inst, "file-nav-arrived", &kinds.ip_url(""))?;
        check(
            &format!("asks {v} file-nav: the tab moves (at {})", s.focused_url()),
            s.focused_url().starts_with(&kinds.ip_url("")),
        );
        check(&format!("asks {v} file-nav: the other site's page loads"), kinds.wait_count("ready 127.0.0.1", 1, 30));
        check(
            &format!("asks {v} file-nav: the move withdraws the first ask"),
            cleared(inst, "file-nav-withdrawn")?.page_ask().is_none(),
        );

        click(inst, page_at(40.0, 10.0))?;
        let s = shown(inst, "file-nav-second", "file")?;
        check(
            &format!(
                "asks {v} file-nav: a chooser on the new site asks again (got {:?}; the page saw {} click)",
                s.page_ask(),
                kinds.count("click f1 @127.0.0.1")
            ),
            items(&s).iter().any(|l| l.contains("pick-me")),
        );
        self.pick_png(inst, &s)?;
        check(
            &format!("asks {v} file-nav: and its answer reaches the new site's page"),
            kinds.wait_line(&format!("change f1 {PNG}:{size} @127.0.0.1"), 20),
        );
        check(
            &format!("asks {v} file-nav: and the ask is gone"),
            cleared(inst, "file-nav-picked")?.page_ask().is_none(),
        );

        click(inst, page_at(40.0, 10.0))?;
        let s = shown(inst, "file-nav-third", "file")?;
        check(&format!("asks {v} file-nav: a third chooser asks (got {:?})", s.page_ask()), kind_of(&s) == "file");
        check(
            &format!("asks {v} file-nav: a close with a file ask up closes the tab"),
            closed(inst, "file-nav-closed")?,
        );
        super::quit(inst, &format!("asks {v} file-nav"));
        Ok(())
    }
}
