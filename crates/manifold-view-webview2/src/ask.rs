//! Page script dialogs (`alert`, `confirm`, `prompt`, `beforeunload`) as asks (spec
//! docs/superpowers/specs/2026-11-15-page-asks-design.md, "Hosts"). The default dialogs are off
//! (`SetAreDefaultScriptDialogsEnabled(false)`, `main.rs`), so `ScriptDialogOpening` fires instead; it takes a deferral
//! and keeps it with the event's args in the shared `AskTable` until the app answers (`answer`) or a navigation ends it
//! (`withdraw_all`, from the app's own navigation commands and from `NavigationStarting` for the page's own). The
//! callback only fills the table; the loop sends what the table queued (`main.rs` drains `outbox`).

use std::cell::RefCell;
use std::rc::Rc;

use manifold_view_protocol::{Answer, Ask, AskTable, DialogKind};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2Deferral, ICoreWebView2ScriptDialogOpeningEventArgs, COREWEBVIEW2_SCRIPT_DIALOG_KIND,
    COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT, COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD,
    COREWEBVIEW2_SCRIPT_DIALOG_KIND_CONFIRM,
};
use webview2_com::{take_pwstr, NavigationStartingEventHandler, ScriptDialogOpeningEventHandler};
use windows::core::{HSTRING, PWSTR};

/// What answers the engine for an ask.
pub enum Handle {
    Dialog(ICoreWebView2ScriptDialogOpeningEventArgs, ICoreWebView2Deferral),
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

/// Registers the dialog handler and the page-navigation withdrawal on `webview`.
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

/// The app's answer to ask `id`; one the table no longer holds is ignored.
pub fn answer(asks: &Asks, id: u32, answer: Answer) {
    let taken = asks.borrow_mut().answer(id, answer);
    if let Some((Handle::Dialog(args, deferral), answer)) = taken {
        complete((args, deferral), answer);
    }
}

/// Ends every open ask with its default and queues `AskWithdrawn` for each. The table's borrow ends before the engine
/// is called, since completing a dialog can fire events that come back here.
pub fn withdraw_all(asks: &Asks) {
    let taken = asks.borrow_mut().withdraw_where(|_| true);
    for (Handle::Dialog(args, deferral), answer) in taken {
        complete((args, deferral), answer);
    }
}
