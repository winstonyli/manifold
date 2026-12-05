//! WebView2 view-host (see the M6 plan). Structured to mirror
//! `manifold-view-cef/src/main.rs`'s shape (a loop that waits on `WakeEvent`, the
//! shared `manifold_view_protocol::nav_state` state) since CEF is the closest existing
//! analog: a real Windows process, no visible window, same-machine IPC.
//! WebView2 is hosted via the Composition controller against a
//! `Windows.UI.Composition` visual (`composition.rs`), and frames are
//! captured directly from that visual via
//! `GraphicsCaptureItem::CreateFromVisual` (`capture.rs`) rather than from
//! the host window -- see
//! `docs/superpowers/specs/2026-09-20-composition-hosting-migration-design.md`
//! for why.

mod accel;
mod ask;
mod audio;
mod capture;
mod composition;
mod cursor;
mod download;
mod find;
mod flush;
mod input;
mod jar_cdp;
mod nav_state;
mod popup;
mod scheme;
mod window;

use capture::Capture;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use manifold_view_protocol::wake::WakeEvent;
use manifold_view_protocol::{transport, FrameSink, HostToView, InputEvent, SeedBody, ViewToHost};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2CompositionController, ICoreWebView2Controller, ICoreWebView2Controller3,
    ICoreWebView2Environment, ICoreWebView2Environment10, ICoreWebView2Environment3, ICoreWebView2Environment5,
    ICoreWebView2Settings3, ICoreWebView2_8, COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC,
};
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, BrowserProcessExitedEventHandler,
    CallDevToolsProtocolMethodCompletedHandler, CreateCoreWebView2CompositionControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, ExecuteScriptCompletedHandler,
};
use windows::core::{Interface, BOOL, HSTRING};
use windows::Win32::Foundation::RECT;
use windows::UI::Composition::ContainerVisual;

use manifold_view_protocol::job;
use manifold_view_protocol::nav_state::{new_shared_json_body, new_shared_nav_state, new_shared_redirect_content_type};

const DEFAULT_WIDTH: u32 = 1024;
const DEFAULT_HEIGHT: u32 = 768;
/// `HRESULT_FROM_WIN32(ERROR_BUSY)`, what creating a controller fails with while its profile is still closing.
const ERROR_BUSY: windows::core::HRESULT = windows::core::HRESULT(0x800700AA_u32 as i32);
/// How long a new host waits for its profile to finish closing, and how often it asks. A name just given up can stay
/// busy past the host's first try, and on one CPU a try alone took about 7 s, so 15 s gave up after two (`q1-1cpu-d`,
/// 2026-11-06). A failed card is what waiting too little costs, a later page what waiting does.
const PROFILE_RELEASE_WAIT: Duration = Duration::from_secs(60);
const PROFILE_RETRY_PAUSE: Duration = Duration::from_millis(100);
/// How often the capture's D3D device is checked for removal (`Capture::device_lost`).
const DEVICE_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// Logs each WebView2 process failure (a renderer that hangs or exits, a GPU process lost) to this tab's log. The app
/// sees none of them otherwise: a hung renderer leaves the host reading its pipe, so the tab never reads as
/// unresponsive (gate `cursor`, 2026-11-14).
fn log_process_failures(webview: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2) {
    let handler = webview2_com::ProcessFailedEventHandler::create(Box::new(|_sender, args| {
        let mut kind = Default::default();
        if let Some(args) = args {
            let _ = unsafe { args.ProcessFailedKind(&mut kind) };
        }
        eprintln!("process failed: {kind:?}");
        Ok(())
    }));
    let mut token = Default::default();
    if unsafe { webview.add_ProcessFailed(&handler, &mut token) }.is_err() {
        eprintln!("process failed: could not register the handler");
    }
}

/// How this host keeps its site data (plan D7): `InPrivate` in the in-memory profile manifold names in
/// `VIEW_WEBVIEW2_PROFILE`, one no other live host uses; else `Persistent`, in the default profile of the user-data
/// folder manifold names, which one jar generation owns and its tabs share.
#[derive(Debug, PartialEq)]
enum Mode {
    InPrivate { profile: String },
    Persistent,
}

impl Mode {
    fn from_profile(profile: Option<String>) -> Mode {
        profile.map_or(Mode::Persistent, |profile| Mode::InPrivate { profile })
    }
}

/// Why an InPrivate host cannot start on an old runtime; it never falls back to the shared profile, whose cookies are
/// the user's.
const NO_PRIVATE_TABS: &str = "This WebView2 runtime cannot open private tabs (needs Environment10)";

/// How long a `Persistent` host's `Shutdown` waits for its folder's browser to exit (`BrowserProcessExited`), so the
/// folder is free for a sweep or the next generation's host. Best effort: the event fires only after a folder's last
/// host, and the browser can outlive it by seconds.
const BROWSER_EXIT_WAIT: Duration = Duration::from_millis(1500);

fn main() {
    // WebView2 spawns its own Chromium-like multi-process tree
    // (msedgewebview2.exe browser/renderer/GPU processes) that are NOT
    // direct children of this process in the Windows sense (they're
    // children of WebView2's own browser-process, a grandchild of us) --
    // a hard-killed manifold-view-webview2.exe (e.g. an
    // external `timeout` cutting the whole tree, or a plain force-kill)
    // leaves those grandchildren running indefinitely, invisible to any
    // cleanup this process's own `Shutdown` handler could do (it never
    // gets to run). A Job Object with `KILL_ON_JOB_CLOSE`, assigned to this
    // process at startup, fixes this generally: Windows terminates every
    // process still in the job the moment its handle closes, which the OS does
    // when this process ends on ANY exit path (graceful, crashed, or
    // force-killed), since it closes all of a dying process's handles.
    // `assign_self` keeps the job open until then: closing it at the end of
    // `main` would end this process with exit code 0 and lose how it really
    // ended (a panic's 101). A failure is said on stderr
    // (`manifold_view_protocol::job`).
    // A `Persistent` host makes no job (plan D9): its folder's browser is shared by every host on that folder, so
    // the first one's exit would kill its siblings' tabs.
    let mode = Mode::from_profile(std::env::var(manifold_view_protocol::host_env::ENV_WEBVIEW2_PROFILE).ok());
    if matches!(mode, Mode::InPrivate { .. }) {
        if let Some(job) = job::kill_on_close("view host") {
            job.assign_self();
        }
    }

    // Must happen before any window exists (`create_host_window` below is
    // the first one) -- `manifold`'s own main process is DPI-aware for free
    // via `winit` (it calls this same API internally), but this process
    // creates its host window with plain Win32 calls (`window.rs`), which
    // gets *no* DPI awareness by default. An unaware process is DPI-
    // *virtualized* by Windows: it's handed a logical/unscaled window size,
    // and the OS bitmap-stretches its rendered output to the real physical
    // size to compensate -- which is exactly blur, a size mismatch between
    // what this process thinks its window is and what it actually occupies
    // on screen (reported live as a "white bar"/content overflowing its
    // borders), and coordinates that don't line up with `manifold`'s own
    // now-DPI-aware idea of where the cursor is. Per-Monitor-V2 makes this
    // process report and receive real physical-pixel values throughout,
    // matching `manifold`'s own winit-provided awareness level.
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }

    // WebView2 is fundamentally a COM component -- unlike CEF/Servo (which
    // never touch raw COM from the Rust side), every `ICoreWebView2*` call
    // here needs an initialized apartment on this thread first, or every
    // single one fails with CO_E_NOTINITIALIZED (HRESULT 0x800401F0, starting
    // with the very first environment-creation call). Apartment-threaded (STA), not multi-threaded, since WebView2
    // is a UI-affine component tied to the thread that pumps its message
    // loop (see `WakeEvent::wait`, called from this same thread below).
    unsafe {
        let _ =
            windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }

    // Required for `composition::create_composition_target` to work at all:
    // without it, `ICompositorDesktopInterop::CreateDesktopWindowTarget` fails with
    // `HRESULT(0x80070005)` ("Access is denied.") on every launch.
    // A plain Win32 desktop app (unlike a packaged UWP app) has no `DispatcherQueue`
    // on its thread by default, and `Windows.UI.Composition`'s interop
    // requires one to exist. `_dispatcher_queue_controller`'s only purpose
    // is to stay alive for the whole process lifetime, same as `_job` above.
    unsafe {
        let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_SINGLETHREADED);
    }
    let _dispatcher_queue_controller = unsafe {
        windows::Win32::System::WinRT::CreateDispatcherQueueController(
            windows::Win32::System::WinRT::DispatcherQueueOptions {
                dwSize: std::mem::size_of::<windows::Win32::System::WinRT::DispatcherQueueOptions>() as u32,
                threadType: windows::Win32::System::WinRT::DQTYPE_THREAD_CURRENT,
                apartmentType: windows::Win32::System::WinRT::DQTAT_COM_NONE,
            },
        )
        .expect("create DispatcherQueueController for Composition hosting")
    };

    let host_env = manifold_view_protocol::HostEnv::from_env();
    manifold_view_protocol::host_env::apply(&host_env.settings);
    let (socket_id, initial_url) = (host_env.socket_id.clone(), host_env.initial_url.clone());

    // A machine without the WebView2 runtime fails here, before connecting, with one `HOST_FATAL` line that
    // manifold shows as the reason, instead of a panic creating the environment that reads as a crash.
    if let Some(reason) = missing_runtime_reason(installed_runtime_version()) {
        eprintln!("{}{reason}", manifold_view_protocol::HOST_FATAL);
        std::process::exit(1);
    }

    // Same convention as manifold-view-cef/-servo: manifold already created
    // both named pipes before spawning us (listen_local_pair), we just
    // connect. `host_to_view`/`control` are one-directional (HostToView
    // in, ViewToHost out) -- see transport.rs's own doc comment.
    // The loop waits on this between turns: the reader sets it after each message, and each wait dispatches the
    // thread's window messages, which WebView2's own multi-process routing and the `DispatcherQueue` that
    // Composition hosting runs on (see above) need pumped.
    let wake = Arc::new(WakeEvent::new().expect("wake event"));
    let (host_to_view, mut control) = transport::connect_local_pair(&socket_id).expect("connect to manifold");
    let rx = manifold_view_protocol::transport::spawn_host_reader(host_to_view, {
        let w = wake.clone();
        move || w.set()
    });

    // Composition hosting against a real host window, owned by the app's window when it passed one (`window.rs`) --
    // see docs/superpowers/specs/2026-09-20-composition-hosting-migration-design.md for why this replaced plain
    // windowed hosting. The app passes none when headless.
    let owner = std::env::var(manifold_view_protocol::host_env::ENV_OWNER_HWND)
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .map(|v| windows::Win32::Foundation::HWND(v as *mut core::ffi::c_void));
    // From here every startup failure ends the host through `or_exit` with a reason the app shows, not a panic: a
    // respawn would fail the same way (a vanished or damaged runtime, an unusable user-data folder, an owner window
    // already gone because the app is quitting).
    let hwnd = or_exit(&mut control, "create its host window", window::create_host_window(owner));
    let (_composition_target, root_visual) = or_exit(
        &mut control,
        "create its composition target",
        composition::create_composition_target(hwnd, DEFAULT_WIDTH, DEFAULT_HEIGHT),
    );

    let environment = or_exit(&mut control, "create its environment", create_environment(&mode));
    let browser_exited = watch_browser_exit(&environment);
    let created = retry_while_busy(
        PROFILE_RELEASE_WAIT,
        PROFILE_RETRY_PAUSE,
        |until| wake.wait(until),
        || create_composition_controller(environment.clone(), hwnd, &mode),
    );
    let (comp_controller, controller, webview) = match created {
        Err(webview2_com::Error::CallbackError(reason)) if reason == NO_PRIVATE_TABS => {
            exit_fatal(&mut control, NO_PRIVATE_TABS)
        }
        created => or_exit(&mut control, "create its controller", created),
    };
    unsafe {
        or_exit(
            &mut control,
            "set its composition root visual target",
            comp_controller.SetRootVisualTarget(&root_visual),
        );
        // The app owns the page scale (`Resize.dpi_scale`); WebView2 must not re-pick it from the monitor.
        let controller3 = or_exit(&mut control, "get its controller3", controller.cast::<ICoreWebView2Controller3>());
        or_exit(
            &mut control,
            "stop its monitor scale detection",
            controller3.SetShouldDetectMonitorScaleChanges(false),
        );
    }

    resize_controller(&controller, &root_visual, DEFAULT_WIDTH, DEFAULT_HEIGHT);

    // Suppresses Chromium's own native right-click context menu. With native
    // `SendMouseInput` right-button events, WebView2's browser process pops up its
    // "Back/Refresh/Save as/.../Inspect" menu as a real top-level `Chrome_WidgetWin_1`
    // window. This host window is a real window (parked off-screen while its tab is
    // not lifted, over the app while lifted), so that popup lands at real screen
    // coordinates, outside the app's own UI and not part of the captured visual tree
    // (the lifted page is the host's own window). `manifold` has its own link-context-menu
    // UI built on this tab's JS-based `elementFromPoint` href-detection (`input.rs`'s
    // `MouseUp` right-click arm; see `manifold_view_protocol::ViewToHost::ContextMenuLink`),
    // so Chromium's menu would be a second, wrongly-positioned menu.
    //
    // Ends the host with a reason rather than `let _ =`'ing, same reasoning as
    // `SetRootVisualTarget` above: a one-time startup call whose silent
    // failure would leave the bug in place for the whole process lifetime.
    unsafe {
        or_exit(
            &mut control,
            "disable its native context menu",
            webview.Settings().and_then(|settings| settings.SetAreDefaultContextMenusEnabled(false)),
        );
    }

    // Page dialogs go to the app as asks (`ask.rs`) instead of WebView2's own windows, which would be a second,
    // unmanaged UI (at the host's parked off-screen position, or over the app while lifted). Applies from the next
    // top-level navigation, so before the first `Navigate` below.
    unsafe {
        or_exit(
            &mut control,
            "disable its script dialogs",
            webview.Settings().and_then(|settings| settings.SetAreDefaultScriptDialogsEnabled(false)),
        );
    }

    // The host takes the app's chords itself (`accel.rs`), so the browser's own accelerators (F5, Ctrl+P, Ctrl+F,
    // zoom...) are off: otherwise they would act on the page as well.
    unsafe {
        or_exit(
            &mut control,
            "disable its browser accelerator keys",
            webview
                .Settings()
                .and_then(|settings| settings.cast::<ICoreWebView2Settings3>())
                .and_then(|settings| settings.SetAreBrowserAcceleratorKeysEnabled(false)),
        );
    }

    // Keeps pages from starting a drag, in every frame and before `initial_url` is navigated to below: see
    // `DRAG_GUARD_SCRIPT`. Ends the host with a reason like the context-menu call above.
    unsafe {
        let added = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
        or_exit(
            &mut control,
            "install its drag guard script",
            webview
                .AddScriptToExecuteOnDocumentCreated(&HSTRING::from(manifold_view_protocol::DRAG_GUARD_SCRIPT), &added),
        );
    }

    // The window procedure needs the controller (`WM_SETFOCUS` moves focus into it) and the owner (close requests).
    window::install(hwnd, Box::new(window::WindowState { controller: controller.clone(), owner }));
    // A move before `install` reached only `DefWindowProc`, so the control may hold a stale position; from here each
    // move is passed on (`WndAction::NotifyMoved`).
    unsafe {
        let _ = controller.NotifyParentWindowPositionChanged();
    }

    // Gives the webview logical focus programmatically, once at startup: a native click focuses a plain `<input>`
    // on its own, and `Char` events type into it, with no per-dispatch `MoveFocus`. Headless and parked hosts never
    // get `WM_SETFOCUS` (the window procedure's own `MoveFocus`), and some WebView2 behaviors depend on the control
    // having logical focus at all.
    unsafe {
        let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
    }

    // Not dirty: the first navigation event reports it (`main.rs` navigates to `initial_url` below).
    let nav_state = new_shared_nav_state(initial_url.clone(), false);
    let pending_json_body = new_shared_json_body();
    let pending_redirect_content_type = new_shared_redirect_content_type();
    let pending_page_state: Rc<RefCell<std::collections::VecDeque<manifold_view_protocol::PageState>>> =
        Rc::new(RefCell::new(Default::default()));
    let pending_page_text: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let pending_cookies: Rc<RefCell<jar_cdp::PullReplies>> = Rc::default();
    let committed = nav_state::register_handlers(
        &webview,
        nav_state.clone(),
        pending_json_body.clone(),
        pending_redirect_content_type.clone(),
    );
    let pending_popup = popup::register(&webview, nav_state.clone());
    let pending_accel = accel::register(&controller);
    let asks = ask::register(&webview);
    ask::deny_engine_permission_saving(&webview);
    // Best-effort -- an `ICoreWebView2_28`/`ICoreWebView2Environment15`-less
    // WebView2 Runtime just means this tab's find bar never reports results.
    let find_state = find::register(&environment, &webview).ok();
    let pending_audio_playing = audio::register(&webview).ok();
    let pending_cursor = cursor::register(&comp_controller).ok();
    log_process_failures(&webview);
    let pending_context_menu: input::PendingContextMenu = Default::default();
    let pointer = input::Pointer::default();
    let (pending_download, stall_check) = match download::register(&webview) {
        Ok((pending, check)) => (Some(pending), Some(check)),
        Err(_) => (None, None),
    };
    let _ = scheme::register(&environment, &webview);

    // Cookie-jar seeding: wait (bounded) for `Seed` so the cookies are in place before the first navigation.
    // Any other first message is kept for the loop below rather than dropped.
    let mut startup = host_env.await_cookies(&rx, |deadline| wake.wait(deadline));
    if host_env.await_cookies {
        let outcome = match &startup.cookies {
            Some(json) => seed_cookies(&webview, json),
            None => jar_cdp::SeedOutcome::TimedOut,
        };
        jar_cdp::seed_done(outcome, |m| {
            let _ = control.send(&m);
        });
    }
    let mut first_message = startup.first_message.take();

    // A tab's stored URL can be anything (an old build's, an import's): one WebView2 rejects opens about:blank,
    // where the user can type another, instead of panicking the host into the crash-respawn loop.
    // The url last sent, which a Reload before any document commits loads (the `Reload` arm below).
    let mut requested = initial_url.clone();
    unsafe {
        if let Err(err) = webview.Navigate(&HSTRING::from(&initial_url)) {
            eprintln!("initial navigate to {initial_url:?} failed ({err}); opening about:blank");
            requested = "about:blank".into();
            let _ = webview.Navigate(&HSTRING::from(&requested));
        }
    }

    let mut capture = Capture::new(&root_visual).expect("create capture pipeline");
    let mut sink = FrameSink::shared(&socket_id);
    let mut last_size = (0, 0);
    let mut last_device_check = std::time::Instant::now();

    // The app finds this tab by its window (`App::tab_of_hwnd`).
    let _ = control.send(&ViewToHost::Window { hwnd: hwnd.0 as u64 });

    loop {
        while let Some(msg) = first_message.take().or_else(|| rx.try_recv().ok()) {
            match msg {
                HostToView::Navigate { url, .. } => unsafe {
                    ask::withdraw_all(&asks);
                    nav_state.borrow_mut().label.host_started = Some((false, std::time::Instant::now()));
                    let _ = webview.Navigate(&HSTRING::from(&url));
                    requested = url;
                },
                // A Back or Forward cancels a pending load first: WebView2 cancels it itself when the step is the
                // main frame's, but lets it commit over a step that is only an iframe's (runtime tested 2026-11-10).
                // Only while loading: `Stop` also aborts the page's own fetches (`gate loads` case `spa-back`).
                HostToView::GoBack => unsafe {
                    ask::withdraw_all(&asks);
                    let mut can_go = BOOL(0);
                    let _ = webview.CanGoBack(&mut can_go);
                    if can_go.as_bool() {
                        nav_state.borrow_mut().label.host_started = Some((true, std::time::Instant::now()));
                        if nav_state.borrow().loading {
                            let _ = webview.Stop();
                        }
                        let _ = webview.GoBack();
                    }
                },
                // Before any document commits, WebView2's Reload reloads its initial about:blank (or nothing, by a
                // race with the first navigation, runtime tested 2026-11-10): the page the tab asked for is loaded
                // again instead.
                HostToView::Reload => unsafe {
                    ask::withdraw_all(&asks);
                    if committed.get() {
                        let _ = webview.Reload();
                    } else {
                        nav_state.borrow_mut().label.host_started = Some((false, std::time::Instant::now()));
                        let _ = webview.Navigate(&HSTRING::from(&requested));
                    }
                },
                HostToView::GoForward => unsafe {
                    ask::withdraw_all(&asks);
                    let mut can_go = BOOL(0);
                    let _ = webview.CanGoForward(&mut can_go);
                    if can_go.as_bool() {
                        nav_state.borrow_mut().label.host_started = Some((true, std::time::Instant::now()));
                        if nav_state.borrow().loading {
                            let _ = webview.Stop();
                        }
                        let _ = webview.GoForward();
                    }
                },
                HostToView::Resize { width, height, dpi_scale } => {
                    window::resize(hwnd, width, height);
                    unsafe {
                        let _ = controller
                            .cast::<ICoreWebView2Controller3>()
                            .and_then(|c| c.SetRasterizationScale(dpi_scale));
                    }
                    resize_controller(&controller, &root_visual, width, height);
                    capture.resize(width, height);
                }
                HostToView::Input(event) => {
                    if matches!(event, InputEvent::MouseDown { .. } | InputEvent::KeyDown { .. }) {
                        nav_state.borrow_mut().label.last_input = Some(std::time::Instant::now());
                    }
                    input::send_input(&webview, &comp_controller, event, &pending_context_menu, &pointer);
                }
                HostToView::SetZoom { factor } => unsafe {
                    // Linear, unlike CEF's log-scale zoom_level -- direct
                    // match to this project's own `factor` semantics.
                    let _ = controller.SetZoomFactor(factor);
                },
                // A hidden WebView2 stops rendering, so its capture stops delivering frames and the loop sleeps
                // (CEF's `was_hidden` is the same step).
                HostToView::SetVisible(v) => unsafe {
                    if !v {
                        pointer.forget();
                    }
                    let _ = controller.SetIsVisible(v);
                    sink.set_visible(v);
                },
                HostToView::GetState => {
                    for m in nav_state.borrow_mut().answer_get_state() {
                        let _ = control.send(&m);
                    }
                }
                // A seed that arrives after the first navigation (not the expected path) still goes in.
                // `seed_cookies` runs a nested message loop whose handlers may fill cells this turn already read,
                // so the next wait returns at once instead of sleeping until the device check.
                HostToView::Seed(json) => {
                    let outcome = seed_cookies(&webview, &json);
                    jar_cdp::seed_done(outcome, |m| {
                        let _ = control.send(&m);
                    });
                    wake.set();
                }
                HostToView::Pull { last } => {
                    let slot = pending_cookies.clone();
                    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |error, result| {
                        // A failed or unreadable read sends nothing: an answer of `[]` would read as a
                        // logout of every cookie this tab held. Manifold's pull just times out.
                        let json = error
                            .ok()
                            .and_then(|_| serde_json::from_str::<serde_json::Value>(&result.to_string()).ok())
                            .and_then(|parsed| jar_cdp::jar_from_cdp(&parsed));
                        match json {
                            Some(json) => {
                                let n = serde_json::from_str::<Vec<serde_json::Value>>(&json).map_or(0, |v| v.len());
                                eprintln!("jar: reported {n} cookies");
                                slot.borrow_mut().complete(last, Some(json));
                            }
                            None => eprintln!("jar: Network.getAllCookies failed; not answering"),
                        }
                        Ok(())
                    }));
                    let _ = unsafe {
                        webview.CallDevToolsProtocolMethod(
                            &HSTRING::from("Network.getAllCookies"),
                            &HSTRING::from("{}"),
                            &handler,
                        )
                    };
                }
                HostToView::QueryPageState { leave_guard } => {
                    let pending = pending_page_state.clone();
                    let handler = ExecuteScriptCompletedHandler::create(Box::new(move |_error, result| {
                        // `ExecuteScript` returns the string JSON-encoded (quoted).
                        if let Ok(Some(text)) = serde_json::from_str::<Option<String>>(&result.to_string()) {
                            if let Some(state) = manifold_view_protocol::PageState::parse(&text) {
                                pending.borrow_mut().push_back(state);
                            }
                        }
                        Ok(())
                    }));
                    let _ = unsafe {
                        webview.ExecuteScript(
                            &HSTRING::from(manifold_view_protocol::page_state_script(leave_guard).as_str()),
                            &handler,
                        )
                    };
                }
                HostToView::QueryPageText => {
                    let pending = pending_page_text.clone();
                    let handler = ExecuteScriptCompletedHandler::create(Box::new(move |_error, result| {
                        // `ExecuteScript` returns the string JSON-encoded; `null` for a page that is not text.
                        let raw = serde_json::from_str::<Option<String>>(&result.to_string()).ok().flatten();
                        if let Some(text) = manifold_view_protocol::page_text_reply(raw.as_deref()) {
                            *pending.borrow_mut() = Some(text);
                        }
                        Ok(())
                    }));
                    let _ = unsafe {
                        webview.ExecuteScript(&HSTRING::from(manifold_view_protocol::PAGE_TEXT_SCRIPT), &handler)
                    };
                }
                HostToView::Answer { id, answer } => ask::answer(&webview, &asks, id, answer),
                HostToView::ForegroundToApp => {
                    if let Some(owner) = owner {
                        window::return_foreground(owner);
                    }
                }
                HostToView::RestoreScroll { x, y } => {
                    let handler = ExecuteScriptCompletedHandler::create(Box::new(|_error, _result| Ok(())));
                    let script = manifold_view_protocol::restore_scroll_script(x, y);
                    let _ = unsafe { webview.ExecuteScript(&HSTRING::from(script), &handler) };
                }
                HostToView::FindStart { text, match_case } => {
                    if let Some(find) = &find_state {
                        find.start(&text, match_case);
                    }
                }
                HostToView::FindNext => {
                    if let Some(find) = &find_state {
                        find.next();
                    }
                }
                HostToView::FindPrevious => {
                    if let Some(find) = &find_state {
                        find.previous();
                    }
                }
                HostToView::FindStop => {
                    if let Some(find) = &find_state {
                        find.stop();
                    }
                }
                HostToView::OpenDevTools => unsafe {
                    let _ = webview.OpenDevToolsWindow();
                },
                HostToView::SetMuted { muted } => {
                    let webview8: windows::core::Result<ICoreWebView2_8> = windows::core::Interface::cast(&webview);
                    if let Ok(webview8) = webview8 {
                        let _ = unsafe { webview8.SetIsMuted(muted) };
                    }
                }
                HostToView::SetSettings(settings) => manifold_view_protocol::host_env::apply(&settings),
                HostToView::Shutdown => {
                    // Each open dialog gets its default, so the engine is not left waiting on a deferral.
                    ask::withdraw_all(&asks);
                    unsafe {
                        let _ = controller.Close();
                    }
                    if mode == Mode::Persistent {
                        let deadline = std::time::Instant::now() + BROWSER_EXIT_WAIT;
                        while !browser_exited.get() && std::time::Instant::now() < deadline {
                            wake.wait(deadline);
                        }
                    }
                    return;
                }
            }
        }

        if let Some(m) = nav_state.borrow_mut().take_message() {
            let _ = control.send(&m);
        }

        if let Some(body) = pending_json_body.borrow_mut().take() {
            let _ = control.send(&ViewToHost::JsonBody { body });
        }

        for m in pending_cookies.borrow_mut().drain() {
            let _ = control.send(&m);
        }

        // Text before state: the host puts the tab to sleep on the `PageState` and drops the engine, so a text sent
        // after it (the sleep asks for both) would arrive for a tab that is gone.
        if let Some(text) = pending_page_text.borrow_mut().take() {
            let _ = control.send(&ViewToHost::PageText { text });
        }

        // A queue, so a sleep's reply and a close's in one tick both go, in order.
        while let Some(state) = pending_page_state.borrow_mut().pop_front() {
            let _ = control.send(&ViewToHost::PageState(state));
        }

        if let Some(content_type) = pending_redirect_content_type.borrow_mut().take() {
            let _ = control.send(&ViewToHost::RedirectableContent { content_type });
        }

        for (url, user_gesture) in pending_popup.borrow_mut().drain(..) {
            let _ = control.send(&ViewToHost::OpenTabRequested { url, user_gesture });
        }

        // Chords the host took (`accel.rs`): the app gets the key; a Windows key also the foreground. Drained before sending, as a
        // send blocks.
        let accel_work: Vec<_> = pending_accel.borrow_mut().drain(..).collect();
        for action in accel_work {
            match action {
                accel::Action::Send(message) => {
                    let _ = control.send(&message);
                }
                accel::Action::ReturnForeground => {
                    if let Some(owner) = owner {
                        window::return_foreground(owner);
                    }
                }
            }
        }

        // The table's borrow ends before the sends: a send blocks, and an engine callback may come back to the table.
        let queued = asks.borrow_mut().outbox();
        for m in queued {
            let _ = control.send(&m);
        }

        if let Some(find) = &find_state {
            if let Some((count, active_index)) = find.pending().borrow_mut().take() {
                let _ = control.send(&ViewToHost::FindResult { count, active_index });
            }
        }

        if let Some(pending) = &pending_audio_playing {
            if let Some(playing) = pending.borrow_mut().take() {
                let _ = control.send(&ViewToHost::AudioPlayingChanged { playing });
            }
        }

        if let Some(pending) = &pending_cursor {
            if let Some(cursor) = pending.borrow_mut().take() {
                let _ = control.send(&ViewToHost::Cursor { cursor });
            }
        }

        if let Some((x, y, href)) = pending_context_menu.borrow_mut().take() {
            let _ = control.send(&ViewToHost::ContextMenuLink { x, y, href });
        }

        if let Some(check) = &stall_check {
            check();
        }
        if let Some(pending) = &pending_download {
            let msgs = std::mem::take(&mut *pending.borrow_mut());
            for msg in manifold_view_protocol::downloads::coalesce_progress(msgs) {
                let _ = control.send(&msg);
            }
        }

        // Every frame goes out: the damage check and the app's one-frame slot absorb unchanged frames, and a
        // still page sends none (t1, 2026-11-09). A hidden tab's frames are not copied.
        if sink.visible() {
            if let Some(size) = capture.with_latest_frame(|src, pitch, w, h| {
                sink.offer(src, pitch, w, h);
                (w, h)
            }) {
                if size != last_size {
                    // Logged permanently -- a frame-size change is rare
                    // enough post-migration that seeing it in the log is
                    // useful signal, not noise.
                    eprintln!("[capture] captured frame size changed to {}x{}", size.0, size.1);
                    last_size = size;
                }
            }
        }
        if let Some(msg) = sink.take() {
            let _ = control.send(&msg);
        }

        // `with_latest_frame` swallows the failures a removed device causes, so the tab would freeze silently:
        // report it instead, and manifold respawns the host on a working device.
        if last_device_check.elapsed() >= DEVICE_CHECK_INTERVAL {
            last_device_check = std::time::Instant::now();
            if let Some(reason) = capture.device_lost() {
                eprintln!("[capture] graphics device lost: {reason}");
                let _ = control.send(&ViewToHost::Crashed { reason: format!("graphics device lost: {reason}") });
                return;
            }
        }

        let device_check = last_device_check + DEVICE_CHECK_INTERVAL;
        let flush = pointer.send_due(&comp_controller, std::time::Instant::now());
        wake.wait(flush.map_or(device_check, |at| at.min(device_check)));
    }
}

/// The installed WebView2 runtime's version, as the loader finds it (honouring
/// `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER`); an error or an empty string when there is none.
fn installed_runtime_version() -> windows::core::Result<String> {
    let mut version = windows::core::PWSTR::null();
    unsafe {
        webview2_com::Microsoft::Web::WebView2::Win32::GetAvailableCoreWebView2BrowserVersionString(
            windows::core::PCWSTR::null(),
            &mut version,
        )?;
    }
    Ok(webview2_com::take_pwstr(version))
}

/// Why this host can't run, given `installed_runtime_version`'s answer: `None` when a runtime was found.
fn missing_runtime_reason(version: windows::core::Result<String>) -> Option<String> {
    let code = match version {
        Ok(v) if !v.is_empty() => return None,
        Ok(_) => String::new(),
        Err(err) => format!(" ({:#010x})", err.code().0),
    };
    Some(format!(
        "WebView2 runtime not found{code}: install the WebView2 runtime (Microsoft Edge WebView2, Evergreen) \
         from https://developer.microsoft.com/microsoft-edge/webview2/"
    ))
}

/// Whether `err` says the profile is in use: the shared browser process has not finished closing the profile a host
/// that just exited had, and manifold has handed its name to this one (`process_manager::claim_webview2_slot`).
fn is_busy(err: &webview2_com::Error) -> bool {
    matches!(err, webview2_com::Error::WindowsError(e) if e.code() == ERROR_BUSY)
}

/// Runs `attempt`, and again after each busy failure (`is_busy`) for up to `wait`. Between attempts `idle` is
/// called with the time `pause` from now; it should dispatch window messages until then (an early return only
/// retries sooner), so the host stays responsive while it waits.
fn retry_while_busy<T>(
    wait: Duration,
    pause: Duration,
    mut idle: impl FnMut(std::time::Instant),
    mut attempt: impl FnMut() -> webview2_com::Result<T>,
) -> webview2_com::Result<T> {
    let deadline = std::time::Instant::now() + wait;
    loop {
        match attempt() {
            Err(e) if is_busy(&e) && std::time::Instant::now() < deadline => {
                eprintln!("jar: profile still in use, trying again");
                idle(std::time::Instant::now() + pause);
            }
            done => return done,
        }
    }
}

/// One line saying which startup step (`what`) failed and how, for `exit_fatal`.
fn startup_failure(what: &str, err: &webview2_com::Error) -> String {
    let how = match err {
        webview2_com::Error::WindowsError(e) => format!("{:#010x}: {}", e.code().0, e.message().trim()),
        other => format!("{other:?}"),
    };
    let why = if is_busy(err) {
        "its profile is still in use"
    } else {
        "its runtime may be damaged, its user-data folder unusable, or the app may be closing"
    };
    format!("WebView2 couldn't {what} ({how}); {why}")
}

/// Ends a host that connected but cannot start, so manifold leaves a failed card naming `reason` instead of
/// respawning (`tabs::after_crash`): `Crashed` with `manifold_view_protocol::HOST_FATAL` before it, and the same line in the log.
fn exit_fatal(control: &mut transport::LocalTransport, reason: &str) -> ! {
    let reason = format!("{}{}", manifold_view_protocol::HOST_FATAL, reason.replace(['\r', '\n'], " "));
    eprintln!("{reason}");
    let _ = control.send(&ViewToHost::Crashed { reason });
    std::process::exit(1)
}

/// The value of a startup step, or the end of the host through `exit_fatal` naming the step (`what`) that failed.
fn or_exit<T, E: Into<webview2_com::Error>>(
    control: &mut transport::LocalTransport,
    what: &str,
    result: Result<T, E>,
) -> T {
    result.unwrap_or_else(|e| exit_fatal(control, &startup_failure(what, &e.into())))
}

/// The environment over the user-data folder manifold names in `VIEW_WEBVIEW2_USER_DATA`, shared by its WebView2 hosts
/// and no other manifold's (`process_manager::webview2_user_data`); WebView2's default, `<this exe>.WebView2`, when run
/// alone.
fn create_environment(mode: &Mode) -> webview2_com::Result<ICoreWebView2Environment> {
    let options = scheme::environment_options(mode).map_err(webview2_com::Error::WindowsError)?;
    let user_data = std::env::var_os(manifold_view_protocol::host_env::ENV_WEBVIEW2_USER_DATA)
        .map(|dir| windows::core::HSTRING::from(dir.as_os_str()));
    let (tx, rx) = mpsc::channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            webview2_com::Microsoft::Web::WebView2::Win32::CreateCoreWebView2EnvironmentWithOptions(
                windows::core::PCWSTR::null(),
                user_data.as_ref().map_or(windows::core::PCWSTR::null(), |dir| windows::core::PCWSTR(dir.as_ptr())),
                &options,
                &handler,
            )
            .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |error_code, environment| {
            error_code?;
            tx.send(environment.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER)))
                .expect("send environment over mpsc channel");
            Ok(())
        }),
    )?;
    Ok(webview2_com::wait_with_pump(rx)??)
}

/// Seeds the profile from a `SeedBody` of neutral cookies, following `jar_cdp::seed_plan`; every call is awaited.
/// Either mode's profile is the jar's own (`Mode`). Never logs cookie values.
fn seed_cookies(webview: &ICoreWebView2, seed_json: &str) -> jar_cdp::SeedOutcome {
    use jar_cdp::SeedOutcome::{Applied, Failed};
    let Ok(raw) = serde_json::from_str::<SeedBody<serde_json::Value>>(seed_json) else {
        eprintln!("jar: unreadable seed");
        return Failed;
    };
    let mut body = SeedBody { replace: raw.replace, cookies: jar_cdp::cdp_cookies_from_jar(&raw.cookies) };
    for step in jar_cdp::seed_plan(&body) {
        match step {
            "Network.clearBrowserCookies" if cdp_call(webview, step, "{}").is_none() => {
                eprintln!("jar: clearing cookies failed; not seeding");
                return Failed;
            }
            "Network.getAllCookies" => {
                let live = cdp_call(webview, step, "{}").and_then(|r| serde_json::from_str(&r).ok());
                let Some(live) = live else {
                    eprintln!("jar: Network.getAllCookies failed; not seeding");
                    return Failed;
                };
                body.cookies = jar_cdp::missing_from(&body.cookies, &live);
            }
            "Network.setCookies" => set_all(webview, &body.cookies),
            _ => {}
        }
    }
    eprintln!("jar: seeded {} cookies (replace {})", body.cookies.len(), body.replace);
    Applied
}

/// Sets `cookies`. One cookie CDP rejects may fail the whole batch, so a failed batch is set one at a time and the
/// rest still go in.
fn set_all(webview: &ICoreWebView2, cookies: &[serde_json::Value]) {
    if cookies.is_empty() || set_cookies(webview, cookies) {
        return;
    }
    let ok = cookies.iter().filter(|c| set_cookies(webview, std::slice::from_ref(c))).count();
    eprintln!("jar: batch seed failed; seeded {ok} of {} one at a time", cookies.len());
}

/// `Network.setCookies` with `cookies`, awaited. Whether it succeeded. Logs nothing (the params hold cookie values;
/// the caller logs counts).
fn set_cookies(webview: &ICoreWebView2, cookies: &[serde_json::Value]) -> bool {
    cdp_call(webview, "Network.setCookies", &jar_cdp::set_cookies_params(cookies)).is_some()
}

/// Calls DevTools `method` with `params` and waits for it: its result JSON, or `None` when it failed.
fn cdp_call(webview: &ICoreWebView2, method: &str, params: &str) -> Option<String> {
    let (webview, method, params) = (webview.clone(), HSTRING::from(method), HSTRING::from(params));
    let out = Rc::new(RefCell::new(None));
    let done = out.clone();
    let res = CallDevToolsProtocolMethodCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            webview.CallDevToolsProtocolMethod(&method, &params, &handler).map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |error_code, result| {
            if error_code.is_ok() {
                *done.borrow_mut() = Some(result.to_string());
            }
            Ok(())
        }),
    );
    res.ok().and_then(|_| out.take())
}

/// Returns `(comp_controller, controller, webview)` -- `comp_controller`
/// (`ICoreWebView2CompositionController`) is used for `SendMouseInput`/
/// `SetRootVisualTarget`; `controller` (`ICoreWebView2Controller`) for
/// bounds/visibility/zoom/focus exactly as before (the object
/// `CreateCoreWebView2CompositionController` returns implements both
/// interfaces); `webview`
/// (`ICoreWebView2`) for navigation/events/keyboard input, also unchanged.
///
/// `InPrivate`: an in-memory profile named by manifold, one no other live host uses, so no two tabs share a cookie
/// store. A runtime without `ICoreWebView2Environment10`, or options that fail, is `CallbackError(NO_PRIVATE_TABS)`:
/// there is no fallback to the shared profile. `Persistent`: the folder's default profile.
fn create_composition_controller(
    environment: ICoreWebView2Environment,
    parent: windows::Win32::Foundation::HWND,
    mode: &Mode,
) -> webview2_com::Result<(ICoreWebView2CompositionController, ICoreWebView2Controller, ICoreWebView2)> {
    let private_options = match mode {
        Mode::InPrivate { profile } => {
            let options = environment.cast::<ICoreWebView2Environment10>().and_then(|env10| unsafe {
                let options = env10.CreateCoreWebView2ControllerOptions()?;
                options.SetIsInPrivateModeEnabled(true)?;
                // Hosts share one browser process (one user-data folder), and InPrivate controllers of one profile
                // share one in-memory cookie store. A profile per live host gives each tab its own store, as a CEF
                // tab has. Manifold reuses names from a small pool (WebView2 remembers every profile name in `Local
                // State`) and deletes the directory a profile leaves (`process_manager::claim_webview2_slot`).
                options.SetProfileName(&HSTRING::from(profile.as_str()))?;
                Ok((env10, options))
            });
            let options = options.map_err(|_| webview2_com::Error::CallbackError(NO_PRIVATE_TABS.to_string()))?;
            eprintln!("jar: InPrivate profile {profile}");
            Some(options)
        }
        Mode::Persistent => {
            let folder = std::env::var(manifold_view_protocol::host_env::ENV_WEBVIEW2_USER_DATA).unwrap_or_default();
            eprintln!("jar: persistent profile {folder}");
            None
        }
    };
    let environment3: ICoreWebView2Environment3 = environment.cast().map_err(webview2_com::Error::WindowsError)?;
    let (tx, rx) = mpsc::channel();
    CreateCoreWebView2CompositionControllerCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            match &private_options {
                Some((env10, options)) => env10
                    .CreateCoreWebView2CompositionControllerWithOptions(parent, options, &handler)
                    .map_err(webview2_com::Error::WindowsError),
                None => environment3
                    .CreateCoreWebView2CompositionController(parent, &handler)
                    .map_err(webview2_com::Error::WindowsError),
            }
        }),
        Box::new(move |error_code, controller| {
            error_code?;
            tx.send(controller.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER)))
                .expect("send composition controller over mpsc channel");
            Ok(())
        }),
    )?;
    let comp_controller = webview2_com::wait_with_pump(rx)??;
    let controller: ICoreWebView2Controller = comp_controller.cast().map_err(webview2_com::Error::WindowsError)?;
    let webview = unsafe { controller.CoreWebView2() }?;
    Ok((comp_controller, controller, webview))
}

/// Set once the environment's browser process exits (`BrowserProcessExited`, `ICoreWebView2Environment5`); stays
/// `false` on a runtime without it, so `Shutdown` waits out `BROWSER_EXIT_WAIT`.
fn watch_browser_exit(environment: &ICoreWebView2Environment) -> Rc<std::cell::Cell<bool>> {
    let exited = Rc::new(std::cell::Cell::new(false));
    if let Ok(environment5) = environment.cast::<ICoreWebView2Environment5>() {
        let flag = exited.clone();
        let handler = BrowserProcessExitedEventHandler::create(Box::new(move |_, _| {
            flag.set(true);
            Ok(())
        }));
        let mut token = Default::default();
        let _ = unsafe { environment5.add_BrowserProcessExited(&handler, &mut token) };
    }
    exited
}

fn resize_controller(controller: &ICoreWebView2Controller, root_visual: &ContainerVisual, width: u32, height: u32) {
    let bounds = RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 };
    unsafe {
        let _ = controller.SetBounds(bounds);
    }
    composition::resize_root_visual(root_visual, width, height);
}

#[cfg(test)]
mod tests {
    use super::{missing_runtime_reason, retry_while_busy, startup_failure, ERROR_BUSY};
    use std::time::Duration;

    #[test]
    fn mode_from_env() {
        assert_eq!(super::Mode::from_profile(Some("p3".into())), super::Mode::InPrivate { profile: "p3".into() });
        assert_eq!(super::Mode::from_profile(None), super::Mode::Persistent);
    }

    #[test]
    fn persistent_options_cap_the_disk_cache() {
        let args = |mode: &super::Mode| unsafe {
            let options = crate::scheme::environment_options(mode).unwrap();
            let mut raw = windows::core::PWSTR::null();
            options.AdditionalBrowserArguments(&mut raw).unwrap();
            webview2_com::take_pwstr(raw)
        };
        assert!(args(&super::Mode::Persistent).contains("--disk-cache-size=67108864"));
        assert!(!args(&super::Mode::InPrivate { profile: "p".into() }).contains("--disk-cache-size"));
    }

    fn error(code: windows::core::HRESULT) -> webview2_com::Error {
        webview2_com::Error::WindowsError(windows::core::Error::from(code))
    }

    #[test]
    fn a_busy_profile_is_tried_again_until_it_frees() {
        let mut tries = 0;
        let got = retry_while_busy(
            Duration::from_secs(60),
            Duration::ZERO,
            |_| {},
            || {
                tries += 1;
                if tries < 3 {
                    Err(error(ERROR_BUSY))
                } else {
                    Ok(tries)
                }
            },
        );
        assert_eq!(got.ok(), Some(3));
    }

    #[test]
    fn retry_idles_once_per_busy_error() {
        let mut tries = 0;
        let mut idles = 0;
        let got = retry_while_busy(
            Duration::from_secs(60),
            Duration::ZERO,
            |_| idles += 1,
            || {
                tries += 1;
                if tries < 3 {
                    Err(error(ERROR_BUSY))
                } else {
                    Ok(tries)
                }
            },
        );
        assert_eq!(got.ok(), Some(3));
        assert_eq!(idles, 2);
    }

    #[test]
    fn a_profile_still_busy_at_the_deadline_gives_up_saying_so() {
        let got = retry_while_busy(Duration::ZERO, Duration::ZERO, |_| {}, || Err::<(), _>(error(ERROR_BUSY)));
        let reason = startup_failure("create its controller", &got.unwrap_err());
        assert!(reason.contains("0x800700aa") && reason.contains("still in use"), "{reason}");
        assert!(!reason.contains("damaged"), "{reason}");
    }

    #[test]
    fn another_error_is_not_tried_again() {
        let mut tries = 0;
        let got = retry_while_busy(
            Duration::from_secs(60),
            Duration::ZERO,
            |_| {},
            || {
                tries += 1;
                Err::<(), _>(error(windows::Win32::Foundation::E_ACCESSDENIED))
            },
        );
        assert!(got.is_err());
        assert_eq!(tries, 1);
    }

    #[test]
    fn a_startup_failure_names_the_step_and_the_error() {
        let denied = windows::core::Error::from(windows::Win32::Foundation::E_ACCESSDENIED);
        let reason = startup_failure("create its environment", &webview2_com::Error::WindowsError(denied));
        assert!(reason.starts_with("WebView2 couldn't create its environment (0x80070005: "), "{reason}");
        assert!(reason.ends_with("the app may be closing") && !reason.contains('\n'), "{reason}");
        let canceled = startup_failure("create its controller", &webview2_com::Error::TaskCanceled);
        assert!(canceled.starts_with("WebView2 couldn't create its controller (TaskCanceled)"), "{canceled}");
    }

    #[test]
    fn a_missing_runtime_says_to_install_it() {
        let not_found = windows::core::Error::from(windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.to_hresult());
        let reason = missing_runtime_reason(Err(not_found)).expect("no runtime is a reason");
        assert!(
            reason.starts_with("WebView2 runtime not found (0x80070002): install the WebView2 runtime"),
            "{reason}"
        );
        assert!(missing_runtime_reason(Ok(String::new())).is_some(), "an empty version is no runtime either");
        assert_eq!(missing_runtime_reason(Ok("131.0.2903.70".into())), None);
    }
}
