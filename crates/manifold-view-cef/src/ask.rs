//! Page script dialogs (`alert`, `confirm`, `prompt`, `beforeunload`) and `<select>` lists as asks (spec
//! docs/superpowers/specs/2026-11-15-page-asks-design.md, "Hosts"). `jsdialog_handler.rs` takes a dialog's
//! `JsdialogCallback` and keeps it in the shared `AskTable` until the app answers (`answer`) or the page goes
//! (`withdraw_all`: a top-level navigation or shutdown; `withdraw_dialogs`: CEF's reset). The callbacks only fill the
//! table; the loop sends what it queued (`main.rs` drains `outbox`).
//!
//! A single-choice `<select>` is the page script's (`SELECT_SCRIPT`, installed in every frame by the render process,
//! `render_process_handler.rs`): each frame posts its own list as a process message, which `client.rs` hands to
//! `select_posted` with the sending frame. A `Select` entry holds that frame and the script's token; the answer runs
//! `select_answer_script` in that frame. A frame's own load or detach withdraws only its lists (`withdraw_frame`).
//!
//! A passkey ask is the wrapper's (`PASSKEY_SCRIPT`, installed beside it): a `Passkey` entry holds the posting frame
//! and the checked origin, and its answer, or the withdrawal at a main-frame navigation (`withdraw_passkeys`), runs
//! the origin-bound answer script in that frame.
//!
//! File, media and permission-prompt asks (`ask_handlers.rs`) hold CEF's callback as it is; a sign-in ask holds the
//! `AuthCallback` that crossed from CEF's IO thread (`SignInSender`, `raise_signins`). Each is ended with the engine's
//! refusal when the page goes (cancel, or deny for a prompt), so no callback is left unanswered.

use std::cell::RefCell;
use std::os::raw::c_int;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

use cef::*;
use manifold_view_protocol::wake::WakeEvent;
use manifold_view_protocol::{
    passkey_answer_script, posting_origin, route_passkey, select_answer_script, select_message, Answer, Ask, AskTable,
    DialogKind, PasskeyHandle,
};

/// What answers the engine for an ask.
pub enum CefAsk {
    Dialog(JsdialogCallback),
    /// A `<select>` list the page script of `frame` opened under this token.
    Select {
        frame: Frame,
        token: u32,
    },
    /// A passkey ask the wrapper of the document at `origin` raised in `frame` under `token`; its answer runs in that
    /// frame, bound to `origin`, so it reaches no other document.
    Passkey {
        frame: Frame,
        token: u64,
        origin: String,
    },
    /// A file chooser: paths continue it, anything else cancels it.
    File(FileDialogCallback),
    /// A camera or microphone request: a yes grants `mask` whole, once it is copied for the tab's `top` url through
    /// the browser's `host` (`media_grant::grant`).
    Media {
        callback: MediaAccessCallback,
        mask: u32,
        top: String,
        host: Option<BrowserHost>,
    },
    /// A permission prompt (geolocation, notifications, clipboard): a yes accepts, anything else denies.
    Prompt(PermissionPromptCallback),
    /// An HTTP auth challenge: credentials continue it, anything else cancels it.
    SignIn(AuthCallback),
    /// A right-click menu: the engine's callback, cancelled by every answer (`menu.rs`).
    Menu(crate::menu::Held),
    /// A link that belongs to another program, already cancelled in `on_before_browse` or `on_before_popup`: nothing
    /// is held, so no answer or withdrawal calls the engine.
    Launch,
}

/// What crosses from CEF's IO thread to the loop: a challenge's callback and its ask.
type SignIn = (AuthCallback, Ask);

/// The IO-thread side of the sign-in channel (`RequestHandler::auth_credentials`), the only part of the handlers that
/// runs off the main thread.
#[derive(Clone)]
pub struct SignInSender {
    tx: Sender<SignIn>,
    wake: Arc<WakeEvent>,
}

/// The loop's side of the channel, shared by the request handler (`on_before_browse`) and the browser (`tick`,
/// `close`). `None` once the browser closed: a later challenge finds no receiver and is cancelled.
pub type SignIns = Channel<SignIn>;

/// A receiver the loop shares with a handler, `None` once closed.
type Channel<T> = Rc<RefCell<Option<Receiver<T>>>>;

pub fn signin_channel(wake: Arc<WakeEvent>) -> (SignInSender, SignIns) {
    let (tx, rx) = std::sync::mpsc::channel();
    (SignInSender { tx, wake }, Rc::new(RefCell::new(Some(rx))))
}

impl SignInSender {
    /// Hands a challenge to the loop and wakes it; `auth_credentials`' return value. A send that fails means the
    /// receiver is gone (the browser closed): the challenge is cancelled here, the engine's own default, and 1 is still
    /// returned so no engine dialog follows.
    pub fn offer(&self, callback: AuthCallback, ask: Ask) -> c_int {
        match self.tx.send((callback, ask)) {
            Ok(()) => self.wake.set(),
            Err(failed) => {
                let (callback, _) = failed.0;
                callback.cancel();
            }
        }
        1
    }
}

/// Raises each challenge that crossed since the last turn as an ask (`tick`).
pub fn raise_signins(asks: &Asks, signins: &SignIns) {
    for (callback, ask) in queued(signins) {
        asks.borrow_mut().ask(CefAsk::SignIn(callback), ask);
    }
}

/// What crossed a channel since it was last read; an empty list once it is closed.
fn queued<T>(channel: &Channel<T>) -> Vec<T> {
    channel.borrow().as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default()
}

/// Closes a channel and returns what was still in it. The receiver is taken out first, so a send that lands after this
/// fails (and its sender cancels the challenge) instead of being lost in a channel nobody reads. Harmless twice.
fn close_channel<T>(channel: &Channel<T>) -> Vec<T> {
    let rx = channel.borrow_mut().take();
    rx.map(|rx| rx.try_iter().collect()).unwrap_or_default()
}

/// Cancels each challenge still in the channel.
pub fn drain_signins(signins: &SignIns) {
    for (callback, _) in queued(signins) {
        callback.cancel();
    }
}

/// A main-frame navigation starts, the app's or the page's own, or the renderer died: every held ask ends with its
/// default and every challenge still crossing is cancelled. (`on_before_browse` only drains: the ask table is ended by
/// the load start, after a `beforeunload` ask the navigation raised.)
pub fn page_navigates(asks: &Asks, signins: &SignIns) {
    drain_signins(signins);
    withdraw_all(asks);
}

/// The browser is gone, by the app's `Shutdown` or by CEF itself (`window.close()`): as `page_navigates`, and the
/// channel is closed. Harmless twice.
pub fn page_closed(asks: &Asks, signins: &SignIns) {
    for (callback, _) in close_channel(signins) {
        callback.cancel();
    }
    withdraw_all(asks);
}

/// Ends a file chooser: paths continue it, anything else cancels it.
fn end_file(callback: FileDialogCallback, answer: &Answer) {
    if let Answer::Files(paths) = answer {
        let mut list = CefStringList::new();
        paths.iter().for_each(|p| {
            list.append(p);
        });
        callback.cont(Some(&mut list));
    } else {
        callback.cancel();
    }
}

/// Ends a media request: `Ok` grants the whole requested mask once it is copied for the tab's `top` url
/// (`media_grant::grant`), anything else cancels.
fn end_media(callback: MediaAccessCallback, mask: u32, top: &str, host: Option<&BrowserHost>, answer: &Answer) {
    if matches!(answer, Answer::Ok) {
        crate::media_grant::grant(host, top, mask, callback);
    } else {
        callback.cancel();
    }
}

/// Ends a permission prompt: `Ok` accepts, anything else denies.
fn end_prompt(callback: PermissionPromptCallback, answer: &Answer) {
    callback.cont(if matches!(answer, Answer::Ok) {
        PermissionRequestResult::ACCEPT
    } else {
        PermissionRequestResult::DENY
    });
}

/// Ends a challenge: credentials continue it (the password is copied into CEF's string and never formatted), anything
/// else cancels.
fn end_signin(callback: AuthCallback, answer: &Answer) {
    if let Answer::SignIn { user, password } = answer {
        callback.cont(Some(&user.as_str().into()), Some(&password.0.as_str().into()));
    } else {
        callback.cancel();
    }
}

impl PasskeyHandle for CefAsk {
    fn passkey_token(&self) -> Option<u64> {
        match self {
            CefAsk::Passkey { token, .. } => Some(*token),
            _ => None,
        }
    }
}

/// Runs the origin-bound answer script for `token` in `frame` while it is valid: `reply` is the app's JSON, `None` the
/// no-reply that ends the page's call with `NotAllowedError`.
fn run_passkey_answer(frame: &Frame, token: u64, reply: Option<&str>, origin: &str) {
    if frame.is_valid() != 0 {
        frame.execute_java_script(Some(&passkey_answer_script(token, reply, origin).as_str().into()), None, 0);
    }
}

/// The host's pending asks, shared by the handlers and the loop.
pub type Asks = Rc<RefCell<AskTable<CefAsk>>>;

pub fn new_asks() -> Asks {
    Rc::default()
}

/// The ask a dialog of type `t` is, `None` for a type this host does not know (CEF then keeps its own default).
/// `origin_url` is `on_jsdialog`'s: the address of the frame that called it.
fn dialog_ask(t: JsdialogType, message: String, default: String, origin_url: String) -> Option<Ask> {
    let kind = if t == JsdialogType::ALERT {
        DialogKind::Alert
    } else if t == JsdialogType::CONFIRM {
        DialogKind::Confirm
    } else if t == JsdialogType::PROMPT {
        DialogKind::Prompt { default }
    } else {
        return None;
    };
    Some(Ask::Dialog { message, kind, origin: Some(origin_url).filter(|u| !u.is_empty()) })
}

/// `JsdialogCallback::cont`'s arguments for an answer: acceptance, and the text of a prompt.
fn callback_args(answer: &Answer) -> (c_int, Option<String>) {
    match answer {
        Answer::Ok => (1, None),
        Answer::Text(t) => (1, Some(t.clone())),
        Answer::Cancel
        | Answer::Pick(_)
        | Answer::Passkey(_)
        | Answer::Files(_)
        | Answer::SignIn { .. }
        | Answer::Do(_) => (0, None),
    }
}

/// Ends the engine's dialog with `answer`.
fn complete(callback: JsdialogCallback, answer: &Answer) {
    let (success, text) = callback_args(answer);
    callback.cont(success, Some(&text.unwrap_or_default().as_str().into()));
}

/// Holds a script dialog as an ask; false for a type the host does not know (the caller returns 0).
pub fn dialog_posted(
    asks: &Asks,
    callback: JsdialogCallback,
    t: JsdialogType,
    message: String,
    default: String,
    origin_url: String,
) -> bool {
    let Some(ask) = dialog_ask(t, message, default, origin_url) else { return false };
    asks.borrow_mut().ask(CefAsk::Dialog(callback), ask);
    true
}

/// Holds a `beforeunload` guard as a `Leave` with an empty message.
pub fn leave_posted(asks: &Asks, callback: JsdialogCallback) {
    asks.borrow_mut()
        .ask(CefAsk::Dialog(callback), Ask::Dialog { message: String::new(), kind: DialogKind::Leave, origin: None });
}

pub fn frame_id(frame: &Frame) -> String {
    CefString::from(&frame.identifier()).to_string()
}

/// Handles a select message text posted by `frame`. The text is the page's, so one that does not parse is dropped; a
/// new `open` replaces any list before it (one list at a time), and a `close` ends that frame's own list under that
/// token.
pub fn select_posted(asks: &Asks, frame: Frame, text: &str) {
    let Some((token, ask)) = select_message(text) else { return };
    let id = frame_id(&frame);
    let taken = asks.borrow_mut().withdraw_where(|h| match (h, &ask) {
        (CefAsk::Select { frame, token: t }, None) => *t == token && frame_id(frame) == id,
        (CefAsk::Select { .. }, Some(_)) => true,
        _ => false,
    });
    drop(taken);
    if let Some(ask) = ask {
        asks.borrow_mut().ask(CefAsk::Select { frame, token }, ask);
    }
}

/// Routes one passkey line the wrapper of `frame` posted (`route_passkey`). `stamped_url` is the renderer's own address
/// for the frame, which page script cannot set; `top_url` is the tab's primary top document, not the sender, so a
/// main-like frame of another tree (a prerender) does not vouch for itself. The refusal's script, if any, runs in
/// `frame`.
pub fn passkey_posted(asks: &Asks, frame: &Frame, stamped_url: &str, top_url: &str, line: &str) {
    let origin = posting_origin(stamped_url, top_url);
    let make = |token, origin: &str| CefAsk::Passkey { frame: frame.clone(), token, origin: origin.into() };
    let reply = route_passkey(&mut asks.borrow_mut(), Instant::now(), origin.as_deref(), line, make);
    if let Some(script) = reply {
        frame.execute_java_script(Some(&script.as_str().into()), None, 0);
    }
}

/// Ends the asks `pred` names. A list needs no engine call (its page is going or its script closed it); a dialog gets
/// its default. The table's borrow ends before the engine is called.
fn withdraw(asks: &Asks, pred: impl Fn(&CefAsk) -> bool) {
    let taken = asks.borrow_mut().withdraw_where(pred);
    end_taken(taken);
}

/// Ends each withdrawn ask in the engine with its answer.
pub(crate) fn end_taken(taken: Vec<(CefAsk, Answer)>) {
    for (handle, answer) in taken {
        match handle {
            CefAsk::Dialog(callback) => complete(callback, &answer),
            // A page whose navigation never replaced it (a download, a 204) gets `NotAllowedError` and can ask again.
            CefAsk::Passkey { frame, token, origin } => run_passkey_answer(&frame, token, None, &origin),
            CefAsk::Select { .. } => {}
            CefAsk::File(callback) => end_file(callback, &answer),
            CefAsk::Media { callback, mask, top, host } => end_media(callback, mask, &top, host.as_ref(), &answer),
            CefAsk::Prompt(callback) => end_prompt(callback, &answer),
            CefAsk::SignIn(callback) => end_signin(callback, &answer),
            CefAsk::Menu(held) => held.complete(&answer),
            CefAsk::Launch => {}
        }
    }
}

/// A main-frame navigation starts: every passkey ask ends with the no-reply script (`on_before_browse`).
pub fn withdraw_passkeys(asks: &Asks) {
    withdraw(asks, |h| matches!(h, CefAsk::Passkey { .. }));
}

/// Ends every open ask with its default and queues `AskWithdrawn` for each: a top-level navigation, or shutdown.
pub fn withdraw_all(asks: &Asks) {
    let taken = asks.borrow_mut().withdraw_all();
    end_taken(taken);
}

/// CEF's reset of the dialog state: every dialog ask ends, lists stay.
pub fn withdraw_dialogs(asks: &Asks) {
    withdraw(asks, |h| matches!(h, CefAsk::Dialog(_)));
}

/// A frame's own navigation or destruction: only its lists end.
pub fn withdraw_frame(asks: &Asks, id: &str) {
    withdraw(asks, |h| matches!(h, CefAsk::Select { frame, .. } if frame_id(frame) == id));
}

/// The app's answer to ask `id`; one the table no longer holds is ignored. A list's answer runs in its frame (even a
/// cancel, so the script forgets the token).
pub fn answer(asks: &Asks, id: u32, answer: Answer) {
    let taken = asks.borrow_mut().answer(id, answer);
    match taken {
        Some((CefAsk::Dialog(callback), answer)) => complete(callback, &answer),
        Some((CefAsk::Select { frame, token }, answer)) => {
            let pick = if let Answer::Pick(i) = answer { Some(i) } else { None };
            if frame.is_valid() != 0 {
                frame.execute_java_script(Some(&select_answer_script(token, pick).as_str().into()), None, 0);
            }
        }
        Some((CefAsk::Passkey { frame, token, origin }, answer)) => {
            let reply = if let Answer::Passkey(json) = &answer { Some(json.as_str()) } else { None };
            run_passkey_answer(&frame, token, reply, &origin);
        }
        Some((CefAsk::File(callback), answer)) => end_file(callback, &answer),
        Some((CefAsk::Media { callback, mask, top, host }, answer)) => {
            end_media(callback, mask, &top, host.as_ref(), &answer)
        }
        Some((CefAsk::Prompt(callback), answer)) => end_prompt(callback, &answer),
        Some((CefAsk::SignIn(callback), answer)) => end_signin(callback, &answer),
        Some((CefAsk::Menu(held), answer)) => held.complete(&answer),
        Some((CefAsk::Launch, _)) => {}
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_types_map_to_kinds() {
        let kind = |t| dialog_ask(t, "m".into(), "d".into(), "https://a.test/x".into());
        let ask = |kind| Some(Ask::Dialog { message: "m".into(), kind, origin: Some("https://a.test/x".into()) });
        assert_eq!(kind(JsdialogType::ALERT), ask(DialogKind::Alert));
        assert_eq!(kind(JsdialogType::CONFIRM), ask(DialogKind::Confirm));
        assert_eq!(kind(JsdialogType::PROMPT), ask(DialogKind::Prompt { default: "d".into() }));
        assert_eq!(kind(JsdialogType::NUM_VALUES), None);
        assert_eq!(dialog_ask(JsdialogType::ALERT, "m".into(), String::new(), String::new()).unwrap(), {
            Ask::Dialog { message: "m".into(), kind: DialogKind::Alert, origin: None }
        });
    }

    #[test]
    fn answers_map_to_callback_arguments() {
        assert_eq!(callback_args(&Answer::Ok), (1, None));
        assert_eq!(callback_args(&Answer::Text("t".into())), (1, Some("t".into())));
        assert_eq!(callback_args(&Answer::Cancel), (0, None));
    }

    fn channel<T>() -> (Sender<T>, Channel<T>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (tx, Rc::new(RefCell::new(Some(rx))))
    }

    #[test]
    fn queued_takes_what_crossed_and_keeps_the_channel() {
        let (tx, rx) = channel();
        tx.send(1).unwrap();
        tx.send(2).unwrap();
        assert_eq!(queued(&rx), vec![1, 2]);
        assert!(queued(&rx).is_empty());
        tx.send(3).unwrap();
        assert_eq!(queued(&rx), vec![3]);
    }

    #[test]
    fn closing_takes_the_receiver_first_so_a_later_send_fails() {
        let (tx, rx) = channel();
        tx.send(1).unwrap();
        assert_eq!(close_channel(&rx), vec![1]);
        assert!(rx.borrow().is_none());
        // The sender's own error hands the item back to be cancelled (`SignInSender::offer`).
        assert_eq!(tx.send(2).unwrap_err().0, 2);
        // Closing twice is harmless.
        assert!(close_channel(&rx).is_empty());
    }
}
