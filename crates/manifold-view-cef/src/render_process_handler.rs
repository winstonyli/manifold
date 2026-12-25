mod carry;

use cef::{rc::Rc, *};
use manifold_view_protocol::{no_passkey_script, PASSKEY_SCRIPT, POST_CAP, PRINT_SCRIPT, SELECT_SCRIPT};

/// Runs inside the renderer subprocess -- this same exe, re-launched by CEF
/// itself with `--type=renderer` (see `main.rs`'s `execute_process` call,
/// which now hands over a real `App` for exactly this reason). Answers
/// `manifold`'s "is this page JSON?" question the way `manifold_view_protocol::
/// ViewToHost::JsonBody`'s own doc comment describes for the other three
/// engines, but through `V8Context::eval` + a `ProcessMessage` reply rather
/// than a script-eval-with-a-result-callback API -- `Frame::execute_java_script`
/// (used for `ContextMenuLink` on other engines) has no way to return a
/// value at all; a `ProcessMessage` round-trip is CEF's real mechanism for a
/// renderer to hand a result back to the browser process. See
/// `nav_handler.rs`'s `on_loading_state_change` for the request side, and
/// `client.rs`'s `on_process_message_received` for where the reply below
/// gets picked up.
pub const CHECK_JSON_BODY: &str = "check-json-body";
pub const JSON_BODY_RESULT: &str = "json-body-result";
/// See `manifold_view_protocol::ViewToHost::RedirectableContent`'s own doc comment
/// -- same request/`document.contentType` check as `JSON_BODY_RESULT`, just
/// the other branch; carries the raw content-type string as its one
/// argument, same as every other engine forwards it, so `manifold`'s own
/// `content::kind_of` (not this handler) decides what it means.
pub const REDIRECT_RESULT: &str = "redirect-content-result";
/// See `manifold_view_protocol::ViewToHost::AudioPlayingChanged`'s own doc comment
/// for why CEF never sent this before -- a real native read would need the
/// same all-or-nothing `AudioHandler` `HostToView::SetMuted`'s own doc
/// comment already rules out. This is a *different*, lighter mechanism:
/// `nav_handler.rs`'s own polling timer sends `CHECK_AUDIO_PLAYING`
/// periodically (not once per navigation, unlike `CHECK_JSON_BODY` --
/// there's no single event to hook, audio can start/stop at any time), and
/// the reply is a real boolean argument, not a string.
pub const CHECK_AUDIO_PLAYING: &str = "check-audio-playing";
pub const AUDIO_PLAYING_RESULT: &str = "audio-playing-result";
/// See `manifold_view_protocol::ViewToHost::PageState`: the renderer evals
/// `manifold_view_protocol::page_state_script` (with the message's bool argument as its `leave_guard`) and replies with
/// its raw text, which `main.rs` parses with `manifold_view_protocol::PageState::parse`.
pub const CHECK_PAGE_STATE: &str = "check-page-state";
pub const PAGE_STATE_RESULT: &str = "page-state-result";
/// See `manifold_view_protocol::ViewToHost::PageText`: the renderer evals `PAGE_TEXT_SCRIPT` and replies with its raw
/// text (nothing when the page is not text); `main.rs` cleans it with `page_text_reply`.
pub const CHECK_PAGE_TEXT: &str = "check-page-text";
pub const PAGE_TEXT_RESULT: &str = "page-text-result";

/// Every line a page script of this renderer posts to the browser process, the select script's and the passkey
/// wrapper's, travels in this message: `[line, the frame's own URL]`. `client.rs` hands a `passkey` line to
/// `ask::passkey_posted` and any other to `ask::select_posted`, with the sending frame.
pub const SELECT_RESULT: &str = "select-result";
/// The global the native post function is bound to for the one expression that installs `SELECT_SCRIPT`.
const POST_GLOBAL: &str = "__manifoldPost";

/// The browser-create `extra_info` key under which a seeded tab's storage carry travels: the
/// `manifold_view_protocol::storage_apply_script` text (plan D5).
pub const STORAGE_CARRY: &str = "manifold-storage-carry";

thread_local! {
    /// This renderer's storage carries. Process-wide, not on the handler: CEF asks the `App` for its render-process
    /// handler at each callback (`app.rs` builds a new one per ask), so a field would not live from
    /// `on_browser_created` to `on_context_created`. Every renderer callback runs on the render thread.
    static CARRIES: std::cell::RefCell<carry::Carries<String>> = std::cell::RefCell::new(carry::Carries::default());
}

#[derive(Clone)]
pub struct ViewRenderProcessHandler;

impl ViewRenderProcessHandler {
    pub fn new() -> Self {
        Self
    }

    /// Applies `browser`'s stashed carry in `context` if this is its first real main-frame document
    /// (`carry::Carries::take`).
    fn apply_carry(&self, browser: &Browser, frame: &Frame, context: &V8Context) {
        let kind = if frame.is_main() == 0 {
            carry::Context::Sub
        } else if matches!(CefString::from(&frame.url()).to_string().as_str(), "" | "about:blank") {
            carry::Context::MainBlank
        } else {
            carry::Context::Main
        };
        context.enter();
        let history = || eval_string(context, "String(history.length)").and_then(|n| n.parse().ok()).unwrap_or(0);
        if let Some(script) = CARRIES.with_borrow_mut(|c| c.take(browser.identifier(), kind, history)) {
            let _ = eval_string(context, &script);
        }
        context.exit();
    }
}

wrap_render_process_handler! {
    pub struct RenderProcessHandlerBuilder {
        handler: ViewRenderProcessHandler,
    }

    impl RenderProcessHandler {
        /// Installs `SELECT_SCRIPT` in every frame's new context, before the page's own script runs (spec "Hosts",
        /// CEF).
        fn on_context_created(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            context: Option<&mut V8Context>,
        ) {
            if let (Some(frame), Some(context)) = (frame, context) {
                if let Some(browser) = browser {
                    self.handler.apply_carry(browser, frame, context);
                }
                install_select_script(frame, context);
            }
        }

        /// Stashes a seeded tab's storage carry (`STORAGE_CARRY`) until its first real document (plan D5).
        fn on_browser_created(&self, browser: Option<&mut Browser>, extra_info: Option<&mut DictionaryValue>) {
            let (Some(browser), Some(extra_info)) = (browser, extra_info) else { return };
            let script = CefString::from(&extra_info.string(Some(&STORAGE_CARRY.into()))).to_string();
            if !script.is_empty() {
                CARRIES.with_borrow_mut(|c| c.stash(browser.identifier(), script));
            }
        }

        fn on_process_message_received(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> ::std::os::raw::c_int {
            let (Some(frame), Some(message)) = (frame, message) else {
                return 0;
            };
            let name = CefString::from(&message.name()).to_string();
            let Some((_, answer)) = REQUESTS.iter().find(|(request, _)| *request == name) else {
                return 0;
            };
            answer(frame, message);
            1
        }
    }
}

/// Answers one request on the frame it was sent to.
type Answer = fn(&mut Frame, &mut ProcessMessage);

/// The browser process's requests the renderer answers, by message name: one place to add a request.
const REQUESTS: &[(&str, Answer)] = &[
    (CHECK_AUDIO_PLAYING, answer_audio_playing),
    (CHECK_PAGE_STATE, answer_page_state),
    (CHECK_PAGE_TEXT, answer_page_text),
    (CHECK_JSON_BODY, answer_page_kind),
];

/// Sends `frame`'s browser process a message named `name` whose one argument is `text`.
fn reply_string(frame: &mut Frame, name: &str, text: &str) {
    if let Some(mut reply) = process_message_create(Some(&name.into())) {
        if let Some(args) = reply.argument_list() {
            args.set_string(0, Some(&text.into()));
        }
        frame.send_process_message(ProcessId::BROWSER, Some(&mut reply));
    }
}

fn answer_audio_playing(frame: &mut Frame, _message: &mut ProcessMessage) {
    if let Some(mut reply) = process_message_create(Some(&AUDIO_PLAYING_RESULT.into())) {
        if let Some(args) = reply.argument_list() {
            let playing = frame.v8_context().is_some_and(|context| eval_audio_playing(&context));
            args.set_bool(0, playing as i32);
        }
        frame.send_process_message(ProcessId::BROWSER, Some(&mut reply));
    }
}

fn answer_page_state(frame: &mut Frame, message: &mut ProcessMessage) {
    // Only reply when the eval produced text: silence means "could not tell".
    let leave_guard = message.argument_list().is_some_and(|args| args.bool(0) != 0);
    let text = frame.v8_context().and_then(|context| {
        context.enter();
        let text = eval_string(&context, &manifold_view_protocol::page_state_script(leave_guard));
        context.exit();
        text
    });
    if let Some(text) = text {
        reply_string(frame, PAGE_STATE_RESULT, &text);
    }
}

fn answer_page_text(frame: &mut Frame, _message: &mut ProcessMessage) {
    // Only reply when the eval produced text: a null (not a text page) or a failed eval stays silent.
    let text = frame.v8_context().and_then(|context| {
        context.enter();
        let text = eval_string(&context, manifold_view_protocol::PAGE_TEXT_SCRIPT);
        context.exit();
        text
    });
    if let Some(text) = text {
        reply_string(frame, PAGE_TEXT_RESULT, &text);
    }
}

fn answer_page_kind(frame: &mut Frame, _message: &mut ProcessMessage) {
    // Only reply for an actual outcome -- a missing/unreadable
    // `document.contentType` needs no reply at all (unlike the
    // other three engines, which always forward whatever
    // content-type string they got -- CEF's own `eval` can
    // genuinely come back empty if the V8 context isn't in a state
    // to run it, which isn't "this page has no content-type", so
    // treating that as silence rather than an empty-string report
    // is deliberate here).
    match frame.v8_context().map(|context| eval_page_kind(&context)) {
        Some(Some(PageKind::Json(body))) => reply_string(frame, JSON_BODY_RESULT, &body),
        Some(Some(PageKind::Other(content_type))) => reply_string(frame, REDIRECT_RESULT, &content_type),
        _ => {}
    }
}

impl RenderProcessHandlerBuilder {
    pub fn build(handler: ViewRenderProcessHandler) -> RenderProcessHandler {
        Self::new(handler)
    }
}

wrap_v8_handler! {
    struct PostHandler {
        frame: Frame,
    }

    impl V8Handler {
        /// `post(text)`: a page script's line, sent to the browser from this handler's frame with the frame's own
        /// address: the renderer's, which page script cannot set. A `passkey` line over `POST_CAP` is dropped here.
        fn execute(
            &self,
            _name: Option<&CefString>,
            _object: Option<&mut V8Value>,
            arguments: Option<&[Option<V8Value>]>,
            _retval: Option<&mut Option<V8Value>>,
            _exception: Option<&mut CefString>,
        ) -> ::std::os::raw::c_int {
            let Some(Some(text)) = arguments.and_then(|a| a.first()) else { return 0 };
            if text.is_string() == 0 {
                return 0;
            }
            let line = CefString::from(&text.string_value());
            let line_text = line.to_string();
            if line_text.starts_with("passkey") && line_text.len() > POST_CAP {
                return 1;
            }
            if let Some(mut message) = process_message_create(Some(&SELECT_RESULT.into())) {
                if let Some(args) = message.argument_list() {
                    args.set_string(0, Some(&line));
                    args.set_string(1, Some(&CefString::from(&self.frame.url())));
                }
                self.frame.send_process_message(ProcessId::BROWSER, Some(&mut message));
            }
            1
        }
    }
}

/// Binds the native post function as a global and evaluates the scripts with it: `SELECT_SCRIPT`, `PRINT_SCRIPT` and
/// (unless `no_passkey_script()`) `PASSKEY_SCRIPT`. The one expression takes the function into a closure, so the page
/// can neither call nor replace the post; each script's `post` is a wrapper that calls the captured function directly
/// (no `Function.prototype.call` lookup a page could hook). Afterwards, whether the eval worked or not, Rust deletes
/// the global before the page's script can run: CEF has no secret, and a surviving global would let a page post lines
/// itself. The passkey wrapper gets an empty secret (its lines carry no prefix).
fn install_select_script(frame: &Frame, context: &V8Context) {
    let mut handler = PostHandler::new(frame.clone());
    let name: CefString = POST_GLOBAL.into();
    context.enter();
    if let (Some(global), Some(mut post)) =
        (context.global(), v8_value_create_function(Some(&name), Some(&mut handler)))
    {
        global.set_value_bykey(Some(&name), Some(&mut post), V8Propertyattribute::default());
        let passkey =
            if no_passkey_script() { String::new() } else { format!("({PASSKEY_SCRIPT})(function(m){{p(m)}},\"\");") };
        // `Window;` first: Blink calls `OnContextCreated` before it installs the [SecureContext] globals
        // (`LocalWindowProxy::Initialize`: `DidCreateScriptContext`, then `InstallConditionalFeatures`), so
        // `PublicKeyCredential` and `CredentialsContainer` are not there yet and the passkey script would return
        // without wrapping. Touching the `Window` interface object builds them now, the same objects the page sees
        // later.
        let script = format!(
            "Window;(function(p){{({SELECT_SCRIPT})(function(m){{p(m)}});({PRINT_SCRIPT})(function(m){{p(m)}});{passkey}}})(window.{POST_GLOBAL});{}",
            // A secure context without `PublicKeyCredential` here means the touch no longer builds it (a Blink
            // change): the wrapper is off, so say so. An insecure context never has it.
            if no_passkey_script() {
                "''"
            } else {
                "isSecureContext&&typeof PublicKeyCredential==='undefined'?'off':''"
            }
        );
        let url = CefString::from(&frame.url());
        match eval_string(context, &script).as_deref() {
            None => eprintln!("renderer: the page script install failed for {url}"),
            Some("off") => {
                eprintln!("renderer: no PublicKeyCredential at install, the passkey wrapper is off for {url}")
            }
            Some(_) => {}
        }
        global.delete_value_bykey(Some(&name));
    }
    context.exit();
}

enum PageKind {
    Json(String),
    /// Any other (non-JSON) content-type, carried through verbatim --
    /// `manifold`'s own `content::kind_of` is what
    /// actually decides whether it means anything.
    Other(String),
}

/// `V8Context::eval` must run inside an entered context when called outside
/// a `cef_v8handler_t`/`cef_v8accessor_t` callback -- CEF's own documented
/// contract for `cef_v8context_t::eval`. `enter`/`exit` bracket every eval
/// this makes (the `contentType` check and, only if it's JSON, the real
/// body read) so a mid-way early return can't ever leave the context
/// entered.
fn eval_page_kind(context: &V8Context) -> Option<PageKind> {
    context.enter();
    let content_type = eval_string(context, "document.contentType");
    let kind = match content_type {
        Some(t) if t == "application/json" => eval_string(context, "document.body.innerText").map(PageKind::Json),
        Some(t) => Some(PageKind::Other(t)),
        None => None,
    };
    context.exit();
    kind
}

/// Same media-element-only approximation `HostToView::SetMuted`'s own CEF
/// handler uses for the write side: true if any `<video>`/`<audio>` element
/// is currently playing and not muted. Misses audio the page produces
/// through the Web Audio API alone, with no media element behind it (some
/// games/synths) -- a real native read (WebView2/WebKit's own passive
/// property) has no such gap, but doesn't exist for CEF at all without the
/// full `AudioHandler` `manifold_view_protocol::ViewToHost::AudioPlayingChanged`'s
/// own doc comment already rules out as disproportionate. This covers the
/// common case (YouTube, most players) without that cost.
fn eval_audio_playing(context: &V8Context) -> bool {
    context.enter();
    let mut retval: Option<V8Value> = None;
    let mut exception: Option<V8Exception> = None;
    let ok = context.eval(
        Some(
            &"Array.from(document.querySelectorAll('video,audio')).some(function(el){return !el.paused&&!el.muted;});"
                .into(),
        ),
        None,
        0,
        Some(&mut retval),
        Some(&mut exception),
    );
    let playing = ok != 0 && retval.is_some_and(|v| v.is_bool() != 0 && v.bool_value() != 0);
    context.exit();
    playing
}

fn eval_string(context: &V8Context, code: &str) -> Option<String> {
    let mut retval: Option<V8Value> = None;
    let mut exception: Option<V8Exception> = None;
    let ok = context.eval(Some(&code.into()), None, 0, Some(&mut retval), Some(&mut exception));
    if ok == 0 {
        return None;
    }
    retval.map(|v| CefString::from(&v.string_value()).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_request_name_is_answered_by_one_function() {
        let mut names: Vec<&str> = REQUESTS.iter().map(|(name, _)| *name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), REQUESTS.len());
    }
}
