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

use std::cell::RefCell;
use std::os::raw::c_int;
use std::rc::Rc;

use cef::*;
use manifold_view_protocol::{select_answer_script, select_message, Answer, Ask, AskTable, DialogKind};

/// What answers the engine for an ask.
pub enum CefAsk {
    Dialog(JsdialogCallback),
    /// A `<select>` list the page script of `frame` opened under this token.
    Select {
        frame: Frame,
        token: u32,
    },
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
        Answer::Cancel | Answer::Pick(_) | Answer::Passkey(_) => (0, None),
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

/// Ends the asks `pred` names. A list needs no engine call (its page is going or its script closed it); a dialog gets
/// its default. The table's borrow ends before the engine is called.
fn withdraw(asks: &Asks, pred: impl Fn(&CefAsk) -> bool) {
    let taken = asks.borrow_mut().withdraw_where(pred);
    for (handle, answer) in taken {
        if let CefAsk::Dialog(callback) = handle {
            complete(callback, &answer);
        }
    }
}

/// Ends every open ask with its default and queues `AskWithdrawn` for each: a top-level navigation, or shutdown.
pub fn withdraw_all(asks: &Asks) {
    withdraw(asks, |_| true);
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
}
