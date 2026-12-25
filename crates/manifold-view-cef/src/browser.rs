//! One browser of the CEF host process, and the process's own lifecycle rules.
//!
//! The process talks to manifold on a control link (`main`): `Seed` (a process-level cookie seed), `OpenBrowser` and
//! `Shutdown` (close every browser and leave). Each `OpenBrowser` names a pair of pipes of its own, which a `Browser`
//! connects: the tab's connection, carrying everything else, with the tab's own `Shutdown` closing that browser only.
//! A `Browser` creates its `cef::Browser` only once its seed wait ends (`SeedWait`), so the cookies the tab was seeded
//! with are in the store before its first navigation. The rules of the waits and of the exit are plain state
//! (`SeedWait`, `ControlSeed`, `Lifecycle`), tested without CEF (`tests.rs`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use cef::*;
use manifold_view_protocol::host_env::{read_wait, COOKIE_SEED_WAIT};
use manifold_view_protocol::nav_state::{
    new_shared_json_body, new_shared_nav_state, new_shared_redirect_content_type, SharedJsonBody, SharedNavState,
    SharedRedirectContentType,
};
use manifold_view_protocol::transport::{self, LocalTransport};
use manifold_view_protocol::wake::WakeEvent;
use manifold_view_protocol::{
    block_fatal, outside_scheme, Ask, Blocker, FrameSink, HostToView, InputEvent, ViewToHost, HOST_FATAL,
};

use crate::ask::{self, Asks, CefAsk, SignInSender, SignIns};
use crate::client::{
    new_shared_audio_playing, new_shared_page_state, new_shared_page_text, ClientBuilder, SharedAudioPlaying,
    SharedPageState, SharedPageText,
};
use crate::context_menu_handler::{new_shared_context_menu_link, SharedContextMenuLink};
use crate::download_handler::{new_shared_download_path, SharedDownloadPath};
use crate::find_handler::{new_shared_find_result, SharedFindResult};
use crate::input;
use crate::input_gate::InputGate;
use crate::jar_cookies::{self, SeedCalls, SharedBlocker, SharedStorage};
use crate::life_span_handler::{new_shared_closed, new_shared_pending_open_tab, SharedClosed, SharedPendingOpenTab};
use crate::nav_handler::{
    new_shared_capture, new_shared_cursor, new_shared_muted, SharedCapture, SharedCursor, SharedMuted,
};
use crate::render_handler::{SharedFrameSink, SharedPainted, SharedSize, ViewRenderHandler};
use crate::render_process_handler::{CHECK_AUDIO_PLAYING, CHECK_PAGE_STATE, CHECK_PAGE_TEXT, STORAGE_CARRY};
use crate::scale::to_surface;

const DEFAULT_WIDTH: u32 = 1024;
const DEFAULT_HEIGHT: u32 = 768;
/// How often to poll for audio-playing state -- see `manifold_view_protocol::
/// ViewToHost::AudioPlayingChanged`'s own doc comment for why CEF needs a
/// poll at all instead of a real native event. A full second is generous
/// (nothing here needs sub-second precision) against the real cost of an
/// extra `V8Context::eval` round trip every tick.
pub(crate) const AUDIO_PLAYING_POLL_INTERVAL: Duration = Duration::from_millis(1000);

/// How long a control `Shutdown` waits for every browser's `on_before_close` before the process exits anyway. It
/// matters when manifold died: `spawn_host_reader` synthesizes the `Shutdown`, and a host that waited for ever would
/// be the orphan. The app waits `HOST_EXIT_WAIT` (4 s) from the same message before it kills the process, so a clean
/// close has the second after this for `cef::shutdown()`.
/// How often a turn looks again while a cookie seed's calls are still completing.
pub(crate) const SEED_POLL_INTERVAL: Duration = Duration::from_millis(25);

pub(crate) const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);

/// What `SeedWait::offer` made of a message.
#[derive(Debug)]
pub(crate) enum Offer {
    /// Kept for later, or consumed by the wait (a queued `Pull`, a `Shutdown`).
    Taken,
    /// A `Seed` for the browser to apply (and report with `SeedWait::issued`). `late`: the wait had already ended, so
    /// the seed is a merge whatever it says, and its storage is dropped (D5).
    Seed { json: String, late: bool },
    /// Handle it as usual.
    Pass(HostToView),
}

/// How a browser's seed wait ended.
#[derive(Debug)]
pub(crate) enum Ready {
    /// Create the browser, apply `replay` in order, then send `Seeded`.
    Create { replay: Vec<HostToView> },
    /// A `Shutdown` ended the wait: nothing is created and the browser counts as closed.
    Closed,
}

/// A browser's wait for its seed (D8), started at its `OpenBrowser`. It ends when a `Seed` has arrived and its cookie
/// calls have completed, or `COOKIE_SEED_WAIT` after the start, whichever is first, and then only once the process's
/// own seed wait has ended (`ControlSeed`); a `Shutdown` ends it at once. A wait that ends on its deadline only stops
/// waiting: the seed's calls keep running. What arrives meanwhile (`Resize`, `SetVisible`, `Navigate`, and the rest
/// the app sends right after landing) is held and replayed, in order, once the browser exists; a `Pull` is queued
/// until the seed's calls have all been issued, so its cookie read follows the sets on the cookie manager.
pub(crate) struct SeedWait {
    deadline: Instant,
    seeds: Vec<SeedCalls>,
    held: Vec<HostToView>,
    pull: Option<(bool, bool)>,
    closing: bool,
    over: bool,
}

impl SeedWait {
    /// A wait that started `at` (the `OpenBrowser`).
    pub(crate) fn start(at: Instant) -> Self {
        SeedWait {
            deadline: at + COOKIE_SEED_WAIT,
            seeds: Vec::new(),
            held: Vec::new(),
            pull: None,
            closing: false,
            over: false,
        }
    }

    /// Routes one message of the tab's connection through the wait.
    pub(crate) fn offer(&mut self, msg: HostToView) -> Offer {
        if self.over {
            return match msg {
                HostToView::Seed(json) => Offer::Seed { json, late: true },
                other => Offer::Pass(other),
            };
        }
        match msg {
            HostToView::Seed(json) => Offer::Seed { json, late: false },
            HostToView::Pull { last, deep } => {
                self.pull = Some((last, deep));
                Offer::Taken
            }
            HostToView::Shutdown => {
                self.closing = true;
                Offer::Taken
            }
            other => {
                self.held.push(other);
                Offer::Taken
            }
        }
    }

    /// A `Seed` offered during the wait was applied: the wait ends once these calls complete.
    pub(crate) fn issued(&mut self, calls: SeedCalls) {
        self.seeds.push(calls);
    }

    /// Whether the wait ended, once: `Ready` the first time it has, `None` before and after. `control`: the process's
    /// seed wait.
    pub(crate) fn poll(&mut self, now: Instant, control: &ControlSeed) -> Option<Ready> {
        if self.over {
            return None;
        }
        if self.closing {
            self.over = true;
            return Some(Ready::Closed);
        }
        let seeded = !self.seeds.is_empty() && self.seeds.iter().all(SeedCalls::complete);
        if (seeded || now >= self.deadline) && control.ended(now) {
            self.over = true;
            return Some(Ready::Create { replay: std::mem::take(&mut self.held) });
        }
        None
    }

    /// The `(last, deep)` of the queued `Pull`, once it may start: every call of the seed has been issued, or the wait
    /// is over with no seed. At most once.
    pub(crate) fn take_pull(&mut self) -> Option<(bool, bool)> {
        let issued = !self.seeds.is_empty() && self.seeds.iter().all(SeedCalls::all_issued);
        if issued || self.over {
            self.pull.take()
        } else {
            None
        }
    }

    /// When the wait gives up on a seed that never comes.
    pub(crate) fn deadline(&self) -> Instant {
        self.deadline
    }

    pub(crate) fn is_over(&self) -> bool {
        self.over
    }

    /// Whether a seed's calls are running that the wait is for.
    pub(crate) fn has_seed(&self) -> bool {
        !self.seeds.is_empty()
    }
}

/// The process's own seed (control `Seed`, D2): it holds the creation, and the `Seeded`, of every browser until its
/// calls complete or `COOKIE_SEED_WAIT` from its arrival passes. Without one a browser waits for nothing but its own.
#[derive(Default)]
pub(crate) struct ControlSeed {
    arrived: Option<(Instant, SeedCalls)>,
}

impl ControlSeed {
    /// The control `Seed` arrived at `at`, and was applied as `calls`.
    pub(crate) fn arrive(&mut self, at: Instant, calls: SeedCalls) {
        self.arrived = Some((at, calls));
    }

    /// Whether the process's seed wait is over (true when there is none).
    pub(crate) fn ended(&self, now: Instant) -> bool {
        match &self.arrived {
            None => true,
            Some((at, calls)) => calls.complete() || now >= *at + COOKIE_SEED_WAIT,
        }
    }

    /// When a seed that never completes stops holding the browsers; `None` when it already has, or there is none.
    pub(crate) fn deadline(&self, now: Instant) -> Option<Instant> {
        self.arrived.as_ref().map(|(at, _)| *at + COOKIE_SEED_WAIT).filter(|_| !self.ended(now))
    }

    /// The process was seeded with cookies: a pull that finds the store empty may only be slow.
    pub(crate) fn may_hold_cookies(&self) -> bool {
        self.arrived.as_ref().is_some_and(|(_, calls)| calls.cookies > 0)
    }
}

/// How the process leaves.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Exit {
    /// Every browser closed: CEF's documented order, then `cef::shutdown()`.
    Clean,
    /// A browser never closed within `SHUTDOWN_GRACE`: leave without `cef::shutdown()`, which can hang in libcef with
    /// a live browser, and let the job object take the subprocesses.
    Forced,
}

/// When the process leaves (D8): only after the control link's `Shutdown`, real or the reader's synthetic one for a
/// dropped connection. A process with no browser yet, or whose last browser closed, stays.
#[derive(Default)]
pub(crate) struct Lifecycle {
    shutdown_at: Option<Instant>,
}

impl Lifecycle {
    /// The control link's `Shutdown` arrived at `at`. True the first time: the caller then issues the store flush and
    /// every browser's close, all under the one deadline `SHUTDOWN_GRACE` from `at`, however long the flush takes.
    pub(crate) fn control_shutdown(&mut self, at: Instant) -> bool {
        if self.shutdown_at.is_some() {
            return false;
        }
        self.shutdown_at = Some(at);
        true
    }

    /// Whether and how the process leaves now, with `open` browsers not yet closed.
    pub(crate) fn exit(&self, now: Instant, open: usize) -> Option<Exit> {
        let since = self.shutdown_at?;
        if open == 0 {
            Some(Exit::Clean)
        } else if now.saturating_duration_since(since) >= SHUTDOWN_GRACE {
            Some(Exit::Forced)
        } else {
            None
        }
    }

    /// The instant the grace ends, once the control `Shutdown` has come.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.shutdown_at.map(|at| at + SHUTDOWN_GRACE)
    }
}

/// `Browser::closed`'s rule: CEF closed the browser, or it was never made (`gone`) and no pull is left to answer.
fn finished(gone: bool, pulling: bool, closed_by_cef: bool) -> bool {
    closed_by_cef || (gone && !pulling)
}

/// When a browser next wants a turn if nothing wakes it.
pub(crate) struct Tick {
    pub(crate) next: Instant,
}

/// The shared handles between a browser's CEF handlers and its loop turn (all on the main thread).
struct Handles {
    nav_state: SharedNavState,
    muted: SharedMuted,
    cursor: SharedCursor,
    pending_open_tab: SharedPendingOpenTab,
    find_result: SharedFindResult,
    /// The answers to `Print` (`print.rs`) and the page's `PrintRequested`s, sent by the next loop turn.
    printed: crate::print::Pending,
    download_path: SharedDownloadPath,
    closed: SharedClosed,
    context_menu_link: SharedContextMenuLink,
    json_body: SharedJsonBody,
    redirect_content_type: SharedRedirectContentType,
    audio_playing: SharedAudioPlaying,
    page_state: SharedPageState,
    page_text: SharedPageText,
    /// The DevTools replies to the running pull's storage read, filled by `devtools`'s observer.
    storage: SharedStorage,
    asks: Asks,
    /// The challenges that crossed from CEF's IO thread (`auth_credentials`), raised as asks each turn.
    signins: SignIns,
    /// The IO-thread end of the same channel, handed to the request handler.
    signin_sender: SignInSender,
    /// Whether the page holds the camera and the microphone, `(video, audio)`.
    capture: SharedCapture,
}

/// One browser: its connection to its tab, its handles and its CEF browser, once created.
pub(crate) struct Browser {
    socket_id: String,
    initial_url: String,
    /// `None` until the seed wait ends, and again once creation failed.
    browser: Option<cef::Browser>,
    /// The browser's DevTools observer (`StorageObserver`), registered for the browser's life.
    devtools: Option<Registration>,
    /// How far the passkey blocker is (`jar_cookies::block`): the browser loads nothing until it is `Ready`.
    blocker: SharedBlocker,
    /// The newest `Navigate` that arrived while the blocker was pending: loaded when it is ready, else the initial
    /// URL.
    held_navigate: Option<String>,
    /// When `blocked` first found the blocker ready but no main frame: the wait for the frame ends at the blocker's
    /// own deadline (`block_fatal`).
    frame_wait: Option<Instant>,
    /// The seed's storage carry (`jar_cookies::seed_carry`), handed to the renderer in the browser-create
    /// `extra_info`.
    carry: Option<String>,
    /// The tab's connection: what it sends is read from `rx`, and `ViewToHost` goes out on `control`.
    control: LocalTransport,
    rx: mpsc::Receiver<HostToView>,
    wait: SeedWait,
    /// The render handler, until the browser takes it.
    render_handler: Option<ViewRenderHandler>,
    sink: SharedFrameSink,
    size: SharedSize,
    painted: SharedPainted,
    gate: InputGate,
    h: Handles,
    last_reported_audio_playing: bool,
    last_reported_capture: (bool, bool),
    last_audio_poll: Instant,
    /// The most recent `FindStart`'s term and case-sensitivity: `BrowserHost::find` needs both repeated on every call,
    /// even a plain `FindNext`/`FindPrevious` continuation of an already-running search.
    find_term: Option<(String, bool)>,
    wheel: manifold_view_protocol::wheel::WheelUnits,
    /// Whether this browser was seeded with cookies or has reported some (`jar_cookies::JarPull::poll`).
    may_hold_cookies: bool,
    /// The running pull and the `last` its request carried. A newer `Pull` replaces an older one, which is then never
    /// answered: the reaper's final request is always the newest.
    pull: Option<(bool, jar_cookies::JarPull)>,
    /// The number of the latest pull's storage read, so a result that comes after its pull went without it is
    /// recognised and dropped (`StorageSlot`).
    pull_seq: u32,
    /// Set once a `Shutdown` has called `close_browser`.
    closing: bool,
    /// Creation failed, or a `Shutdown` ended the seed wait: there is no browser and there never will be.
    gone: bool,
}

impl Browser {
    /// Opens the browser the app named: connects its own pipe pair, which fails when the app is gone or never accepts
    /// (the caller drops the browser, and the app's accept times out as for a hung spawn). Its `cef::Browser` is made
    /// from `tick` once the seed wait ends, so a creation failure surfaces there as a closed browser.
    pub(crate) fn open(socket_id: String, initial_url: String, wake: Arc<WakeEvent>) -> std::io::Result<Browser> {
        let (host_to_view, control) = transport::connect_local_pair(&socket_id)?;
        let (signin_sender, signins) = ask::signin_channel(wake.clone());
        let rx = transport::spawn_host_reader(host_to_view, move || wake.set());
        let sink: SharedFrameSink = Rc::new(RefCell::new(FrameSink::shared(&socket_id)));
        let (render_handler, size, painted) = ViewRenderHandler::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, sink.clone());
        let h = Handles {
            // Dirty: the browser is created at `initial_url`, and that state is sent on the first tick.
            nav_state: new_shared_nav_state(initial_url.clone(), true),
            muted: new_shared_muted(),
            cursor: new_shared_cursor(),
            pending_open_tab: new_shared_pending_open_tab(),
            find_result: new_shared_find_result(),
            printed: Default::default(),
            download_path: new_shared_download_path(),
            closed: new_shared_closed(),
            context_menu_link: new_shared_context_menu_link(),
            json_body: new_shared_json_body(),
            redirect_content_type: new_shared_redirect_content_type(),
            audio_playing: new_shared_audio_playing(),
            page_state: new_shared_page_state(),
            page_text: new_shared_page_text(),
            storage: SharedStorage::default(),
            asks: ask::new_asks(),
            signins,
            signin_sender,
            capture: new_shared_capture(),
        };
        let now = Instant::now();
        Ok(Browser {
            socket_id,
            initial_url,
            browser: None,
            devtools: None,
            blocker: Rc::new(Cell::new(Blocker::Pending(now))),
            held_navigate: None,
            frame_wait: None,
            carry: None,
            control,
            rx,
            wait: SeedWait::start(now),
            render_handler: Some(render_handler),
            sink,
            size,
            painted,
            gate: InputGate::new(DEFAULT_WIDTH, DEFAULT_HEIGHT),
            h,
            last_reported_audio_playing: false,
            last_reported_capture: (false, false),
            last_audio_poll: now,
            find_term: None,
            wheel: Default::default(),
            may_hold_cookies: false,
            pull: None,
            pull_seq: 0,
            closing: false,
            gone: false,
        })
    }

    /// Whether this browser is finished: closed by CEF (`on_before_close`), or never made and with no pull left to
    /// answer. The loop drops it, which closes its connection; a never-made browser stays until its last pull has
    /// answered (the reaper's final request, D8).
    pub(crate) fn closed(&self) -> bool {
        let closed_by_cef = *self.h.closed.borrow();
        if closed_by_cef {
            // CEF closed it itself (`window.close()`), so `close` never ran: end what the page still held.
            ask::page_closed(&self.h.asks, &self.h.signins);
        }
        finished(self.gone, self.pull.is_some(), closed_by_cef)
    }

    /// Reads what the tab sent since the last turn, through the seed wait.
    pub(crate) fn drain(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            self.receive(msg);
        }
    }

    /// One message of the tab's connection, or the control `Shutdown`'s close of this browser: through the seed wait
    /// until it has ended, then `handle`.
    pub(crate) fn receive(&mut self, msg: HostToView) {
        match self.wait.offer(msg) {
            Offer::Taken => {}
            Offer::Seed { json, late } => {
                let calls = self.apply_seed(&json, late);
                if !late {
                    self.carry = jar_cookies::seed_carry(&json, late);
                    self.wait.issued(calls);
                }
            }
            Offer::Pass(msg) => self.handle(msg),
        }
    }

    /// Applies a seed. Logs counts only. A late seed (after the wait ended) is a merge whatever it says, and its
    /// storage is dropped: a late clear would remove cookies the page, or a sibling, already set.
    fn apply_seed(&mut self, json: &str, late: bool) -> SeedCalls {
        let calls = jar_cookies::seed(json, late);
        self.may_hold_cookies |= calls.cookies > 0;
        if late {
            eprintln!("jar: late seed applied");
        }
        calls
    }

    /// The seed wait ended in `Ready::Create`: makes the browser, then applies what the tab sent meanwhile in order,
    /// then reports `Seeded`. A failed creation closes the browser instead (never a panic: the process and its other
    /// browsers go on, and this tab reads `Crashed` once its connection drops).
    fn create(&mut self, replay: Vec<HostToView>) {
        let Some(render_handler) = self.render_handler.take() else { return };
        let window_info = WindowInfo {
            windowless_rendering_enabled: true as _,
            shared_texture_enabled: false as _,
            ..Default::default()
        };
        let browser_settings = BrowserSettings { windowless_frame_rate: 60, ..Default::default() };
        // The browser has no document until its blocker is ready: the tab sees the initial URL, loading, and `handle`
        // keeps the newest `Navigate` (`NavState::hold`, released by `tick`).
        self.h.nav_state.borrow_mut().hold(self.initial_url.clone());
        let h = &self.h;
        // The renderer applies the carry in the tab's first real document, before the site's scripts (plan D5).
        let mut extra_info = self.carry.take().and_then(|script| {
            let info = dictionary_value_create()?;
            info.set_string(Some(&STORAGE_CARRY.into()), Some(&script.as_str().into()));
            Some(info)
        });
        let browser = browser_host_create_browser_sync(
            Some(&window_info),
            Some(&mut ClientBuilder::build(
                render_handler,
                h.nav_state.clone(),
                h.muted.clone(),
                h.cursor.clone(),
                h.pending_open_tab.clone(),
                h.find_result.clone(),
                h.download_path.clone(),
                h.closed.clone(),
                h.context_menu_link.clone(),
                h.asks.clone(),
                h.json_body.clone(),
                h.redirect_content_type.clone(),
                h.audio_playing.clone(),
                h.page_state.clone(),
                h.page_text.clone(),
                h.printed.clone(),
                h.signin_sender.clone(),
                h.signins.clone(),
                h.capture.clone(),
            )),
            // Empty: no navigation, no history entry. The first document waits for the passkey blocker (`tick`).
            Some(&"".into()),
            Some(&browser_settings),
            extra_info.as_mut(),
            None,
        );
        let Some(browser) = browser else {
            eprintln!("browser {}: CEF could not create it; closing its connection", self.socket_id);
            self.gone = true;
            return;
        };
        let host = browser.host();
        let observer = host.as_ref().and_then(|host| {
            let observer = jar_cookies::StorageObserver::new(h.storage.clone(), self.blocker.clone());
            host.add_dev_tools_message_observer(Some(&mut { observer }))
        });
        self.devtools = observer;
        self.browser = Some(browser.clone());
        // The blocker goes out before anything else on this DevTools session: its ids are the lowest, and no pull has
        // started. Without the observer there would be no reply to wait for, so that is fatal too.
        self.blocker.set(Blocker::Pending(Instant::now()));
        if self.devtools.is_none() || !host.as_ref().is_some_and(jar_cookies::block) {
            eprintln!("browser {}: the passkey blocker could not be sent", self.socket_id);
            self.fatal(&browser, "passkey blocker");
            return;
        }
        // One pump before the replay, as the host always had before its first drain: a `Navigate` needs the browser's
        // main frame.
        do_message_loop_work();
        for msg in replay {
            self.handle(msg);
        }
        let _ = self.control.send(&ViewToHost::Seeded);
    }

    /// The first page cannot be loaded (`what`: the passkey blocker cannot be put in place, or the browser has no main
    /// frame to load it in), so no page may be: tells the tab (`HOST_FATAL`, like the other hosts' start-up failures)
    /// and closes this browser.
    fn fatal(&mut self, browser: &cef::Browser, what: &str) {
        let reason = format!("{HOST_FATAL}{what}");
        eprintln!("{reason}");
        let _ = self.control.send(&ViewToHost::Crashed { reason });
        self.close(browser);
    }

    /// The first turns' wait for the passkey blocker, and the first load after it: `Some(next)` while this turn must
    /// end (the blocker is pending, or ready with no main frame yet); `None` once the held start has loaded. The pump
    /// does not wake the loop by itself, so `next` is a poll.
    fn blocked(&mut self, browser: &cef::Browser, now: Instant) -> Option<Instant> {
        let poll = Some(now + SEED_POLL_INTERVAL);
        let state = self.blocker.get();
        if matches!(state, Blocker::Pending(_)) {
            if block_fatal(state, now) {
                self.fatal(browser, "passkey blocker");
            }
            return poll;
        }
        self.h.nav_state.borrow().holding.as_ref()?;
        // A missing frame counts as not ready, until the blocker's own deadline.
        let Some(frame) = browser.main_frame() else {
            if block_fatal(Blocker::Pending(*self.frame_wait.get_or_insert(now)), now) {
                eprintln!("browser {}: no main frame 5 s after the passkey blocker was ready", self.socket_id);
                self.fatal(browser, "main frame");
            }
            return poll;
        };
        let url = self.held_navigate.take().unwrap_or_else(|| self.initial_url.clone());
        let mut state = self.h.nav_state.borrow_mut();
        state.release(url.clone());
        state.label.host_started = Some((false, Instant::now()));
        drop(state);
        frame.load_url(Some(&url.as_str().into()));
        None
    }

    /// The tab's `Shutdown`, real or the reader's synthetic one: closes this browser only.
    fn close(&mut self, browser: &cef::Browser) {
        // Each held ask gets its default (a dialog's callback is answered), each queued challenge is cancelled, and
        // the channel is closed: a later challenge is cancelled by its sender.
        ask::page_closed(&self.h.asks, &self.h.signins);
        // Must call `close_browser` and wait for `LifeSpanHandler::on_before_close` before `cef::shutdown()` -- CEF's
        // own documented contract. Calling `cef::shutdown()` immediately, with the browser/renderer still alive, risks
        // a crash or hang inside libcef itself. `force_close: true` since there's nothing here (no unsaved-changes
        // prompt) that would need a graceful, cancelable close.
        if let Some(host) = browser.host() {
            host.close_browser(true as _);
        }
        self.closing = true;
    }

    /// Acts on one message once the browser exists (before that `receive` holds them).
    pub(crate) fn handle(&mut self, msg: HostToView) {
        // Answered even with no browser: a `Print` always gets its one `Printed`.
        if let HostToView::Print { path, paper } = msg {
            return crate::print::start(self.browser.as_ref(), path, paper, &self.h.printed);
        }
        let Some(browser) = self.browser.clone() else { return };
        match msg {
            // Until the blocker is ready nothing loads: the newest start is kept for `blocked`.
            HostToView::Navigate { url, .. } if self.h.nav_state.borrow().holding.is_some() => {
                self.held_navigate = Some(url);
            }
            HostToView::Navigate { url, .. } => {
                ask::page_navigates(&self.h.asks, &self.h.signins);
                self.h.nav_state.borrow_mut().label.host_started = Some((false, Instant::now()));
                if let Some(frame) = browser.main_frame() {
                    frame.load_url(Some(&url.as_str().into()));
                }
            }
            HostToView::GoBack => {
                if browser.can_go_back() != 0 {
                    ask::page_navigates(&self.h.asks, &self.h.signins);
                    self.h.nav_state.borrow_mut().label.host_started = Some((true, Instant::now()));
                    browser.go_back();
                }
            }
            HostToView::GoForward => {
                if browser.can_go_forward() != 0 {
                    ask::page_navigates(&self.h.asks, &self.h.signins);
                    self.h.nav_state.borrow_mut().label.host_started = Some((true, Instant::now()));
                    browser.go_forward();
                }
            }
            HostToView::Reload => {
                ask::page_navigates(&self.h.asks, &self.h.signins);
                browser.reload();
            }
            HostToView::Resize { width: w, height: h, dpi_scale } => {
                let (_, stored) = self.size.get();
                // A scale that is not a positive number keeps the stored one (it divides the size).
                let scale = if dpi_scale.is_finite() && dpi_scale > 0.0 { dpi_scale } else { stored };
                self.size.set(((w, h), scale));
                self.gate.resized(w, h, scale);
                if cfg!(debug_assertions) {
                    eprintln!(
                        "input: resize to {w}x{h} at {scale}, the input gate waits for {:?}",
                        self.gate.waiting_for()
                    );
                }
                if let Some(host) = browser.host() {
                    // The scale first: `was_resized` asks `view_rect` and `screen_info` again, and CEF reads the new
                    // scale only after being told it changed.
                    if scale != stored {
                        host.notify_screen_info_changed();
                    }
                    host.was_resized();
                }
                // The sink resizes its store from the next painted frame's own dimensions: CEF may still
                // deliver one more frame at the old size after `was_resized()`.
            }
            HostToView::Input(event) => {
                if let (true, InputEvent::MouseDown { x, y, .. }) = (cfg!(debug_assertions), &event) {
                    eprintln!(
                        "input: a press at ({x}, {y}) arrived, the input gate waits for {:?}",
                        self.gate.waiting_for()
                    );
                }
                self.gate.push(event)
            }
            HostToView::SetZoom { factor } => {
                // CEF's own `zoom_level` is log-scale (Chromium's internal representation, each whole step ~20%
                // larger/smaller), not a linear multiplier like WebKit's/Servo's `factor` — convert so the same
                // `factor` value means the same visual result on every engine: `zoom_level = log_1.2(factor)`.
                if let Some(host) = browser.host() {
                    host.set_zoom_level(factor.max(0.01).ln() / 1.2_f64.ln());
                }
            }
            HostToView::SetVisible(v) => {
                // M5: a background tab stays alive but sends no frames (the sink holds the flag).
                self.sink.borrow_mut().set_visible(v);
                // A hidden browser stops painting; showing it repaints.
                if let Some(host) = browser.host() {
                    host.was_hidden(!v as _);
                }
            }
            HostToView::GetState => {
                for m in self.h.nav_state.borrow_mut().answer_get_state() {
                    let _ = self.control.send(&m);
                }
            }
            HostToView::Seed(json) => {
                self.apply_seed(&json, true);
            }
            HostToView::Pull { last, deep } => self.begin_pull(last, deep),
            HostToView::QueryPageState { leave_guard } => {
                if let Some(frame) = browser.main_frame() {
                    if let Some(mut message) = process_message_create(Some(&CHECK_PAGE_STATE.into())) {
                        if let Some(args) = message.argument_list() {
                            args.set_bool(0, leave_guard as i32);
                        }
                        frame.send_process_message(ProcessId::RENDERER, Some(&mut message));
                    }
                }
            }
            HostToView::QueryPageText => {
                if let Some(frame) = browser.main_frame() {
                    if let Some(mut message) = process_message_create(Some(&CHECK_PAGE_TEXT.into())) {
                        frame.send_process_message(ProcessId::RENDERER, Some(&mut message));
                    }
                }
            }
            HostToView::Answer { id, answer } => ask::answer(&self.h.asks, id, answer),
            // Answered above, before the browser check.
            HostToView::Print { .. } => {}
            HostToView::Revoke { origin, kinds } => {
                if let Some(host) = browser.host() {
                    crate::media_grant::revoke(&host, &origin, &kinds);
                }
            }
            HostToView::ForegroundToApp => {}
            HostToView::RestoreScroll { x, y } => {
                if let Some(frame) = browser.main_frame() {
                    frame.execute_java_script(
                        Some(&manifold_view_protocol::restore_scroll_script(x, y).as_str().into()),
                        None,
                        0,
                    );
                }
            }
            HostToView::FindStart { text, match_case } => {
                if let Some(host) = browser.host() {
                    host.find(Some(&text.as_str().into()), true as _, match_case as _, false as _);
                }
                self.find_term = Some((text, match_case));
            }
            HostToView::FindNext => {
                if let (Some(host), Some((text, match_case))) = (browser.host(), &self.find_term) {
                    host.find(Some(&text.as_str().into()), true as _, *match_case as _, true as _);
                }
            }
            HostToView::FindPrevious => {
                if let (Some(host), Some((text, match_case))) = (browser.host(), &self.find_term) {
                    host.find(Some(&text.as_str().into()), false as _, *match_case as _, true as _);
                }
            }
            HostToView::FindStop => {
                self.find_term = None;
                if let Some(host) = browser.host() {
                    host.stop_finding(true as _);
                }
            }
            HostToView::OpenDevTools => {
                // All `None`: a default (real, windowed, OS-visible) `WindowInfo` rather than inheriting this
                // browser's own `windowless_rendering_enabled` client/settings -- DevTools is meant to be an actual
                // on-screen window, not something this project's off-screen capture pipeline should try to composite.
                if let Some(host) = browser.host() {
                    host.show_dev_tools(None, None, None, None);
                }
            }
            // A real native mute would still mean the full `AudioHandler`
            // `manifold_view_protocol::HostToView::SetMuted`'s own doc comment
            // rules out -- but muting is a *write*, unlike the audio-
            // playing indicator's read, so it doesn't need a value back
            // at all: `Frame::execute_java_script` (fire-and-forget,
            // already available on every engine) just sets `.muted` on
            // every `<video>`/`<audio>` element directly. Same
            // media-element-only approximation the audio-playing check
            // below uses -- misses audio from the Web Audio API alone
            // with no element behind it, but covers the common case
            // (YouTube, most players) a `<video>`/`<audio>` tag actually
            // backs.
            HostToView::SetMuted { muted } => {
                // Recorded so `nav_handler`'s `on_loading_state_change` can re-apply it on every future navigation --
                // this JS write only ever affects elements that already exist right now, unlike WebView2/WebKit's real
                // view-level mute property.
                self.h.muted.set(muted);
                if let Some(frame) = browser.main_frame() {
                    let code =
                        format!("document.querySelectorAll('video,audio').forEach(function(el){{el.muted={muted};}});");
                    frame.execute_java_script(Some(&code.as_str().into()), None, 0);
                }
            }
            HostToView::SetSettings(settings) => manifold_view_protocol::host_env::apply(&settings),
            // On a tab's connection nothing sends it: it is the control link's.
            HostToView::OpenBrowser { .. } => {}
            HostToView::Shutdown => self.close(&browser),
        }
    }

    /// One turn of this browser, after the pump: the seed wait and its creation, then the gate, the pull, and what the
    /// handlers collected since the last turn, sent to the tab. `control`: the process's seed wait.
    pub(crate) fn tick(&mut self, now: Instant, control: &ControlSeed) -> Tick {
        match self.wait.poll(now, control) {
            Some(Ready::Create { replay }) => self.create(replay),
            Some(Ready::Closed) => self.gone = true,
            None => {}
        }
        if let Some((last, deep)) = self.wait.take_pull() {
            self.begin_pull(last, deep);
        }
        let may_hold = self.may_hold_cookies || control.may_hold_cookies();
        self.send_pull(may_hold, now);
        self.send_printed();
        let Some(browser) = self.browser.clone() else {
            // Waiting: until the seed gives up, looking again soon while its calls complete (inside the pump, which
            // does not wake the loop by itself); a gone browser needs no turn.
            let next = if self.pull.is_some() {
                now + SEED_POLL_INTERVAL
            } else if self.wait.is_over() {
                now + AUDIO_PLAYING_POLL_INTERVAL
            } else if self.wait.has_seed() {
                self.wait.deadline().min(now + SEED_POLL_INTERVAL)
            } else {
                self.wait.deadline()
            };
            return Tick { next };
        };

        if !self.closing {
            if let Some(next) = self.blocked(&browser, now) {
                return Tick { next };
            }
        }
        // A paint arrives inside the pump, so it is counted before this turn's `Resize`s, which a paint of the old size
        // must not open.
        if let Some(size) = self.painted.take() {
            let waiting = self.gate.waiting_for();
            self.gate.painted(size);
            // Debug builds name each paint a closed gate sees (`input_gate.rs`: a paint CEF never sent held input).
            if let (true, Some(target)) = (cfg!(debug_assertions), waiting) {
                eprintln!("input: a paint at {size:?} while the gate waits for {target:?}");
            }
        }
        // A closed gate asks for the paint it waits for: CEF does not always send one after `was_resized()`.
        if self.gate.ask(now) {
            if let Some(host) = browser.host() {
                host.invalidate(PaintElementType::VIEW);
            }
        }
        // The one send site for input: held until the browser has painted at the current size (`InputGate`).
        for event in self.gate.drain() {
            if matches!(event, InputEvent::MouseDown { .. } | InputEvent::KeyDown { .. }) {
                self.h.nav_state.borrow_mut().label.last_input = Some(Instant::now());
            }
            // Debug builds name each press the host hands CEF, so a press a page never saw shows whether it got here
            // (`input_gate.rs`).
            if let (true, InputEvent::MouseDown { x, y, .. }) = (cfg!(debug_assertions), &event) {
                eprintln!("input: a press at ({x}, {y}) sent to CEF");
            }
            input::send_input(&browser, event, &mut self.wheel, self.size.get().1);
        }
        ask::raise_signins(&self.h.asks, &self.h.signins);
        self.reports(&browser, now);
        // A pull's own deadlines (its storage read, an empty store's give-up, the hard limit) are wakes of their own:
        // the loop must look again by then, or the answer waits for the audio poll.
        // So are a closed input gate's next ask for a paint.
        let audio = self.last_audio_poll + AUDIO_PLAYING_POLL_INTERVAL;
        let next = [self.pull_wake(now), self.gate.next_ask()].into_iter().flatten().fold(audio, Instant::min);
        Tick { next }
    }

    /// The next instant the running pull changes state by time alone.
    fn pull_wake(&self, now: Instant) -> Option<Instant> {
        self.pull.as_ref().and_then(|(_, pull)| pull.wake(now))
    }

    /// Starts a pull: the cookie read, and the top frame's storage read through DevTools (`send_storage_read`, its
    /// message ids numbered by the pull and step so a late result cannot answer a later pull). A newer pull replaces an
    /// older one.
    fn begin_pull(&mut self, last: bool, deep: bool) {
        self.pull_seq = self.pull_seq.wrapping_add(1);
        let seq = self.pull_seq;
        let asked = self.browser.as_ref().is_some_and(|browser| {
            browser.host().is_some_and(|host| jar_cookies::send_storage_read(&host, seq, deep, &self.h.storage))
        });
        self.pull =
            Some((last, jar_cookies::start_pull(asked.then(|| (self.h.storage.clone(), seq)), read_wait(deep))));
    }

    /// Sends the answers to `Print` (`print.rs`), also those of a tab with no browser.
    fn send_printed(&mut self) {
        // The borrow ends before the sends, as a send blocks.
        let printed = std::mem::take(&mut *self.h.printed.borrow_mut());
        for m in printed {
            let _ = self.control.send(&m);
        }
    }

    /// Starts nothing: answers the running pull once it has an answer.
    fn send_pull(&mut self, may_hold_cookies: bool, now: Instant) {
        let polled = self.pull.as_ref().map(|(last, p)| (*last, p.poll(may_hold_cookies, now), p.took(now), p));
        match polled.map(|(last, state, took, p)| (last, state, took, p.why_no_storage())) {
            Some((last, jar_cookies::PullState::Answer(answer), took, why)) => {
                let storage =
                    answer.storage.as_ref().map(|(origin, bytes)| (origin.as_str(), *bytes)).ok_or(why.as_str());
                eprintln!("{}", manifold_view_protocol::pull_log_line(answer.cookies, answer.gave_up, storage, took));
                self.may_hold_cookies |= answer.cookies > 0;
                let _ = self.control.send(&ViewToHost::Pulled { last, json: answer.json });
                self.pull = None;
            }
            Some((_, jar_cookies::PullState::Silent, ..)) => {
                eprintln!("jar: no complete cookie read; not answering");
                self.pull = None;
            }
            Some((_, jar_cookies::PullState::Pending, ..)) | None => {}
        }
    }

    /// Sends the tab what its handlers collected.
    fn reports(&mut self, browser: &cef::Browser, now: Instant) {
        let control = &mut self.control;
        let h = &self.h;
        if let Some(m) = h.nav_state.borrow_mut().take_message() {
            let _ = control.send(&m);
        }
        if let Some(cursor) = h.cursor.take() {
            let _ = control.send(&ViewToHost::Cursor { cursor });
        }
        for (url, user_gesture) in h.pending_open_tab.borrow_mut().drain(..) {
            // An outside link opens no tab: it is raised as the launch ask a link in the page is (`None` over the cap,
            // which is dropped). The popup was cancelled in `on_before_popup`, so the engine has started nothing.
            if outside_scheme(&url).is_some() {
                let origin = h.nav_state.borrow().url.clone();
                if let Some(ask) = Ask::launch(&url, &origin) {
                    h.asks.borrow_mut().ask(CefAsk::Launch, ask);
                }
                continue;
            }
            let _ = control.send(&ViewToHost::OpenTabRequested { url, user_gesture });
        }
        if let Some((count, active_index)) = h.find_result.borrow_mut().take() {
            let _ = control.send(&ViewToHost::FindResult { count, active_index });
        }
        if let Some((x, y, href)) = h.context_menu_link.borrow_mut().take() {
            let scale = self.size.get().1;
            let _ =
                control.send(&ViewToHost::ContextMenuLink { x: to_surface(x, scale), y: to_surface(y, scale), href });
        }
        if let Some(body) = h.json_body.borrow_mut().take() {
            let _ = control.send(&ViewToHost::JsonBody { body });
        }
        if let Some(content_type) = h.redirect_content_type.borrow_mut().take() {
            let _ = control.send(&ViewToHost::RedirectableContent { content_type });
        }
        // A queue, so a sleep's reply and a close's in one tick both go, in order.
        while let Some(text) = h.page_state.borrow_mut().pop_front() {
            if let Some(state) = manifold_view_protocol::PageState::parse(&text) {
                let _ = control.send(&ViewToHost::PageState(state));
            }
        }
        // The table's borrow ends before the sends: a send blocks, and a CEF callback may come back to the table.
        let queued = h.asks.borrow_mut().outbox();
        for m in queued {
            let _ = control.send(&m);
        }
        if let Some(raw) = h.page_text.borrow_mut().take() {
            if let Some(text) = manifold_view_protocol::page_text_reply(Some(&raw)) {
                let _ = control.send(&ViewToHost::PageText { text });
            }
        }
        // See `AUDIO_PLAYING_POLL_INTERVAL`'s own doc comment for why this is a poll, not a real event -- fires whether
        // the tab is shown or not (background-tab audio still needs an accurate indicator, same as every other
        // engine's own passive native read).
        if now.saturating_duration_since(self.last_audio_poll) >= AUDIO_PLAYING_POLL_INTERVAL {
            self.last_audio_poll = now;
            if let Some(frame) = browser.main_frame() {
                if let Some(mut message) = process_message_create(Some(&CHECK_AUDIO_PLAYING.into())) {
                    frame.send_process_message(ProcessId::RENDERER, Some(&mut message));
                }
            }
        }
        // Only sent on an actual change, matching `ViewToHost::AudioPlayingChanged`'s own documented contract --
        // `audio_playing` itself is overwritten on every reply regardless (see `SharedAudioPlaying`'s own doc comment),
        // so the dedupe has to happen here, not there.
        if let Some(playing) = *h.audio_playing.borrow() {
            if playing != self.last_reported_audio_playing {
                self.last_reported_audio_playing = playing;
                let _ = control.send(&ViewToHost::AudioPlayingChanged { playing });
            }
        }
        // Only sent on a change, as the audio state is.
        let capture = h.capture.get();
        if capture != self.last_reported_capture {
            self.last_reported_capture = capture;
            let _ = control.send(&ViewToHost::Capture { video: capture.0, audio: capture.1 });
        }
        h.download_path.borrow_mut().check_stalls(Instant::now());
        let download_msgs = std::mem::take(&mut h.download_path.borrow_mut().queue);
        for msg in manifold_view_protocol::downloads::coalesce_progress(download_msgs) {
            let _ = control.send(&msg);
        }
        // Taken in its own statement so the `RefMut` is released before the send, and before the next CEF pump (whose
        // `on_paint` borrows the sink again).
        let frame = self.sink.borrow_mut().take();
        if let Some(msg) = frame {
            let _ = control.send(&msg);
        }
    }
}

#[cfg(test)]
mod tests;
