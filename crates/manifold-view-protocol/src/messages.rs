use crate::page_cursor::PageCursor;
use crate::passkey::{PasskeyAsk, PasskeySignal};
use crate::storage::StorageBody;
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
    F1 0x70 "F1";
    F2 0x71 "F2";
    F5 0x74 "F5";
    F12 0x7B "F12";
    Equal 0xBB "=";
    Minus 0xBD "-";
    NumpadAdd 0x6B "+";
    NumpadSubtract 0x6D "-";
    Numpad0 0x60 "0";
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

    /// The key types a character of its own (letters, digits, space, `=`, `-`, numpad `+`, `-`, `0`): its DOM
    /// `key` is that one character. Engines send such keys without text and let
    /// `InputEvent::Char` insert it. A new key fails
    /// `text_keys_type_one_character`; check the WebKit and Servo key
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
/// it (CEF takes `Resize.dpi_scale` as its `device_scale_factor`: it is told the size divided by it, crops its paint
/// to the surface, and divides these positions by it at its own boundary; Servo/WebKit size their
/// offscreen surface directly in those pixels), and `manifold` composites
/// that surface 1:1 into its content quad, so a physical offset into the
/// on-screen content is already the correct value to send. WebView2 is the
/// other engine, with CEF, that keeps its own separate CSS space (it sets
/// `RasterizationScale` from `Resize.dpi_scale`, so the page's CSS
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
    /// The page's press is cancelled (the app took the pointer, e.g. for a window-edge resize): it ends with no click
    /// and no context menu. `buttons` is the held set of the press it ends. The page may see no closing event at all,
    /// no `pointerup` or `mouseup` (none on CEF and WebView2), so its own drag state stays open until its next press;
    /// on Servo and WebKitGTK it gets `pointerup` and `mouseup` on the element at the view's corner. On WebView2 the
    /// page also sees an enter after it, from the re-entry (`ReenterMove`).
    PointerCancel { buttons: u8 },
    /// A move with no button held to a page that may have lost track of the pointer: its tab was hidden, its document
    /// changed, or a press was cancelled. It must reach the page and refresh its hover and cursor, even at the point
    /// the page last saw.
    ReenterMove { x: f64, y: f64, modifiers: u8 },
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

/// The JSON body of `HostToView::Seed`, generic over the cookie type so each side parses with its own type and its own
/// `serde_json`. Unknown fields are ignored, so a later body can add one.
#[derive(Serialize, Deserialize)]
pub struct SeedBody<C> {
    pub replace: bool,
    pub cookies: Vec<C>,
    /// The top frame's storage to write back before the site's scripts run (an engine swap or a wake); `None`: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<StorageBody>,
}

/// The JSON body of `ViewToHost::Pulled`, generic over the cookie type as `SeedBody` is: the engine's whole cookie jar
/// and, when the read succeeded, the top frame's storage.
#[derive(Serialize, Deserialize)]
pub struct PulledBody<C> {
    pub cookies: Vec<C>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<StorageBody>,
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
    /// yet settled into the frame its card keeps). The host's loop keeps running (title and url keep updating). Where
    /// the engine has a hidden state the host also sets it, and the engine stops rendering and throttles the page:
    /// CEF `was_hidden`, WebView2 `IsVisible`, Servo `hide()` (timers slowed to 1 s, no rAF, but no
    /// `visibilitychange`: PARKED.md "Servo's hidden pages stay visible"). WebKitGTK only stops sending frames, so its
    /// pages keep running at full rate.
    SetVisible(bool),
    /// An engine swap asks the old engine for `ViewToHost::StateSnapshot` before replacing it.
    GetState,
    /// Asks for the page's scroll position and dirty-form flag
    /// (`page_state_script`); the engine answers with `ViewToHost::PageState`.
    /// Sent before a tab sleeps. An engine that cannot answer stays silent
    /// and the host gives up after a few seconds. `leave_guard` (set only when a tab is being closed) also asks
    /// whether the page has a `beforeunload` guard; sleep leaves it off, so no page handler runs.
    QueryPageState { leave_guard: bool },
    /// Seeds the engine's cookie jar: a JSON `SeedBody` of `jar::Cookie`s. Sent once, first, when the app takes in the
    /// connected host, to hosts started with `VIEW_AWAIT_COOKIES=1`, which wait for it before their first navigation
    /// (a CEF browser waits for it from its `OpenBrowser`). With `replace` the engine's cookies are cleared first;
    /// without it only cookies the profile lacks are added.
    ///
    /// The payload holds cookie values (session credentials): the derived `Debug` would print them, so never format
    /// this message (or `ViewToHost::Pulled`) with `{:?}`.
    Seed(String),
    /// Asks for every cookie in the engine's jar; the engine answers with `ViewToHost::Pulled`, echoing `last`.
    /// `last` marks the reaper's final pull of a closing tab, so its reply can be told from a periodic one in flight.
    /// `deep` also reads the page's IndexedDB (a swap's pull), so the host allows its storage read `DEEP_READ_WAIT`.
    /// An engine that cannot answer, or whose read failed or may be incomplete, stays silent: an answer is only ever a
    /// complete read, since a cookie missing from it can be taken as deleted.
    Pull { last: bool, deep: bool },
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
    /// The answer to `ViewToHost::Ask` `id` (the user's, or the app's default for an ask it will not show). The
    /// host reads an answer the ask does not admit (`Ask::admits`) as `Ask::default_answer`. Never refused or
    /// coalesced by the app's send queue.
    Answer { id: u32, answer: Answer },
    /// Hand the foreground back to the app's window. The app sends it whenever a host window (or one it owns) is in
    /// front and the app owns the keyboard: a text field, modal or palette wants keys, or the lift ended. The host
    /// obeys only while the foreground window's root owner is the app (`return_foreground`), so a late message never
    /// steals from another application.
    ForegroundToApp,
    /// On a CEF host's control link: opens one more browser in the host's process, whose own pipe pair is named by
    /// `socket_id`, loading `initial_url`. The tab's `Seed` follows on that pair.
    OpenBrowser { socket_id: String, initial_url: String },
    /// The tab's jar no longer allows `kinds` on `origin` (a forgotten grant or a remembered Block). A host that keeps
    /// an engine copy of a grant drops it (CEF's media permission overrides, `manifold-view-cef` `media_grant`); the
    /// others keep none and ignore it. Never refused or coalesced by the app's send queue.
    Revoke { origin: String, kinds: Vec<PermissionKind> },
    /// Writes the page as a PDF at `path` (absolute, ending `.pdf`) on `paper`, with the engine's own margins and scale and no
    /// header or footer, then answers with exactly one `ViewToHost::Printed`, whether it worked or not. Hosts without
    /// a PDF call (Servo, WebKitGTK) ignore it; the app asks only a host that reports `Tag::Print`.
    Print { path: String, paper: Paper },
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

/// The dirty-form half of `page_state_script`: declares `d`, true when any form field differs from its default (the
/// dirty-form check of idle sleep). A text/number input, textarea or select counts when its value differs from its
/// default; a checkbox or radio when `checked` does; a `contenteditable` element when it has any text. Button-like
/// inputs are ignored. Pages that keep state outside form elements are not detected.
const PAGE_STATE_DIRTY: &str = "var d=false;var els=document.querySelectorAll('input,textarea,select,[contenteditable]');for(var i=0;i<els.length&&!d;i++){var e=els[i];var t=(e.type||'').toLowerCase();if(e.tagName==='INPUT'){if(t==='button'||t==='submit'||t==='reset'||t==='image'||t==='hidden'||t==='file'){continue;}if(t==='checkbox'||t==='radio'){d=e.checked!==e.defaultChecked;}else{d=e.value!==e.defaultValue;}}else if(e.tagName==='TEXTAREA'){d=e.value!==e.defaultValue;}else if(e.tagName==='SELECT'){for(var j=0;j<e.options.length;j++){if(e.options[j].selected!==e.options[j].defaultSelected){d=true;break;}}}else if(e.isContentEditable){d=(e.textContent||'')!=='';}}";

/// Declares `g`: whether the page would ask before it is left (a `beforeunload` guard), for a tab being closed. A page
/// the user never activated reports none, as Chromium and WebKit decline the dialog then (where
/// `navigator.userActivation` is missing it counts as activated). Otherwise an initialised `BeforeUnloadEvent` goes to
/// `window` in the top frame and each same-origin child frame, and a guard is any event that came back
/// `defaultPrevented` or with a non-empty string `returnValue`. A throw (a cross-origin frame, say) reports none for
/// that frame. A handler that only sets `returnValue = ''` reads as no guard on every engine (spec Risk P7).
const PAGE_STATE_GUARD: &str = "var g=0;try{if(!(navigator.userActivation&&navigator.userActivation.hasBeenActive===false)){var f=function(w,n){try{var e=w.document.createEvent('BeforeUnloadEvent');e.initEvent('beforeunload', false, true);w.dispatchEvent(e);if(e.defaultPrevented||(typeof e.returnValue==='string'&&e.returnValue!=='')){g=1;}for(var k=0;n<8&&k<w.frames.length;k++){f(w.frames[k],n+1);}}catch(x){}};f(window,0);}}catch(x){}";

/// Returns `"<scrollX> <scrollY> <1|0> <1|0|->"`: where the page is scrolled, whether any form field differs from its
/// default (`PAGE_STATE_DIRTY`), and, when `leave_guard` is set, whether the page would ask before it is left
/// (`PAGE_STATE_GUARD`). Without the flag the script dispatches no event, so no page handler runs, and the fourth token
/// is `-`.
pub fn page_state_script(leave_guard: bool) -> String {
    let (probe, token) = if leave_guard { (PAGE_STATE_GUARD, "(g?' 1':' 0')") } else { ("", "' -'") };
    format!("(function(){{{PAGE_STATE_DIRTY}{probe}return (window.scrollX||0)+' '+(window.scrollY||0)+' '+(d?1:0)+{token};}})();")
}

/// Cancels every drag a page would start (links, images, selected text, `draggable`). Hosts that need it install it
/// in every frame before the page's own script runs. An engine drag can't finish under manifold's input: on
/// WebKitGTK it ends cancelled and swallows the release (or kills the host on Wayland; spike v1), and on WebView2 a
/// real OS drag starts an OLE `DoDragDrop` loop that never sees the release, because manifold's window holds the
/// capture, so the tab takes no input until it ends (spike s2). Pages see `dragstart` with `defaultPrevented` and
/// keep their pointer and mouse events. CEF needs none: it cancels the drag itself (s2). The `auxclick` listener
/// swallows the button-0 `auxclick` a WebKitGTK cancel (`PointerCancel`) would otherwise deliver to the page (spec
/// "Cancel", g1).
pub const DRAG_GUARD_SCRIPT: &str = "addEventListener('dragstart', e => e.preventDefault(), true);addEventListener('auxclick', e => { if (e.button === 0) { e.preventDefault(); e.stopImmediatePropagation(); } }, true);";

/// The page script that takes a single-choice `<select>` from the engine on WebView2 and CEF (spec "Hosts", `<select>`
/// on WebView2 and CEF). A function expression: a host installs `"(" + SELECT_SCRIPT + ")(" + post + ")"` in every
/// frame before the page's own script, with `post` the host's send function, bound by the host at install (WebView2:
/// `(w, p) => m => p.call(w, m)` over `chrome.webview` and its `postMessage`). The script stops the opening inputs (a
/// primary `mousedown`, Alt+Down, Alt+Up, F4 and Space), reads the options, and sends `open <token> <x> <y> <w> <h>
/// <selected|-1>` then one line per item (`g`, `d` or `o`, then the label) or `close <token>` (`select_message` reads
/// them); the rect is in physical pixels of the top page. Every frame posts its own list to the host (user decision r1,
/// spec Risks P2): the embedding page sees no label, selection or answer. Only geometry crosses frames: a child asks
/// its parent `where` and gets back its content box's origin and clip, which it adds to its rect. Tokens are per frame,
/// so the host keeps the frame with each ask, and answers by running `select_answer_script` in that frame.
pub const SELECT_SCRIPT: &str = include_str!("select_script.js");

/// The page script that replaces `window.print` with a post of the line `print` (`print_request` reads it). A function
/// expression, installed beside `SELECT_SCRIPT` in every frame with the same bound `post`, so a page that posts
/// `print` itself, past the host's secret, is dropped as a select line is.
pub const PRINT_SCRIPT: &str = include_str!("print_script.js");

/// What a line posted by `PRINT_SCRIPT` says, from the top page or (`frame`) a child frame: `None` for any other line.
/// A host routes this before `select_message`, which drops a line it does not know.
pub fn print_request(line: &str, frame: bool) -> Option<ViewToHost> {
    (line == "print").then_some(ViewToHost::PrintRequested { frame })
}

/// Queues the `PrintRequested` `line` makes onto a host's outgoing `queue`, if it is one; whether it was. At most one
/// of each `frame` kind waits, so a page calling `print()` in a loop queues nothing more between two turns of the
/// host's loop.
pub fn queue_print_request(queue: &mut Vec<ViewToHost>, line: &str, frame: bool) -> bool {
    let Some(request) = print_request(line, frame) else { return false };
    let waiting = queue.iter().any(|m| matches!(m, ViewToHost::PrintRequested { frame: f } if *f == frame));
    if !waiting {
        queue.push(request);
    }
    true
}

/// The largest edge or offset of a select's rect `select_message` keeps, in physical pixels: the surface cap
/// (`crates/manifold/src/gpu.rs`, `frame_is_valid`). A page can post any number, so one outside `0..=RECT_MAX` is
/// clamped.
pub const RECT_MAX: f64 = 16384.0;

/// What a select message from `SELECT_SCRIPT` says: its token, and the `Ask::Select` for an `open` (`None` for a
/// `close`), capped like `AskTable::ask`, its rect clamped to `0..=RECT_MAX` and `selected` dropped unless it names an
/// item. A message that does not parse is `None`: a page can post anything, so it is dropped whole.
pub fn select_message(text: &str) -> Option<(u32, Option<Ask>)> {
    let mut lines = text.split('\n');
    let head: Vec<&str> = lines.next()?.split(' ').collect();
    match head[..] {
        ["close", token] => Some((token.parse().ok()?, None)),
        ["open", token, x, y, w, h, selected] => {
            let num = |s: &str| s.parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| n.clamp(0.0, RECT_MAX));
            let rect = Rect { x: num(x)?, y: num(y)?, w: num(w)?, h: num(h)? };
            let selected = match selected.parse::<i64>().ok()? {
                -1 => None,
                i => Some(u32::try_from(i).ok()?),
            };
            let mut items = Vec::new();
            for line in lines {
                let flag = line.chars().next()?;
                if !matches!(flag, 'g' | 'd' | 'o') {
                    return None;
                }
                if items.len() < crate::ask_table::ITEMS_CAP {
                    let mut label = line[1..].to_string();
                    crate::ask_table::cut(&mut label, crate::ask_table::LABEL_CAP);
                    items.push(SelectItem { label, group: flag == 'g', enabled: flag != 'd' });
                }
            }
            let selected = selected.filter(|&i| (i as usize) < items.len());
            Some((token.parse().ok()?, Some(Ask::Select { rect, items, selected })))
        }
        _ => None,
    }
}

/// The script a host runs in the ask's own frame to answer select `token`: `pick` is an index into the ask's
/// `items`, `None` leaves the element as it is.
pub fn select_answer_script(token: u32, pick: Option<u32>) -> String {
    let pick = pick.map_or(-1, i64::from);
    format!("window.__mfSelectAnswer&&window.__mfSelectAnswer({token},{pick});")
}

/// A rectangle in the surface pixels `InputEvent` uses.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// What an engine wants the user to answer: a script dialog, a `<select>` list the app draws, or a passkey call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Ask {
    /// `origin` is the address (an origin, or a url on it) of the document that called the dialog, which a frame's is
    /// not the tab's; `None` when the engine cannot say, and for a `Leave`, which the app words itself.
    /// Page-controlled.
    Dialog { message: String, kind: DialogKind, origin: Option<String> },
    /// `rect` is the element's; `items` one flat list in page order; `selected` indexes `items`.
    Select { rect: Rect, items: Vec<SelectItem>, selected: Option<u32> },
    /// A page's `navigator.credentials.create` or `get`, raised by `route_passkey` from the wrapper's post. Admits
    /// `Answer::Passkey` and `Cancel`.
    Passkey(PasskeyAsk),
    /// A file or folder chooser. `accept` is lower-cased tokens (".png", "image/*"). Admits `Answer::Files`
    /// (non-empty, one path unless `multiple`) and `Cancel`.
    File { accept: Vec<String>, multiple: bool, folder: bool },
    /// A page's request for `kinds`. `origin` is the asker's, as the engine gives it. Admits `Ok` and `Cancel`.
    Permission { origin: String, kinds: Vec<PermissionKind> },
    /// An HTTP auth challenge. Admits `Answer::SignIn` and `Cancel`.
    SignIn { origin: String, realm: String },
    /// A right-click on the page, held by the engine until the app answers: the app draws the menu. `at` is the
    /// click's point in the page's surface pixels, the space `InputEvent`'s `x` and `y` use. `link` and `image` are
    /// the URLs under the click and `selection` the selected text (all page-controlled); `can` lists the commands
    /// the engine can run now, each once. A URL longer than `URL_CAP` is left out (`None`), never cut. Admits
    /// `Answer::Do` of a command in `can`, and `Cancel`.
    Menu { at: (f64, f64), link: Option<String>, image: Option<String>, selection: String, can: Vec<PageCommand> },
    /// A page's link that belongs to another program (`mailto:`, `zoommtg:`), which the host has already cancelled:
    /// the host ignores the answer, since being an ask gives it the queue, caps, withdrawal and box. `origin` is the
    /// asking frame's, as the engine gives it (page-controlled). `url` is never cut: made only by `Ask::launch`,
    /// which leaves out one over `URL_CAP`. Admits `Ok` and `Cancel`.
    Launch { url: String, origin: String },
}

/// Longest URL a `Ask::Menu` carries; one over it is left out, since a cut URL would name another page.
pub const URL_CAP: usize = 10_000;

/// A command an engine runs on a page when the user picks it from a `Ask::Menu`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageCommand {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    CopyImage,
    SaveImage,
    SaveLink,
}

/// What a `Ask::Permission` asks to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PermissionKind {
    Camera,
    Microphone,
    Geolocation,
    Notifications,
    ClipboardRead,
}

/// The paper a print is laid out on (`HostToView::Print`), by the system locale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Paper {
    A4,
    Letter,
}

/// What an engine could not do for a page, which the app says in a toast (`ViewToHost::Refused`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    Picker,
    ScreenShare,
}

/// A sign-in password: never printed by `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Which script dialog a `Ask::Dialog` is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DialogKind {
    Alert,
    Confirm,
    Prompt {
        default: String,
    },
    /// `beforeunload`; the message is empty.
    Leave,
}

/// One entry of a `Ask::Select` list. A group label is an item with `group: true`: drawn as a header, never pickable
/// (kept apart from `enabled: false` because the two look different).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectItem {
    pub label: String,
    pub group: bool,
    pub enabled: bool,
}

/// The answer to an `Ask` (`HostToView::Answer`): `Alert` takes `Ok`; `Confirm` `Ok`/`Cancel`; `Prompt`
/// `Text`/`Cancel`; `Leave` `Ok` (leave) or `Cancel` (stay); `Select` `Pick`/`Cancel` (unchanged); `Passkey`
/// `Passkey`/`Cancel`; `File` `Files`/`Cancel`; `Permission` `Ok`/`Cancel`; `SignIn` `SignIn`/`Cancel`; `Menu`
/// `Do`/`Cancel`; `Launch` `Ok`/`Cancel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Answer {
    Ok,
    Cancel,
    Text(String),
    /// An index into the `Select`'s `items`.
    Pick(u32),
    /// A passkey ask's reply: the JSON the wrapper settles the page's call with (`passkey_answer_script`).
    Passkey(String),
    /// A file ask's chosen paths.
    Files(Vec<String>),
    /// A sign-in ask's credentials.
    SignIn {
        user: String,
        password: Secret,
    },
    /// A menu ask's pick: the engine runs the command.
    Do(PageCommand),
}

/// How the app treats one kind of ask, the same way for every kind (`Ask::policy`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AskPolicy {
    /// Refused unseen (answered its default) when its tab is not in front at arrival.
    pub front_only: bool,
    /// Cancelled unless alone at the front of a shown tab.
    pub transient: bool,
    /// Drawn by the input guard, and cancelled when the tab's origin leaves the origin of the page that raised it.
    pub bound: bool,
}

impl Ask {
    /// The rules for this kind of ask: the one table the app's arrival, sweep and draw read.
    pub fn policy(&self) -> AskPolicy {
        let none = AskPolicy { front_only: false, transient: false, bound: false };
        match self {
            Ask::Dialog { .. } => none,
            Ask::Select { .. } | Ask::Menu { .. } => AskPolicy { transient: true, ..none },
            Ask::Passkey(_) => AskPolicy { front_only: true, bound: true, ..none },
            // Never queued for a tab the user cannot see, and gone once the tab leaves the origin that raised it.
            Ask::Launch { .. } => AskPolicy { front_only: true, bound: true, ..none },
            // A file ask waits while hidden, and is drawn by the guard like the others: a keystroke or click meant for
            // the page must not choose what the page gets.
            Ask::File { .. } | Ask::Permission { .. } | Ask::SignIn { .. } => AskPolicy { bound: true, ..none },
        }
    }

    /// A launch ask for `url` from the frame at `origin`: `None` when `outside_scheme(url)` is `None` (a link a page
    /// keeps, or no URL) or `url` is over `URL_CAP` characters, since a cut link would name another one. The only way
    /// a host makes one.
    pub fn launch(url: &str, origin: &str) -> Option<Ask> {
        let outside = crate::outside_scheme(url).is_some() && url.chars().count() <= URL_CAP;
        outside.then(|| Ask::Launch { url: url.to_owned(), origin: origin.to_owned() })
    }

    /// What the engine gets when nobody answers: `Ok` for an alert, `Cancel` for everything else.
    pub fn default_answer(&self) -> Answer {
        match self {
            Ask::Dialog { kind: DialogKind::Alert, .. } => Answer::Ok,
            _ => Answer::Cancel,
        }
    }

    /// Whether `answer` is one this ask takes (the table in `Answer`'s doc; a `Pick` must be an enabled, non-group
    /// item in range).
    pub fn admits(&self, answer: &Answer) -> bool {
        match (self, answer) {
            (Ask::Dialog { kind: DialogKind::Alert, .. }, Answer::Ok) => true,
            (Ask::Dialog { kind: DialogKind::Confirm | DialogKind::Leave, .. }, Answer::Ok | Answer::Cancel) => true,
            (Ask::Launch { .. }, Answer::Ok | Answer::Cancel) => true,
            (Ask::Dialog { kind: DialogKind::Prompt { .. }, .. }, Answer::Text(_) | Answer::Cancel) => true,
            (Ask::Select { .. }, Answer::Cancel) => true,
            (Ask::Passkey(_), Answer::Passkey(_) | Answer::Cancel) => true,
            (Ask::File { multiple, .. }, Answer::Files(v)) => !v.is_empty() && (*multiple || v.len() == 1),
            (Ask::File { .. }, Answer::Cancel) => true,
            (Ask::Permission { .. }, Answer::Ok | Answer::Cancel) => true,
            (Ask::SignIn { .. }, Answer::SignIn { .. } | Answer::Cancel) => true,
            (Ask::Menu { can, .. }, Answer::Do(command)) => can.contains(command),
            (Ask::Menu { .. }, Answer::Cancel) => true,
            (Ask::Select { items, .. }, Answer::Pick(i)) => {
                items.get(*i as usize).is_some_and(|item| item.enabled && !item.group)
            }
            _ => false,
        }
    }
}

/// A tab's page state at the moment of `HostToView::QueryPageState`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageState {
    pub scroll_x: f64,
    pub scroll_y: f64,
    pub dirty_form: bool,
    /// Whether the page has a `beforeunload` guard; `None` when the query did not ask (`leave_guard: false`).
    pub leave_guard: Option<bool>,
}

impl PageState {
    /// Parses `page_state_script`'s result; `None` for any other text.
    pub fn parse(text: &str) -> Option<PageState> {
        let mut parts = text.split_whitespace();
        let scroll_x: f64 = parts.next()?.parse().ok().filter(|v: &f64| v.is_finite())?;
        let scroll_y: f64 = parts.next()?.parse().ok().filter(|v: &f64| v.is_finite())?;
        let dirty_form = match parts.next()? {
            "1" => true,
            "0" => false,
            _ => return None,
        };
        // The fourth token is optional: a reply without one reads as no answer, like `-`.
        let leave_guard = match parts.next() {
            Some("1") => Some(true),
            Some("0") => Some(false),
            Some("-") | None => None,
            Some(_) => return None,
        };
        parts.next().is_none().then_some(PageState { scroll_x, scroll_y, dirty_form, leave_guard })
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
    /// swap restarts at the tab's URL those reports left. The top frame's storage rides the jar's `Seed` instead (from the
    /// last `Pulled`), and no history moves: the engines expose only relative back/forward, no list to copy.
    StateSnapshot,
    PageState(PageState),
    /// The engine's whole cookie jar and the top frame's storage as a JSON `PulledBody` of `jar::Cookie` (name, value,
    /// domain, path, expires, secure, http_only, same_site), the answer to `HostToView::Pull`, with the `last` it was
    /// asked with.
    Pulled { last: bool, json: String },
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
    /// The cursor the page's element under the pointer resolved to. A host sends it whenever its engine reports one.
    Cursor { cursor: PageCursor },
    /// The engine wants an answer from the user (`Ask`). `id` is the host's own counter, unique for the host's life.
    Ask { id: u32, ask: Ask },
    /// The engine took ask `id` back, or a navigation ended it: it will not take an answer.
    AskWithdrawn { id: u32 },
    /// The host's top-level window handle (an `HWND` as a number), sent once after the window exists so the app can
    /// own it.
    Window { hwnd: u64 },
    /// A key chord of `APP_CHORDS` the host's window took while it had the keyboard (the app owns these, the page never
    /// sees them); `key` is the key as `chord_key` reads it on the host's layout, not the physical key, `modifiers`
    /// are the `modifiers` bits held, `repeat` an auto-repeat press.
    AppKey { key: KeyCode, modifiers: u8, pressed: bool, repeat: bool },
    /// The wait for `HostToView::Seed` ended, however it ended: applied, timed out or failed. A tab waiting for
    /// this host's profile to be seeded may start once it arrives.
    Seeded,
    /// A `signal*` call a page made (`route_passkey` queues it); the app updates the jar's passkeys by it.
    PasskeySignal(PasskeySignal),
    /// Whether the page is capturing the camera (`video`) or microphone (`audio`) now; sent on every change.
    Capture { video: bool, audio: bool },
    /// The engine could not do something the page asked; the app says so in a toast.
    Refused(Refusal),
    /// The one answer to `HostToView::Print`: `path` is the request's, and `error` is why no file was written.
    Printed { path: String, error: Option<String> },
    /// The page called `window.print()` (`PRINT_SCRIPT`); `frame` is true when a child frame did. The app prints the
    /// whole page if the top page's tab is in front and has its turn, and only toasts for a frame, since the engines'
    /// PDF calls take no frame.
    PrintRequested { frame: bool },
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
mod tests;
