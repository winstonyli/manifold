//! Same-point moves that make WebView2 show a cursor the page changed under a still pointer.
//!
//! WebView2 raises `CursorChanged` only while it handles a `SendMouseInput` call: a cursor the renderer settles after
//! that call returns (the hit test of a move sent just after a tab is shown, a link scrolled under the pointer by the
//! wheel, a page that restyles on a click or a key) is held until the next mouse input, so with the pointer at rest it
//! never shows (spec 2026-11-12-pointer-leave-design, "WebView2's held cursor"). Every input event re-arms two moves at
//! the last pointer point; WebView2 does not pass a same-point move on to the page, so the page sees nothing, and the
//! held cursor comes out with it.

use std::time::{Duration, Instant};

/// When the moves go out after an input. Flushing every 50 ms, a cursor held after a tab is shown came out 50-150 ms
/// after the input and one held after a wheel notch at 550 ms, in each of 3 runs; a move with nothing held raised no
/// `CursorChanged`, so an early move costs nothing (gate `cursor`, run `2026-11-13-webview2-cursor-hold-measure`).
pub const DELAYS: [Duration; 2] = [Duration::from_millis(300), Duration::from_millis(1000)];

/// Where the pointer last was in the view, with the buttons and modifiers held there (protocol `buttons` and
/// `modifiers` sets), so a move never tells the page a held button was let go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
    pub buttons: u8,
    pub modifiers: u8,
}

/// The last point and the moves still due there.
#[derive(Debug, Default)]
pub struct Flush {
    point: Option<Point>,
    /// Ascending; the next is first.
    due: Vec<Instant>,
}

impl Flush {
    /// A mouse input at `point`: the moves go there from now on.
    pub fn note(&mut self, point: Point, now: Instant) {
        self.point = Some(point);
        self.rearm(now);
    }

    /// The buttons held at the last point.
    pub fn buttons(&self) -> u8 {
        self.point.map_or(0, |p| p.buttons)
    }

    /// A key with the modifiers now held: the moves restart at the last point and carry them.
    pub fn keyed(&mut self, modifiers: u8, now: Instant) {
        if let Some(point) = &mut self.point {
            point.modifiers = modifiers;
        }
        self.rearm(now);
    }

    /// An input with no point (a character): the moves restart at the last point, if there is one.
    pub fn rearm(&mut self, now: Instant) {
        self.due.clear();
        if self.point.is_some() {
            self.due.extend(DELAYS.map(|d| now + d));
        }
    }

    /// The pointer left the view, or the view was hidden: no point, nothing due.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    /// The point to move to if a move is due at `now`, spending every move due by then.
    pub fn take_due(&mut self, now: Instant) -> Option<Point> {
        let spent = self.due.iter().take_while(|&&t| t <= now).count();
        self.due.drain(..spent);
        if spent > 0 {
            self.point
        } else {
            None
        }
    }

    /// When the next move is due.
    pub fn next(&self) -> Option<Instant> {
        self.due.first().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: Point = Point { x: 10, y: 20, buttons: 0, modifiers: 0 };

    #[test]
    fn an_input_arms_one_move_per_delay_at_its_point() {
        let (mut flush, now) = (Flush::default(), Instant::now());
        flush.note(AT, now);
        assert_eq!((flush.take_due(now), flush.next()), (None, Some(now + DELAYS[0])));
        assert_eq!((flush.take_due(now + DELAYS[0]), flush.next()), (Some(AT), Some(now + DELAYS[1])));
        assert_eq!((flush.take_due(now + DELAYS[1]), flush.next()), (Some(AT), None));
        assert_eq!(flush.take_due(now + DELAYS[1] * 2), None);
    }

    #[test]
    fn a_late_turn_sends_one_move_for_every_move_due() {
        let (mut flush, now) = (Flush::default(), Instant::now());
        flush.note(AT, now);
        assert_eq!((flush.take_due(now + DELAYS[1]), flush.next()), (Some(AT), None));
    }

    #[test]
    fn a_later_input_restarts_the_moves_at_its_point() {
        let (mut flush, now) = (Flush::default(), Instant::now());
        flush.note(AT, now);
        let (there, later) = (Point { x: 30, ..AT }, now + DELAYS[0] / 2);
        flush.note(there, later);
        assert_eq!(flush.next(), Some(later + DELAYS[0]));
        assert_eq!(flush.take_due(later + DELAYS[0]), Some(there));
    }

    #[test]
    fn a_key_rearms_at_the_last_point_and_with_none_arms_nothing() {
        let (mut flush, now) = (Flush::default(), Instant::now());
        flush.rearm(now);
        assert_eq!(flush.next(), None);
        flush.note(AT, now);
        assert_eq!(flush.take_due(now + DELAYS[1]), Some(AT));
        let later = now + DELAYS[1] * 2;
        flush.rearm(later);
        assert_eq!((flush.next(), flush.take_due(later + DELAYS[0])), (Some(later + DELAYS[0]), Some(AT)));
    }

    #[test]
    fn forgetting_drops_the_point_and_the_moves() {
        let (mut flush, now) = (Flush::default(), Instant::now());
        flush.note(AT, now);
        flush.forget();
        assert_eq!((flush.next(), flush.take_due(now + DELAYS[1])), (None, None));
        flush.rearm(now);
        assert_eq!(flush.next(), None, "a key after a leave has no point to move to");
    }
}
