use manifold_view_protocol::{HostToView, InputEvent};

/// The second re-entry move after a clearer: an engine that reports the load end before the new document can take
/// input (CEF, WebKitGTK) drops the move sent for that report, so the first frame after the move clears `hover` again.
/// Every clearer (hide, cancel, load end, url change) arms it, not only a navigation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Reenter {
    #[default]
    Idle,
    /// A clearer cleared `hover`; its move is not sent yet (a frame drained with the clearer is not the new
    /// document's). Its first idle move goes out as `ReenterMove`.
    Armed,
    /// A move went out after the clearer; the next frame clears `hover` once more.
    AwaitFrame,
}

impl super::ViewTab {
    /// Forgets where the page last saw the pointer, so `App::sync_page_pointer` sends a re-entry move, and arms the
    /// second one for the tab's next frame. Every clearer goes through here.
    pub(crate) fn clear_hover(&mut self) {
        self.hover = None;
        self.reenter = Reenter::Armed;
    }

    /// A move to `at`, relative to the page's corner. With no button held on an armed tab it is a `ReenterMove`, which
    /// every host delivers even at the point the page last saw; else a `MouseMove`. Only a move that was queued
    /// counts: it records `hover`, and an idle one leaves the armed re-entry awaiting the next frame. A move during
    /// a gesture leaves it armed and `hover` unset, so the first idle sync after the release is the re-entry, even
    /// at the same point.
    pub(crate) fn send_move(&mut self, at: (f64, f64), buttons: u8, modifiers: u8) {
        let (x, y) = at;
        let armed = self.reenter == Reenter::Armed;
        let event = if buttons == 0 && armed {
            InputEvent::ReenterMove { x, y, modifiers }
        } else {
            InputEvent::MouseMove { x, y, buttons, modifiers }
        };
        if !self.send(&HostToView::Input(event)) {
            return;
        }
        if buttons == 0 {
            self.hover = Some(at);
            if armed {
                self.reenter = Reenter::AwaitFrame;
            }
        } else if !armed {
            self.hover = Some(at);
        }
    }

    /// The pointer went to another pane: one move just outside the page, so its hover styles and tooltips clear. The
    /// page is not re-entered until the pointer is back over it, so nothing is armed.
    pub(crate) fn send_leave(&mut self) {
        self.send(&HostToView::Input(InputEvent::MouseMove { x: -1.0, y: -1.0, buttons: 0, modifiers: 0 }));
        self.hover = None;
    }

    /// A frame came in: an awaited re-entry is spent and `hover` clears so the next sync re-sends the move.
    pub(crate) fn framed(&mut self) {
        if self.reenter == Reenter::AwaitFrame {
            self.reenter = Reenter::Idle;
            self.hover = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Reenter;
    use crate::process_manager::{ViewKind, ViewTab};

    #[test]
    fn a_refused_reentry_stays_armed() {
        let (mut tab, _peer, _feed) = ViewTab::fake_fed(ViewKind::Servo);
        tab.clear_hover();
        tab.writer.shutdown();
        tab.send_move((1.0, 2.0), 0, 0);
        assert_eq!((tab.hover, tab.reenter), (None, Reenter::Armed));
    }

    #[test]
    fn an_accepted_reentry_awaits_the_frame_and_a_held_move_does_not() {
        let (mut tab, _peer, _feed) = ViewTab::fake_fed(ViewKind::Servo);
        tab.clear_hover();
        tab.send_move((1.0, 2.0), manifold_view_protocol::buttons::LEFT, 0);
        assert_eq!((tab.hover, tab.reenter), (None, Reenter::Armed), "a held move leaves it armed and unhovered");
        tab.send_move((1.0, 2.0), 0, 0);
        assert_eq!(tab.reenter, Reenter::AwaitFrame);
    }
}
