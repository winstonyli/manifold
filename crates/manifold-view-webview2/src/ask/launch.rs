//! Outside links (spec docs/superpowers/specs/2026-12-24-menu-print-design.md, section 3): a page's link to another
//! program (`mailto:`, `zoommtg:`) is never started by the engine, and is raised as `Ask::Launch`, which the app
//! judges. `Ask::Launch.origin` is the asking frame's, so a host sends the page's own origin only where the engine
//! names the asker, and an empty one (unknown, which the app treats as another origin: the box, no remember tick)
//! where it does not. Never the page's url as a stand-in. What each event gives (probe `2026-12-25-t11-probe-*`):
//!
//! - `LaunchingExternalUriScheme` fires for a scheme with a program, for the page's click and for a frame's
//!   (`target=_top`, `top.location`, its own link), with the right `InitiatingOrigin`, as long as `NavigationStarting`
//!   did not cancel the navigation (it never fired after one that was). Its `SetCancel(true)`, the first thing it does,
//!   is the one guard against the engine's own launch: `NavigationStarting` cancels nothing, and a runtime without
//!   `ICoreWebView2_18` ends the host (`register`). It raises with `InitiatingOrigin`.
//! - `NavigationStarting` (top frame) also fires for a scheme with no program, and then nothing else but
//!   `NavigationCompleted` does; the engine drops that navigation itself (`OPERATION_CANCELED`, the page stays). So the
//!   navigation is noted at its start (`Outside`), and if its `NavigationCompleted` comes with no launch event having
//!   taken it, it is raised with an empty origin: the app only toasts there.
//! - `NavigationCompleted` follows every one of them with the same id, so `nav_state` skips it (`is_pages_completion`),
//!   or it would end the loading of a page that is still loading.
//!
//! A `target=_blank` link reaches none of them: it comes through `NewWindowRequested` (`popup`), which names the
//! opener frame, and is raised at the host's drain. An outside navigation is not a page change, so neither `nav_state`
//! nor the withdrawal in `ask.rs` act on its start (`outside_navigation`), and `nav_state` skips its completion unless
//! it began that navigation itself (a page's navigation a server redirected to an outside link: `is_pages_completion`).
//! A launch holds nothing of the engine's, so no answer or withdrawal calls it.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use manifold_view_protocol::{outside_scheme, Ask};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2NavigationStartingEventArgs, ICoreWebView2_18,
};
use webview2_com::{
    take_pwstr, LaunchingExternalUriSchemeEventHandler, NavigationCompletedEventHandler, NavigationStartingEventHandler,
};
use windows::core::{Interface, PWSTR};

use super::{Asks, Handle};

#[derive(Default)]
struct Seen {
    /// The ids of the outside navigations whose `NavigationCompleted` has not come.
    outside: HashSet<u64>,
    /// The ids `nav_state` itself marked as loading (`began`).
    began: HashSet<u64>,
    /// An outside navigation that no launch event has taken yet: its id and link.
    pending: Option<(u64, String)>,
}

/// The top-frame navigations to an outside link, so the launch event and the completion that follow find them.
#[derive(Clone, Default)]
pub struct Outside(Rc<RefCell<Seen>>);

impl Outside {
    /// Navigation `id` to `url` started.
    fn started(&self, id: u64, url: &str) {
        let mut seen = self.0.borrow_mut();
        seen.outside.insert(id);
        seen.pending = Some((id, url.to_owned()));
    }

    /// A launch event raised the pending navigation's link itself. Not matched by link text: the engine may spell it
    /// differently in the two events, and a second ask for one link is the worse mistake.
    fn launched(&self) {
        self.0.borrow_mut().pending = None;
    }

    /// Navigation `id` completed: the link it was to, if no launch event took it (a scheme with no program).
    fn finished(&self, id: u64) -> Option<String> {
        let mut seen = self.0.borrow_mut();
        seen.outside.remove(&id);
        seen.pending.take_if(|(pending, _)| *pending == id).map(|(_, url)| url)
    }

    /// `nav_state` marked navigation `id` as loading.
    pub(crate) fn began(&self, id: u64) {
        let mut seen = self.0.borrow_mut();
        if seen.began.len() > 64 {
            seen.began.clear();
        }
        seen.began.insert(id);
    }

    /// Whether the completion of navigation `id` is a page's, for `nav_state` to act on: one it marked as loading
    /// (a page's navigation a server redirected to an outside link keeps its id, and its one completion must end
    /// the load it began), or one that is not to an outside link. The completion of an outside navigation `nav_state`
    /// never began is not: it would end the loading of a page that is still loading.
    pub(crate) fn is_pages_completion(&self, id: u64) -> bool {
        let mut seen = self.0.borrow_mut();
        let began = seen.began.remove(&id);
        began || !seen.outside.contains(&id)
    }
}

/// Whether this top-level navigation is to an outside link: `nav_state` and the withdrawal skip it.
pub(crate) fn outside_navigation(args: &ICoreWebView2NavigationStartingEventArgs) -> bool {
    let mut uri = PWSTR::null();
    unsafe { args.Uri(&mut uri) }.is_ok() && outside_scheme(&take_pwstr(uri)).is_some()
}

/// Raises the launch ask for `url` from `origin`; nothing for a link over the cap.
pub(crate) fn raise(asks: &Asks, url: &str, origin: &str) {
    if let Some(ask) = Ask::launch(url, origin) {
        asks.borrow_mut().ask(Handle::Launch, ask);
    }
}

/// Registers the handlers. A runtime without `ICoreWebView2_18` is an error: no launch could be cancelled, and the
/// engine would open the program itself.
pub(super) fn register(webview: &ICoreWebView2, asks: &Asks, outside: &Outside) -> Result<(), webview2_com::Error> {
    let webview18 = webview.cast::<ICoreWebView2_18>()?;
    let mut token = Default::default();

    // Notes an outside navigation for the launch event and the completion that follow. It cancels nothing here: the
    // launch event is the one guard.
    let seen = outside.clone();
    let navigating = NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        let mut uri = PWSTR::null();
        if unsafe { args.Uri(&mut uri) }.is_err() {
            return Ok(());
        }
        let uri = take_pwstr(uri);
        if outside_scheme(&uri).is_some() {
            let mut id = 0u64;
            if unsafe { args.NavigationId(&mut id) }.is_ok() {
                seen.started(id, &uri);
            }
        }
        Ok(())
    }));
    unsafe {
        let _ = webview.add_NavigationStarting(&navigating, &mut token);
    }

    let (table, seen) = (asks.clone(), outside.clone());
    let launching = LaunchingExternalUriSchemeEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        // First, on every path: the engine's own launch never runs.
        let _ = unsafe { args.SetCancel(true) };
        seen.launched();
        let (mut uri, mut origin) = (PWSTR::null(), PWSTR::null());
        if unsafe { args.Uri(&mut uri).and(args.InitiatingOrigin(&mut origin)) }.is_err() {
            return Ok(());
        }
        raise(&table, &take_pwstr(uri), &take_pwstr(origin));
        Ok(())
    }));
    unsafe { webview18.add_LaunchingExternalUriScheme(&launching, &mut token) }?;

    let (table, seen) = (asks.clone(), outside.clone());
    let completed = NavigationCompletedEventHandler::create(Box::new(move |_sender, args| {
        let mut id = 0u64;
        if args.is_some_and(|a| unsafe { a.NavigationId(&mut id) }.is_ok()) {
            if let Some(url) = seen.finished(id) {
                // No launch event came: nothing names who asked.
                raise(&table, &url, "");
            }
        }
        Ok(())
    }));
    unsafe {
        let _ = webview.add_NavigationCompleted(&completed, &mut token);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_navigation_a_launch_event_took_is_not_raised_again() {
        let outside = Outside::default();
        outside.started(5, "mailto:a@b.test");
        outside.launched();
        assert_eq!(outside.finished(5), None);
    }

    #[test]
    fn a_navigation_no_launch_event_took_is_raised_once_at_its_completion() {
        let outside = Outside::default();
        outside.started(5, "nothing-handles-this://x");
        assert_eq!(outside.finished(4), None, "another navigation's completion");
        assert_eq!(outside.finished(5).as_deref(), Some("nothing-handles-this://x"));
        assert_eq!(outside.finished(5), None, "once");
    }

    #[test]
    fn a_completion_of_an_outside_navigation_is_not_a_pages() {
        let outside = Outside::default();
        assert!(outside.is_pages_completion(5), "an ordinary navigation");
        outside.started(5, "mailto:a@b.test");
        outside.launched();
        assert!(!outside.is_pages_completion(5), "even after a launch event took it");
        assert!(outside.is_pages_completion(6));
    }

    #[test]
    fn two_outside_navigations_in_a_row_are_both_skipped() {
        let outside = Outside::default();
        outside.started(5, "mailto:a@b.test");
        outside.started(6, "mailto:c@b.test");
        assert!(!outside.is_pages_completion(5) && !outside.is_pages_completion(6));
        outside.finished(5);
        outside.finished(6);
        assert!(outside.is_pages_completion(5), "forgotten once completed");
    }

    #[test]
    fn a_page_navigation_redirected_to_an_outside_link_still_ends_its_load() {
        let outside = Outside::default();
        outside.began(5);
        outside.started(5, "mailto:a@b.test");
        assert!(outside.is_pages_completion(5), "nav_state marked it loading, so its completion ends it");
        assert!(outside.finished(5).is_some(), "and the link is still raised once");
        assert!(outside.is_pages_completion(5));
        outside.started(6, "mailto:a@b.test");
        assert!(!outside.is_pages_completion(6), "one nav_state never began");
    }
}
