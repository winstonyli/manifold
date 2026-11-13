//! Click counting for page input: engines need a press's click count
//! (double-click selects a word, fires `dblclick`), and the window system
//! only delivers single presses.

use crate::store::model::NodeId;
use std::time::{Duration, Instant};

use manifold_view_protocol::MouseButton;

/// Windows' default double-click time.
pub(crate) const MULTI_CLICK_TIME: Duration = Duration::from_millis(500);
/// How far (physical px) a press may land from the last and still count.
pub(crate) const MULTI_CLICK_SLOP: f64 = 4.0;

#[derive(Debug, Default)]
pub(crate) struct ClickCounter {
    /// The tab, button, place and time of the last press.
    last: Option<(NodeId, MouseButton, (f64, f64), Instant)>,
    count: u8,
}

impl ClickCounter {
    /// Records a press on tab `tab` and returns its click count: 1, or one
    /// more than the last press when it was on the same tab with the same
    /// button, close by and soon after.
    pub(crate) fn press(&mut self, tab: NodeId, button: MouseButton, pos: (f64, f64), now: Instant) -> u8 {
        let continues = self.last.as_ref().is_some_and(|(id, b, p, t)| {
            *id == tab
                && *b == button
                && now.duration_since(*t) <= MULTI_CLICK_TIME
                && (p.0 - pos.0).abs() <= MULTI_CLICK_SLOP
                && (p.1 - pos.1).abs() <= MULTI_CLICK_SLOP
        });
        self.count = if continues { self.count.saturating_add(1) } else { 1 };
        self.last = Some((tab, button, pos, now));
        self.count
    }

    /// A press no tab gets (on the chrome, say): the next press on a page
    /// starts over, and a release the page gets meanwhile counts 1.
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// The count a `MouseDown` or `MouseUp` of `button` carries when it did not start the gesture: the count of the
    /// last press when `button` is the one it counted, else 1 (also after `reset`).
    pub(crate) fn count_for(&self, button: MouseButton) -> u8 {
        match self.last {
            Some((_, last, _, _)) if last == button => self.count.max(1),
            _ => 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card_id::testutil::node;

    #[test]
    fn quick_presses_in_one_place_count_up() {
        let mut clicks = ClickCounter::default();
        let t = Instant::now();
        assert_eq!(clicks.press(node(1), MouseButton::Left, (10.0, 10.0), t), 1);
        assert_eq!(clicks.press(node(1), MouseButton::Left, (12.0, 9.0), t + Duration::from_millis(200)), 2);
        assert_eq!(clicks.press(node(1), MouseButton::Left, (12.0, 9.0), t + Duration::from_millis(400)), 3);
        assert_eq!(clicks.count_for(MouseButton::Left), 3);
    }

    #[test]
    fn slow_far_or_other_button_presses_start_over() {
        let mut clicks = ClickCounter::default();
        let t = Instant::now();
        clicks.press(node(1), MouseButton::Left, (0.0, 0.0), t);
        assert_eq!(clicks.press(node(1), MouseButton::Left, (0.0, 0.0), t + Duration::from_millis(600)), 1, "slow");
        assert_eq!(clicks.press(node(1), MouseButton::Left, (20.0, 0.0), t + Duration::from_millis(700)), 1, "far");
        assert_eq!(
            clicks.press(node(1), MouseButton::Right, (20.0, 0.0), t + Duration::from_millis(800)),
            1,
            "other button"
        );
    }

    #[test]
    fn count_for_is_the_count_for_the_last_button_and_one_for_another() {
        let mut clicks = ClickCounter::default();
        let t = Instant::now();
        assert_eq!(clicks.count_for(MouseButton::Left), 1, "nothing counted yet");
        clicks.press(node(1), MouseButton::Left, (0.0, 0.0), t);
        clicks.press(node(1), MouseButton::Left, (0.0, 0.0), t + Duration::from_millis(100));
        assert_eq!(clicks.count_for(MouseButton::Left), 2);
        assert_eq!(clicks.count_for(MouseButton::Right), 1, "a button that was not the last counted");
        clicks.reset();
        assert_eq!(clicks.count_for(MouseButton::Left), 1, "after reset");
    }

    #[test]
    fn a_press_on_another_tab_or_off_the_page_starts_over() {
        let mut clicks = ClickCounter::default();
        let t = Instant::now();
        clicks.press(node(1), MouseButton::Left, (0.0, 0.0), t);
        assert_eq!(
            clicks.press(node(2), MouseButton::Left, (0.0, 0.0), t + Duration::from_millis(100)),
            1,
            "other tab"
        );
        assert_eq!(clicks.press(node(2), MouseButton::Left, (0.0, 0.0), t + Duration::from_millis(200)), 2);
        clicks.reset();
        assert_eq!(clicks.count_for(MouseButton::Left), 1, "a release after a press on the chrome");
        assert_eq!(
            clicks.press(node(2), MouseButton::Left, (0.0, 0.0), t + Duration::from_millis(300)),
            1,
            "after reset"
        );
    }
}
