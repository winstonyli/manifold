//! `mouse-regress`: mouse behaviour that the Tab-focus model must not disturb, asserted rather than shot.

use std::io;

use super::{rect, Shots};
use crate::check::check_eq;
use crate::state::{State, NOTE};

impl Shots {
    /// Mouse behaviour that the Tab-focus model must not disturb, asserted rather than shot: dragging a card moves
    /// it, middle-click closes it.
    pub(super) fn mouse_regress(&mut self) -> io::Result<()> {
        let note_rect = |s: &mut Self| -> io::Result<[i64; 4]> {
            let st = s.state()?;
            let c = st
                .all_cards()
                .iter()
                .find(|c| State::card_is(c, NOTE, None))
                .ok_or_else(|| io::Error::other("no note"))?;
            Ok(rect(c)?.map(|v| v as i64))
        };
        let drag = |s: &mut Self, (cx, cy): (i64, i64), (dx, dy): (i64, i64)| -> io::Result<()> {
            send!(
                s,
                format!("MOUSEMOVE {cx} {cy}"),
                format!("MOUSEDOWN {cx} {cy}"),
                format!("MOUSEMOVE {} {}", cx + dx / 3, cy + dy / 3),
                format!("MOUSEMOVE {} {}", cx + dx * 2 / 3, cy + dy * 2 / 3),
                format!("MOUSEMOVE {} {}", cx + dx, cy + dy),
                format!("MOUSEUP {} {}", cx + dx, cy + dy),
                "WAITIDLE"
            )
        };
        let [x0, y0, x1, y1] = note_rect(self)?;
        drag(self, ((x0 + x1) / 2, (y0 + y1) / 2), (90, 45))?;
        let [n0, m0, n1, m1] = note_rect(self)?;
        check_eq("drag moves the card by the drag distance", "90,45".to_string(), format!("{},{}", n0 - x0, m0 - y0));
        // Back where it was, so the layout after this view is the one before it.
        drag(self, ((n0 + n1) / 2, (m0 + m1) / 2), (-90, -45))?;
        let [n0, m0, n1, m1] = note_rect(self)?;
        let before = self.card_count()?;
        let (mx, my) = ((n0 + n1) / 2, (m0 + m1) / 2);
        send!(
            self,
            format!("MOUSEMOVE {mx} {my}"),
            format!("MOUSEDOWN {mx} {my} middle"),
            format!("MOUSEUP {mx} {my} middle"),
            "WAITIDLE"
        )?;
        check_eq("middle-click closes the card", before - 1, self.card_count()?);
        self.reset()
    }
}
