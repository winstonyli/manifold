//! Page script dialogs (`alert`, `confirm`, `prompt`, `beforeunload`) as asks (spec
//! docs/superpowers/specs/2026-11-15-page-asks-design.md, "Hosts"). The default dialogs are off
//! (`SetAreDefaultScriptDialogsEnabled(false)`, `main.rs`), so `ScriptDialogOpening` fires instead; it takes a deferral
//! and keeps it with the event's args in the shared `AskTable` until the app answers (`answer`) or a navigation ends it
//! (`withdraw_all`, from the app's own navigation commands, from
//! `NavigationStarting` for the page's own and from a `ProcessFailed` exit that takes the page). The callback only
//! fills the table; the loop sends what the table queued (`main.rs` drains `outbox`). File, permission, sign-in and
//! page-menu asks, and the refused screen share, live in `ask/file.rs`, `permission.rs`, `signin.rs` and `menu.rs`;
//! every one is answered or held under a deferral here, so no engine dialog opens.
//!
//! A single-choice `<select>` is the page script's (`SELECT_SCRIPT`, installed in every frame): it stops the engine's
//! popup and each frame posts its own options straight to the host, so the embedding page never sees them (spec Risks
//! P2, user decision r1). The top frame's arrive at the webview's `WebMessageReceived`, a child frame's only at its own
//! `ICoreWebView2Frame2` one, registered from `FrameCreated` (and each frame's child-frame event, for nested ones). A
//! `Select` entry holds the script's token and its frame (`None` for the top one); the answer runs
//! `select_answer_script` in that frame. A frame's own navigation or destruction withdraws only its selects.
//!
//! `PRINT_SCRIPT` is installed beside it with the same bound post: a `window.print()` or `execCommand("print")` posts
//! the line `print`, which both handlers queue as a `PrintRequested` (`frame` true from a child) into `print::Pending`,
//! drained by `main.rs`.

mod file;
mod launch;
mod menu;
mod permission;

pub(crate) use launch::{outside_navigation, raise as raise_launch, Outside};
pub use permission::{release_due, Media};
mod signin;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use std::time::Instant;

use manifold_view_protocol::{
    no_passkey_script, passkey_answer_script, posting_origin, queue_print_request, route_passkey, select_answer_script,
    select_message, Answer, Ask, AskTable, DialogKind, PasskeyHandle, PASSKEY_SCRIPT, PRINT_SCRIPT, SELECT_SCRIPT,
};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2BasicAuthenticationRequestedEventArgs, ICoreWebView2Controller3, ICoreWebView2Deferral,
    ICoreWebView2Frame, ICoreWebView2Frame2, ICoreWebView2Frame7, ICoreWebView2ScriptDialogOpeningEventArgs,
    ICoreWebView2_14, ICoreWebView2_4, COREWEBVIEW2_PROCESS_FAILED_KIND,
    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, COREWEBVIEW2_SCRIPT_DIALOG_KIND,
    COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT, COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD,
    COREWEBVIEW2_SCRIPT_DIALOG_KIND_CONFIRM, COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL,
};
use webview2_com::{
    take_pwstr, AddScriptToExecuteOnDocumentCreatedCompletedHandler, ExecuteScriptCompletedHandler,
    FrameChildFrameCreatedEventHandler, FrameCreatedEventHandler, FrameDestroyedEventHandler,
    FrameNavigationStartingEventHandler, FrameWebMessageReceivedEventHandler, NavigationStartingEventHandler,
    ProcessFailedEventHandler, ScriptDialogOpeningEventHandler, ServerCertificateErrorDetectedEventHandler,
    WebMessageReceivedEventHandler,
};
use windows::core::{Interface, HSTRING, PWSTR};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};

/// What answers the engine for an ask.
pub enum Handle {
    Dialog(ICoreWebView2ScriptDialogOpeningEventArgs, ICoreWebView2Deferral),
    /// A `<select>` list the page script of `frame` (`None`: the top frame) opened under this token.
    Select {
        frame: Option<FrameRef>,
        token: u32,
    },
    /// A passkey ask the wrapper of the document at `origin` raised under `token`; its answer runs in the top document
    /// and only if that is still `origin`.
    Passkey {
        token: u64,
        origin: String,
    },
    /// A file input the engine's chooser was intercepted for, by DevTools `backendNodeId`.
    File {
        node: i64,
    },
    /// Permission requests held under their deferrals: one, or a camera and microphone pair (`permission::MediaHold`).
    Permission(Vec<permission::Request>),
    /// A basic-authentication challenge held under a deferral.
    SignIn(ICoreWebView2BasicAuthenticationRequestedEventArgs, ICoreWebView2Deferral),
    /// A link that belongs to another program, whose launch the host cancels (`launch.rs`): nothing of the engine's is
    /// held.
    Launch,
    /// A page menu's event under its deferral (`menu.rs`).
    Menu(menu::Held),
}

impl PasskeyHandle for Handle {
    fn passkey_token(&self) -> Option<u64> {
        match self {
            Handle::Passkey { token, .. } => Some(*token),
            _ => None,
        }
    }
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

/// Registers the dialog handler, the select and passkey scripts and their messages, the page-navigation and crash
/// withdrawals and the certificate-error cancel on `webview`. Before the first navigation: the scripts are installed
/// for the documents created from then on. An install that fails is an `Err` (the host ends), since a page left without
/// the passkey wrapper could reach the engine's own WebAuthn. Returns the table and the camera and microphone hold,
/// which the host loop releases (`release_due`) and wakes for (`MediaHold::wake`).
pub fn register(
    webview: &ICoreWebView2,
    controller: &ICoreWebView2Controller3,
    prints: &crate::print::Pending,
    outside: &Outside,
) -> Result<(Asks, Media), webview2_com::Error> {
    let asks = Asks::default();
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
    let nav_webview = webview.clone();
    let handler = NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
        // A link to another program is not a page change (`launch.rs`).
        if !args.as_ref().is_some_and(outside_navigation) {
            withdraw_all(&nav_webview, &table);
        }
        Ok(())
    }));
    unsafe {
        let _ = webview.add_NavigationStarting(&handler, &mut token);
    }
    // A process exit that takes the page ends the asks too: no navigation follows a crash, so a list or dialog would
    // stay up over a dead page. A frame's renderer ends them all, since a dialog does not say which frame raised it.
    let (table, failed_webview) = (asks.clone(), webview.clone());
    let handler = ProcessFailedEventHandler::create(Box::new(move |_sender, args| {
        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
        if args.is_some_and(|a| unsafe { a.ProcessFailedKind(&mut kind) }.is_ok()) && takes_the_page(kind) {
            withdraw_all(&failed_webview, &table);
        }
        Ok(())
    }));
    unsafe {
        let _ = webview.add_ProcessFailed(&handler, &mut token);
    }
    // Every certificate error is cancelled, so no page is reached past one and nothing is remembered: no passkey ask
    // comes from a document reached past an error (Global Constraints, "Certificate errors").
    let webview14 = webview.cast::<ICoreWebView2_14>()?;
    let handler = ServerCertificateErrorDetectedEventHandler::create(Box::new(|_sender, args| {
        if let Some(args) = args {
            let _ = unsafe { args.SetAction(COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL) };
        }
        Ok(())
    }));
    unsafe { webview14.add_ServerCertificateErrorDetected(&handler, &mut token) }?;
    // The posts from the top frame; a child frame's arrive through `watch_frame` (select lines only). A line the select
    // script or the passkey wrapper posted leads with the webview's secret, which only a script bound at install knows:
    // the page's own `chrome.webview` post cannot forge one.
    let secret = new_secret()?;
    let lead: Rc<str> = format!("{secret} ").into();
    let (table, post_webview, top_lead, top_prints) = (asks.clone(), webview.clone(), lead.clone(), prints.clone());
    let handler = WebMessageReceivedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        let mut text = PWSTR::null();
        if unsafe { args.TryGetWebMessageAsString(&mut text) }.is_err() {
            return Ok(());
        }
        let text = take_pwstr(text);
        match text.strip_prefix(&*top_lead) {
            Some(line) if line.starts_with("passkey") => {
                let (mut document, mut top) = (PWSTR::null(), PWSTR::null());
                let read = unsafe { args.Source(&mut document).and(post_webview.Source(&mut top)) };
                let (document, top) = (take_pwstr(document), take_pwstr(top));
                let origin = read.ok().and_then(|()| posting_origin(&document, &top));
                let make = |token, origin: &str| Handle::Passkey { token, origin: origin.into() };
                let reply = route_passkey(&mut table.borrow_mut(), Instant::now(), origin.as_deref(), line, make);
                if let Some(script) = reply {
                    run_script(&post_webview, &script);
                }
            }
            Some(line) if queue_print_request(&mut top_prints.borrow_mut(), line, false) => {}
            Some(line) => select_posted(&table, None, line),
            // A page posting directly, without the secret: dropped.
            None => {}
        }
        Ok(())
    }));
    unsafe {
        let _ = webview.add_WebMessageReceived(&handler, &mut token);
        // Hard-failed like the drag guard: without the script a `<select>` opens the engine's own popup, a second,
        // unmanaged window (at the host's parked off-screen position, or over the app while lifted). The host's post
        // is bound here, at install, with the secret its lines lead with: the page's later script cannot swap the post
        // or read the secret.
        let added = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
        let post = format!(
            "((w, p, a, s) => m => a(p, w, [s + m]))(chrome.webview, chrome.webview.postMessage, Reflect.apply, \"{lead}\")"
        );
        let script = format!("({SELECT_SCRIPT})({post});({PRINT_SCRIPT})({post})");
        webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(script), &added).expect("install the select script");
    }
    if !no_passkey_script() {
        // The post is bound with no property lookup a page could hook (`Function.prototype.call` read at each post
        // would hand the secret to a page that replaced it); awaited, like `Carry::arm`.
        let script = HSTRING::from(format!(
            "({PASSKEY_SCRIPT})(((w, p, a) => m => a(p, w, [m]))(chrome.webview, chrome.webview.postMessage, Reflect.apply), \"{secret}\")"
        ));
        let wv = webview.clone();
        AddScriptToExecuteOnDocumentCreatedCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                wv.AddScriptToExecuteOnDocumentCreated(&script, &handler).map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(|error, _id| error),
        )?;
    }
    // Frames: each is registered as it is created, with the ids the host gives them.
    let (table, ids, frame_prints) = (asks.clone(), Rc::new(Cell::new(1u32)), prints.clone());
    if let Ok(webview4) = webview.cast::<ICoreWebView2_4>() {
        let handler = FrameCreatedEventHandler::create(Box::new(move |_sender, args| {
            if let Some(Ok(frame)) = args.map(|a| unsafe { a.Frame() }) {
                watch_frame(&table, &ids, &lead, &frame_prints, frame);
            }
            Ok(())
        }));
        unsafe {
            let _ = webview4.add_FrameCreated(&handler, &mut token);
        }
    }
    file::register(webview, &asks)?;
    let media = permission::register(webview, &asks)?;
    signin::register(webview, &asks)?;
    launch::register(webview, &asks, outside)?;
    menu::register(webview, controller, &asks)?;
    Ok((asks, media))
}

/// Runs `script` in the top document, ignoring its result.
fn run_script(webview: &ICoreWebView2, script: &str) {
    let handler = ExecuteScriptCompletedHandler::create(Box::new(|_error, _result| Ok(())));
    let _ = unsafe { webview.ExecuteScript(&HSTRING::from(script), &handler) };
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
fn watch_frame(
    asks: &Asks,
    ids: &Rc<Cell<u32>>,
    lead: &Rc<str>,
    prints: &crate::print::Pending,
    frame: ICoreWebView2Frame,
) {
    let id = ids.get();
    ids.set(id + 1);
    let mut token = Default::default();
    if let Ok(frame7) = frame.cast::<ICoreWebView2Frame7>() {
        let (table, ids, lead, prints) = (asks.clone(), ids.clone(), lead.clone(), prints.clone());
        let handler = FrameChildFrameCreatedEventHandler::create(Box::new(move |_sender, args| {
            if let Some(Ok(child)) = args.map(|a| unsafe { a.Frame() }) {
                watch_frame(&table, &ids, &lead, &prints, child);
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
    let (table, lead, prints) = (asks.clone(), lead.clone(), prints.clone());
    let on_post = FrameWebMessageReceivedEventHandler::create(Box::new(move |sender, args| {
        let (Some(frame), Some(args)) = (sender.and_then(|f| f.cast::<ICoreWebView2Frame2>().ok()), args) else {
            return Ok(());
        };
        let mut text = PWSTR::null();
        if unsafe { args.TryGetWebMessageAsString(&mut text) }.is_ok() {
            // Only the page scripts' lines, which lead with the secret; a frame's own post is dropped.
            if let Some(line) = take_pwstr(text).strip_prefix(&*lead) {
                if !queue_print_request(&mut prints.borrow_mut(), line, true) {
                    select_posted(&table, Some(FrameRef { id, frame }), line);
                }
            }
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
            Answer::Cancel
            | Answer::Pick(_)
            | Answer::Passkey(_)
            | Answer::Files(_)
            | Answer::SignIn { .. }
            | Answer::Do(_) => {}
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
        Some((Handle::Passkey { token, origin }, answer)) => {
            let reply = if let Answer::Passkey(json) = &answer { Some(json.as_str()) } else { None };
            run_script(webview, &passkey_answer_script(token, reply, &origin));
        }
        Some((Handle::File { node }, answer)) => file::complete(webview, node, answer),
        Some((Handle::Permission(requests), answer)) => permission::complete(requests, answer),
        Some((Handle::SignIn(args, deferral), answer)) => signin::complete(args, deferral, answer),
        // Cancelled before it was raised: the answer needs no engine call.
        Some((Handle::Launch, _)) => {}
        Some((Handle::Menu(held), answer)) => held.complete(&answer),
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

/// Whether a WebView2 process failure of `kind` takes the page's document with it: the browser, or a renderer of the
/// page or one of its frames, exited. A hung renderer may recover, and a GPU or utility process lost leaves the page
/// running, so their asks stand.
fn takes_the_page(kind: COREWEBVIEW2_PROCESS_FAILED_KIND) -> bool {
    [
        COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED,
    ]
    .contains(&kind)
}

/// Ends every open ask with its default and queues `AskWithdrawn` for each. The table's borrow ends before the engine
/// is called, since completing a dialog can fire events that come back here.
pub fn withdraw_all(webview: &ICoreWebView2, asks: &Asks) {
    withdraw_all_then(webview, asks, || {});
}

/// `withdraw_all` for a navigation (Navigate, Back, Forward, Reload) the app is about to start: `navigate` runs before
/// any sign-in is cancelled. The engine handles a cancelled sign-in after the call returns, by showing the challenged
/// page's 401 body, and that cancels a navigation started before it (`NavigationCompleted` OPERATION_CANCELED for the
/// new url, then the old url again; run `2026-12-18-p3-fix1-wv2-diag`). Started first, the navigation ends the
/// challenge itself and the late cancel finds nothing to show.
pub fn withdraw_all_then(webview: &ICoreWebView2, asks: &Asks, navigate: impl FnOnce()) {
    let taken = asks.borrow_mut().withdraw_all();
    let mut sign_ins = Vec::new();
    for (handle, answer) in taken {
        match handle {
            Handle::Dialog(args, deferral) => complete((args, deferral), answer),
            // A page whose navigation never replaced it (a download, a 204) gets `NotAllowedError` and can ask again;
            // the script is bound to the asking origin, so it reaches no other document.
            Handle::Passkey { token, origin } => run_script(webview, &passkey_answer_script(token, None, &origin)),
            // A list needs no call: its page is the one going away (or its script closed it).
            Handle::Select { .. } => {}
            // The page is going: a chooser is left alone, a permission denied and a sign-in cancelled.
            Handle::File { .. } => {}
            Handle::Permission(requests) => permission::complete(requests, answer),
            Handle::SignIn(args, deferral) => sign_ins.push((args, deferral, answer)),
            Handle::Launch => {}
            Handle::Menu(held) => held.complete(&answer),
        }
    }
    navigate();
    for (args, deferral, answer) in sign_ins {
        signin::complete(args, deferral, answer);
    }
}

/// The per-webview secret's text: lower-case hex of `bytes`, or `None` for an empty or all-zero buffer, which a failed
/// fill of the random buffer would leave and which must never become a secret.
fn secret_hex(bytes: &[u8]) -> Option<String> {
    use std::fmt::Write;
    if bytes.iter().all(|&b| b == 0) {
        return None;
    }
    Some(bytes.iter().fold(String::new(), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    }))
}

/// A fresh per-webview secret: 16 bytes from the OS RNG, hex-encoded. A failed call is an error, never a zeroed buffer.
fn new_secret() -> Result<String, webview2_com::Error> {
    let mut bytes = [0u8; 16];
    let status = unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status.is_err() {
        return Err(webview2_com::Error::WindowsError(windows::core::Error::from(status.to_hresult())));
    }
    secret_hex(&bytes).ok_or_else(|| webview2_com::Error::WindowsError(windows::core::Error::from(E_FAIL)))
}

#[cfg(test)]
mod tests {
    use super::{secret_hex, takes_the_page};
    use webview2_com::Microsoft::Web::WebView2::Win32::*;

    #[test]
    fn only_a_process_exit_that_takes_the_page_ends_its_asks() {
        for kind in [
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED,
        ] {
            assert!(takes_the_page(kind), "{kind:?}");
        }
        for kind in [
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
            COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_UTILITY_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_SANDBOX_HELPER_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_PLUGIN_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_BROKER_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_UNKNOWN_PROCESS_EXITED,
        ] {
            assert!(!takes_the_page(kind), "{kind:?}");
        }
    }

    #[test]
    fn a_secret_is_never_empty_or_zero() {
        assert_eq!(secret_hex(&[]), None);
        assert_eq!(secret_hex(&[0; 16]), None);
        assert_eq!(secret_hex(&[0, 0, 0xab, 1]).as_deref(), Some("0000ab01"));
    }
}
