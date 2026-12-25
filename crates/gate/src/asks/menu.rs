//! The `menu` row of `gate asks` (spec 2026-12-24-menu-print-design, section 1): a right-click on the page is held by
//! the engine until the app answers, and the app draws the menu (`EXPORTSTATE`'s `page_ask`, `kind: "menu"`). Rows, on
//! `kinds`' `/menu` pages: a right-click on a link shows the link rows; a second one on the text box replaces that menu
//! with the text rows, and "Select All" makes the page report the box's selection (so a run never touches the
//! clipboard: no row here picks Copy, Cut or a copy-address row); a page that cancels `contextmenu` shows no menu while
//! one that does not still does; a navigation with a menu open clears it, and the next right-click works.

use std::io;

use crate::check::check;
use crate::instance::Instance;
use crate::state::State;

use super::kinds::{click_named, items, page_at, Kinds};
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
        self.menu_navigation()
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
