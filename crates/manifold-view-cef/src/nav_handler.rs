use std::time::Instant;

use cef::sys::cef_cursor_type_t::{self, *};
use cef::{rc::Rc, *};
use manifold_view_protocol::nav_state::SharedNavState;
use manifold_view_protocol::{outside_scheme, Ask, PageCursor};

use crate::ask::{
    drain_signins, frame_id, page_navigates, withdraw_all, withdraw_frame, withdraw_passkeys, Asks, CefAsk,
    SignInSender, SignIns,
};

/// The last `HostToView::SetMuted` value requested for this tab -- CEF's
/// own mute (`main.rs`'s `SetMuted` handler) is a one-shot JS write against
/// whatever `<video>`/`<audio>` elements exist at that instant, unlike
/// WebView2/WebKit's real view-level mute property, which persists through
/// navigation on its own. Re-applying this on every load completion (see
/// `on_loading_state_change` below) gets CEF the same "stays muted across
/// navigation" behavior the other two engines get for free.
pub type SharedMuted = std::rc::Rc<std::cell::Cell<bool>>;

pub fn new_shared_muted() -> SharedMuted {
    std::rc::Rc::new(std::cell::Cell::new(false))
}

/// The page's latest cursor, written by `on_cursor_change` and taken by the main loop, which sends
/// `ViewToHost::Cursor`. CEF reports a change only, so a value taken is a change.
pub type SharedCursor = std::rc::Rc<std::cell::Cell<Option<PageCursor>>>;

pub fn new_shared_cursor() -> SharedCursor {
    std::rc::Rc::new(std::cell::Cell::new(None))
}

/// Whether the page holds the camera and the microphone, `(video, audio)`: written by `on_media_access_change`, which
/// CEF calls on a change only, and read by the main loop, which sends `ViewToHost::Capture` when it differs from the
/// last report.
pub type SharedCapture = std::rc::Rc<std::cell::Cell<(bool, bool)>>;

pub fn new_shared_capture() -> SharedCapture {
    std::rc::Rc::new(std::cell::Cell::new((false, false)))
}

/// Every `cef_cursor_type_t` value and its kind (spec 2026-11-11-page-cursor-design, "CEF"). `CT_CUSTOM` is `Default`:
/// CEF passes the image, not the fallback keyword.
#[rustfmt::skip]
pub(crate) const CURSOR_TABLE: &[(cef_cursor_type_t, PageCursor)] = &[
    (CT_POINTER, PageCursor::Default),
    (CT_CROSS, PageCursor::Crosshair),
    (CT_HAND, PageCursor::Pointer),
    (CT_IBEAM, PageCursor::Text),
    (CT_WAIT, PageCursor::Wait),
    (CT_HELP, PageCursor::Help),
    (CT_EASTRESIZE, PageCursor::EResize),
    (CT_NORTHRESIZE, PageCursor::NResize),
    (CT_NORTHEASTRESIZE, PageCursor::NeResize),
    (CT_NORTHWESTRESIZE, PageCursor::NwResize),
    (CT_SOUTHRESIZE, PageCursor::SResize),
    (CT_SOUTHEASTRESIZE, PageCursor::SeResize),
    (CT_SOUTHWESTRESIZE, PageCursor::SwResize),
    (CT_WESTRESIZE, PageCursor::WResize),
    (CT_NORTHSOUTHRESIZE, PageCursor::NsResize),
    (CT_EASTWESTRESIZE, PageCursor::EwResize),
    (CT_NORTHEASTSOUTHWESTRESIZE, PageCursor::NeswResize),
    (CT_NORTHWESTSOUTHEASTRESIZE, PageCursor::NwseResize),
    (CT_COLUMNRESIZE, PageCursor::ColResize),
    (CT_ROWRESIZE, PageCursor::RowResize),
    (CT_MIDDLEPANNING, PageCursor::AllScroll),
    (CT_EASTPANNING, PageCursor::AllScroll),
    (CT_NORTHPANNING, PageCursor::AllScroll),
    (CT_NORTHEASTPANNING, PageCursor::AllScroll),
    (CT_NORTHWESTPANNING, PageCursor::AllScroll),
    (CT_SOUTHPANNING, PageCursor::AllScroll),
    (CT_SOUTHEASTPANNING, PageCursor::AllScroll),
    (CT_SOUTHWESTPANNING, PageCursor::AllScroll),
    (CT_WESTPANNING, PageCursor::AllScroll),
    (CT_MOVE, PageCursor::Move),
    (CT_VERTICALTEXT, PageCursor::VerticalText),
    (CT_CELL, PageCursor::Cell),
    (CT_CONTEXTMENU, PageCursor::ContextMenu),
    (CT_ALIAS, PageCursor::Alias),
    (CT_PROGRESS, PageCursor::Progress),
    (CT_NODROP, PageCursor::NoDrop),
    (CT_COPY, PageCursor::Copy),
    (CT_NONE, PageCursor::None),
    (CT_NOTALLOWED, PageCursor::NotAllowed),
    (CT_ZOOMIN, PageCursor::ZoomIn),
    (CT_ZOOMOUT, PageCursor::ZoomOut),
    (CT_GRAB, PageCursor::Grab),
    (CT_GRABBING, PageCursor::Grabbing),
    (CT_MIDDLE_PANNING_VERTICAL, PageCursor::AllScroll),
    (CT_MIDDLE_PANNING_HORIZONTAL, PageCursor::AllScroll),
    (CT_CUSTOM, PageCursor::Default),
    (CT_DND_NONE, PageCursor::NoDrop),
    (CT_DND_MOVE, PageCursor::Move),
    (CT_DND_COPY, PageCursor::Copy),
    (CT_DND_LINK, PageCursor::Alias),
];

/// The kind for a CEF cursor type, `Default` for a value the table lacks (the enum is `#[non_exhaustive]`).
pub(crate) fn page_cursor(t: cef_cursor_type_t) -> PageCursor {
    CURSOR_TABLE.iter().find(|(c, _)| *c == t).map_or(PageCursor::Default, |(_, k)| *k)
}

#[derive(Clone)]
pub struct ViewDisplayHandler {
    state: SharedNavState,
    cursor: SharedCursor,
    capture: SharedCapture,
}

impl ViewDisplayHandler {
    pub fn new(state: SharedNavState, cursor: SharedCursor, capture: SharedCapture) -> Self {
        Self { state, cursor, capture }
    }
}

wrap_display_handler! {
    pub struct DisplayHandlerBuilder {
        handler: ViewDisplayHandler,
    }

    impl DisplayHandler {
        fn on_address_change(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            if frame.is_none_or(|f| f.is_main() == 0) {
                return;
            }
            if let Some(url) = url {
                let mut state = self.handler.state.borrow_mut();
                // A change no navigation is under way for is same-document
                // (`on_before_browse` labels every other): a navigation of
                // its own, already complete. During a load it is part of
                // that navigation (a router rewriting the url as the page
                // starts).
                if !state.label.under_way() {
                    state.label.label_new(None, Instant::now());
                    state.label.finished = true;
                }
                state.url = url.to_string();
                state.dirty = true;
            }
        }

        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            let mut state = self.handler.state.borrow_mut();
            state.title = title.map(|t| t.to_string()).unwrap_or_default();
            state.dirty = true;
        }

        fn on_cursor_change(
            &self,
            _browser: Option<&mut Browser>,
            _cursor: cef::CursorHandle,
            type_: CursorType,
            _custom_cursor_info: Option<&CursorInfo>,
        ) -> ::std::os::raw::c_int {
            self.handler.cursor.set(Some(page_cursor(type_.into())));
            1
        }

        fn on_media_access_change(
            &self,
            _browser: Option<&mut Browser>,
            has_video_access: ::std::os::raw::c_int,
            has_audio_access: ::std::os::raw::c_int,
        ) {
            self.handler.capture.set((has_video_access != 0, has_audio_access != 0));
        }

        // There is no `on_favicon_urlchange` handler: CEF's own favicon
        // plumbing only ever hands over a URL, and its `icon_urls` list
        // is always empty, even for pages with real favicons (github.com,
        // iana.org). Root cause, per CEF's own issue tracker (chromiumembedded/cef
        // #3293/#3685): `windowless_rendering_enabled` forces CEF's legacy
        // "Alloy" runtime rather than the modern "Chrome" runtime (OSR
        // isn't supported by the Chrome runtime at all) — Alloy predates
        // and never fully wired up the chrome-layer favicon-candidate
        // collection a normal windowed Chrome/CEF browser gets, which is
        // why the callback fired (it was genuinely called) but never
        // carried real candidate URLs -- a CEF/Alloy-runtime limitation in
        // windowless mode, not fixable from this handler's side. Favicons
        // come from `manifold`'s own uniform `{origin}/favicon.ico` HTTP
        // fetch, independent of any engine.
    }
}

impl DisplayHandlerBuilder {
    pub fn build(handler: ViewDisplayHandler) -> DisplayHandler {
        Self::new(handler)
    }
}

#[derive(Clone)]
pub struct ViewLoadHandler {
    state: SharedNavState,
    muted: SharedMuted,
    asks: Asks,
}

impl ViewLoadHandler {
    pub fn new(state: SharedNavState, muted: SharedMuted, asks: Asks) -> Self {
        Self { state, muted, asks }
    }
}

wrap_load_handler! {
    pub struct LoadHandlerBuilder {
        handler: ViewLoadHandler,
    }

    impl LoadHandler {
        /// A load starts in a frame: a top-level one ends every ask (the page's own navigation; the app's commands
        /// withdraw theirs in `main.rs`), a child's only that frame's lists. A `beforeunload` ask comes before this
        /// (the navigation has not committed), so it is not withdrawn by the navigation that raised it (spec P6).
        fn on_load_start(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _transition_type: TransitionType,
        ) {
            let Some(frame) = frame else { return };
            if frame.is_main() != 0 {
                withdraw_all(&self.handler.asks);
            } else {
                withdraw_frame(&self.handler.asks, &frame_id(frame));
            }
        }

        fn on_loading_state_change(
            &self,
            browser: Option<&mut Browser>,
            is_loading: ::std::os::raw::c_int,
            can_go_back: ::std::os::raw::c_int,
            can_go_forward: ::std::os::raw::c_int,
        ) {
            {
                let mut state = self.handler.state.borrow_mut();
                state.loading = is_loading != 0;
                state.label.finished |= is_loading == 0;
                state.can_go_back = can_go_back != 0;
                state.can_go_forward = can_go_forward != 0;
                state.dirty = true;
            }
            // CEF fires this only on a real transition, not per-frame -- so
            // `is_loading == 0` here already *is* the "loading: true -> false"
            // edge WebKit's own poll loop has to detect manually. Ask the
            // renderer whether the page that just finished loading is raw
            // JSON; see `render_process_handler.rs` for the reply side and
            // `manifold_view_protocol::ViewToHost::JsonBody`'s own doc comment.
            if is_loading == 0 {
                if let Some(frame) = browser.and_then(|b| b.main_frame()) {
                    if let Some(mut message) =
                        process_message_create(Some(&crate::render_process_handler::CHECK_JSON_BODY.into()))
                    {
                        frame.send_process_message(ProcessId::RENDERER, Some(&mut message));
                    }
                    // Re-apply the last requested mute state to this
                    // newly-loaded page's own elements -- see `SharedMuted`'s
                    // own doc comment for why CEF needs this and the other
                    // three engines don't.
                    if self.handler.muted.get() {
                        let code = "document.querySelectorAll('video,audio').forEach(function(el){el.muted=true;});";
                        frame.execute_java_script(Some(&code.into()), None, 0);
                    }
                }
            }
        }
    }
}

impl LoadHandlerBuilder {
    pub fn build(handler: ViewLoadHandler) -> LoadHandler {
        Self::new(handler)
    }
}

/// Ends a destroyed frame's lists (its script cannot close them).
#[derive(Clone)]
pub struct ViewFrameHandler {
    asks: Asks,
}

impl ViewFrameHandler {
    pub fn new(asks: Asks) -> Self {
        Self { asks }
    }
}

wrap_frame_handler! {
    pub struct FrameHandlerBuilder {
        handler: ViewFrameHandler,
    }

    impl FrameHandler {
        fn on_frame_detached(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>) {
            if let Some(frame) = frame {
                withdraw_frame(&self.handler.asks, &frame_id(frame));
            }
        }
    }
}

impl FrameHandlerBuilder {
    pub fn build(handler: ViewFrameHandler) -> FrameHandler {
        Self::new(handler)
    }
}

/// What `on_before_browse` makes of a navigation.
#[derive(Debug, PartialEq)]
enum Step {
    /// A link that belongs to another program: cancelled and raised as an ask (`None` when it is over the cap, which
    /// is cancelled and raises nothing). Not a page change, and a frame's counts as much as the page's.
    Outside(Option<Ask>),
    /// A navigation of a child frame: left alone.
    Frame,
    /// A navigation of the page: it labels the load and ends the page's passkey asks.
    Main,
}

/// Classifies a navigation to `url` (`main`: the top frame). The outside link comes first, before the frame check, so
/// no program starts from a frame's navigation. `initiator` is who asked, as far as the engine says: the request's
/// referrer, which is the initiating document's (probe `2026-12-25-t11-probe-cef-a`: the frame's for its `target=_top`
/// link and its `top.location`, the page's for the page's own), and empty when the page's referrer policy withholds it.
/// An empty one is kept: the app treats it as another origin (the box), and the frame being navigated (`frame.url()`)
/// is not the asker.
fn step(url: &str, initiator: &str, main: bool) -> Step {
    if outside_scheme(url).is_some() {
        Step::Outside(Ask::launch(url, initiator))
    } else if main {
        Step::Main
    } else {
        Step::Frame
    }
}

#[derive(Clone)]
pub struct ViewRequestHandler {
    state: SharedNavState,
    asks: Asks,
    /// `auth_credentials` runs on CEF's IO thread and touches only this (the sender and the loop's wake): the rest is
    /// main-thread state.
    signin_sender: SignInSender,
    signins: SignIns,
}

impl ViewRequestHandler {
    pub fn new(state: SharedNavState, asks: Asks, signin_sender: SignInSender, signins: SignIns) -> Self {
        Self { state, asks, signin_sender, signins }
    }
}

wrap_request_handler! {
    pub struct RequestHandlerBuilder {
        handler: ViewRequestHandler,
    }

    impl RequestHandler {
        /// Labels each main-frame navigation by how it started (see
        /// `NavLabel::user_started`). `Request::transition_type` isn't read:
        /// the binding makes it a Rust enum, and a source combined with its
        /// qualifier flags (a redirected link) is no variant of it.
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            user_gesture: ::std::os::raw::c_int,
            is_redirect: ::std::os::raw::c_int,
        ) -> ::std::os::raw::c_int {
            let (url, initiator) = request
                .map(|r| (CefString::from(&r.url()).to_string(), CefString::from(&r.referrer_url()).to_string()))
                .unwrap_or_default();
            let main = frame.is_some_and(|f| f.is_main() != 0);
            match step(&url, &initiator, main) {
                // Cancelled first: nothing after this can start the program. Not a page change, so the page's asks,
                // passkeys and nav label stay as they are.
                Step::Outside(ask) => {
                    if let Some(ask) = ask {
                        self.handler.asks.borrow_mut().ask(CefAsk::Launch, ask);
                    }
                    return 1;
                }
                Step::Frame => return 0,
                Step::Main => {}
            }
            // A download or a 204 never commits, so `on_load_start` alone would leave a passkey ask unsettled.
            withdraw_passkeys(&self.handler.asks);
            // A challenge still crossing from the IO thread belongs to the page that is leaving.
            drain_signins(&self.handler.signins);
            let mut state = self.handler.state.borrow_mut();
            // A redirect continues the navigation it came from, and keeps
            // its label, while that one is under way; a client redirect
            // after the load gets its own.
            if !(is_redirect != 0 && state.label.under_way()) {
                state.label.label_new(Some(user_gesture != 0), Instant::now());
            }
            0 // let it proceed
        }

        /// An HTTP auth challenge, on CEF's IO thread. A proxy's is left to CEF (0: cancelled, as before). A site's
        /// crosses to the main thread with its callback (`SignInSender::offer`, which returns 1), so no engine dialog
        /// opens.
        fn auth_credentials(
            &self,
            _browser: Option<&mut Browser>,
            origin_url: Option<&CefString>,
            is_proxy: ::std::os::raw::c_int,
            _host: Option<&CefString>,
            _port: ::std::os::raw::c_int,
            realm: Option<&CefString>,
            _scheme: Option<&CefString>,
            callback: Option<&mut AuthCallback>,
        ) -> ::std::os::raw::c_int {
            let Some(callback) = callback else { return 0 };
            if is_proxy != 0 {
                return 0;
            }
            let text = |s: Option<&CefString>| s.map(|s| s.to_string()).unwrap_or_default();
            let ask = Ask::SignIn { origin: text(origin_url), realm: text(realm) };
            self.handler.signin_sender.offer(callback.clone(), ask)
        }

        /// A renderer that dies takes the page and every callback it was waiting on: the asks end.
        fn on_render_process_terminated(
            &self,
            _browser: Option<&mut Browser>,
            _status: TerminationStatus,
            _error_code: ::std::os::raw::c_int,
            _error_string: Option<&CefString>,
        ) {
            page_navigates(&self.handler.asks, &self.handler.signins);
        }
    }
}

impl RequestHandlerBuilder {
    pub fn build(handler: ViewRequestHandler) -> RequestHandler {
        Self::new(handler)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outside_link_is_classified_before_the_frame_check() {
        let page = "https://a.test/";
        // Nothing names the asker: the ask says so, and never names the page or the frame instead.
        assert_eq!(
            step("mailto:x@a.test", "", false),
            Step::Outside(Some(Ask::Launch { url: "mailto:x@a.test".into(), origin: String::new() }))
        );
        let ask = |url: &str| Step::Outside(Ask::launch(url, page));
        for main in [true, false] {
            assert_eq!(step("mailto:x@a.test", page, main), ask("mailto:x@a.test"), "main {main}");
            assert_eq!(step("zoommtg://a.test/j", page, main), ask("zoommtg://a.test/j"), "main {main}");
        }
        let Step::Outside(Some(Ask::Launch { url, origin })) = step("tel:+1555", "https://b.test/x", false) else {
            panic!("a tel link is an outside link from a frame")
        };
        assert_eq!((url.as_str(), origin.as_str()), ("tel:+1555", "https://b.test/x"));
        // Over the cap: still cancelled, but nothing is raised.
        let long = format!("mailto:{}", "a".repeat(manifold_view_protocol::URL_CAP));
        assert_eq!(step(&long, page, true), Step::Outside(None));
        // A link the page keeps goes the old ways.
        assert_eq!(step("https://a.test/next", page, true), Step::Main);
        assert_eq!(step("https://a.test/next", page, false), Step::Frame);
        assert_eq!(step("about:blank", page, false), Step::Frame);
    }

    #[test]
    fn the_cursor_table_covers_every_cef_value_once() {
        assert_eq!(CURSOR_TABLE.len(), CT_NUM_VALUES as usize);
        for (i, (c, _)) in CURSOR_TABLE.iter().enumerate() {
            assert!(CURSOR_TABLE[..i].iter().all(|(d, _)| d != c), "{c:?} listed twice");
        }
        assert_eq!(page_cursor(CT_HAND), PageCursor::Pointer);
        assert_eq!(page_cursor(CT_CUSTOM), PageCursor::Default);
        assert_eq!(page_cursor(CT_MIDDLE_PANNING_VERTICAL), PageCursor::AllScroll);
        assert_eq!(page_cursor(CT_DND_LINK), PageCursor::Alias);
    }
}
