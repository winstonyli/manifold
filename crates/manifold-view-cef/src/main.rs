mod app;
mod ask;
mod ask_handlers;
mod browser;
mod client;
mod context_menu_handler;
mod download_handler;
mod find_handler;
mod input;
mod input_gate;
mod jar_cookies;
mod jsdialog_handler;
mod life_span_handler;
mod media_grant;
mod nav_handler;
mod pages;
mod print;
mod render_handler;
mod render_process_handler;
mod scale;

use std::sync::Arc;
use std::time::Instant;

use cef::args::Args;
use cef::*;
use manifold_view_protocol::host_env::{ENV_CEF_CACHE_DIR, ENV_CEF_PROFILE_DIR};
#[cfg(windows)]
use manifold_view_protocol::job;
use manifold_view_protocol::wake::WakeEvent;
use manifold_view_protocol::HostToView;

use app::{AppBuilder, ViewApp};
use browser::{Browser, ControlSeed, Exit, Lifecycle, AUDIO_PLAYING_POLL_INTERVAL, SEED_POLL_INTERVAL};

/// Whether libcef answered `api_hash` with a hash. A runtime that doesn't support the requested API
/// version (an older CEF, e.g. 151.3.24 for 15200: verified 2026-10-04) logs "Request for unsupported CEF API
/// version N" and returns null; without this check the next CEF call died on an assertion (exit 0x80000003).
fn api_hash_found(hash: *const std::ffi::c_char) -> bool {
    // SAFETY: a non-null result is a NUL-terminated string owned by libcef (cef_api_hash.h).
    !hash.is_null() && !unsafe { std::ffi::CStr::from_ptr(hash) }.to_bytes().is_empty()
}

/// The reason a runtime without our API version gets. Usually that's an older CEF, but a future one may
/// drop this version from its supported range, so it doesn't say "too old". API version `NNNXX` is CEF `NNN`'s.
fn unsupported_api_message(api_version: i32) -> String {
    format!(
        "CEF runtime doesn't support CEF API version {api_version} (the host was built for CEF {})",
        api_version / 100
    )
}

fn main() {
    // Matches cefsimple's shared::load_cef(): initializes the CEF API
    // version before any other CEF call. A runtime that can't serve it
    // fails cleanly here, with one `HOST_FATAL` line that manifold shows
    // as the reason, instead of on the next CEF call's assertion.
    if !api_hash_found(api_hash(sys::CEF_API_VERSION_LAST, 0)) {
        eprintln!("{}{}", manifold_view_protocol::HOST_FATAL, unsupported_api_message(sys::CEF_API_VERSION_LAST));
        std::process::exit(1);
    }

    let args = Args::new();
    let cmd = args.as_cmd_line().expect("cef command line");
    let type_switch = CefString::from("type");
    let is_browser_process = cmd.has_switch(Some(&type_switch)) != 1;

    // Unlike cefsimple's shared::run_main() (which passes no App at all to
    // this first execute_process call, since its own App has nothing a
    // subprocess needs), this one now does need a real App here too: a
    // renderer subprocess is this same exe re-launched by CEF with
    // `--type=renderer`, and only the App passed to *this* call ever gets
    // asked for a `render_process_handler` (see `app.rs` and
    // `render_process_handler.rs`, added for CEF's side of JSON viewing).
    // Harmless for the actual browser-process invocation below despite
    // being the same instance -- CEF never calls that getter outside a
    // renderer subprocess.
    // What the loop below waits on: CEF's pump requests (`app.rs`) and the readers set it. Subprocesses make one too,
    // and nothing sets it there.
    let wake = Arc::new(WakeEvent::new().expect("wake event"));
    // A persistent jar's root (`ENV_CEF_PROFILE_DIR`) or a throwaway one (`ENV_CEF_CACHE_DIR`), by which env name
    // carries it (D8); the subprocesses inherit the env, so every process sees the same.
    let persistent = std::env::var_os(ENV_CEF_PROFILE_DIR).is_some();
    let mut cef_app = AppBuilder::build(ViewApp::new(wake.clone(), persistent));
    let ret = execute_process(Some(args.as_main_args()), Some(&mut cef_app), std::ptr::null_mut());

    if !is_browser_process {
        // A CEF subprocess (renderer/gpu/utility/...): execute_process has
        // already run its whole lifetime by the time this returns. There is
        // no socket id to parse — that is only ever passed to the
        // top-level browser-process invocation that manifold spawns.
        std::process::exit(if ret >= 0 { 0 } else { 1 });
    }
    assert_eq!(ret, -1, "cannot execute browser process");

    // CEF's own renderer/GPU/utility subprocesses are spawned by CEF
    // itself, not tracked by anything else in this process -- a Job Object
    // with KILL_ON_JOB_CLOSE, assigned to this (browser) process only,
    // fixes that generally: Windows terminates every process still in the
    // job the moment its handle closes, which the OS does when this process
    // ends on any exit path (graceful, crashed, or force-killed), since child
    // processes created by a process already in a job join the same job
    // automatically. `assign_self` keeps the job open until then: closing it
    // at the end of `main` would end this process with exit code 0 and lose
    // how it really ended (a panic's 101). Same fix `manifold-view-webview2`
    // applies for its own multi-process tree (`manifold_view_protocol::job`;
    // a failure is said on stderr). Elsewhere there is no job; on Linux
    // CEF's subprocesses exited by themselves within 5 s of a `kill -9` of
    // this process (WSL2, 2026-10-02; the engine-install spec's Platforms
    // section).
    #[cfg(windows)]
    if let Some(job) = job::kill_on_close("view host") {
        job.assign_self();
    }

    // Read via env vars, not argv: this process's argv is CEF's own command
    // line (parsed above via Args::new()/as_cmd_line()) — mixing in our own
    // positional args risks CEF's Chromium-style parser misinterpreting
    // them as its own flags/URLs-to-open.
    // `socket_id` names the process's control pair (`HostToView::OpenBrowser`, `Seed` and `Shutdown`); every browser
    // dials a pair of its own, named by its `OpenBrowser`. `initial_url` and `await_cookies` are the one-browser
    // spawn's and are ignored here: a browser's URL comes with its `OpenBrowser`, and its seed over its own pair.
    let host_env = manifold_view_protocol::HostEnv::from_env();
    manifold_view_protocol::host_env::apply(&host_env.settings);
    // A persistent root (`ENV_CEF_PROFILE_DIR`, a jar's folder shared by every browser of this process, kept after it
    // ends) is both `root_cache_path` and `cache_path`: cookies, localStorage and IndexedDB live on disk there.
    // `ENV_CEF_CACHE_DIR` is a throwaway root, fresh per spawn and deleted by manifold once the process has ended
    // (`process_manager::spawn_tab`): `cache_path` stays empty, so browsing data lives in memory. Chromium's process
    // singleton lets one browser process at a time use a given root, so CEF's machine-wide default would allow one CEF
    // process at a time.
    let root = std::env::var(ENV_CEF_PROFILE_DIR)
        .or_else(|_| std::env::var(ENV_CEF_CACHE_DIR))
        .unwrap_or_else(|_| panic!("{ENV_CEF_PROFILE_DIR} or {ENV_CEF_CACHE_DIR} env var required"));
    let cache_path = if persistent { root.as_str() } else { "" };

    let settings = Settings {
        root_cache_path: root.as_str().into(),
        cache_path: cache_path.into(),
        windowless_rendering_enabled: true as _,
        external_message_pump: true as _,
        // The `sandbox` cargo feature is off (it needs a separate bootstrap
        // process this project doesn't bundle), so CEF must be told not to
        // expect one, or it CHECK()-fails at startup. Renderers run
        // unsandboxed: PARKED.md, "CEF tabs run with `--no-sandbox`".
        no_sandbox: true as _,
        ..Default::default()
    };
    assert_eq!(
        initialize(Some(args.as_main_args()), Some(&settings), Some(&mut cef_app), std::ptr::null_mut(),),
        1,
        "cef initialize failed"
    );
    pages::register_factory();

    // Two one-directional sockets back to manifold — same convention as manifold-view-servo (see
    // manifold_view_protocol::transport) — for the process's control link.
    let (host_to_view, _control) = manifold_view_protocol::transport::connect_local_pair(&host_env.socket_id)
        .expect("connect to manifold control sockets");
    let control_rx = manifold_view_protocol::transport::spawn_host_reader(host_to_view, {
        let wake = wake.clone();
        move || wake.set()
    });

    let mut browsers: Vec<Browser> = Vec::new();
    let mut control_seed = ControlSeed::default();
    let mut life = Lifecycle::default();
    loop {
        let now = Instant::now();
        // What manifold sent on the control link: the process's cookie seed, the browsers to open and the end.
        while let Ok(msg) = control_rx.try_recv() {
            match msg {
                HostToView::Seed(json) => control_seed.arrive(now, jar_cookies::seed(&json, false)),
                HostToView::OpenBrowser { socket_id, initial_url } => {
                    if life.deadline().is_some() {
                        eprintln!("browser {socket_id}: not opened, the process is shutting down");
                    } else {
                        match Browser::open(socket_id.clone(), initial_url, wake.clone()) {
                            Ok(browser) => browsers.push(browser),
                            Err(e) => eprintln!("browser {socket_id}: cannot connect to manifold: {e}"),
                        }
                    }
                }
                HostToView::SetSettings(settings) => manifold_view_protocol::host_env::apply(&settings),
                // Closes every browser and leaves: the store is flushed and every browser asked to close together,
                // so one `SHUTDOWN_GRACE` covers them all.
                HostToView::Shutdown => {
                    if life.control_shutdown(now) {
                        jar_cookies::flush_store();
                        for browser in &mut browsers {
                            browser.receive(HostToView::Shutdown);
                        }
                    }
                }
                other => eprintln!("control link: ignored {other:?}"),
            }
        }

        // The seeds' next steps, whose answers came inside the last pump, before the browsers' waits read their state.
        jar_cookies::advance_pending(now);
        let mut next = now + AUDIO_PLAYING_POLL_INTERVAL;
        if jar_cookies::has_pending() {
            next = next.min(now + SEED_POLL_INTERVAL);
        }
        if let Some(due) = media_grant::expire(now) {
            next = next.min(due);
        }
        for browser in &mut browsers {
            browser.drain();
            next = next.min(browser.tick(now, &control_seed).next);
        }
        browsers.retain(|browser| !browser.closed());
        if let Some(deadline) = life.deadline() {
            next = next.min(deadline);
        }
        if control_seed.deadline(now).is_some() {
            next = next.min(now + SEED_POLL_INTERVAL);
        }

        match life.exit(Instant::now(), browsers.len()) {
            Some(Exit::Clean) => {
                let started = Instant::now();
                cef::shutdown();
                eprintln!("shutdown: cef::shutdown() took {:?}", started.elapsed());
                return;
            }
            Some(Exit::Forced) => {
                // `cef::shutdown()` with a browser still alive can hang inside libcef:
                // leave instead, and let the job object take the subprocesses.
                eprintln!("shutdown: {} browser(s) did not close within the grace; exiting", browsers.len());
                std::process::exit(0);
            }
            None => {}
        }

        // One turn's wait: until a message, a pump request or `next`, then the pump. The pump comes after the wait, so
        // the next turn's drain and reads see what its callbacks did.
        wake.wait(next);
        do_message_loop_work();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runtime_without_our_api_version_is_named() {
        assert!(!api_hash_found(std::ptr::null()));
        assert!(!api_hash_found(c"".as_ptr()));
        assert!(api_hash_found(c"0123abcd".as_ptr()));
        assert_eq!(
            unsupported_api_message(15200),
            "CEF runtime doesn't support CEF API version 15200 (the host was built for CEF 152)"
        );
    }
}
