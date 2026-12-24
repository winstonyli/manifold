//! The views driven from the keyboard: Tab to a card by its name, then what its keys do there.

use std::io;

use super::Shots;
use crate::check::check;

impl Shots {
    pub(super) fn keyboard_views(&mut self) -> io::Result<()> {
        // A click focuses the group card without entering it; Enter then does what a double-click does.
        self.view("graph-enter-group", |s| {
            s.tab_to("Group: ")?;
            s.shot("graph-enter-group-click")?;
            send!(s, "ENTER")?;
            s.shot("graph-enter-group")?;
            s.reset()
        })?;
        // Tab to the JSON card and Enter: the level opens with its root card focused.
        self.view("graph-enter-json", |s| {
            s.tab_to("JSON: ")?;
            send!(s, "ENTER")?;
            s.shot("graph-enter-json")?;
            s.reset()
        })?;
        // The menu opens on the focused card.
        self.view("graph-menu-key", |s| {
            s.tab_to("Tab: ")?;
            send!(s, "SHIFTF10", "WAITIDLE")?;
            check("Shift+F10 on a Tab-focused card opens its menu", s.menu_open()?);
            s.shot("graph-menu-key-open")?;
            send!(s, "TABKEY")?;
            s.shot("graph-menu-key-tab")?;
            // Still open: Down through the rows.
            for i in 1..=5 {
                send!(s, "ARROWDOWN")?;
                s.shot(&format!("graph-menu-key-down{i}"))?;
            }
            send!(s, "ESCAPE")?;
            s.shot("graph-menu-key-closed")?;
            s.reset()?;
            // Keys sent back to back act in order, as with a wait between each: Down, Down, Enter opens the same page.
            let page = |s: &mut Self, keys: &[&str]| -> io::Result<Vec<String>> {
                s.tab_to("Tab: ")?;
                send!(s, "SHIFTF10", "WAITIDLE", "TABKEY", "WAITIDLE")?;
                s.send_all(&keys.iter().map(|k| k.to_string()).collect::<Vec<_>>())?;
                send!(s, "WAITIDLE")?;
                let names = s.state()?.popup_controls().iter().map(|c| c["name"].to_string()).collect();
                send!(s, "ESCAPE", "WAITIDLE", "ESCAPE", "WAITIDLE", "ESCAPE", "WAITIDLE")?;
                s.reset()?;
                Ok(names)
            };
            let paced = page(s, &["ARROWDOWN", "WAITIDLE", "ARROWDOWN", "WAITIDLE", "ENTER"])?;
            let burst = page(s, &["ARROWDOWN", "ARROWDOWN", "ENTER"])?;
            println!("Down Down Enter, paced: {paced:?}; back to back: {burst:?}");
            check("Down, Down, Enter sent back to back open the page they do with a wait between", burst == paced);
            Ok(())
        })?;
        // Space on a Tab-focused tab card selects it (and Space again clears it).
        self.view("graph-select-key", |s| {
            s.tab_to("Tab: ")?;
            send!(s, "SPACEKEY")?;
            s.shot("graph-select-key-on")?;
            send!(s, "SPACEKEY")?;
            s.shot("graph-select-key-off")?;
            // Two more cards selected, by name (both on screen): the selection bar sits on a box around both.
            s.tab_to("JSON: ")?;
            send!(s, "SPACEKEY", "WAITIDLE")?;
            s.tab_to("Group: ")?;
            send!(s, "SPACEKEY", "WAITIDLE")?;
            let selected = s.state()?.0["selected"].as_array().map_or(0, Vec::len);
            check(
                &format!("Space on the JSON card and on the Group selects both ({selected} selected)"),
                selected == 2,
            );
            s.shot("graph-select-key-two")?;
            // Pinned: the bar's pin goes accent, and each card keeps its passive pin mark.
            send!(s, "TOGGLEPIN")?;
            s.shot("graph-select-key-pinned")?;
            send!(s, "TOGGLEPIN", "WAITIDLE")?;
            s.reset()
        })?;
        // Over `LOD_SIMPLIFY_COUNT` cards the graph draws simple: a pinned card shows its accent dot, not the glyph.
        // The new notes are the ones pinned, by id: a pin writes the card's drawn position into the document and
        // unpin leaves it there, so a seeded card pinned here (the first in Tab order among 77, which varied between
        // launches) kept its dense-layout spot and moved the layout of every view after this one (2026-11-13).
        self.view("graph-pinned-dense", |s| {
            let before = s.session()?;
            for _ in 0..70 {
                send!(s, "NEWNOTE")?;
            }
            s.settle()?;
            // The last note opens in its editor; a click elsewhere ends the edit (Escape would show the key hints).
            let (x, y) = s.empty_canvas()?;
            s.click(x, y)?;
            send!(s, "MOUSEMOVE 5 790")?;
            let notes = super::session::new_ids(&before, &s.session()?);
            // Unselected after, so the shot shows the pins, not the selection's box; the fit frames all 77 cards.
            send!(s, format!("SELECTCARDS {}", notes.join(" ")), "WAITIDLE", "TOGGLEPIN", "SELECTCARDS", "WAITIDLE")?;
            send!(s, "FITVIEW", "WAITIDLE")?;
            s.settle()?;
            s.shot("graph-pinned-dense")?;
            // The notes would reach every view after this one; they go before the fit, so it frames the seeded cards.
            s.restore(&before)?;
            send!(s, "FITVIEW", "WAITIDLE")?;
            s.reset()
        })?;
        // Shift+Tab walks back out of the cards through the canvas, a stop with no name, to the bar's last control; Tab
        // comes back the same way.
        self.view("graph-shift-tab", |s| {
            let focus = |s: &mut Self| -> io::Result<Vec<String>> {
                Ok(s.state()?.selected_controls().into_iter().map(|c| c.name.clone()).collect())
            };
            send!(s, "DIGITKEY 1", "WAITIDLE")?;
            let card = focus(s)?;
            send!(s, "TABKEY shift", "WAITIDLE")?;
            let canvas = s.state()?.focus();
            send!(s, "TABKEY shift", "WAITIDLE")?;
            let bar = focus(s)?;
            println!("Shift+Tab twice from {card:?} went to {bar:?}");
            check("Digit 1 focuses the first card", !card.is_empty());
            check("Shift+Tab leaves the first card", canvas.is_some());
            check("A second Shift+Tab reaches a named control", !bar.is_empty() && bar != card);
            send!(s, "TABKEY", "WAITIDLE", "TABKEY", "WAITIDLE")?;
            check("Two Tabs come back to the first card", focus(s)? == card);
            s.reset()
        })?;
        // Tab to the Note card and Enter: the note starts editing; Escape ends it and Enter edits again (focus
        // returned to the card).
        self.view("note-key", |s| {
            s.tab_to("Note: ")?;
            send!(s, "ENTER", "WAITIDLE")?;
            check("Enter on the Note card starts editing", s.editing()?);
            s.shot("note-key-editing")?;
            send!(s, "ESCAPE", "WAITIDLE")?;
            check("Escape ends editing", !s.editing()?);
            send!(s, "ENTER", "WAITIDLE")?;
            check("Enter edits again, so focus returned to the card", s.editing()?);
            s.reset()
        })?;
        // Enter the JSON level by keyboard in a small window (so some cards are off screen) and Tab through every
        // card after the root: each Tab must select a new card, off-screen ones included (zoomed in so they are).
        self.view("json-tab-offscreen", |s| {
            let sel = |s: &mut Self| -> io::Result<(String, usize)> {
                let st = s.state()?;
                let j = &st.0["json_level"];
                Ok((j["selected"].to_string(), j["cards"].as_array().map_or(0, Vec::len)))
            };
            s.tab_to("JSON: ")?;
            send!(s, "ENTER", "WAITIDLE")?;
            // Zoomed in, the cards other than the root fall off screen.
            send!(
                s,
                "ZOOMIN",
                "ZOOMIN",
                "ZOOMIN",
                "MOUSEMOVE 700 650",
                "MOUSEDOWN 700 650",
                "MOUSEMOVE 400 650",
                "MOUSEMOVE 100 650",
                "MOUSEUP 100 650",
                "MOUSEMOVE 100 650",
                "MOUSEMOVE 5 790",
                "WAITIDLE"
            )?;
            s.settle()?;
            s.shot("json-tab-offscreen-before")?;
            let total = sel(s)?.1;
            let mut seen = Vec::new();
            for _ in 1..total {
                send!(s, "TABKEY", "WAITIDLE")?;
                s.settle()?;
                seen.push(sel(s)?.0);
            }
            println!("selected after each Tab: {} (cards: {total})", seen.join(" "));
            seen.sort();
            seen.dedup();
            check(
                &format!("Tab reached {} of {} JSON cards after the root", seen.len(), total.saturating_sub(1)),
                total > 1 && seen.len() >= total - 1,
            );
            s.shot("json-tab-offscreen")?;
            s.reset()
        })?;
        // Digits jump to the card with that badge number, so Enter on the Note's starts editing. Which number the Note
        // has follows the layout, so each digit is tried in turn. (Tab order is not badge order: Tab also stops on a
        // card's jar chip.)
        self.view("digit-jump", |s| {
            let focus = |s: &mut Self| -> io::Result<Vec<String>> {
                Ok(s.state()?.selected_controls().into_iter().map(|c| c.name.clone()).collect())
            };
            let (mut found, mut seen) = (None, Vec::new());
            for n in 1..=9 {
                s.reset()?;
                send!(s, format!("DIGITKEY {n}"), "WAITIDLE")?;
                let names = focus(s)?;
                if names.iter().any(|name| name.starts_with("Note: ")) {
                    found = Some(n);
                    break;
                }
                seen.push(format!("{n} {names:?}"));
            }
            let Some(n) = found else {
                return Err(io::Error::other(format!("no digit focuses the Note card: {}", seen.join(", "))));
            };
            s.shot("digit-jump")?;
            send!(s, "ENTER", "WAITIDLE")?;
            check(&format!("Enter on card {n}, the Note, edits it"), s.editing()?);
            s.reset()
        })
    }
}
