//! Page script dialogs (`alert`, `confirm`, `prompt`, `beforeunload`) as asks (spec
//! docs/superpowers/specs/2026-11-15-page-asks-design.md, "Hosts"). The default dialogs are off
//! (`SetAreDefaultScriptDialogsEnabled(false)`, `main.rs`), so `ScriptDialogOpening` fires instead; it takes a deferral
//! and keeps it with the event's args in the shared `AskTable` until the app answers (`answer`) or a navigation ends it
//! (`withdraw_all`, from the app's own navigation commands and from `NavigationStarting` for the page's own). The
//! callback only fills the table; the loop sends what the table queued (`main.rs` drains `outbox`).
//!
//! A single-choice `<select>` is the page script's (`SELECT_SCRIPT`, installed in every frame): it stops the engine's
//! popup and posts the options to `WebMessageReceived` (only the top frame posts; child frames relay up through it), and
//! an answer runs `select_answer_script` in the page. A `Select` entry holds only the script's token.

use std::cell::RefCell;
use std::rc::Rc;

use manifold_view_protocol::{select_answer_script, select_message, Answer, Ask, AskTable, DialogKind, SELECT_SCRIPT};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2Deferral, ICoreWebView2ScriptDialogOpeningEventArgs, COREWEBVIEW2_SCRIPT_DIALOG_KIND,
    COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT, COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD,
    COREWEBVIEW2_SCRIPT_DIALOG_KIND_CONFIRM,
};
use webview2_com::{
    take_pwstr, AddScriptToExecuteOnDocumentCreatedCompletedHandler, ExecuteScriptCompletedHandler,
    NavigationStartingEventHandler, ScriptDialogOpeningEventHandler, WebMessageReceivedEventHandler,
};
use windows::core::{HSTRING, PWSTR};

/// What answers the engine for an ask.
pub enum Handle {
    Dialog(ICoreWebView2ScriptDialogOpeningEventArgs, ICoreWebView2Deferral),
    /// A `<select>` list the page script opened under this token.
    Select {
        token: u32,
    },
}

/// The host's pending asks.
pub type Asks = Rc<RefCell<AskTable<Handle>>>;

/// The ask a dialog of `kind` with this text is: `beforeunload` is a `Leave` with an empty message.
fn dialog_ask(kind: COREWEBVIEW2_SCRIPT_DIALOG_KIND, message: String, default: String) -> Ask {
    let (message, kind) = match kind {
        k if k == COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT => (message, DialogKind::Alert),
        k if k == COREWEBVIEW2_SCRIPT_DIALOG_KIND_CONFIRM => (message, DialogKind::Confirm),
        k if k == COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD => (String::new(), DialogKind::Leave),
        _ => (message, DialogKind::Prompt { default }),
    };
    Ask::Dialog { message, kind }
}

/// Registers the dialog handler, the select script and its messages, and the page-navigation withdrawal on `webview`.
/// Before the first navigation: the script is installed for the documents created from then on.
pub fn register(webview: &ICoreWebView2) -> Asks {
    let asks: Asks = Rc::default();
    let table = asks.clone();
    let handler = ScriptDialogOpeningEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        let (mut message, mut default) = (PWSTR::null(), PWSTR::null());
        let mut kind = COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT;
        let read = unsafe { args.Kind(&mut kind).and(args.Message(&mut message)).and(args.DefaultText(&mut default)) };
        let (message, default) = (take_pwstr(message), take_pwstr(default));
        // Without a deferral the dialog cannot be held: the engine's own default (dismiss) applies.
        if let (Ok(()), Ok(deferral)) = (read, unsafe { args.GetDeferral() }) {
            table.borrow_mut().ask(Handle::Dialog(args, deferral), dialog_ask(kind, message, default));
        }
        Ok(())
    }));
    let mut token = Default::default();
    unsafe {
        let _ = webview.add_ScriptDialogOpening(&handler, &mut token);
    }
    // A second `NavigationStarting` handler beside `nav_state`'s: whoever starts a top-level navigation ends the asks.
    let table = asks.clone();
    let handler = NavigationStartingEventHandler::create(Box::new(move |_sender, _args| {
        withdraw_all(&table);
        Ok(())
    }));
    unsafe {
        let _ = webview.add_NavigationStarting(&handler, &mut token);
    }
    // The select script's posts. Only the top frame's arrive here (a child frame relays through it); the text is the
    // page's, so one that does not parse is dropped, and a new `open` replaces the one before it.
    let table = asks.clone();
    let handler = WebMessageReceivedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        let mut text = PWSTR::null();
        if unsafe { args.TryGetWebMessageAsString(&mut text) }.is_err() {
            return Ok(());
        }
        let Some((token, ask)) = select_message(&take_pwstr(text)) else { return Ok(()) };
        let mut table = table.borrow_mut();
        table.withdraw_where(|h| match (h, &ask) {
            (Handle::Select { token: t }, None) => *t == token,
            (Handle::Select { .. }, Some(_)) => true,
            _ => false,
        });
        if let Some(ask) = ask {
            table.ask(Handle::Select { token }, ask);
        }
        Ok(())
    }));
    unsafe {
        let _ = webview.add_WebMessageReceived(&handler, &mut token);
        // Hard-failed like the drag guard: without the script a `<select>` opens the engine's own popup, which lands
        // at the host's off-screen position.
        let added = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
        let script = format!("({SELECT_SCRIPT})(m => chrome.webview.postMessage(m))");
        webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(script), &added).expect("install the select script");
    }
    asks
}

/// Ends the engine's dialog with `answer`: text and acceptance, or leaving it unaccepted (cancel).
fn complete((args, deferral): (ICoreWebView2ScriptDialogOpeningEventArgs, ICoreWebView2Deferral), answer: Answer) {
    unsafe {
        match answer {
            Answer::Ok => {
                let _ = args.Accept();
            }
            Answer::Text(text) => {
                let _ = args.SetResultText(&HSTRING::from(text));
                let _ = args.Accept();
            }
            Answer::Cancel | Answer::Pick(_) => {}
        }
        let _ = deferral.Complete();
    }
}

/// The app's answer to ask `id`; one the table no longer holds is ignored. A list's answer runs in the page (even a
/// cancel, so the script forgets the token).
pub fn answer(webview: &ICoreWebView2, asks: &Asks, id: u32, answer: Answer) {
    let taken = asks.borrow_mut().answer(id, answer);
    match taken {
        Some((Handle::Dialog(args, deferral), answer)) => complete((args, deferral), answer),
        Some((Handle::Select { token }, answer)) => {
            let pick = if let Answer::Pick(i) = answer { Some(i) } else { None };
            let handler = ExecuteScriptCompletedHandler::create(Box::new(|_error, _result| Ok(())));
            let _ = unsafe { webview.ExecuteScript(&HSTRING::from(select_answer_script(token, pick)), &handler) };
        }
        None => {}
    }
}

/// Ends every open ask with its default and queues `AskWithdrawn` for each. The table's borrow ends before the engine
/// is called, since completing a dialog can fire events that come back here.
pub fn withdraw_all(asks: &Asks) {
    let taken = asks.borrow_mut().withdraw_where(|_| true);
    for (handle, answer) in taken {
        // A list needs no call: its page is the one going away (or its script closed it).
        if let Handle::Dialog(args, deferral) = handle {
            complete((args, deferral), answer);
        }
    }
}
