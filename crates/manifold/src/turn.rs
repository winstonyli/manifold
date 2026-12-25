//! A page's turn: what it may do outside itself (print, later open a program) is one thing for each time the user acts
//! on its tab. The tab's payload holds it (`TabPayload::turn`). The user renews it by a mouse press or a fresh key
//! press sent to the page, or by loading, reloading or going back or forward; another replica's navigation, a wake, a
//! swap and a theme reload do not. A tab opened here starts with one, a restored one does not.
//!
//! A turn is *asked for* when a press or key renewed it within `GESTURE_WINDOW` and the same page is still committed,
//! so clicking a link never lets the next page open a program unasked.

use super::*;
use manifold_view_protocol::GESTURE_WINDOW;
use std::time::Instant;

/// What a page may do outside itself: one thing for each time the user acts on its tab.
pub(crate) struct Turn {
    /// Whether the page still has its one thing to do.
    left: bool,
    /// The last press or key that renewed it: when, and the page it was sent to.
    input: Option<(Instant, String)>,
}

impl Turn {
    /// A tab opened here (`opened_here`) has a turn; a restored one has none until the user acts.
    pub(crate) fn new(opened_here: bool) -> Self {
        Turn { left: opened_here, input: None }
    }

    /// The user loaded, reloaded or went back or forward. Clears `input`.
    pub(crate) fn renew_by_load(&mut self) {
        self.left = true;
        self.input = None;
    }

    /// The user pressed the mouse or a fresh key on the committed page `page`.
    pub(crate) fn renew_by_input(&mut self, page: &str, now: Instant) {
        self.left = true;
        self.input = Some((now, page.to_owned()));
    }

    /// Uses the turn. `None`: there was none. `Some(true)`: a press or key within `GESTURE_WINDOW` renewed it and
    /// `page` is still the page it was on.
    pub(crate) fn spend(&mut self, page: &str, now: Instant) -> Option<bool> {
        if !std::mem::take(&mut self.left) {
            return None;
        }
        let asked =
            self.input.take().is_some_and(|(at, on)| on == page && now.saturating_duration_since(at) <= GESTURE_WINDOW);
        Some(asked)
    }
}

/// What a page that did something outside itself with no turn left is told.
pub(crate) const NO_TURN: &str = "This page tried to print or open a program on its own";

impl App {
    /// Uses tab `tab`'s turn for its committed page; `None` (and a toast, once) when it had none.
    pub(crate) fn spend_turn(&mut self, tab: NodeId, now: Instant) -> Option<bool> {
        let page = self.committed_url(tab);
        let spent = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut())?.turn.spend(&page, now);
        if spent.is_none() {
            self.queue_toast_once(NO_TURN.to_owned());
        }
        spent
    }

    /// The user pressed the mouse or a fresh key on tab `tab`'s page.
    pub(crate) fn renew_turn_by_input(&mut self, tab: NodeId) {
        let page = self.committed_url(tab);
        if let Some(node) = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()) {
            node.turn.renew_by_input(&page, Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_turn_is_used_once() {
        let (mut turn, t0) = (Turn::new(true), Instant::now());
        assert_eq!(turn.spend("https://a/", t0), Some(false));
        assert_eq!(turn.spend("https://a/", t0), None);
        turn.renew_by_input("https://a/", t0);
        assert_eq!(turn.spend("https://a/", t0), Some(true));
        assert_eq!(turn.spend("https://a/", t0), None);
    }

    #[test]
    fn input_on_this_page_is_asked_for_within_the_window() {
        let t0 = Instant::now();
        let mut turn = Turn::new(false);
        turn.renew_by_input("https://a/", t0);
        assert_eq!(turn.spend("https://a/", t0 + Duration::from_secs(4)), Some(true));
        turn.renew_by_input("https://a/", t0);
        assert_eq!(turn.spend("https://a/", t0 + Duration::from_secs(6)), Some(false));
    }

    #[test]
    fn the_next_page_is_not_asked_for() {
        let t0 = Instant::now();
        let mut turn = Turn::new(false);
        turn.renew_by_input("https://a/", t0);
        assert_eq!(turn.spend("https://b/", t0), Some(false), "a click that led here asked for nothing of this page");
    }

    #[test]
    fn a_restored_tab_starts_without_one() {
        let mut turn = Turn::new(false);
        assert_eq!(turn.spend("https://a/", Instant::now()), None);
    }

    /// Tab `tab`'s turn, spent for its url.
    pub(crate) fn spent(app: &mut App, tab: NodeId) -> Option<bool> {
        let page = app.committed_url(tab);
        app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().turn.spend(&page, Instant::now())
    }

    #[test]
    fn a_typed_address_and_a_reload_renew_the_turn() {
        use crate::session_sync::tests::live_tab;
        use crate::ViewKind;
        let mut app = App::default();
        let (tab, _peer) = live_tab(&mut app, ViewKind::Cef, "https://a/");
        app.focused = Some(tab);
        assert_eq!(spent(&mut app, tab), None, "a restored tab has none");
        app.navigate_tab(tab, "https://b/".into());
        assert_eq!(spent(&mut app, tab), Some(false), "a typed address");
        assert_eq!(spent(&mut app, tab), None);
        app.reload_focused_tab_shortcut();
        assert_eq!(spent(&mut app, tab), Some(false), "a reload");
    }

    #[test]
    fn spending_for_a_tab_with_none_toasts_once() {
        use crate::session_sync::tests::live_tab;
        use crate::ViewKind;
        let mut app = App::default();
        let (tab, _peer) = live_tab(&mut app, ViewKind::Cef, "https://a/");
        for _ in 0..3 {
            assert_eq!(app.spend_turn(tab, Instant::now()), None);
        }
        assert_eq!(app.toasts.save_toast_queue.len() + usize::from(app.toasts.save_toast.is_some()), 1);
        assert_eq!(app.toasts.save_toast_queue.iter().next().map(String::as_str), Some(NO_TURN));
    }

    #[test]
    fn a_load_renews_but_is_not_asked_for() {
        let t0 = Instant::now();
        let mut turn = Turn::new(false);
        turn.renew_by_input("https://a/", t0);
        turn.renew_by_load();
        assert_eq!(turn.spend("https://a/", t0), Some(false), "a load clears the input it followed");
    }
}
