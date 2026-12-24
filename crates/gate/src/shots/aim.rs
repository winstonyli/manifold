//! Finding a card to aim at. A card off the window fails here rather than as a click on empty canvas, which would
//! leave a shot of nothing happening and no error.

use std::io;

use serde_json::Value;

use super::{rect, Shots};
use crate::state::State;

impl Shots {
    /// The first top-level (`place` "top"; else any) card of type `ty` (and engine state `loaded`): the centre of the
    /// part of its rect inside the window, since a card can hang off the edge. Place "chip" is the point where the
    /// jar chip hangs, a fixed number of screen points above the card's bottom-left corner.
    pub(super) fn center(&mut self, ty: &str, place: &str, loaded: Option<bool>) -> io::Result<(i64, i64)> {
        let s = self.state()?;
        let c = s
            .all_cards()
            .iter()
            .find(|c| State::card_is(c, ty, loaded) && (place != "top" || c["group"].is_null()))
            .ok_or_else(|| io::Error::other(format!("no {place} card of type {ty}")))?;
        self.aim(c, place)
    }

    /// The centre of the visible part of card `id`, as `center` aims.
    pub(super) fn center_of(&mut self, id: &str) -> io::Result<(i64, i64)> {
        let s = self.state()?;
        self.aim(s.require_card(id).map_err(io::Error::other)?, "top")
    }

    fn aim(&self, c: &Value, place: &str) -> io::Result<(i64, i64)> {
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let r = rect(c)?;
        if r[2] <= 0.0 || r[0] >= w || r[3] <= 36.0 || r[1] >= h {
            return Err(io::Error::other(format!("the {} card {} is off the window: {r:?}", c["type"], c["id"])));
        }
        Ok(if place == "chip" {
            ((r[0] + 18.0) as i64, (r[3] - 33.0) as i64)
        } else {
            (((r[0].max(0.0) + r[2].min(w)) / 2.0) as i64, ((r[1].max(36.0) + r[3].min(h)) / 2.0) as i64)
        })
    }

    /// A point on empty canvas, wherever this window has some.
    pub(super) fn empty_canvas(&mut self) -> io::Result<(i64, i64)> {
        let at = self.state()?.empty_point(f64::from(self.size.0), f64::from(self.size.1));
        at.map(|(x, y)| (x as i64, y as i64)).ok_or_else(|| io::Error::other("no empty canvas in the window"))
    }

    /// Right-click on empty canvas; fails if no menu opened.
    pub(super) fn menu_at_empty(&mut self) -> io::Result<()> {
        let (x, y) = self.empty_canvas()?;
        self.menu_at(x, y)?;
        if self.menu_open()? {
            return Ok(());
        }
        Err(io::Error::other(format!("a right-click on empty canvas at {x} {y} opened no menu")))
    }

    /// The id of the first top-level card of type `ty` (import gives the seeded nodes fresh ids).
    pub(super) fn card_id(&mut self, ty: &str) -> io::Result<String> {
        let s = self.state()?;
        s.all_cards()
            .iter()
            .find(|c| State::card_is(c, ty, None) && c["group"].is_null())
            .and_then(|c| c["id"].as_str().map(str::to_string))
            .ok_or_else(|| io::Error::other(format!("no top-level card of type {ty}")))
    }
}
