use std::sync::Arc;

use cef::{self, rc::Rc, BrowserProcessHandler, ImplBrowserProcessHandler, WrapBrowserProcessHandler, *};
use manifold_view_protocol::host_env::ENV_FAKE_MEDIA;
use manifold_view_protocol::wake::WakeEvent;

use crate::render_process_handler::{RenderProcessHandlerBuilder, ViewRenderProcessHandler};

/// Top-level CEF app callbacks. Mirrors tauri-apps/cef-rs's `examples/osr`
/// reference: append the switches that make windowless (OSR) rendering
/// behave in a headless-friendly way (no crash-restore UI, no error
/// dialogs — this process has no window at all).
#[derive(Clone)]
pub struct ViewApp {
    /// The host loop's wake, which CEF's pump requests set (`ViewBrowserProcessHandler`).
    wake: Arc<WakeEvent>,
    /// This process keeps a persistent jar's root (`ENV_CEF_PROFILE_DIR`): its disk cache is capped.
    persistent: bool,
}

/// A persistent root's disk cache cap, in bytes: the figure WebView2's persistent profiles use
/// (`manifold-view-webview2/src/scheme.rs`), so a jar's folder stays the same size on either engine.
const DISK_CACHE_SIZE: u64 = 67_108_864;

impl ViewApp {
    pub fn new(wake: Arc<WakeEvent>, persistent: bool) -> Self {
        Self { wake, persistent }
    }
}

wrap_app! {
    pub struct AppBuilder {
        app: ViewApp,
    }

    impl App {
        fn on_before_command_line_processing(
            &self,
            _process_type: Option<&cef::CefStringUtf16>,
            command_line: Option<&mut cef::CommandLine>,
        ) {
            let Some(command_line) = command_line else {
                return;
            };
            command_line.append_switch(Some(&"no-sandbox".into()));
            command_line.append_switch(Some(&"no-startup-window".into()));
            command_line.append_switch(Some(&"noerrdialogs".into()));
            command_line.append_switch(Some(&"hide-crash-restore-bubble".into()));
            command_line.append_switch(Some(&"use-mock-keychain".into()));
            // Chromium 151 made a first-run EULA required on Linux; with no
            // dialog to show, initialize fails with exit code 28
            // (CHROME_RESULT_CODE_EULA_REFUSED). An embedded engine has no
            // first run at all.
            command_line.append_switch(Some(&"no-first-run".into()));
            // Chromium's own sign-in prompt stays off: a challenge reaches `auth_credentials` (an ask) or is cancelled.
            command_line.append_switch(Some(&"disable-chrome-login-prompt".into()));
            // Fake camera and microphone, for tests and the gate: set by the app, not by a user.
            if std::env::var_os(ENV_FAKE_MEDIA).is_some_and(|v| v == "1") {
                command_line.append_switch(Some(&"use-fake-device-for-media-stream".into()));
            }
            if self.app.persistent {
                command_line.append_switch_with_value(
                    Some(&"disk-cache-size".into()),
                    Some(&DISK_CACHE_SIZE.to_string().as_str().into()),
                );
            }
            command_line.append_switch_with_value(Some(&"enable-logging".into()), Some(&"stderr".into()));
            // Chromium's verbose log is a debugging aid, and per-tab logs append across spawns:
            // only on request. `--v=1` alone logs nothing: CEF then applies its own `log-severity` (info by default),
            // which raises the minimum level back above `VLOG(1)` (run `2026-12-19-cef-verbose-sev`).
            if std::env::var_os("MANIFOLD_CEF_VERBOSE").is_some_and(|v| v == "1") {
                command_line.append_switch_with_value(Some(&"v".into()), Some(&"1".into()));
                command_line.append_switch_with_value(Some(&"log-severity".into()), Some(&"verbose".into()));
            }
        }

        // Runs in every CEF process (this `App` goes to `execute_process` and `initialize` alike); the scheme list
        // must match in all of them.
        fn on_register_custom_schemes(&self, registrar: Option<&mut cef::SchemeRegistrar>) {
            if let Some(registrar) = registrar {
                crate::pages::register_scheme(registrar);
            }
        }

        fn browser_process_handler(&self) -> Option<cef::BrowserProcessHandler> {
            Some(BrowserProcessHandlerBuilder::build(
                ViewBrowserProcessHandler::new(self.app.wake.clone()),
            ))
        }

        // Only ever actually invoked by CEF inside a renderer subprocess --
        // this same `App` is also handed to the browser-process `initialize`
        // call (see `main.rs`), where CEF never calls this getter at all, so
        // returning a real handler unconditionally is harmless there.
        fn render_process_handler(&self) -> Option<cef::RenderProcessHandler> {
            Some(RenderProcessHandlerBuilder::build(
                ViewRenderProcessHandler::new(),
            ))
        }
    }
}

impl AppBuilder {
    pub fn build(app: ViewApp) -> cef::App {
        Self::new(app)
    }
}

#[derive(Clone)]
pub struct ViewBrowserProcessHandler {
    wake: Arc<WakeEvent>,
}

impl ViewBrowserProcessHandler {
    pub fn new(wake: Arc<WakeEvent>) -> Self {
        Self { wake }
    }
}

wrap_browser_process_handler! {
    pub struct BrowserProcessHandlerBuilder {
        handler: ViewBrowserProcessHandler,
    }

    impl BrowserProcessHandler {
        // CEF calls this from any thread when it wants `do_message_loop_work`; the host loop pumps once the wake ends
        // its wait. On Windows CEF 152 only asked for 0 (plan `2026-11-09-cef-event-driven-loop.md`; Linux not
        // measured). A positive delay is pumped at once, which CEF allows, and its delayed task then runs on a later
        // turn: PARKED "CEF does not signal delayed pump work".
        fn on_schedule_message_pump_work(&self, _delay_ms: i64) {
            self.handler.wake.set();
        }

        /// Clears the camera and microphone copies a run before this one left in the profile (`media_grant`).
        fn on_context_initialized(&self) {
            crate::media_grant::clear_all();
        }
    }
}

impl BrowserProcessHandlerBuilder {
    pub fn build(handler: ViewBrowserProcessHandler) -> BrowserProcessHandler {
        Self::new(handler)
    }
}
