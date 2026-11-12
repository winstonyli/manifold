use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

impl MouseButton {
    /// This button's bit in a `buttons` set.
    pub const fn bit(self) -> u8 {
        match self {
            MouseButton::Left => buttons::LEFT,
            MouseButton::Right => buttons::RIGHT,
            MouseButton::Middle => buttons::MIDDLE,
        }
    }
}

/// Bits of a set of held mouse buttons, in the DOM's `MouseEvent.buttons` order (`InputEvent::MouseMove`'s
/// `buttons`). `manifold` is the only producer: the buttons of the page's press still down.
pub mod buttons {
    pub const LEFT: u8 = 1 << 0;
    pub const RIGHT: u8 = 1 << 1;
    pub const MIDDLE: u8 = 1 << 2;
}

// One row per key: the variant (which is also its DOM `KeyboardEvent.code`), its Windows virtual-key
// code, and its DOM `KeyboardEvent.key`. Generates the enum, `KeyCode::ALL` and the accessors, so the
// table exists once. A doc comment on a row lands on its variant.
macro_rules! key_codes {
    ($($(#[$m:meta])* $name:ident $vk:literal $key:literal;)*) => {
        /// A physical key, engine-agnostic — deliberately not winit's own `KeyCode`
        /// (not guaranteed FFI/serialization-stable across winit versions) or any
        /// one engine's native representation (Windows `VK_*` for CEF, a GDK keyval
        /// for WebKitGTK, `keyboard_types::Code` for Servo). `manifold` translates
        /// winit's key into this; each view-host translates this into whatever
        /// its own embedding API wants. Two encodings are standards rather than one
        /// engine's own, so they live here with the table (`key_codes!`): the DOM
        /// `code`/`key` strings and Windows virtual-key codes. GDK keyvals and
        /// Servo's `Code`/`Key` stay in their engine crates.
        ///
        /// Deliberately not exhaustive — common keys only (letters, digits,
        /// navigation, the usual modifiers and editing keys) covers real usage
        /// (typing into a page's form fields, basic shortcuts) without trying to
        /// enumerate every key on every keyboard layout.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        pub enum KeyCode {
            $($(#[$m])* $name,)*
        }

        impl KeyCode {
            /// Every key, in declaration order.
            pub const ALL: &'static [KeyCode] = &[$(KeyCode::$name,)*];

            /// The DOM `KeyboardEvent.code` (`"KeyA"`, `"ShiftLeft"`), which is the variant's own name.
            pub fn dom_code(self) -> &'static str {
                match self {
                    $(KeyCode::$name => stringify!($name),)*
                }
            }

            /// The DOM `KeyboardEvent.key` (`"a"`, `"Enter"`, `" "`). Left and right modifiers share one.
            pub fn dom_key(self) -> &'static str {
                match self {
                    $(KeyCode::$name => $key,)*
                }
            }

            /// The Windows virtual-key code (`VK_*`). Modifiers use the side-specific codes
            /// (`VK_LSHIFT`, ...); `windows_vk_generic` folds them to `VK_SHIFT` and friends.
            pub fn windows_vk(self) -> u32 {
                match self {
                    $(KeyCode::$name => $vk,)*
                }
            }
        }
    };
}

key_codes! {
    KeyA 0x41 "a";
    KeyB 0x42 "b";
    KeyC 0x43 "c";
    KeyD 0x44 "d";
    KeyE 0x45 "e";
    KeyF 0x46 "f";
    KeyG 0x47 "g";
    KeyH 0x48 "h";
    KeyI 0x49 "i";
    KeyJ 0x4A "j";
    KeyK 0x4B "k";
    KeyL 0x4C "l";
    KeyM 0x4D "m";
    KeyN 0x4E "n";
    KeyO 0x4F "o";
    KeyP 0x50 "p";
    KeyQ 0x51 "q";
    KeyR 0x52 "r";
    KeyS 0x53 "s";
    KeyT 0x54 "t";
    KeyU 0x55 "u";
    KeyV 0x56 "v";
    KeyW 0x57 "w";
    KeyX 0x58 "x";
    KeyY 0x59 "y";
    KeyZ 0x5A "z";
    Digit0 0x30 "0";
    Digit1 0x31 "1";
    Digit2 0x32 "2";
    Digit3 0x33 "3";
    Digit4 0x34 "4";
    Digit5 0x35 "5";
    Digit6 0x36 "6";
    Digit7 0x37 "7";
    Digit8 0x38 "8";
    Digit9 0x39 "9";
    Enter 0x0D "Enter";
    Backspace 0x08 "Backspace";
    Tab 0x09 "Tab";
    Space 0x20 " ";
    Escape 0x1B "Escape";
    Delete 0x2E "Delete";
    ArrowLeft 0x25 "ArrowLeft";
    ArrowRight 0x27 "ArrowRight";
    ArrowUp 0x26 "ArrowUp";
    ArrowDown 0x28 "ArrowDown";
    Home 0x24 "Home";
    End 0x23 "End";
    PageUp 0x21 "PageUp";
    PageDown 0x22 "PageDown";
    ShiftLeft 0xA0 "Shift";
    ShiftRight 0xA1 "Shift";
    ControlLeft 0xA2 "Control";
    ControlRight 0xA3 "Control";
    AltLeft 0xA4 "Alt";
    AltRight 0xA5 "Alt";
}

impl KeyCode {
    /// `windows_vk` with left/right modifiers folded to the generic `VK_SHIFT` (0x10),
    /// `VK_CONTROL` (0x11) and `VK_MENU` (0x12), as real Windows key messages and CDP carry them.
    pub fn windows_vk_generic(self) -> u32 {
        match self.windows_vk() {
            0xA0 | 0xA1 => 0x10,
            0xA2 | 0xA3 => 0x11,
            0xA4 | 0xA5 => 0x12,
            vk => vk,
        }
    }

    /// The key types a character of its own (letters, digits, space): its DOM
    /// `key` is that one character. Engines send such keys without text and let
    /// `InputEvent::Char` insert it. A new key fails
    /// `text_keys_are_letters_digits_and_space`; check the WebKit and Servo key
    /// tables then.
    pub fn produces_text(self) -> bool {
        let mut chars = self.dom_key().chars();
        chars.next().is_some() && chars.next().is_none()
    }
}

/// Bitflags for `InputEvent::KeyDown`/`KeyUp`'s `modifiers` field — the
/// modifier keys held *at the time of* this key event, not the event's own
/// key (a `Shift` keypress itself also arrives as a normal `KeyDown` with
/// `Self::SHIFT` set). Combine with `|`; `manifold` is the only producer
/// (tracked from winit's `WindowEvent::ModifiersChanged`).
pub mod modifiers {
    pub const SHIFT: u8 = 1 << 0;
    pub const CONTROL: u8 = 1 << 1;
    pub const ALT: u8 = 1 << 2;
    pub const SUPER: u8 = 1 << 3;
}

/// How far a wheel or touchpad asked to scroll, in the unit its device reports, as winit gives it: each view host
/// converts it once into its engine's own unit (`wheel::WheelUnits` for the Chromium engines). winit's sign: positive
/// values move the content right and down, so positive `y` scrolls up (toward the top of the page) and positive `x`
/// scrolls left, as CEF and Servo read them; Windows' and GDK's horizontal wheel scrolls right on positive.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ScrollDelta {
    /// Wheel notches (winit's `LineDelta`; fractional from a high-resolution wheel or a Windows touchpad). The
    /// engine decides how far a notch goes, as it does for its own browser.
    Lines { x: f64, y: f64 },
    /// Physical pixels of the engine's surface (winit's `PixelDelta`, from a touchpad), the same space as the
    /// coordinates below.
    Pixels { x: f64, y: f64 },
}

impl ScrollDelta {
    /// The two steps as one, when they are in the same unit (a queued run of wheel steps sums); `None` otherwise.
    pub fn plus(self, next: ScrollDelta) -> Option<ScrollDelta> {
        match (self, next) {
            (Self::Lines { x, y }, Self::Lines { x: nx, y: ny }) => Some(Self::Lines { x: x + nx, y: y + ny }),
            (Self::Pixels { x, y }, Self::Pixels { x: nx, y: ny }) => Some(Self::Pixels { x: x + nx, y: y + ny }),
            _ => None,
        }
    }
}

/// Every `x`/`y` below is in **physical
/// pixels of the engine's own rendered surface**, relative to its top-left
/// corner — the exact same space as `HostToView::Resize`'s `width`/
/// `height`. Not CSS pixels, and not DPI-independent logical points.
///
/// That is the one space that needs no per-engine translation: each
/// view-host renders a surface of precisely the pixel size `Resize` gave
/// it (CEF pins `device_scale_factor` to 1.0, Servo/WebKit size their
/// offscreen surface directly in those pixels), and `manifold` composites
/// that surface 1:1 into its content quad, so a physical offset into the
/// on-screen content is already the correct value to send. WebView2 is the
/// one engine that keeps its own separate CSS space (it picks a
/// `RasterizationScale` from the host monitor's DPI, so the page's CSS
/// viewport is the surface divided by that) — `SendMouseInput` takes the
/// raw surface coordinate regardless, and the one remaining script-based
/// consumer there divides by `devicePixelRatio` itself.
///
/// Confirmed live on a 125%-scaled monitor: dividing these by the scale
/// factor before sending (an earlier fix aimed at WebView2's
/// `elementFromPoint` path, back when that drove clicks) made every native
/// click land at 80% of the intended distance from the content's top-left
/// corner.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[rustfmt::skip]
pub enum InputEvent {
    /// `modifiers` (see the `modifiers` module) are the modifier keys held
    /// at the time of this mouse event; every engine forwards them, so
    /// Ctrl+click/Shift+click reach the page instead of a bare click.
    ///
    /// `buttons` (see the `buttons` module) are the page's buttons still down, which an engine needs on a move to
    /// extend a selection or start a drag.
    MouseMove { x: f64, y: f64, buttons: u8, modifiers: u8 },
    /// `click_count` is 1 for a single press, 2 for the second of a double
    /// click, and so on (`manifold`'s `ClickCounter`); `MouseUp` repeats
    /// its press's count.
    MouseDown { x: f64, y: f64, button: MouseButton, modifiers: u8, click_count: u8 },
    MouseUp { x: f64, y: f64, button: MouseButton, modifiers: u8, click_count: u8 },
    Scroll { x: f64, y: f64, delta: ScrollDelta, modifiers: u8 },
    KeyDown { key: KeyCode, modifiers: u8 },
    KeyUp { key: KeyCode, modifiers: u8 },
    /// The actual text a keypress produced (after layout/shift/dead-key
    /// processing) — what a page's text field should actually insert.
    /// Sent alongside `KeyDown`, not instead of it: shortcuts need the
    /// physical key, typing needs the produced character, and they don't
    /// always correspond 1:1 (e.g. Shift+A produces one `KeyDown{KeyA}`
    /// plus one `Char{'A'}`, not two key events).
    Char { codepoint: u32 },
}

/// The app's settings a host acts on, given at spawn (`host_env::ENV_SETTINGS`) and sent again on every change
/// (`HostToView::SetSettings`); applied by `host_env::apply`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostSettings {
    /// Serve `manifold://` pages in the dark palette (a page already open keeps its colors until `Reload`).
    pub dark: bool,
    /// The absolute folder downloads are saved in, as this host sees it (a `/mnt/...` path under WSL). `None`: every
    /// download is refused (reported started and failed).
    pub download_dir: Option<String>,
}

/// Messages sent from the manifold process manager to a view host.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[rustfmt::skip]
pub enum HostToView {
    Navigate { url: String, referrer: Option<String> },
    GoBack,
    GoForward,
    /// Reloads the currently loaded page — every engine here exposes a
    /// plain no-argument reload on its own embedding API (`WebView::
    /// reload`/`Browser::reload`/`WebViewExt::reload`/`ICoreWebView2::
    /// Reload`), unlike `GoBack`/`GoForward`'s can-go-back/forward guard,
    /// so there's nothing to check before sending this.
    Reload,
    Resize { width: u32, height: u32, dpi_scale: f64 },
    Input(InputEvent),
    SetZoom { factor: f64 },
    /// M5: tabs off screen stay alive but stop capturing and sending frames. A host starts `true`; manifold decides
    /// each tab's value in one place (`App::tab_visible`: the tabs on screen, and any tab whose loaded page has not
    /// yet settled into the frame its card keeps). The engine's own event/message-loop pump keeps running regardless (the page keeps
    /// executing, title/url keep updating), only the final capture-and-send step is gated on this.
    SetVisible(bool),
    /// An engine swap asks the old engine for `ViewToHost::StateSnapshot` before replacing it.
    GetState,
    /// Asks for the page's scroll position and dirty-form flag
    /// (`PAGE_STATE_SCRIPT`); the engine answers with `ViewToHost::PageState`.
    /// Sent before a tab sleeps. An engine that cannot answer stays silent
    /// and the host gives up after a few seconds.
    QueryPageState,
    /// Seeds the engine's cookie jar from a JSON array of `jar::Cookie`. Sent once, first, when the app takes in the
    /// connected host, to hosts started with `VIEW_AWAIT_COOKIES=1`, which wait for it before their first navigation.
    ///
    /// The payload holds cookie values (session credentials): the derived `Debug` would print them, so never format
    /// this message (or `ViewToHost::Cookies`) with `{:?}`.
    SetCookies(String),
    /// Asks for every cookie in the engine's jar; the engine answers with `ViewToHost::Cookies`.
    /// An engine that cannot answer, or whose read failed or may be incomplete, stays silent: an answer is only ever a
    /// complete read, since a cookie missing from it can be taken as deleted.
    GetCookies,
    /// Scrolls the page to `(x, y)` once, with retries (`restore_scroll_script`).
    /// Sent after a woken tab's first load.
    RestoreScroll { x: f64, y: f64 },
    /// Begin (or replace) a find-in-page search for `text` in this tab,
    /// jumping to the nearest match. Sent when the find bar's text changes,
    /// or the bar opens with existing text. Supported by CEF, WebKit, and
    /// WebView2 — all three have a real native find API (see each
    /// view-host's own find-handling code); Servo's embedding API has
    /// none, so this is a silent no-op there, same per-engine support gap
    /// as `ViewToHost::OpenTabRequested`.
    FindStart { text: String, match_case: bool },
    /// Advance to the next/previous match of the current find session (the
    /// most recent `FindStart`'s term) — Enter/Shift+Enter in the find bar.
    FindNext,
    FindPrevious,
    /// Ends the find session: clears highlighted matches/selection. Sent
    /// when the find bar closes.
    FindStop,
    /// Opens this engine's own native DevTools UI — a separate real window
    /// the engine manages itself, not part of the tab's own captured
    /// content, so nothing comes back over `ViewToHost` for this. `F12`.
    /// CEF and WebView2 both have a real API for this
    /// (`BrowserHost::show_dev_tools`/`ICoreWebView2::OpenDevToolsWindow`);
    /// WebKit's host ignores it: the inspector window would wait forever under
    /// Xvfb, which has no window manager. Servo's embedding API has no
    /// DevTools/inspector method at all. The host toasts for both instead of
    /// sending (`Tag::DevTools`).
    OpenDevTools,
    /// Mutes/unmutes this tab's audio output — host-initiated (the mute
    /// button), unlike `ViewToHost::AudioPlayingChanged`'s passive
    /// engine-reported state, so there's no matching `ViewToHost` reply:
    /// `manifold` already knows the state it just asked for, same
    /// fire-and-forget shape as `SetZoom`. WebView2 (`ICoreWebView2_8::
    /// SetIsMuted` — the same interface `IsDocumentPlayingAudio` already
    /// uses) and WebKitGTK (`WebView::set_is_muted`, needing the
    /// `webkit2gtk` Cargo feature bumped to `v2_30`) both have a real
    /// native mute API. CEF has no such API short of the same full
    /// `AudioHandler` `AudioPlayingChanged`'s own doc comment already rules
    /// out -- but unlike that read, muting is a plain write, so it doesn't
    /// need `AudioHandler`, or even the `V8Context`/`ProcessMessage` round
    /// trip the audio-playing poll needs: `Frame::execute_java_script`
    /// (fire-and-forget, no return value required either) just sets
    /// `.muted` directly on every `<video>`/`<audio>` element, the same
    /// media-element-only approximation `AudioPlayingChanged`'s own CEF
    /// path uses. Servo's embedding API has no audio control at all --
    /// silent no-op there only.
    SetMuted { muted: bool },
    Shutdown,
    /// The app's settings changed (`HostSettings`): sent to every host whose settings differ, once per change. A
    /// download already running keeps its path.
    SetSettings(HostSettings),
    /// Asks for the page's visible text (`PAGE_TEXT_SCRIPT`) for the local search index; the engine answers
    /// `ViewToHost::PageText`, or stays silent when it cannot or the page has none. Sent a moment after a load ends
    /// and just before a tab sleeps.
    QueryPageText,
}

/// The script every engine that reports `JsonBody`/`RedirectableContent` (all but CEF, which
/// evals the two properties itself) runs once a load finishes. It returns `"json\n<body>"` for a
/// JSON response, `"type\n<content type>"` for any other, and null when the page has none.
pub const PAGE_KIND_SCRIPT: &str = "(function(){var t=document.contentType;if(t==='application/json'){return 'json\\n'+document.body.innerText;}if(t){return 'type\\n'+t;}return null;})();";

/// What `PAGE_KIND_SCRIPT` returned, split by its prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageKindReply {
    /// A JSON response: its `document.body.innerText`.
    Json(String),
    /// Any other response: its content type.
    Other(String),
}

impl PageKindReply {
    /// Parses the script's string result; `None` for any other text.
    pub fn parse(text: &str) -> Option<PageKindReply> {
        if let Some(body) = text.strip_prefix("json\n") {
            Some(PageKindReply::Json(body.to_string()))
        } else {
            text.strip_prefix("type\n").map(|t| PageKindReply::Other(t.to_string()))
        }
    }
}

/// Returns `"<scrollX> <scrollY> <1|0>"`: where the page is scrolled and
/// whether any form field differs from its default (the dirty-form check
/// of idle sleep). A text/number input, textarea or select counts when its
/// value differs from its default; a checkbox or radio when `checked` does;
/// a `contenteditable` element when it has any text. Button-like inputs are
/// ignored. Pages that keep state outside form elements are not detected.
pub const PAGE_STATE_SCRIPT: &str = "(function(){var d=false;var els=document.querySelectorAll('input,textarea,select,[contenteditable]');for(var i=0;i<els.length&&!d;i++){var e=els[i];var t=(e.type||'').toLowerCase();if(e.tagName==='INPUT'){if(t==='button'||t==='submit'||t==='reset'||t==='image'||t==='hidden'||t==='file'){continue;}if(t==='checkbox'||t==='radio'){d=e.checked!==e.defaultChecked;}else{d=e.value!==e.defaultValue;}}else if(e.tagName==='TEXTAREA'){d=e.value!==e.defaultValue;}else if(e.tagName==='SELECT'){for(var j=0;j<e.options.length;j++){if(e.options[j].selected!==e.options[j].defaultSelected){d=true;break;}}}else if(e.isContentEditable){d=(e.textContent||'')!=='';}}return (window.scrollX||0)+' '+(window.scrollY||0)+' '+(d?1:0);})();";

/// Cancels every drag a page would start (links, images, selected text, `draggable`). Hosts that need it install it
/// in every frame before the page's own script runs. An engine drag can't finish under manifold's input: on
/// WebKitGTK it ends cancelled and swallows the release (or kills the host on Wayland; spike v1), and on WebView2 a
/// real OS drag starts an OLE `DoDragDrop` loop that never sees the release, because manifold's window holds the
/// capture, so the tab takes no input until it ends (spike s2). Pages see `dragstart` with `defaultPrevented` and
/// keep their pointer and mouse events. CEF needs none: it cancels the drag itself (s2).
pub const DRAG_GUARD_SCRIPT: &str = "addEventListener('dragstart', e => e.preventDefault(), true);";

/// A tab's page state at the moment of `HostToView::QueryPageState`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageState {
    pub scroll_x: f64,
    pub scroll_y: f64,
    pub dirty_form: bool,
}

impl PageState {
    /// Parses `PAGE_STATE_SCRIPT`'s result; `None` for any other text.
    pub fn parse(text: &str) -> Option<PageState> {
        let mut parts = text.split_whitespace();
        let scroll_x: f64 = parts.next()?.parse().ok().filter(|v: &f64| v.is_finite())?;
        let scroll_y: f64 = parts.next()?.parse().ok().filter(|v: &f64| v.is_finite())?;
        let dirty_form = match parts.next()? {
            "1" => true,
            "0" => false,
            _ => return None,
        };
        parts.next().is_none().then_some(PageState { scroll_x, scroll_y, dirty_form })
    }
}

/// Largest page text kept, in UTF-16 units (the script's `slice` unit) and, after `clean_page_text`, in chars.
pub const TEXT_CAP_UNITS: usize = 65_536;

/// Returns the page's visible text, or null for a page that is not html or plain text. `innerText` omits script and
/// style; whitespace runs are collapsed; the cut is at `TEXT_CAP_UNITS`.
pub const PAGE_TEXT_SCRIPT: &str = "(function(){var t=document.contentType;if(t!=='text/html'&&t!=='text/plain'){return null;}var b=document.body;if(!b){return null;}var s=(b.innerText||'').replace(/\\s+/g,' ').trim().slice(0,65536);if(/[\\uD800-\\uDBFF]$/.test(s)){s=s.slice(0,-1);}return s;})();";

/// A host's reply, guarded: whitespace collapsed again, a replacement char left by a cut surrogate trimmed from the
/// ends, at most `TEXT_CAP_UNITS` chars.
pub fn clean_page_text(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.trim_matches('\u{FFFD}').chars().take(TEXT_CAP_UNITS).collect()
}

/// What a host sends for a `PAGE_TEXT_SCRIPT` result: the cleaned text, or `None` for a null, failed or blank one.
/// Every host runs its result through this before sending `ViewToHost::PageText`.
pub fn page_text_reply(raw: Option<&str>) -> Option<String> {
    let text = clean_page_text(raw?);
    (!text.is_empty()).then_some(text)
}

/// Scrolls to `(x, y)`, retrying on animation frames for up to 3 s until the
/// page is tall (wide) enough to reach it, then to the nearest reachable
/// point. Gives up at once if the user scrolls first (wheel, key, touch).
/// A non-finite coordinate is replaced by 0, so no `NaN`/`inf` reaches the
/// page as source.
pub fn restore_scroll_script(x: f64, y: f64) -> String {
    let f = |v: f64| if v.is_finite() { v } else { 0.0 };
    format!(
        "(function(x,y){{var stop=false;var end=Date.now()+3000;['wheel','keydown','touchstart'].forEach(function(n){{addEventListener(n,function(){{stop=true;}},{{once:true,passive:true}});}});function go(){{if(stop){{return;}}var de=document.documentElement;var reach=de.scrollHeight-innerHeight>=y&&de.scrollWidth-innerWidth>=x;if(reach||Date.now()>=end){{scrollTo(x,y);return;}}scrollTo(x,y);requestAnimationFrame(go);}}go();}})({},{});",
        f(x),
        f(y)
    )
}

/// Messages sent from a view host back to the manifold process manager.
///
/// `FrameReady`'s `pixels` field distinguishes the two transports: a
/// same-machine view-host (Servo, CEF, WebView2) leaves it `None` and writes pixels
/// into the `SharedFrameBuffer` named after the tab id instead (cheaper —
/// no copy through serialization); a WSL2-hosted view-host (WebKit,
/// over `RemoteTransport`) has no shared memory with the Windows host
/// process, so it sends the raw pixel bytes inline here instead.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[rustfmt::skip]
pub enum ViewToHost {
    FrameReady {
        /// Which frame file the frame is in (`frame_path(socket_id, generation)`); unchanged while the size is
        /// unchanged, a new value means a new file. Always 0 on the inline transport (WebKit).
        generation: u32,
        width: u32,
        height: u32,
        /// `None`: the whole frame changed. `Some((x, y, w, h))`: only that rectangle changed since this tab's
        /// previous `FrameReady`; engines report whole rows (`x == 0`, `w == width`).
        damage: Option<(u32, u32, u32, u32)>,
        pixels: Option<Vec<u8>>,
    },
    NavigationStateChanged {
        url: String,
        title: String,
        can_go_back: bool,
        can_go_forward: bool,
        loading: bool,
        /// How the current navigation started, so the host shares only the
        /// url changes a person made (spec "Fields", `url`). `Some(true)`:
        /// a link click, a form submit, back/forward. `Some(false)`: a page
        /// script without a gesture, or the host's own `Navigate`. Redirects
        /// keep the label of the navigation they continue. `None`: the
        /// engine can't tell (Servo, WebKit), or no navigation is under way.
        user_started: Option<bool>,
    },
    /// The reply to `GetState`. It carries nothing: the host sends it after reporting every change its engine had
    /// made when `GetState` was read (`NavState::answer_get_state`; WebKitGTK polls before it reads messages), so the
    /// swap restarts at the tab's URL those reports left. Nothing else moves across a swap: storage stays in each engine, and the
    /// engines expose only relative back/forward, no history list to copy.
    StateSnapshot,
    PageState(PageState),
    /// The engine's whole cookie jar as a JSON array of `jar::Cookie` (name, value, domain, path, expires,
    /// secure, http_only, same_site), the answer to `HostToView::GetCookies`.
    Cookies(String),
    Crashed { reason: String },
    /// The page asked to open a new tab (`target=_blank`, `window.open()`,
    /// ctrl+click) and the view-host intercepted and cancelled it in
    /// place — `manifold` spawns a real child tab for `url` instead.
    /// CEF, WebKit, and WebView2 (`ICoreWebView2::NewWindowRequested`, see
    /// `manifold-view-webview2/src/popup.rs`) send this: their
    /// popup-interception APIs all hand over the target URL before creating
    /// anything. Servo's equivalent
    /// (`WebViewDelegate::request_create_new`) doesn't expose a URL until
    /// you've already constructed a same-process auxiliary `WebView` —
    /// doesn't fit this project's one-process-per-tab architecture, so
    /// Servo tabs don't send this (page-triggered popups fall back to
    /// whatever Servo's own unhandled-request default behavior is).
    /// `user_gesture`: the engine saw a user action (click, key) behind the
    /// request; the host drops requests without one (`page_tab_gate.rs`).
    OpenTabRequested { url: String, user_gesture: bool },
    /// A find-in-page result update for the current search term: `count`
    /// matches found, `active_index` the 1-based position of the currently
    /// selected match among them (0 if `count` is 0). WebKitGTK's
    /// `WebKitFindController` only ever reports a total count, never which
    /// match is currently selected — its view-host always sends
    /// `active_index: 0`, so `manifold` shows just the count for a WebKit
    /// tab rather than "3 of 12".
    FindResult { count: u32, active_index: u32 },
    /// Whether this tab's page is currently producing audio — shown as a
    /// speaker icon on its graph node. Only sent when the value actually
    /// changes. WebView2 (`ICoreWebView2_8::IsDocumentPlayingAudio`/
    /// `add_IsDocumentPlayingAudioChanged`) and WebKitGTK (`WebView::
    /// is_playing_audio`/its `is-playing-audio` GObject notify) both have a
    /// real *passive* native API for this — reading/observing a value
    /// Chromium/WebKit already track internally, no different in kind from
    /// reading `title`, so those two never poll for it. CEF has no such API
    /// short of registering a `Client::audio_handler()`, which takes over
    /// delivering every raw PCM audio packet to the app instead of playing
    /// it through normal OS audio output — a real audio-routing feature,
    /// not a passive read, and a much bigger and riskier change than a tab
    /// icon warrants (get it wrong and CEF tabs go silent). CEF sends this
    /// too, by a different and much lighter route instead: a periodic
    /// `V8Context::eval` (`manifold-view-cef`'s own polling timer, see
    /// `AUDIO_PLAYING_POLL_INTERVAL`) checking whether any `<video>`/
    /// `<audio>` element is currently playing and unmuted -- a real
    /// approximation, not the same guarantee the other two engines'
    /// passive reads give (misses audio the page produces through the Web
    /// Audio API alone with no media element behind it), but covers the
    /// common case without the `AudioHandler` risk. Servo's embedding API
    /// has no such property at all, passive or otherwise.
    AudioPlayingChanged { playing: bool },
    /// A right-click landed on a link — `href` is its resolved absolute
    /// target URL. `manifold` shows a minimal single-item "Open in new
    /// tab" menu at `(x, y)` when this arrives; a right-click that didn't
    /// land on a link sends nothing (no menu to show). All four engines
    /// send this now, each via whichever mechanism fits how that engine
    /// already reports/intercepts input, not one shared implementation:
    /// WebView2/WebKit drive every other input event through a script-
    /// execution API already (`ExecuteScript`/`run_javascript`), so this
    /// reuses that directly — `document.elementFromPoint(x, y)`, walking up
    /// to the nearest `<a href>` ancestor (see `input.rs` in each). CEF
    /// drives input via real native mouse-event injection instead (a
    /// completely different mechanism — see `manifold-view-cef/src/input.rs`)
    /// but has its own native `ContextMenuHandler::on_before_context_menu`
    /// API that hands over `link_url`/`xcoord`/`ycoord` directly, no script
    /// round-trip needed (`context_menu_handler.rs`); `run_context_menu`
    /// always returns "handled" so CEF never tries to show a real popup —
    /// windowless/OSR mode has no window to anchor one to anyway. Servo
    /// requests an `EmbedderControl::ContextMenu` for every right-click,
    /// carrying a structured `ContextMenuElementInformation` (`link_url`
    /// among other fields) directly; letting it drop without an explicit
    /// `.select()`/`.dismiss()` still tells Servo "dismissed, no selection"
    /// (its own `Drop` impl), the same "read the data, suppress the real
    /// menu" outcome the other three engines reach by different means.
    ContextMenuLink { x: f64, y: f64, href: String },
    /// A download started -- `path` is where the host saves it (this project
    /// never prompts for a save location). Every host names the file by one
    /// rule, `crate::downloads::destination`: the suggested name's last
    /// component, made safe and numbered `name (n).ext` if taken, in the
    /// folder `HostSettings::download_dir` names, made if missing. The WebView2
    /// host sets it with `SetResultFilePath` (a retry of a broken transfer
    /// keeps the broken download's path); CEF and WebKit hand it to their
    /// engines. A download the host can't place is reported started and then
    /// failed (`crate::downloads::refused`). `total_bytes` is the
    /// expected final size if the server reported a real `Content-Length`;
    /// `None` for a chunked/unknown-length response, shown as a byte count
    /// with no percentage rather than a guessed bar. `path` is the stable
    /// key `DownloadProgress`/`DownloadCompleted` for this same download are
    /// reported under, final at this point (the host names the file before it
    /// reports it). A WebKit host under WSL reports a Linux path, which the app
    /// maps to a Windows one as it arrives (`process_manager::in_app_terms`).
    /// WebView2, CEF, and WebKit all have a
    /// real native download-progress API; Servo's embedding surface has no
    /// download hook of any kind, so it never sends any `Download*` message.
    /// `url` is what the engine is fetching, when it can say (shown as the card's source line).
    DownloadStarted { path: String, total_bytes: Option<u64>, url: Option<String> },
    /// Bytes received so far for an in-progress download, keyed by the same
    /// `path` its own `DownloadStarted` reported.
    DownloadProgress { path: String, bytes_received: u64 },
    /// A download finished — `path` is the same one its `DownloadStarted`
    /// reported. `manifold` shows a brief "Saved `<path>`" toast here and
    /// marks that download's own graph node/popup row as no longer in
    /// progress.
    DownloadCompleted { path: String },
    /// A download ended without finishing -- `path` is the one its `DownloadStarted` reported, and `failure` says
    /// why: a refusal the host classified itself (`crate::downloads::destination`), or its engine's own failure code,
    /// mapped by the host's `failure_kind`. `manifold` marks the card failed, words the reason on it
    /// (`download_failure.rs`), and stops treating it as in flight.
    DownloadFailed { path: String, failure: DownloadFailure },
    /// The page that just finished loading is a raw JSON response --
    /// `body` is its full text, so `manifold` can parse and show a real
    /// tree view instead of whatever a given engine's own default
    /// plain-text/JSON-viewer rendering looks like (inconsistent across
    /// engines, and not this project's own uniform UI). Detected the same
    /// way on every engine that sends it: once the load finishes, a script
    /// eval checks `document.contentType === 'application/json'` and, only
    /// then, reads back `document.body.innerText` -- `document.contentType`
    /// is a real DOM property every engine here already exposes to script,
    /// reflecting the actual HTTP response header, not a guess from the
    /// URL's own file extension. Sent by WebKit/WebView2/Servo via a script-
    /// eval-with-a-result-callback API -- see `ContextMenuLink`'s own doc
    /// comment for the same three-way split. CEF's `execute_java_script` has
    /// no way to return a value at all, but CEF sends this too, by a
    /// different route: a `RenderProcessHandler` in the renderer subprocess
    /// runs the same two checks via `V8Context::eval` and hands the result
    /// back to the browser process over a `ProcessMessage` -- no V8
    /// extension needed, just CEF's own real mechanism for a renderer to
    /// return a value at all (see `manifold-view-cef`'s `render_process_
    /// handler.rs`). The host converts the tab to a `Json` node from this
    /// same body, right away -- see
    /// `RedirectableContent`'s own doc comment for why JSON takes this
    /// separate route instead of that message's own refetch-and-check path.
    JsonBody { body: String },
    /// The page that just finished loading is a raw, non-JSON response --
    /// detected the exact same way as `JsonBody` (once the load finishes, a
    /// script/`V8Context` eval reads `document.contentType`), just carrying
    /// that raw content-type string back instead of the page's own body.
    /// `manifold` never tries to read the response's actual bytes back
    /// out of the engine for this message -- it does its own independent
    /// `GET` of the tab's current url (same "manifold does its own
    /// uniform HTTP fetch, engine-agnostic" posture `favicon_fetch` already
    /// established for favicons), classifies `content_type` with
    /// `content::kind_of` (the host's one MIME table), refetches the url,
    /// checks the bytes and, when they pass, replaces the tab with the node
    /// the table names at the same position. Sent by all four engines for
    /// any content type but `application/json`, which comes as `JsonBody`
    /// instead and converts from that body.
    RedirectableContent { content_type: String },
    /// The answer to `HostToView::QueryPageText`: the page's visible text, already through `clean_page_text`.
    PageText { text: String },
}

/// Why a download failed, by what the user can do about it (`DownloadFailure::kind`). Closed and payload-free: each
/// host maps its engine's own codes onto these in one function ending `_ => Other` (`failure_kind` in each host).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FailureKind {
    /// The host can't see the app's download folder: a WSL host given a folder it can't map, or a host started by
    /// hand with no folder or a relative one. The failed path is then the bare file name.
    FolderUnreachable,
    /// The folder can't be made, isn't a folder, can't be written to, or can't hold this file (a name too long, a
    /// file too large for its file system).
    FolderUnusable,
    /// The disk the folder is on is full.
    DiskFull,
    /// Security software, a policy, or a malware verdict blocked it.
    Blocked,
    /// The connection failed, timed out or dropped.
    Network,
    /// The server refused it or answered with an error.
    Server,
    /// Anything else, an engine's own cancel included: nothing the user can act on.
    Other,
}

impl FailureKind {
    /// Every kind, in declaration (wire) order.
    pub const ALL: [FailureKind; 7] = [
        FailureKind::FolderUnreachable,
        FailureKind::FolderUnusable,
        FailureKind::DiskFull,
        FailureKind::Blocked,
        FailureKind::Network,
        FailureKind::Server,
        FailureKind::Other,
    ];
}

/// Why `ViewToHost::DownloadFailed`'s download failed: the `kind` the app words, and `detail`, the engine's or OS's
/// own words for the tooltip, empty when there is nothing to add. `detail` never holds a path: only
/// `DownloadFailed::path` is mapped between a WSL host's terms and the app's (`process_manager::in_app_terms`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadFailure {
    pub kind: FailureKind,
    pub detail: String,
}

impl DownloadFailure {
    pub fn new(kind: FailureKind, detail: impl Into<String>) -> Self {
        Self { kind, detail: detail.into() }
    }
}

#[cfg(test)]
mod mouse_button_tests {
    use super::*;

    #[test]
    fn each_button_has_its_dom_buttons_bit() {
        assert_eq!(MouseButton::Left.bit(), buttons::LEFT);
        assert_eq!(MouseButton::Right.bit(), buttons::RIGHT);
        assert_eq!(MouseButton::Middle.bit(), buttons::MIDDLE);
        assert_eq!((buttons::LEFT, buttons::RIGHT, buttons::MIDDLE), (1, 2, 4), "MouseEvent.buttons order");
    }
}

#[cfg(test)]
mod key_code_tests {
    use super::*;

    #[test]
    fn text_keys_are_letters_digits_and_space() {
        let text: Vec<KeyCode> = KeyCode::ALL.iter().copied().filter(|k| k.produces_text()).collect();
        assert_eq!(text.len(), 26 + 10 + 1, "{text:?}");
        assert!(KeyCode::KeyQ.produces_text() && KeyCode::Digit7.produces_text() && KeyCode::Space.produces_text());
        assert!(
            !KeyCode::Enter.produces_text() && !KeyCode::ShiftLeft.produces_text() && !KeyCode::Tab.produces_text()
        );
    }

    #[test]
    fn dom_code_is_the_variant_name_and_vk_codes_are_distinct_per_key() {
        for &key in KeyCode::ALL {
            assert_eq!(key.dom_code(), format!("{key:?}"));
        }
        let mut vks: Vec<u32> = KeyCode::ALL.iter().map(|k| k.windows_vk()).collect();
        vks.sort();
        vks.dedup();
        assert_eq!(vks.len(), KeyCode::ALL.len());
    }

    #[test]
    fn spot_checks_against_the_old_per_view_tables() {
        assert_eq!(KeyCode::KeyA.windows_vk(), 0x41);
        assert_eq!(KeyCode::Digit9.windows_vk(), 0x39);
        assert_eq!(KeyCode::PageUp.windows_vk(), 0x21);
        assert_eq!(KeyCode::AltRight.windows_vk(), 0xA5);
        assert_eq!(KeyCode::AltRight.windows_vk_generic(), 0x12);
        assert_eq!(KeyCode::ShiftLeft.dom_key(), "Shift");
        assert_eq!(KeyCode::Space.dom_key(), " ");
        assert_eq!(KeyCode::KeyQ.dom_key(), "q");
    }

    #[allow(
        dead_code,
        reason = "the macro also emits `ALL`, `dom_code` and `windows_vk`, which this one-key table never calls"
    )]
    mod attrs_pass_through {
        // A doc comment on a variant must compile: `key_codes!` forwards attributes.
        use serde::{Deserialize, Serialize};
        key_codes! {
            /// A documented key.
            KeyA 0x41 "a";
        }

        #[test]
        fn a_documented_variant_compiles() {
            assert_eq!(KeyCode::KeyA.dom_key(), "a");
        }
    }
}

#[cfg(test)]
mod cookie_message_tests {
    use super::*;
    use crate::channel::MessageChannel;
    use std::io::Cursor;

    /// Sends `msg` through the real postcard framing and reads it back.
    fn round_trip<T: Serialize + serde::de::DeserializeOwned>(msg: &T) -> T {
        let mut out = MessageChannel::new(Cursor::new(Vec::new()));
        out.send(msg).unwrap();
        MessageChannel::new(Cursor::new(out.into_inner().into_inner())).recv().unwrap()
    }

    #[test]
    fn the_cookie_messages_round_trip() {
        assert!(matches!(round_trip(&HostToView::GetCookies), HostToView::GetCookies));
        assert!(matches!(round_trip(&HostToView::SetCookies("[]".into())), HostToView::SetCookies(s) if s == "[]"));
        assert!(matches!(round_trip(&ViewToHost::Cookies("[]".into())), ViewToHost::Cookies(s) if s == "[]"));
    }
}

#[cfg(test)]
mod page_kind_tests {
    use super::*;

    #[test]
    fn page_kind_reply_splits_on_the_scripts_prefixes() {
        assert_eq!(PageKindReply::parse("json\n{\"a\":1}"), Some(PageKindReply::Json("{\"a\":1}".into())));
        assert_eq!(PageKindReply::parse("type\nimage/png"), Some(PageKindReply::Other("image/png".into())));
        assert_eq!(PageKindReply::parse("text/html"), None);
        assert_eq!(PageKindReply::parse(""), None);
    }
}

#[cfg(test)]
mod page_state_tests {
    use super::*;

    #[test]
    fn page_state_parses_the_scripts_three_numbers() {
        assert_eq!(
            PageState::parse("12.5 340 1"),
            Some(PageState { scroll_x: 12.5, scroll_y: 340.0, dirty_form: true })
        );
        assert_eq!(PageState::parse("0 0 0"), Some(PageState { scroll_x: 0.0, scroll_y: 0.0, dirty_form: false }));
    }

    #[test]
    fn page_state_rejects_anything_else() {
        for bad in ["", "1 2", "a b c", "1 2 3 4", "1 2 2", "NaN 0 0", "inf 0 0"] {
            assert_eq!(PageState::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn restore_scroll_script_embeds_only_finite_numbers() {
        let s = restore_scroll_script(1.5, 2400.0);
        assert!(s.contains("1.5") && s.contains("2400"), "{s}");
        // A non-finite value must not reach the page as JS source.
        assert_eq!(restore_scroll_script(f64::NAN, 5.0), restore_scroll_script(0.0, 5.0));
        assert_eq!(restore_scroll_script(1.0, f64::INFINITY), restore_scroll_script(1.0, 0.0));
    }
}

/// Fails when the wire shape of `HostToView` or `ViewToHost` changes without `PROTOCOL_VERSION` changing.
/// The fingerprint is FNV-1a over the frames `MessageChannel::send` writes for one representative value per variant,
/// including every `InputEvent`, `MouseButton`, `KeyCode` and `FailureKind`.
#[cfg(test)]
mod wire_shape_tests {
    use super::*;
    use crate::channel::MessageChannel;
    use crate::PROTOCOL_VERSION;
    use std::io::Cursor;

    /// The `PROTOCOL_VERSION` that `RECORDED_FINGERPRINT` was recorded for.
    const RECORDED_FOR_VERSION: u32 = 11;
    /// The fingerprint of the wire shape at `RECORDED_FOR_VERSION`.
    const RECORDED_FINGERPRINT: u64 = 0xc779_5785_e2c6_400f;
    const HOST_TO_VIEW_VARIANTS: usize = 22;
    const VIEW_TO_HOST_VARIANTS: usize = 17;
    const INPUT_EVENT_VARIANTS: usize = 7;
    const MOUSE_BUTTON_VARIANTS: usize = 3;
    const FAILURE_KIND_VARIANTS: usize = 7;

    /// The index of each variant's representative in `host_samples`. Exhaustive on purpose: a new variant does not
    /// compile until it has an index here, and then `host_samples` needs a value at that index.
    fn host_slot(m: &HostToView) -> usize {
        match m {
            HostToView::Navigate { .. } => 0,
            HostToView::GoBack => 1,
            HostToView::GoForward => 2,
            HostToView::Reload => 3,
            HostToView::Resize { .. } => 4,
            HostToView::Input(_) => 5,
            HostToView::SetZoom { .. } => 6,
            HostToView::SetVisible(_) => 7,
            HostToView::GetState => 8,
            HostToView::QueryPageState => 9,
            HostToView::SetCookies(_) => 10,
            HostToView::GetCookies => 11,
            HostToView::RestoreScroll { .. } => 12,
            HostToView::FindStart { .. } => 13,
            HostToView::FindNext => 14,
            HostToView::FindPrevious => 15,
            HostToView::FindStop => 16,
            HostToView::OpenDevTools => 17,
            HostToView::SetMuted { .. } => 18,
            HostToView::Shutdown => 19,
            HostToView::SetSettings(_) => 20,
            HostToView::QueryPageText => 21,
        }
    }

    /// As `host_slot`, for `ViewToHost`.
    fn view_slot(m: &ViewToHost) -> usize {
        match m {
            ViewToHost::FrameReady { .. } => 0,
            ViewToHost::NavigationStateChanged { .. } => 1,
            ViewToHost::StateSnapshot => 2,
            ViewToHost::PageState(_) => 3,
            ViewToHost::Cookies(_) => 4,
            ViewToHost::Crashed { .. } => 5,
            ViewToHost::OpenTabRequested { .. } => 6,
            ViewToHost::FindResult { .. } => 7,
            ViewToHost::AudioPlayingChanged { .. } => 8,
            ViewToHost::ContextMenuLink { .. } => 9,
            ViewToHost::DownloadStarted { .. } => 10,
            ViewToHost::DownloadProgress { .. } => 11,
            ViewToHost::DownloadCompleted { .. } => 12,
            ViewToHost::DownloadFailed { .. } => 13,
            ViewToHost::JsonBody { .. } => 14,
            ViewToHost::RedirectableContent { .. } => 15,
            ViewToHost::PageText { .. } => 16,
        }
    }

    /// As `host_slot`, for `InputEvent`, which `HostToView::Input` carries.
    fn input_slot(e: &InputEvent) -> usize {
        match e {
            InputEvent::MouseMove { .. } => 0,
            InputEvent::MouseDown { .. } => 1,
            InputEvent::MouseUp { .. } => 2,
            InputEvent::Scroll { .. } => 3,
            InputEvent::KeyDown { .. } => 4,
            InputEvent::KeyUp { .. } => 5,
            InputEvent::Char { .. } => 6,
        }
    }

    /// As `host_slot`, for `MouseButton`.
    fn button_slot(b: &MouseButton) -> usize {
        match b {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            MouseButton::Middle => 2,
        }
    }

    /// As `host_slot`, for `FailureKind`, which `ViewToHost::DownloadFailed` carries.
    fn failure_kind_slot(k: &FailureKind) -> usize {
        match k {
            FailureKind::FolderUnreachable => 0,
            FailureKind::FolderUnusable => 1,
            FailureKind::DiskFull => 2,
            FailureKind::Blocked => 3,
            FailureKind::Network => 4,
            FailureKind::Server => 5,
            FailureKind::Other => 6,
        }
    }

    fn input_samples() -> Vec<InputEvent> {
        let key = KeyCode::KeyA;
        vec![
            InputEvent::MouseMove { x: 1.0, y: 2.0, buttons: crate::buttons::RIGHT, modifiers: modifiers::ALT },
            InputEvent::MouseDown {
                x: 1.0,
                y: 2.0,
                button: MouseButton::Left,
                modifiers: modifiers::SHIFT,
                click_count: 2,
            },
            InputEvent::MouseUp {
                x: 1.0,
                y: 2.0,
                button: MouseButton::Right,
                modifiers: modifiers::CONTROL,
                click_count: 3,
            },
            InputEvent::Scroll {
                x: 1.0,
                y: 2.0,
                delta: ScrollDelta::Lines { x: 3.0, y: 4.0 },
                modifiers: modifiers::SUPER,
            },
            InputEvent::KeyDown { key, modifiers: modifiers::SHIFT },
            InputEvent::KeyUp { key, modifiers: modifiers::CONTROL },
            InputEvent::Char { codepoint: 0x1F600 },
        ]
    }

    fn host_samples() -> Vec<HostToView> {
        vec![
            HostToView::Navigate { url: "https://example.com".into(), referrer: Some("https://a.test".into()) },
            HostToView::GoBack,
            HostToView::GoForward,
            HostToView::Reload,
            HostToView::Resize { width: 800, height: 600, dpi_scale: 1.25 },
            HostToView::Input(input_samples().remove(1)),
            HostToView::SetZoom { factor: 1.5 },
            HostToView::SetVisible(true),
            HostToView::GetState,
            HostToView::QueryPageState,
            HostToView::SetCookies("[]".into()),
            HostToView::GetCookies,
            HostToView::RestoreScroll { x: 3.0, y: 4.0 },
            HostToView::FindStart { text: "needle".into(), match_case: true },
            HostToView::FindNext,
            HostToView::FindPrevious,
            HostToView::FindStop,
            HostToView::OpenDevTools,
            HostToView::SetMuted { muted: true },
            HostToView::Shutdown,
            HostToView::SetSettings(HostSettings {
                dark: true,
                download_dir: Some("C:\\Users\\Zoë Q\\Downloads".into()),
            }),
            HostToView::QueryPageText,
        ]
    }

    fn view_samples() -> Vec<ViewToHost> {
        vec![
            ViewToHost::FrameReady {
                generation: 7,
                width: 800,
                height: 600,
                damage: Some((0, 0, 10, 10)),
                pixels: None,
            },
            ViewToHost::NavigationStateChanged {
                url: "https://example.com".into(),
                title: "Example".into(),
                can_go_back: true,
                can_go_forward: false,
                loading: true,
                user_started: Some(true),
            },
            ViewToHost::StateSnapshot,
            ViewToHost::PageState(PageState { scroll_x: 1.0, scroll_y: 2.0, dirty_form: true }),
            ViewToHost::Cookies("[]".into()),
            ViewToHost::Crashed { reason: "gone".into() },
            ViewToHost::OpenTabRequested { url: "https://example.com".into(), user_gesture: true },
            ViewToHost::FindResult { count: 3, active_index: 1 },
            ViewToHost::AudioPlayingChanged { playing: true },
            ViewToHost::ContextMenuLink { x: 5.0, y: 6.0, href: "https://example.com".into() },
            ViewToHost::DownloadStarted {
                path: "a.bin".into(),
                total_bytes: Some(1 << 40),
                url: Some("https://example.com/a.bin".into()),
            },
            ViewToHost::DownloadProgress { path: "a.bin".into(), bytes_received: 1 << 40 },
            ViewToHost::DownloadCompleted { path: "a.bin".into() },
            ViewToHost::DownloadFailed {
                path: "a.bin".into(),
                failure: DownloadFailure::new(FailureKind::Network, "connection reset"),
            },
            ViewToHost::JsonBody { body: "{}".into() },
            ViewToHost::RedirectableContent { content_type: "image/png".into() },
            ViewToHost::PageText { text: "hello".into() },
        ]
    }

    /// The frames `MessageChannel::send` writes for `samples`, one after another.
    fn frames<T: Serialize>(samples: &[T]) -> Vec<u8> {
        let mut ch = MessageChannel::new(Cursor::new(Vec::new()));
        for s in samples {
            ch.send(s).unwrap();
        }
        ch.into_inner().into_inner()
    }

    /// FNV-1a, 64-bit.
    fn fnv1a(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
    }

    #[test]
    fn wire_shape_matches_the_recorded_fingerprint() {
        let host = host_samples();
        let view_kind = view_samples();
        assert_eq!(host.len(), HOST_TO_VIEW_VARIANTS, "HostToView has a new variant: add its sample and index");
        assert_eq!(view_kind.len(), VIEW_TO_HOST_VARIANTS, "ViewToHost has a new variant: add its sample and index");
        for (i, m) in host.iter().enumerate() {
            assert_eq!(host_slot(m), i, "host_samples is out of step with host_slot");
        }
        for (i, m) in view_kind.iter().enumerate() {
            assert_eq!(view_slot(m), i, "view_samples is out of step with view_slot");
        }

        let inputs = input_samples();
        assert_eq!(inputs.len(), INPUT_EVENT_VARIANTS, "InputEvent has a new variant: add its sample and index");
        for (i, e) in inputs.iter().enumerate() {
            assert_eq!(input_slot(e), i, "input_samples is out of step with input_slot");
        }
        let buttons = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];
        assert_eq!(buttons.len(), MOUSE_BUTTON_VARIANTS, "MouseButton has a new variant: add it and its index");
        for (i, b) in buttons.iter().enumerate() {
            assert_eq!(button_slot(b), i, "buttons is out of step with button_slot");
        }
        assert_eq!(
            FailureKind::ALL.len(),
            FAILURE_KIND_VARIANTS,
            "FailureKind has a new variant: add it to ALL and its index"
        );
        for (i, k) in FailureKind::ALL.iter().enumerate() {
            assert_eq!(failure_kind_slot(k), i, "FailureKind::ALL is out of step with failure_kind_slot");
        }
        // Every `MouseButton`, and every `KeyCode` (its wire form is its position in the table).
        let press = |button| InputEvent::MouseDown { x: 0.0, y: 0.0, button, modifiers: 0, click_count: 1 };
        let mut bytes = frames(&inputs);
        bytes.extend(frames(&buttons.map(press)));
        // The `ScrollDelta` variant `input_samples` doesn't carry (exhaustive: a new one doesn't compile until listed).
        let pixels = ScrollDelta::Pixels { x: 5.0, y: 6.0 };
        match pixels {
            ScrollDelta::Lines { .. } | ScrollDelta::Pixels { .. } => {}
        }
        bytes.extend(frames(&[InputEvent::Scroll { x: 0.0, y: 0.0, delta: pixels, modifiers: 0 }]));
        bytes.extend(frames(
            &KeyCode::ALL.iter().map(|&key| InputEvent::KeyDown { key, modifiers: 0 }).collect::<Vec<_>>(),
        ));
        // Every `FailureKind`, as `DownloadFailed` carries it.
        let failed = |kind| ViewToHost::DownloadFailed { path: String::new(), failure: DownloadFailure::new(kind, "") };
        bytes.extend(frames(&FailureKind::ALL.map(failed)));
        bytes.extend(frames(&host));
        bytes.extend(frames(&view_kind));
        let actual = fnv1a(&bytes);
        assert!(
            actual == RECORDED_FINGERPRINT,
            "the HostToView/ViewToHost wire shape changed (fingerprint {actual:#018x}, recorded \
             {RECORDED_FINGERPRINT:#018x}). Bump PROTOCOL_VERSION in manifold-view-protocol/src/lib.rs, then in this test set \
             RECORDED_FOR_VERSION to the new PROTOCOL_VERSION and RECORDED_FINGERPRINT to {actual:#018x}."
        );
        assert_eq!(
            PROTOCOL_VERSION, RECORDED_FOR_VERSION,
            "PROTOCOL_VERSION is {PROTOCOL_VERSION} but this test records version {RECORDED_FOR_VERSION}. If the bump \
             was deliberate and the wire shape is unchanged, set RECORDED_FOR_VERSION to {PROTOCOL_VERSION}."
        );
    }
}

#[cfg(test)]
mod page_text_tests {
    use super::*;

    #[test]
    fn page_text_script_is_one_expression_returning_a_string_or_null() {
        assert!(PAGE_TEXT_SCRIPT.starts_with("(function(){"));
        assert!(PAGE_TEXT_SCRIPT.contains("text/html") && PAGE_TEXT_SCRIPT.contains("text/plain"));
        assert!(PAGE_TEXT_SCRIPT.contains(&TEXT_CAP_UNITS.to_string()));
        // The cut must not leave half a surrogate pair: serde_json rejects the reply and the page's text is lost.
        assert!(PAGE_TEXT_SCRIPT.contains("[\\uD800-\\uDBFF]$"));
    }

    #[test]
    fn clean_page_text_collapses_whitespace_and_caps() {
        assert_eq!(clean_page_text("a \n\t b  c"), "a b c");
        let long = "x".repeat(TEXT_CAP_UNITS * 2);
        assert_eq!(clean_page_text(&long).chars().count(), TEXT_CAP_UNITS);
        assert_eq!(
            clean_page_text("\u{FFFD}ok"),
            "ok",
            "a replacement char from a cut surrogate is dropped at the edges"
        );
    }

    #[test]
    fn a_null_or_blank_reply_sends_nothing() {
        assert_eq!(page_text_reply(None), None);
        assert_eq!(page_text_reply(Some("  \n ")), None);
    }

    #[test]
    fn a_reply_is_cleaned() {
        assert_eq!(page_text_reply(Some(" a  b ")).as_deref(), Some("a b"));
    }
}
