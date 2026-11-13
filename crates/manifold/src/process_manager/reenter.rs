/// The second re-entry move after a navigation: an engine that reports the load end before the new document can take
/// input (CEF, WebKitGTK) drops the move sent for the report, so the first frame after that move clears `hover` again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Reenter {
    #[default]
    Idle,
    /// A load-end report cleared `hover`; its move is not sent yet (a frame drained with the report is not the new
    /// document's).
    Armed,
    /// The move went out; the next frame clears `hover` once more.
    AwaitFrame,
}

impl super::ViewTab {
    /// Forgets where the page last saw the pointer, so `App::sync_page_pointer` sends a re-entry move, and arms the
    /// second one for the tab's next frame. Every clearer goes through here.
    pub(crate) fn clear_hover(&mut self) {
        self.hover = None;
        self.reenter = Reenter::Armed;
    }
}
