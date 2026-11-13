//! Holds input until the browser has painted at the size the host reports (spec 2026-11-11-page-cursor-design, "CEF
//! input gate"). CEF drops input sent before the view's first frame at that size, so every input from the host's
//! start and from each `Resize` of a new size waits here, and is replayed in order once a paint at that size
//! arrives. A plain struct fed sizes and events: no browser needed to test it.

use std::collections::VecDeque;

use manifold_view_protocol::InputEvent;

pub(crate) struct InputGate {
    /// The size `view_rect` reports (`HostToView::Resize`'s fields as they arrive).
    target: (u32, u32),
    /// A paint at `target` has arrived since `target` last changed.
    open: bool,
    held: VecDeque<InputEvent>,
    /// The newest `MouseMove` pushed.
    last_move: Option<InputEvent>,
    /// A navigation has ended and no paint has followed: the next one replays `last_move`.
    replay: bool,
}

impl InputGate {
    /// Closed, at the size the browser starts with.
    pub(crate) fn new(width: u32, height: u32) -> Self {
        Self { target: (width, height), open: false, held: VecDeque::new(), last_move: None, replay: false }
    }

    /// A `HostToView::Resize`. A zero dimension changes nothing, as `view_rect` ignores it (`render_handler.rs`); the
    /// current size changes nothing; a new size closes the gate until a paint at it.
    pub(crate) fn resized(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 || (width, height) == self.target {
            return;
        }
        self.target = (width, height);
        self.open = false;
    }

    /// A paint at `size` arrived (since the last call). A paint at another size, such as a stale frame of the old size
    /// that CEF delivers after `was_resized()`, leaves the gate as it was.
    pub(crate) fn painted(&mut self, size: (u32, u32)) {
        self.open |= size == self.target;
        if std::mem::take(&mut self.replay) {
            self.held.extend(self.last_move.clone());
        }
    }

    /// A navigation's load ended. CEF reports it about half a second before the new document's first paint, and a move
    /// sent in between (the app's re-entry move) is lost, so the newest move is sent again after the next paint. Input
    /// is not held meanwhile: if no paint comes, nothing is lost that was not already.
    pub(crate) fn navigated(&mut self) {
        self.replay = true;
    }

    pub(crate) fn push(&mut self, event: InputEvent) {
        if matches!(event, InputEvent::MouseMove { .. }) {
            self.last_move = Some(event.clone());
        }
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
        g.resized(B.0, B.1);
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
        g.resized(A.0, A.1);
        g.push(mv(1.0));
        assert_eq!(texts(g.drain()), texts(vec![mv(1.0)]));
    }

    #[test]
    fn a_zero_dimension_resize_changes_nothing() {
        let mut g = open_at_a();
        g.resized(0, 600);
        g.resized(800, 0);
        g.resized(0, 0);
        g.push(mv(1.0));
        assert_eq!(texts(g.drain()), texts(vec![mv(1.0)]));
    }

    #[test]
    fn a_stale_old_size_paint_after_a_resize_does_not_open_it() {
        let mut g = open_at_a();
        g.resized(B.0, B.1);
        g.push(mv(1.0));
        g.painted(A);
        assert!(g.drain().is_empty());
    }

    #[test]
    fn a_bounce_back_resize_holds_until_a_paint_at_the_old_size_after_it() {
        let mut g = open_at_a();
        g.resized(B.0, B.1);
        g.resized(A.0, A.1);
        g.push(mv(1.0));
        assert!(g.drain().is_empty());
        g.painted(A);
        assert_eq!(texts(g.drain()), texts(vec![mv(1.0)]));
    }

    #[test]
    fn a_navigation_replays_the_last_move_after_the_next_paint() {
        let mut g = open_at_a();
        g.push(mv(1.0));
        g.push(mv(2.0));
        g.drain();
        g.navigated();
        g.painted(A);
        assert_eq!(texts(g.drain()), texts(vec![mv(2.0)]));
        g.painted(A);
        assert!(g.drain().is_empty(), "replayed once");
    }

    #[test]
    fn a_paint_before_the_navigation_replays_nothing() {
        let mut g = open_at_a();
        g.push(mv(1.0));
        g.drain();
        g.painted(A);
        g.navigated();
        assert!(g.drain().is_empty());
    }

    #[test]
    fn a_navigation_without_a_move_replays_nothing() {
        let mut g = open_at_a();
        g.navigated();
        g.painted(A);
        assert!(g.drain().is_empty());
    }

    #[test]
    fn a_navigation_replay_never_holds_input() {
        let mut g = open_at_a();
        g.push(mv(1.0));
        g.drain();
        g.navigated();
        g.push(mv(2.0));
        assert_eq!(texts(g.drain()), texts(vec![mv(2.0)]), "no paint yet, and the gate stays open");
    }
}
