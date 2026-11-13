/// The second re-entry move after a clearer: an engine that reports the load end before the new document can take
/// input (CEF, WebKitGTK) drops the move sent for that report, so the first frame after the move clears `hover` again.
/// Every clearer (hide, cancel, load end, url change) arms it, not only a navigation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Reenter {
    #[default]
    Idle,
    /// A clearer cleared `hover`; its move is not sent yet (a frame drained with the clearer is not the new
    /// document's).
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

    /// A move to `at` went out (a real one or the re-entry move): the page has seen the pointer there, and an armed
    /// re-entry now awaits the next frame.
    pub(crate) fn moved_to(&mut self, at: (f64, f64)) {
        self.hover = Some(at);
        if self.reenter == Reenter::Armed {
            self.reenter = Reenter::AwaitFrame;
        }
    }

    /// A frame came in: an awaited re-entry is spent and `hover` clears so the next sync re-sends the move.
    pub(crate) fn framed(&mut self) {
        if self.reenter == Reenter::AwaitFrame {
            self.reenter = Reenter::Idle;
            self.hover = None;
        }
    }
}
