//! The `manifold://` custom URL scheme -- registered at environment
//! creation via `environment_options()`, then served via `register()`'s
//! `WebResourceRequested` handler. Both are called from `main.rs` (see
//! `create_environment`/the webview-setup block) since scheme registration
//! is genuinely split across two different WebView2 lifecycle points: the
//! scheme name itself must be known before the environment is created, but
//! actually serving requests needs a live `ICoreWebView2` to attach the
//! event handler to. See the design doc
//! (`docs/superpowers/specs/2026-09-19-manifold-scheme-design.md`) for why
//! this is a real custom scheme (not an `https://` virtual host) and why
//! pages are compiled in rather than supplied dynamically by `manifold.exe`.

use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2CustomSchemeRegistration, ICoreWebView2Environment, ICoreWebView2EnvironmentOptions,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
};
use webview2_com::{
    take_pwstr, CoreWebView2CustomSchemeRegistration, CoreWebView2EnvironmentOptions, WebResourceRequestedEventHandler,
};
use windows::core::HSTRING;
use windows::Win32::UI::Shell::SHCreateMemStream;

/// `HasAuthorityComponent` (set below) means a URL like `manifold://welcome`
/// parses with `host = "welcome"`, the same shape `http`/`https` URLs have.
use manifold_pages::{CONTENT_TYPE, SCHEME as SCHEME_NAME};

/// Builds the `ICoreWebView2EnvironmentOptions` that `create_environment`
/// passes to `CreateCoreWebView2EnvironmentWithOptions`, with the
/// `"manifold"` custom scheme registered on it. Called once, before the
/// environment exists. A `Persistent` host's disk cache is capped at 64 MB, since its folder outlives the tab.
pub fn environment_options(mode: &crate::Mode) -> windows::core::Result<ICoreWebView2EnvironmentOptions> {
    let scheme_registration = CoreWebView2CustomSchemeRegistration::new(SCHEME_NAME.to_string());
    unsafe {
        scheme_registration.set_has_authority_component(true);
        // Local, static content -- no network trust boundary to actually
        // secure, but this avoids WebView2 flagging the page as insecure/
        // mixed content the way a real custom scheme without this flag
        // otherwise would.
        scheme_registration.set_treat_as_secure(true);
    }
    let scheme_registration: ICoreWebView2CustomSchemeRegistration = scheme_registration.into();

    let options = CoreWebView2EnvironmentOptions::default();
    unsafe {
        options.set_scheme_registrations(vec![Some(scheme_registration)]);
        let mut args = Vec::new();
        if *mode == crate::Mode::Persistent {
            args.push("--disk-cache-size=67108864");
        }
        // Fake camera and microphone, for tests and the gate: set by the app, not by a user.
        if std::env::var_os(manifold_view_protocol::host_env::ENV_FAKE_MEDIA).is_some_and(|v| v == "1") {
            args.push("--use-fake-device-for-media-stream");
        }
        if !args.is_empty() {
            options.set_additional_browser_arguments(args.join(" "));
        }
    }
    Ok(options.into())
}

/// Attaches the `WebResourceRequested` handler that actually serves
/// `manifold://` pages. Called once per tab, right after the webview is
/// created -- same call shape as `find::register`/`download::register`
/// elsewhere in this crate. Best-effort: if this fails (e.g. an older
/// WebView2 Runtime missing the interface the environment-options
/// path needs), `manifold://` pages simply won't render for this tab,
/// same soft-degradation posture `find::register`'s own caller already
/// gives its own best-effort registration.
pub fn register(environment: &ICoreWebView2Environment, webview: &ICoreWebView2) -> windows::core::Result<()> {
    unsafe {
        webview.AddWebResourceRequestedFilter(
            &HSTRING::from(format!("{SCHEME_NAME}://*")),
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        )?;
    }

    let environment = environment.clone();
    let handler = WebResourceRequestedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        let Ok(request) = (unsafe { args.Request() }) else { return Ok(()) };
        let mut uri = windows::core::PWSTR::null();
        if unsafe { request.Uri(&mut uri) }.is_err() {
            return Ok(());
        }
        let uri = take_pwstr(uri);

        let (status, body) = manifold_pages::serve(&uri);
        let reason = if status == 200 { "OK" } else { "Not Found" };
        let Some(stream) = (unsafe { SHCreateMemStream(Some(body.as_bytes())) }) else {
            return Ok(());
        };
        if let Ok(response) = unsafe {
            environment.CreateWebResourceResponse(
                &stream,
                i32::from(status),
                &HSTRING::from(reason),
                &HSTRING::from(format!("Content-Type: {CONTENT_TYPE}")),
            )
        } {
            let _ = unsafe { args.SetResponse(&response) };
        }
        Ok(())
    }));
    let mut token = Default::default();
    unsafe {
        webview.add_WebResourceRequested(&handler, &mut token)?;
    }
    Ok(())
}
