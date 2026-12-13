//! Page script dialogs (`alert`, `confirm`, `prompt`, `beforeunload`) as asks (spec
//! docs/superpowers/specs/2026-11-15-page-asks-design.md, "Hosts"). The default dialogs are off
//! (`SetAreDefaultScriptDialogsEnabled(false)`, `main.rs`), so `ScriptDialogOpening` fires instead; it takes a deferral
//! and keeps it with the event's args in the shared `AskTable` until the app answers (`answer`) or a navigation ends it
//! (`withdraw_all`, from the app's own navigation commands and from `NavigationStarting` for the page's own). The
//! callback only fills the table; the loop sends what the table queued (`main.rs` drains `outbox`).
//!
//! A single-choice `<select>` is the page script's (`SELECT_SCRIPT`, installed in every frame): it stops the engine's
//! popup and each frame posts its own options straight to the host, so the embedding page never sees them (spec Risks
//! P2, user decision r1). The top frame's arrive at the webview's `WebMessageReceived`, a child frame's only at its own
//! `ICoreWebView2Frame2` one, registered from `FrameCreated` (and each frame's child-frame event, for nested ones). A
//! `Select` entry holds the script's token and its frame (`None` for the top one); the answer runs
//! `select_answer_script` in that frame. A frame's own navigation or destruction withdraws only its selects.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use manifold_view_protocol::{select_answer_script, select_message, Answer, Ask, AskTable, DialogKind, SELECT_SCRIPT};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2Deferral, ICoreWebView2Frame, ICoreWebView2Frame2, ICoreWebView2Frame7,
    ICoreWebView2PermissionRequestedEventArgs3, ICoreWebView2ScriptDialogOpeningEventArgs, ICoreWebView2_4,
    COREWEBVIEW2_SCRIPT_DIALOG_KIND, COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT,
    COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD, COREWEBVIEW2_SCRIPT_DIALOG_KIND_CONFIRM,
};
use webview2_com::{
    take_pwstr, AddScriptToExecuteOnDocumentCreatedCompletedHandler, ExecuteScriptCompletedHandler,
    FrameChildFrameCreatedEventHandler, FrameCreatedEventHandler, FrameDestroyedEventHandler,
    FrameNavigationStartingEventHandler, FrameWebMessageReceivedEventHandler, NavigationStartingEventHandler,
    PermissionRequestedEventHandler, ScriptDialogOpeningEventHandler, WebMessageReceivedEventHandler,
};
use windows::core::{Interface, HSTRING, PWSTR};

/// What answers the engine for an ask.
pub enum Handle {
    Dialog(ICoreWebView2ScriptDialogOpeningEventArgs, ICoreWebView2Deferral),
    /// A `<select>` list the page script of `frame` (`None`: the top frame) opened under this token.
    Select {
        frame: Option<FrameRef>,
        token: u32,
    },
}

/// A child frame the host registered: a host-side id (the frame's identity for withdrawals; tokens are per frame, so
/// only the pair names a list) and the frame to run its answer in.
#[derive(Clone)]
pub struct FrameRef {
    id: u32,
    frame: ICoreWebView2Frame2,
}

fn frame_id(frame: &Option<FrameRef>) -> u32 {
    frame.as_ref().map_or(0, |f| f.id)
}

/// The host's pending asks.
pub type Asks = Rc<RefCell<AskTable<Handle>>>;

/// The ask a dialog of `kind` with this text is: `beforeunload` is a `Leave` with an empty message. `uri` is the
/// calling document's (`ScriptDialogOpeningEventArgs::Uri`, a frame's own for a frame's dialog).
fn dialog_ask(kind: COREWEBVIEW2_SCRIPT_DIALOG_KIND, message: String, default: String, uri: String) -> Ask {
    let origin = Some(uri).filter(|u| !u.is_empty());
    let (message, kind, origin) = match kind {
        k if k == COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT => (message, DialogKind::Alert, origin),
        k if k == COREWEBVIEW2_SCRIPT_DIALOG_KIND_CONFIRM => (message, DialogKind::Confirm, origin),
        k if k == COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD => (String::new(), DialogKind::Leave, None),
        _ => (message, DialogKind::Prompt { default }, origin),
    };
    Ask::Dialog { message, kind, origin }
}

/// Registers the dialog handler, the select script and its messages, and the page-navigation withdrawal on `webview`.
/// Before the first navigation: the script is installed for the documents created from then on.
pub fn register(webview: &ICoreWebView2) -> Asks {
    let asks: Asks = Rc::default();
    let table = asks.clone();
    let handler = ScriptDialogOpeningEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        let (mut message, mut default, mut uri) = (PWSTR::null(), PWSTR::null(), PWSTR::null());
        let mut kind = COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT;
        let read = unsafe {
            args.Kind(&mut kind)
                .and(args.Message(&mut message))
                .and(args.DefaultText(&mut default))
                .and(args.Uri(&mut uri))
        };
        let (message, default, uri) = (take_pwstr(message), take_pwstr(default), take_pwstr(uri));
        // Without a deferral the dialog cannot be held: the engine's own default (dismiss) applies.
        if let (Ok(()), Ok(deferral)) = (read, unsafe { args.GetDeferral() }) {
            table.borrow_mut().ask(Handle::Dialog(args, deferral), dialog_ask(kind, message, default, uri));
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
    // The select script's posts from the top frame; a child frame's arrive through `watch_frame`.
    let table = asks.clone();
    let handler = WebMessageReceivedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        let mut text = PWSTR::null();
        if unsafe { args.TryGetWebMessageAsString(&mut text) }.is_ok() {
            select_posted(&table, None, &take_pwstr(text));
        }
        Ok(())
    }));
    unsafe {
        let _ = webview.add_WebMessageReceived(&handler, &mut token);
        // Hard-failed like the drag guard: without the script a `<select>` opens the engine's own popup, a second,
        // unmanaged window (at the host's parked off-screen position, or over the app while lifted). The host's post
        // is bound here, at install: the page's later script cannot swap it.
        let added = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
        let script =
            format!("({SELECT_SCRIPT})(((w, p) => m => p.call(w, m))(chrome.webview, chrome.webview.postMessage))");
        webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(script), &added).expect("install the select script");
    }
    // Frames: each is registered as it is created, with the ids the host gives them.
    let (table, ids) = (asks.clone(), Rc::new(Cell::new(1u32)));
    if let Ok(webview4) = webview.cast::<ICoreWebView2_4>() {
        let handler = FrameCreatedEventHandler::create(Box::new(move |_sender, args| {
            if let Some(Ok(frame)) = args.map(|a| unsafe { a.Frame() }) {
                watch_frame(&table, &ids, frame);
            }
            Ok(())
        }));
        unsafe {
            let _ = webview4.add_FrameCreated(&handler, &mut token);
        }
    }
    asks
}

/// Withdraws the selects `pred` names. A list needs no engine call (its page is going or its script closed it), so the
/// taken handles are dropped; one that is not a select would need its default applied, hence the assertion.
fn withdraw_selects(table: &mut AskTable<Handle>, pred: impl Fn(&Handle) -> bool) {
    let taken = table.withdraw_where(pred);
    debug_assert!(
        taken.iter().all(|(h, _)| matches!(h, Handle::Select { .. })),
        "a withdrawn ask that is not a select"
    );
}

/// Handles a select message text from a frame (`None`: the top one). The text is the page's, so one that does not
/// parse is dropped; a new `open` replaces any list before it (one list at a time), and a `close` ends that frame's
/// own list under that token.
fn select_posted(asks: &Asks, frame: Option<FrameRef>, text: &str) {
    let Some((token, ask)) = select_message(text) else { return };
    let id = frame_id(&frame);
    let mut table = asks.borrow_mut();
    withdraw_selects(&mut table, |h| match (h, &ask) {
        (Handle::Select { frame, token: t }, None) => *t == token && frame_id(frame) == id,
        (Handle::Select { .. }, Some(_)) => true,
        _ => false,
    });
    if let Some(ask) = ask {
        table.ask(Handle::Select { frame, token }, ask);
    }
}

/// Registers `frame`'s select posts, its end (its own navigation or destruction withdraws its lists), and its own child
/// frames. A frame the runtime cannot give `ICoreWebView2Frame2` (an old runtime) is skipped: its select shows nothing.
fn watch_frame(asks: &Asks, ids: &Rc<Cell<u32>>, frame: ICoreWebView2Frame) {
    let id = ids.get();
    ids.set(id + 1);
    let mut token = Default::default();
    if let Ok(frame7) = frame.cast::<ICoreWebView2Frame7>() {
        let (table, ids) = (asks.clone(), ids.clone());
        let handler = FrameChildFrameCreatedEventHandler::create(Box::new(move |_sender, args| {
            if let Some(Ok(child)) = args.map(|a| unsafe { a.Frame() }) {
                watch_frame(&table, &ids, child);
            }
            Ok(())
        }));
        unsafe {
            let _ = frame7.add_FrameCreated(&handler, &mut token);
        }
    }
    let Ok(frame2) = frame.cast::<ICoreWebView2Frame2>() else { return };
    let ends = |asks: &Asks| {
        let asks = asks.clone();
        move || {
            let mut table = asks.borrow_mut();
            withdraw_selects(&mut table, |h| matches!(h, Handle::Select { frame: Some(f), .. } if f.id == id));
        }
    };
    let (destroyed, navigating) = (ends(asks), ends(asks));
    let on_destroyed = FrameDestroyedEventHandler::create(Box::new(move |_sender, _args| {
        destroyed();
        Ok(())
    }));
    let on_navigation = FrameNavigationStartingEventHandler::create(Box::new(move |_sender, _args| {
        navigating();
        Ok(())
    }));
    let table = asks.clone();
    let on_post = FrameWebMessageReceivedEventHandler::create(Box::new(move |sender, args| {
        let (Some(frame), Some(args)) = (sender.and_then(|f| f.cast::<ICoreWebView2Frame2>().ok()), args) else {
            return Ok(());
        };
        let mut text = PWSTR::null();
        if unsafe { args.TryGetWebMessageAsString(&mut text) }.is_ok() {
            select_posted(&table, Some(FrameRef { id, frame }), &take_pwstr(text));
        }
        Ok(())
    }));
    unsafe {
        let _ = frame.add_Destroyed(&on_destroyed, &mut token);
        let _ = frame2.add_NavigationStarting(&on_navigation, &mut token);
        let _ = frame2.add_WebMessageReceived(&on_post, &mut token);
    }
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
            Answer::Cancel | Answer::Pick(_) | Answer::Passkey(_) => {}
        }
        let _ = deferral.Complete();
    }
}

/// The app's answer to ask `id`; one the table no longer holds is ignored. A list's answer runs in its frame (even a
/// cancel, so the script forgets the token).
pub fn answer(webview: &ICoreWebView2, asks: &Asks, id: u32, answer: Answer) {
    let taken = asks.borrow_mut().answer(id, answer);
    match taken {
        Some((Handle::Dialog(args, deferral), answer)) => complete((args, deferral), answer),
        Some((Handle::Select { frame, token }, answer)) => {
            let pick = if let Answer::Pick(i) = answer { Some(i) } else { None };
            let handler = ExecuteScriptCompletedHandler::create(Box::new(|_error, _result| Ok(())));
            let script = HSTRING::from(select_answer_script(token, pick));
            let _ = unsafe {
                match frame {
                    Some(f) => f.frame.ExecuteScript(&script, &handler),
                    None => webview.ExecuteScript(&script, &handler),
                }
            };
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

/// Keeps the engine from saving a permission answer in its profile (`SavesInProfile(false)`): in a `Persistent`
/// profile a saved answer would outlive manifold's own record of it. The decision stays `Default`, the engine's own
/// prompt-free answer, until phase 3 answers from the jar. Registered in both modes.
pub fn deny_engine_permission_saving(webview: &ICoreWebView2) {
    let handler = PermissionRequestedEventHandler::create(Box::new(|_, args| {
        if let Some(args) = args.and_then(|a| a.cast::<ICoreWebView2PermissionRequestedEventArgs3>().ok()) {
            let _ = unsafe { args.SetSavesInProfile(false) };
        }
        Ok(())
    }));
    let mut token = Default::default();
    let _ = unsafe { webview.add_PermissionRequested(&handler, &mut token) };
}
