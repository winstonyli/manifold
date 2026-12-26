//! The `menu` row of `gate asks` (spec 2026-12-24-menu-print-design, section 1): a right-click on the page is held by
//! the engine until the app answers, and the app draws the menu (`EXPORTSTATE`'s `page_ask`, `kind: "menu"`). Rows, on
//! `kinds`' `/menu` pages: a right-click on a link shows the link rows; a second one on the text box replaces that menu
//! with the text rows, and "Select All" makes the page report the box's selection (so a run never touches the
//! clipboard: no row here picks Copy, Cut, Copy Image or a copy-address row); a page that cancels `contextmenu` shows
//! no menu while one that does not still does; a navigation with a menu open clears it, and the next right-click works.
//! `menu-img` right-clicks an image the gate serves and lists its rows; on CEF, the one engine that offers them, it
//! then picks Save Image and Save Link and reads the saved files.

use std::io;

use crate::check::check;
use crate::instance::{download_dir, Instance};
use crate::state::{State, CHROME_HEIGHT};

use super::kinds::{click_named, items, page_at, Kinds, IMAGE_PNG, SAVED_TEXT};
use super::{cleared, kind_of, quit, shown, Run};

/// The tops of the pages' elements, and the text box's middle.
const LINK_TOP: f64 = 10.0;
const BOX_TOP: f64 = 50.0;
const BOX_X: f64 = 500.0;

/// A right-click at `at`: the pointer moves there, then a right press and release (the way the app opens a menu).
fn right_click(inst: &mut Instance, at: (f64, f64)) -> io::Result<()> {
    inst.send(&format!("MOUSEMOVE {:.0} {:.0}", at.0, at.1))?;
    inst.send(&format!("MOUSEDOWN {:.0} {:.0} right", at.0, at.1))?;
    inst.send(&format!("MOUSEUP {:.0} {:.0} right", at.0, at.1))
}

fn has(s: &State, label: &str) -> bool {
    items(s).iter().any(|i| i == label)
}

impl Run<'_> {
    /// The rows in the file's header.
    pub(super) fn menu(&self) -> io::Result<()> {
        self.menu_rows()?;
        self.menu_cancelled()?;
        self.menu_at()?;
        self.menu_image()?;
        self.menu_navigation()
    }

    /// A right-click on an image the gate's server sends lists the image rows, and Escape closes it. Save Image and
    /// Save Link are the engine's commands on CEF only (WebView2's open a Save As window of their own, so they are
    /// not offered there, `webview2`'s `ask/menu.rs`): there each is picked, and saves the server's bytes in the
    /// profile's download folder under one finished card.
    fn menu_image(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("menu-img", &kinds, "/menu-img", false)?;
        let inst = &mut inst;
        check(&format!("asks {v} menu-img: the page draws"), kinds.wait_count("ready", 1, 30));
        inst.send("WAITIDLE")?;

        right_click(inst, page_at(70.0, LINK_TOP))?;
        let s = shown(inst, "menu-img-shown", "menu")?;
        let rows = items(&s);
        for want in ["Open Image in New Tab", "Copy Image", "Copy Image Address"] {
            check(&format!("asks {v} menu-img: the image rows list {want} (got {rows:?})"), has(&s, want));
        }
        let save = v == "cef";
        check(
            &format!("asks {v} menu-img: Save Image is listed only on cef (got {rows:?})"),
            has(&s, "Save Image") == save,
        );
        inst.send("ESCAPE")?;
        cleared(inst, "menu-img-gone")?;
        if save {
            let folder = download_dir(&self.work.join(format!("appdata-asks-menu-img-{v}")))?;
            for (row, top, file, bytes) in
                [("Save Image", LINK_TOP, "img.png", &IMAGE_PNG[..]), ("Save Link", BOX_TOP, "saved.txt", SAVED_TEXT)]
            {
                right_click(inst, page_at(70.0, top))?;
                click_named(inst, row)?;
                let (url, path) = (kinds.url(&format!("/{file}")), folder.join(file));
                let done = |s: &State| {
                    matches!(s.downloads_from(&url)[..], [d] if d["completed"] == true
                        && d["path"] == path.to_string_lossy().as_ref())
                };
                let s = inst.export_until("menu-img-saved", done)?;
                check(
                    &format!(
                        "asks {v} menu-img: {row} makes one finished card for {file} (got {:?})",
                        s.downloads_from(&url)
                    ),
                    done(&s),
                );
                let saved = std::fs::read(&path);
                check(
                    &format!("asks {v} menu-img: {row} saved the server's bytes (got {saved:?})"),
                    saved.as_ref().is_ok_and(|got| got == bytes),
                );
            }
        }
        quit(inst, &format!("asks {v} menu-img"));
        Ok(())
    }

    /// A link, then the text box over it, then Select All.
    fn menu_rows(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("menu", &kinds, "/menu", false)?;
        let inst = &mut inst;
        check(&format!("asks {v} menu: the page draws"), kinds.wait_count("ready", 1, 30));
        inst.send("WAITIDLE")?;

        right_click(inst, page_at(70.0, LINK_TOP))?;
        let s = shown(inst, "menu-link", "menu")?;
        check(
            &format!("asks {v} menu: a right-click on a link shows the link rows (got {:?})", items(&s)),
            kind_of(&s) == "menu" && has(&s, "Open in New Tab") && has(&s, "Copy Link Address"),
        );
        check(&format!("asks {v} menu: and the page saw it"), kinds.wait_line("ctx link @localhost", 10));

        // The menu holds the page's pointer: a right-click outside it closes it and opens the page's own there.
        right_click(inst, page_at(BOX_X, BOX_TOP))?;
        let s = inst.export_until("menu-box", |s| has(s, "Select All"))?;
        check(
            &format!("asks {v} menu: a second right-click elsewhere replaces the first menu (got {:?})", items(&s)),
            has(&s, "Select All") && !has(&s, "Open in New Tab"),
        );
        check(&format!("asks {v} menu: and the page saw that one"), kinds.wait_line("ctx box @localhost", 10));

        click_named(inst, "Select All")?;
        check(
            &format!("asks {v} menu: Select All makes the page report its selection"),
            kinds.wait_line("sel 0-9 @localhost", 10),
        );
        let s = cleared(inst, "menu-answered")?;
        check(&format!("asks {v} menu: and the menu is gone (got {})", kind_of(&s)), kind_of(&s) == "none");
        quit(inst, &format!("asks {v} menu"));
        Ok(())
    }

    /// The menu opens at the click whatever the display scale and the page zoom: the ask's `at` (the debug export's
    /// `page_ask.at`) is the click's surface point, the window point less the chrome. A page with nothing at the point
    /// gets the page menu all the same. Each case resets the zoom first.
    fn menu_at(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("menu-at", &kinds, "/menu-at", false)?;
        let inst = &mut inst;
        check(&format!("asks {v} menu-at: the page draws"), kinds.wait_count("ready", 1, 30));
        inst.send("WAITIDLE")?;
        // (scale, zoom keys): 1.5 is five steps in, 0.8 is two out, each of 0.1.
        for (scale, zoom_in, zoom_out) in [(1.0, 5, 0), (1.0, 0, 2), (1.25, 5, 0)] {
            inst.send(&format!("SCALE {scale}"))?;
            inst.send("ZOOMRESET")?;
            (0..zoom_in).try_for_each(|_| inst.send("ZOOMIN"))?;
            (0..zoom_out).try_for_each(|_| inst.send("ZOOMOUT"))?;
            inst.send("WAITIDLE")?;
            // The page's own ratio shows the scale and the zoom both took hold before the click.
            let ratio = scale * (1.0 + 0.1 * f64::from(zoom_in - zoom_out));
            let seen = || {
                kinds.lines().iter().rev().find_map(|l| l.strip_prefix("dpr ")?.split(' ').next()?.parse::<f64>().ok())
            };
            let took = crate::instance::poll("the ratio", std::time::Duration::from_secs(20), || {
                seen().is_some_and(|r| (r - ratio).abs() < 0.01)
            })
            .is_ok();
            check(&format!("asks {v} menu-at: the page's devicePixelRatio is {ratio} (got {:?})", seen()), took);
            let ppp = inst.export_until("menu-at-ppp", |s| s.ppp() == scale)?.ppp();
            let chrome = (CHROME_HEIGHT * ppp).round();
            let click = (400.0, chrome + 300.0);
            right_click(inst, click)?;
            let s = shown(inst, "menu-at-shown", "menu")?;
            let at: Vec<f64> = s
                .page_ask()
                .and_then(|a| a["at"].as_array())
                .map_or(vec![], |a| a.iter().filter_map(serde_json::Value::as_f64).collect());
            let near = |got: f64, want: f64| (got - want).abs() <= 1.5;
            check(
                &format!(
                    "asks {v} menu-at: at scale {scale}, zoom {zoom_in} in {zoom_out} out, the menu is at the click (got {at:?}, want [400, 300])"
                ),
                at.len() == 2 && near(at[0], click.0) && near(at[1], click.1 - chrome),
            );
            inst.send("ESCAPE")?;
            cleared(inst, "menu-at-gone")?;
        }
        quit(inst, &format!("asks {v} menu-at"));
        Ok(())
    }

    /// A page that cancels `contextmenu` shows none; a link below it on the same page still does.
    fn menu_cancelled(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("menu-cancel", &kinds, "/menu-cancel", false)?;
        let inst = &mut inst;
        check(&format!("asks {v} menu-cancel: the page draws"), kinds.wait_count("ready", 1, 30));
        inst.send("WAITIDLE")?;

        right_click(inst, page_at(70.0, LINK_TOP))?;
        check(&format!("asks {v} menu-cancel: the page cancelled it"), kinds.wait_line("ctx cancelled @localhost", 10));
        inst.send("WAITIDLE")?;
        let s = inst.export_state("menu-cancel-after")?;
        check(&format!("asks {v} menu-cancel: and no menu shows (got {:?})", s.page_ask()), kind_of(&s) == "none");

        right_click(inst, page_at(70.0, BOX_TOP))?;
        let s = shown(inst, "menu-cancel-link", "menu")?;
        check(
            &format!("asks {v} menu-cancel: a link the page left alone still shows one (got {:?})", items(&s)),
            has(&s, "Copy Link Address"),
        );
        quit(inst, &format!("asks {v} menu-cancel"));
        Ok(())
    }

    /// The page moves itself while the engine holds its menu: the menu goes, and the next right-click on the new page
    /// shows one.
    fn menu_navigation(&self) -> io::Result<()> {
        let (v, kinds) = (self.view, Kinds::start()?);
        let mut inst = self.open("menu-go", &kinds, "/menu-go", false)?;
        let inst = &mut inst;
        check(&format!("asks {v} menu-go: the page draws"), kinds.wait_count("ready", 1, 30));
        inst.send("WAITIDLE")?;

        right_click(inst, page_at(70.0, LINK_TOP))?;
        let s = shown(inst, "menu-go-shown", "menu")?;
        check(&format!("asks {v} menu-go: the menu shows (got {})", kind_of(&s)), kind_of(&s) == "menu");
        // The page waits for this: the menu is held for as long as the machine needs to show it.
        kinds.release();
        check(&format!("asks {v} menu-go: the page then moves"), kinds.wait_count("ready", 2, 30));
        let s = cleared(inst, "menu-go-cleared")?;
        check(&format!("asks {v} menu-go: and the menu is gone (got {})", kind_of(&s)), kind_of(&s) == "none");

        inst.send("WAITIDLE")?;
        right_click(inst, page_at(70.0, LINK_TOP))?;
        let s = shown(inst, "menu-go-again", "menu")?;
        check(
            &format!("asks {v} menu-go: the next right-click shows a menu (got {:?})", items(&s)),
            has(&s, "Copy Link Address"),
        );
        quit(inst, &format!("asks {v} menu-go"));
        Ok(())
    }
}
