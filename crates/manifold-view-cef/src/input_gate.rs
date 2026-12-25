//! Holds input until the browser has painted at the size the host reports (spec 2026-11-11-page-cursor-design, "CEF
//! input gate"). CEF drops input sent before the view's first frame at that size, so every input from the host's
//! start and from each `Resize` of a new size waits here, and is replayed in order once a paint at that size
//! arrives. CEF does not always paint after `was_resized()`: a static page got one stale frame of the old size and then
//! none (`asks cef frame-nested`, runs `2026-12-14-s1-asks-cef-*`), which held every later input. So a closed
//! gate also asks for the paint it waits for (`ask`, the host calling `invalidate`). A plain struct fed sizes, events
//! and times: no browser needed to test it.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use manifold_view_protocol::InputEvent;

pub(crate) struct InputGate {
    /// The surface size and scale `HostToView::Resize` gave (its fields as they arrive); the paint to wait for is at
    /// `target`, which `scale::cropped` makes of CEF's.
    target: (u32, u32),
    scale: f64,
    /// A paint at `target` has arrived since `target` last changed.
    open: bool,
    held: VecDeque<InputEvent>,
    /// When the gate last asked for a paint at `target`; `None` since `target` last changed.
    asked: Option<Instant>,
}

/// How often a closed gate asks again for its paint.
pub(crate) const PAINT_ASK_INTERVAL: Duration = Duration::from_millis(100);

impl InputGate {
    /// Closed, at the size the browser starts with.
    pub(crate) fn new(width: u32, height: u32) -> Self {
        Self { target: (width, height), scale: 1.0, open: false, held: VecDeque::new(), asked: None }
    }

    /// A `HostToView::Resize`. A zero dimension changes nothing, as `view_rect` ignores it (`render_handler.rs`); the
    /// current size and scale change nothing; a new size or scale closes the gate until a paint at it.
    pub(crate) fn resized(&mut self, width: u32, height: u32, scale: f64) {
        if width == 0 || height == 0 || ((width, height) == self.target && scale == self.scale) {
            return;
        }
        self.target = (width, height);
        self.scale = scale;
        self.open = false;
        self.asked = None;
    }

    /// Whether to ask the browser for a paint now (`invalidate`): a closed gate holding input asks at once, then every
    /// `PAINT_ASK_INTERVAL` until a paint at `target` opens it. One holding nothing (a hidden tab, which paints
    /// nothing) asks nothing.
    pub(crate) fn ask(&mut self, now: Instant) -> bool {
        let due = self.asking() && self.asked.is_none_or(|at| now >= at + PAINT_ASK_INTERVAL);
        if due {
            self.asked = Some(now);
        }
        due
    }

    /// When the next `ask` comes due, for the loop's wake; `None` while nothing is asked for.
    pub(crate) fn next_ask(&self) -> Option<Instant> {
        self.asked.filter(|_| self.asking()).map(|at| at + PAINT_ASK_INTERVAL)
    }

    fn asking(&self) -> bool {
        !self.open && !self.held.is_empty()
    }

    /// A paint at `size` arrived (since the last call). A paint at another size, such as a stale frame of the old size
    /// that CEF delivers after `was_resized()`, leaves the gate as it was.
    pub(crate) fn painted(&mut self, size: (u32, u32)) {
        self.open |= size == self.target;
    }

    /// The size a paint must have for input pushed now to pass; `None` when it passes at the next `drain`.
    pub(crate) fn waiting_for(&self) -> Option<(u32, u32)> {
        (!self.open).then_some(self.target)
    }

    pub(crate) fn push(&mut self, event: InputEvent) {
        self.held.push_back(event);
    }

    /// Everything held, in order, when the gate is open; else nothing.
    pub(crate) fn drain(&mut self) -> Vec<InputEvent> {
        if self.open {
            self.held.drain(..).collect()
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const A: (u32, u32) = (1024, 768);
    const B: (u32, u32) = (800, 600);

    fn gate() -> InputGate {
        InputGate::new(A.0, A.1)
    }

    fn mv(x: f64) -> InputEvent {
        InputEvent::MouseMove { x, y: 0.0, buttons: 0, modifiers: 0 }
    }

    /// `InputEvent` has no `PartialEq`; its `Debug` text names every field.
    fn texts(events: Vec<InputEvent>) -> Vec<String> {
        events.iter().map(|e| format!("{e:?}")).collect()
    }

    fn open_at_a() -> InputGate {
        let mut g = gate();
        g.painted(A);
        g
    }

    #[test]
    fn input_before_the_first_paint_is_held_and_replayed_in_order() {
        let mut g = gate();
        g.push(mv(1.0));
        g.push(mv(2.0));
        assert!(g.drain().is_empty());
        g.painted(A);
        assert_eq!(texts(g.drain()), texts(vec![mv(1.0), mv(2.0)]));
        assert!(g.drain().is_empty(), "replayed once");
    }

    #[test]
    fn an_open_gate_passes_input_at_once() {
        let mut g = open_at_a();
        g.push(mv(1.0));
        assert_eq!(texts(g.drain()), texts(vec![mv(1.0)]));
    }

    #[test]
    fn a_resize_to_a_new_size_holds_until_a_paint_at_that_size() {
        let mut g = open_at_a();
        g.resized(B.0, B.1, 1.0);
        g.push(mv(1.0));
        assert!(g.drain().is_empty());
        g.painted(A);
        assert!(g.drain().is_empty());
        g.painted(B);
        assert_eq!(texts(g.drain()), texts(vec![mv(1.0)]));
    }

    #[test]
    fn a_resize_to_the_current_size_holds_nothing() {
        let mut g = open_at_a();
        g.resized(A.0, A.1, 1.0);
        g.push(mv(1.0));
        assert_eq!(texts(g.drain()), texts(vec![mv(1.0)]));
    }

    #[test]
    fn a_change_of_scale_alone_holds_until_a_paint() {
        let mut g = open_at_a();
        g.resized(A.0, A.1, 1.0);
        g.push(mv(1.0));
        assert_eq!(texts(g.drain()), texts(vec![mv(1.0)]), "the same scale holds nothing");
        g.resized(A.0, A.1, 1.25);
        g.push(mv(2.0));
        assert!(g.drain().is_empty());
        g.painted(A);
        assert_eq!(texts(g.drain()), texts(vec![mv(2.0)]));
    }

    #[test]
    fn a_zero_dimension_resize_changes_nothing() {
        let mut g = open_at_a();
        g.resized(0, 600, 1.0);
        g.resized(800, 0, 1.0);
        g.resized(0, 0, 1.0);
        g.push(mv(1.0));
        assert_eq!(texts(g.drain()), texts(vec![mv(1.0)]));
    }

    #[test]
    fn a_stale_old_size_paint_after_a_resize_does_not_open_it() {
        let mut g = open_at_a();
        g.resized(B.0, B.1, 1.0);
        g.push(mv(1.0));
        g.painted(A);
        assert!(g.drain().is_empty());
    }

    #[test]
    fn a_bounce_back_resize_holds_until_a_paint_at_the_old_size_after_it() {
        let mut g = open_at_a();
        g.resized(B.0, B.1, 1.0);
        g.resized(A.0, A.1, 1.0);
        g.push(mv(1.0));
        assert!(g.drain().is_empty());
        g.painted(A);
        assert_eq!(texts(g.drain()), texts(vec![mv(1.0)]));
    }

    #[test]
    fn waiting_for_names_the_size_a_closed_gate_waits_for() {
        let mut g = gate();
        assert_eq!(g.waiting_for(), Some(A), "closed before the first paint");
        g.painted(A);
        assert_eq!(g.waiting_for(), None);
        g.resized(B.0, B.1, 1.0);
        assert_eq!(g.waiting_for(), Some(B), "closed again by a new size");
    }

    #[test]
    fn a_closed_gate_holding_input_asks_for_a_paint_at_once_then_every_interval() {
        let (t, every) = (Instant::now(), PAINT_ASK_INTERVAL);
        let mut g = gate();
        g.push(mv(1.0));
        assert!(g.ask(t), "the first look asks");
        assert!(!g.ask(t + every / 2));
        assert_eq!(g.next_ask(), Some(t + every));
        assert!(g.ask(t + every), "and again once the interval has passed");
    }

    #[test]
    fn an_open_gate_asks_for_nothing() {
        let mut g = open_at_a();
        g.push(mv(1.0));
        assert!(!g.ask(Instant::now()));
        assert_eq!(g.next_ask(), None);
    }

    /// A hidden tab paints nothing: a closed gate with no input to deliver must not wake the host for a paint.
    #[test]
    fn a_closed_gate_holding_nothing_asks_for_nothing() {
        let mut g = gate();
        assert!(!g.ask(Instant::now()));
        assert_eq!(g.next_ask(), None);
    }

    #[test]
    fn a_new_size_asks_again_at_once() {
        let t = Instant::now();
        let mut g = gate();
        g.push(mv(1.0));
        assert!(g.ask(t));
        g.resized(B.0, B.1, 1.0);
        assert!(g.ask(t + Duration::from_millis(1)), "a new target is a new wait");
    }
}
