//! The host's DevTools calls in one place: awaited (`call_blocking`, for set-up that must succeed first), asynchronous
//! (`call`, which always runs its continuation) and event subscription (`on_event`). A call's params are the caller's
//! JSON text, and nothing here logs them (they can hold cookie values).

use std::cell::RefCell;
use std::rc::Rc;

use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use webview2_com::{take_pwstr, CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler};
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::E_FAIL;

/// Calls DevTools `method` with `params` and waits for it: its result JSON, or the error.
pub fn call_blocking(webview: &ICoreWebView2, method: &str, params: &str) -> windows::core::Result<String> {
    let (webview, method, params) = (webview.clone(), HSTRING::from(method), HSTRING::from(params));
    let out = Rc::new(RefCell::new(None));
    let done = out.clone();
    let res = CallDevToolsProtocolMethodCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            webview.CallDevToolsProtocolMethod(&method, &params, &handler).map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |error_code, result| {
            *done.borrow_mut() = Some(error_code.map(|()| result.to_string()));
            Ok(())
        }),
    );
    match res {
        Ok(_) => out.take().unwrap_or(Err(E_FAIL.into())),
        Err(webview2_com::Error::WindowsError(e)) => Err(e),
        Err(_) => Err(E_FAIL.into()),
    }
}

/// Calls DevTools `method` with `params` without waiting; `then` gets the result JSON, or `None` when the call failed
/// or could not start. `then` runs exactly once.
pub fn call(webview: &ICoreWebView2, method: &str, params: &str, then: impl FnOnce(Option<String>) + 'static) {
    let then = Rc::new(RefCell::new(Some(then)));
    let on_done = then.clone();
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |error, result| {
        if let Some(then) = on_done.borrow_mut().take() {
            then(error.ok().map(|()| result.to_string()));
        }
        Ok(())
    }));
    let started =
        unsafe { webview.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(params), &handler) };
    if started.is_err() {
        // The handler never runs for a call that did not start.
        let then = then.borrow_mut().take();
        if let Some(then) = then {
            then(None);
        }
    }
}

/// Calls `f` with the parameters of each DevTools event `name` (`Null` when they are unreadable). A subscription that
/// fails is an error, since the caller relies on the event.
pub fn on_event(
    webview: &ICoreWebView2,
    name: &str,
    f: impl Fn(serde_json::Value) + 'static,
) -> windows::core::Result<()> {
    let receiver = unsafe { webview.GetDevToolsProtocolEventReceiver(&HSTRING::from(name)) }?;
    let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_sender, args| {
        let mut raw = PWSTR::null();
        let json = args.and_then(|a| unsafe { a.ParameterObjectAsJson(&mut raw) }.ok().map(|()| take_pwstr(raw)));
        f(json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or(serde_json::Value::Null));
        Ok(())
    }));
    let mut token = 0i64;
    unsafe { receiver.add_DevToolsProtocolEventReceived(&handler, &mut token) }
}
