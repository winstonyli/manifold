//! Popup interception via WebView2's real `NewWindowRequested` event --
//! mirrors CEF/WebKit's own `OpenTabRequested` path: a page asking to open
//! a new window (`target=_blank`, `window.open()`, ctrl+click) hands over
//! the target URL here before WebView2 would otherwise create anything, so
//! `manifold` can spawn a real child tab for it instead of a stray
//! WebView2 window escaping this project's one-host-window-per-tab model (a window parked off-screen, or lifted
//! over the app).
//!
//! Confirmed live: clicking a real `target="_blank"` link (via `input.rs`'s
//! `el.click()` `MouseUp` handling) took the manifold-view-webview2.exe
//! process count from 1 to 2 -- a real child tab spawned, not a stray
//! window. No second window ever became visible/capturable, consistent
//! with `SetHandled(true)` suppressing WebView2's own default popup
//! creation as intended.

use std::cell::RefCell;
use std::rc::Rc;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2NewWindowRequestedEventArgs, ICoreWebView2NewWindowRequestedEventArgs3,
};
use webview2_com::{take_pwstr, NewWindowRequestedEventHandler};
use windows::core::{Interface, BOOL, PWSTR};

use manifold_view_protocol::nav_state::SharedNavState;

/// The scheme of `url` for a log line (the url itself is the page's, and holds addresses): at most 32 characters of
/// `[a-z0-9+.-]` before the colon, else `none`.
fn scheme_for_log(url: &str) -> String {
    let scheme = url.split_once(':').map(|(scheme, _)| scheme.to_ascii_lowercase());
    scheme
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 32
                && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
        })
        .unwrap_or_else(|| "none".to_owned())
}

/// The url of the frame that asked for the window, empty when the engine does not say.
fn opener(args: &ICoreWebView2NewWindowRequestedEventArgs) -> String {
    let frame =
        args.cast::<ICoreWebView2NewWindowRequestedEventArgs3>().and_then(|a| unsafe { a.OriginalSourceFrameInfo() });
    let mut source = PWSTR::null();
    match frame {
        Ok(frame) if unsafe { frame.Source(&mut source) }.is_ok() => take_pwstr(source),
        _ => String::new(),
    }
}

/// A queue, not a single slot -- a page opening several popups
/// synchronously (e.g. back-to-back `window.open()` calls) fires this
/// handler more than once before `main.rs`'s tick loop next drains it, and
/// a single `Option` would silently lose all but the last one. Each entry is
/// `(url, user_gesture, opener)`; the host drops popups without a gesture. `opener` is the url of the frame that asked
/// (`OriginalSourceFrameInfo`), empty when the engine does not say: an outside link is raised from that frame, never
/// from the page's.
pub type PendingPopup = Rc<RefCell<Vec<(String, bool, String)>>>;

/// Registers the `NewWindowRequested` handler on `webview`. Every request is
/// marked `Handled` (via `SetHandled`) and `SetNewWindow` is never called,
/// so WebView2 never creates a real window of its own for it -- the target
/// URL lands in the returned queue instead, drained by `main.rs`'s tick loop
/// the same way `favicon::register`'s result is.
///
/// A request counts as the user's only when WebView2's `IsUserInitiated`
/// says so *and* the page got a click or key press within the gesture
/// window (`NavLabel::had_recent_input`): `IsUserInitiated` on navigations
/// was true even for a `setTimeout` navigation in a tab that never got
/// input (see `manifold_view_protocol::nav_state::NavState::label`), so it isn't trusted alone.
pub fn register(webview: &ICoreWebView2, nav_state: SharedNavState) -> PendingPopup {
    let pending: PendingPopup = Rc::new(RefCell::new(Vec::new()));
    let mut token = Default::default();

    let pending_for_handler = pending.clone();
    let handler = NewWindowRequestedEventHandler::create(Box::new(move |_sender, args| {
        if let Some(args) = args {
            let mut uri = PWSTR::null();
            let mut user = BOOL::default();
            let user_initiated = unsafe { args.IsUserInitiated(&mut user) }.is_ok() && user.as_bool();
            // `try_borrow`: a WebView2 call made while `nav_state` is borrowed
            // can dispatch this event re-entrantly; treat that as no gesture.
            let user_gesture = user_initiated && nav_state.try_borrow().is_ok_and(|s| s.label.had_recent_input());
            if unsafe { args.Uri(&mut uri) }.is_ok() {
                let uri = take_pwstr(uri);
                // A plain link click that opens a tab means a modifier reached the page (two-1, 2026-11-14).
                let real = crate::input::real_modifiers();
                eprintln!(
                    "popup: {}: user_initiated={user_initiated} gesture={user_gesture} real_keys={real:?}",
                    scheme_for_log(&uri)
                );
                pending_for_handler.borrow_mut().push((uri, user_gesture, opener(&args)));
            }
            unsafe {
                let _ = args.SetHandled(true);
            }
        }
        Ok(())
    }));
    unsafe {
        let _ = webview.add_NewWindowRequested(&handler, &mut token);
    }

    pending
}

#[cfg(test)]
mod tests {
    use super::scheme_for_log;

    #[test]
    fn a_log_names_the_scheme_and_nothing_of_the_link() {
        assert_eq!(scheme_for_log("mailto:a@b.test?subject=x"), "mailto");
        assert_eq!(scheme_for_log("HTTPS://a.test/p?q=1"), "https");
        assert_eq!(scheme_for_log("zoommtg://x"), "zoommtg");
        assert_eq!(scheme_for_log("no scheme here"), "none");
        assert_eq!(scheme_for_log("a@b.test:80"), "none");
        assert_eq!(scheme_for_log(&format!("{}:x", "a".repeat(40))), "none");
    }
}
