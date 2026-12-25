//! Outside links (spec docs/superpowers/specs/2026-12-24-menu-print-design.md, section 3): a page's link to another
//! program (`mailto:`, `zoommtg:`) is cancelled here, never started by the engine, and raised as `Ask::Launch`, which
//! the app judges. Two engine events can carry one link, so one of them raises it:
//!
//! - `NavigationStarting` (top frame) fires for every outside link, a registered scheme or not (run
//!   `2026-12-25-v015-*`: an unregistered one raises it alone). It cancels the navigation and raises the ask.
//! - `LaunchingExternalUriScheme` fires for a registered scheme after that, and for one a frame started. It cancels the
//!   launch first, and raises only a link `NavigationStarting` did not (`Claim`).
//!
//! A `target=_blank` link reaches neither: it comes through `NewWindowRequested` and is raised at the host's drain
//! (`popup`). A cancelled navigation is not a page change, so neither `nav_state` nor the withdrawal in `ask.rs` act on
//! it (`outside_navigation`). A launch holds nothing of the engine's, so no answer or withdrawal calls it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use manifold_view_protocol::{outside_scheme, Ask};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2NavigationStartingEventArgs, ICoreWebView2_18,
};
use webview2_com::{take_pwstr, LaunchingExternalUriSchemeEventHandler, NavigationStartingEventHandler};
use windows::core::{Interface, PWSTR};

use super::{Asks, Handle};

/// How long a top-level navigation's claim on its link stands: the launch event follows the navigation's at once.
const CLAIM_WINDOW: Duration = Duration::from_secs(2);

/// The link a top-level `NavigationStarting` raised an ask for, so the `LaunchingExternalUriScheme` that follows for
/// the same link raises none.
#[derive(Default)]
struct Claim(Option<(String, Instant)>);

impl Claim {
    fn set(&mut self, url: &str, now: Instant) {
        self.0 = Some((url.to_owned(), now));
    }

    /// Whether `url` is the claimed link, still within the window. A claim covers one launch.
    fn covers(&mut self, url: &str, now: Instant) -> bool {
        self.0.take_if(|(claimed, at)| claimed == url && now.duration_since(*at) <= CLAIM_WINDOW).is_some()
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

/// Registers the two handlers. A runtime without `ICoreWebView2_18` is an error: a launch a frame started could not be
/// cancelled, and the engine would open the program itself.
pub(super) fn register(webview: &ICoreWebView2, asks: &Asks) -> Result<(), webview2_com::Error> {
    let webview18 = webview.cast::<ICoreWebView2_18>()?;
    let claim = Rc::new(RefCell::new(Claim::default()));
    let mut token = Default::default();

    let (table, page, claimed) = (asks.clone(), webview.clone(), claim.clone());
    let navigating = NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        let mut uri = PWSTR::null();
        if unsafe { args.Uri(&mut uri) }.is_err() {
            return Ok(());
        }
        let uri = take_pwstr(uri);
        if outside_scheme(&uri).is_none() {
            return Ok(());
        }
        // First: nothing after this can start the program.
        let _ = unsafe { args.SetCancel(true) };
        claimed.borrow_mut().set(&uri, Instant::now());
        let mut source = PWSTR::null();
        let origin = if unsafe { page.Source(&mut source) }.is_ok() { take_pwstr(source) } else { String::new() };
        raise(&table, &uri, &origin);
        Ok(())
    }));
    unsafe {
        let _ = webview.add_NavigationStarting(&navigating, &mut token);
    }

    let table = asks.clone();
    let launching = LaunchingExternalUriSchemeEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        // First, on every path: the engine's own launch never runs.
        let _ = unsafe { args.SetCancel(true) };
        let (mut uri, mut origin) = (PWSTR::null(), PWSTR::null());
        if unsafe { args.Uri(&mut uri).and(args.InitiatingOrigin(&mut origin)) }.is_err() {
            return Ok(());
        }
        let (uri, origin) = (take_pwstr(uri), take_pwstr(origin));
        if !claim.borrow_mut().covers(&uri, Instant::now()) {
            raise(&table, &uri, &origin);
        }
        Ok(())
    }));
    unsafe { webview18.add_LaunchingExternalUriScheme(&launching, &mut token) }?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_navigation_claims_one_launch_of_its_link() {
        let t0 = Instant::now();
        let mut claim = Claim::default();
        assert!(!claim.covers("mailto:a@b.test", t0), "nothing claimed");
        claim.set("mailto:a@b.test", t0);
        assert!(!claim.covers("mailto:other@b.test", t0), "another link");
        assert!(claim.covers("mailto:a@b.test", t0 + Duration::from_millis(500)));
        assert!(!claim.covers("mailto:a@b.test", t0 + Duration::from_millis(600)), "used up");
    }

    #[test]
    fn a_claim_runs_out() {
        let t0 = Instant::now();
        let mut claim = Claim::default();
        claim.set("zoommtg://x", t0);
        assert!(!claim.covers("zoommtg://x", t0 + CLAIM_WINDOW + Duration::from_millis(1)));
    }
}
