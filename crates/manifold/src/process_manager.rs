//! Engine kinds and the view-host child process behind a tab: spawn, connect, read and reap. Its child modules hold
//! the kill-on-exit job (`job`), profile and cache folders (`profiles`), engine availability (`availability`), the
//! WSL-hosted WebKit spawn (`webkit`), the connect and reader thread of a local host (`connect`) and the control
//! channel (`view_io`).

use crate::caps::{Tag, TagSet};
use crate::store::model::NodeId;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use crate::view_install::download::verify_installed_host;
use crate::view_install::embedded_host;
use crate::view_install::state::{host_state, runtime_state, OnDisk, RuntimeOnDisk};
use crate::view_install::{downloads, has_runtime, host_components, plan_for, Plan, ViewStatus};
use manifold_hosts::{Host, Os, CEF};
use manifold_view_protocol::host_env;
use manifold_view_protocol::transport::{self, LocalTransport};
use manifold_view_protocol::{HostSettings, HostToView, PageCursor, ViewToHost};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewKind {
    Servo,
    Cef,
    /// WebKit, via WebKitGTK — hosted inside WSL2 (no native Windows
    /// embedding story for WebKit exists; see project plan/memory).
    Webkit,
    /// Microsoft Edge WebView2 — native Windows API, same-machine process
    /// like Servo/Cef (no WSL2 relay needed).
    Webview2,
}

/// What each engine is: the one place everything that differs between engines lives -- name (its host's id), store
/// code, host, label, pixel order, jar use, how its host reaches manifold, and how the picker shows it. The host's own
/// layout (its exe, the OS it is built for, its dev folder, how it is delivered, its runtime) is its row in the host
/// table (`manifold_hosts`), which `build.rs` and the gate read too.
/// `desc` is an exhaustive `match`, so a new `ViewKind` fails to compile until it has a row here.
pub(crate) struct ViewDesc {
    /// The store's `view_kind` field code: `store::model::VIEW_KINDS[code - 1]` is `host.id`.
    pub(crate) code: u64,
    /// The host's row: its `id` is the string `settings.json`, session exports and the `view_kind` store field hold,
    /// and its `os` the OS it is built for (`runtime::HostRuntime::between` says where that runs).
    pub(crate) host: &'static Host,
    pub(crate) label: &'static str,
    /// What the host is and can do (`Tag`: its rendering-engine family, frame format, jar, DevTools and find). A live
    /// tab inherits them (`App::card_kind`).
    pub(crate) tags: TagSet,
    /// How the host reaches manifold.
    pub(crate) link: runtime::HostLink,
    /// The process has a control link besides each tab's own connection: one process-level pipe pair, named by the
    /// spawn's `ENV_SOCKET_ID`, on which the app sends `OpenBrowser` per tab and the process `Shutdown`, and each
    /// browser dials its own pair (`HostSpawn::socket_id`). True for CEF only.
    pub(crate) control_link: bool,
    /// May be a fresh profile's starting engine (`platform_default_view_kind`): not an opt-in download, nor one
    /// that needs setup first.
    pub(crate) starting_default: bool,
    /// System libraries the host needs that this machine lacks, so the download dialog can warn before a host that
    /// cannot start. Empty when none are needed, all are present, or that cannot be read.
    pub(crate) missing_system_libs: fn() -> Vec<&'static str>,
    /// What the engine's download does not include, appended to the download dialog's detail (empty: nothing).
    pub(crate) download_note: &'static str,
    /// The folder under the site-data root that holds this engine's persistent profiles (`site_data::profile_dir`);
    /// `None`: its hosts keep no profile between runs.
    pub(crate) profile_folder: Option<&'static str>,
    /// Chooses the exe to run and takes what the spawn needs (cache folder, profile slot, env), before `spawn_tab`
    /// starts a `Local` host.
    pub(crate) prepare: fn(&mut HostSpawn) -> Result<Prepared, SpawnError>,
    /// A color per engine (loosely nodding to each project's own branding), the small identifying dot wherever a
    /// tab's engine matters at a glance. Separate from `ACCENT` ("focused"), a different axis of meaning.
    pub(crate) color: egui::Color32,
    /// Where the engine stands *in this app* (not a verdict on the upstream project).
    pub(crate) tier: crate::view_info::ViewTier,
    /// Short, specific claims only; each `cons` entry is the tradeoff the pros don't mention. Specific to how this
    /// app integrates the engine today, not a permanent verdict.
    pub(crate) pros: &'static [&'static str],
    pub(crate) cons: &'static [&'static str],
    /// Position in the engine picker, lowest first: best-supported first, so a first-time chooser sees the safe
    /// defaults before the tradeoffs.
    pub(crate) picker_rank: u8,
}

impl ViewKind {
    /// Whether this host has `tag` (a capability or its engine family).
    pub(crate) fn has(self, tag: Tag) -> bool {
        self.desc().tags.has(tag)
    }

    pub(crate) const ALL: [ViewKind; 4] = [ViewKind::Servo, ViewKind::Cef, ViewKind::Webkit, ViewKind::Webview2];

    /// `ALL` in picker order (`ViewDesc::picker_rank`).
    pub(crate) fn picker_order() -> [ViewKind; 4] {
        let mut kinds = Self::ALL;
        kinds.sort_by_key(|kind| kind.desc().picker_rank);
        kinds
    }

    pub(crate) fn desc(self) -> ViewDesc {
        match self {
            ViewKind::Servo => ViewDesc {
                code: 1,
                host: &manifold_hosts::SERVO,
                label: "Servo",
                tags: TagSet::of(&[Tag::Servo]),
                link: HostLink::PipesShm,
                control_link: false,
                starting_default: true,
                missing_system_libs: crate::view_install::state::missing_vc_runtime,
                download_note: "",
                profile_folder: None,
                prepare: prepare_plain,
                color: egui::Color32::from_rgb(255, 138, 80),
                tier: crate::view_info::ViewTier::Experimental,
                pros: &[
                    "Modern, from-scratch Rust engine -- same language as this app itself",
                    "No legacy multi-decade codebase to work around, unlike the other three",
                ],
                cons: &[
                    "Runs via software (CPU) rendering only in this app today -- slower than the other three",
                    "Younger engine -- some sites may render incorrectly or not at all yet",
                ],
                picker_rank: 2,
            },
            ViewKind::Cef => ViewDesc {
                code: 2,
                host: &manifold_hosts::CEF,
                label: "Blink (CEF)",
                tags: TagSet::of(&[Tag::Blink, Tag::Bgra, Tag::Jars, Tag::DevTools, Tag::Find, Tag::Print]),
                link: HostLink::PipesShm,
                control_link: true,
                starting_default: false,
                missing_system_libs: crate::view_install::state::missing_cef_libs,
                download_note: "",
                profile_folder: Some("cef"),
                prepare: prepare_cef,
                color: egui::Color32::from_rgb(66, 133, 244),
                tier: crate::view_info::ViewTier::Recommended,
                pros: &[
                    "Full Chromium/Blink compatibility -- broadest real-world site support of the four",
                    "Mature, widely embedded elsewhere -- not this app's own experiment",
                ],
                cons: &["Heaviest process footprint of the four"],
                picker_rank: 0,
            },
            ViewKind::Webkit => ViewDesc {
                code: 3,
                // A Linux program (`WEBKIT.os`): native on Linux, through WSL on Windows (pinned under linux-x64;
                // README "Engines by OS").
                host: &manifold_hosts::WEBKIT,
                label: "WebKit",
                tags: TagSet::of(&[Tag::WebKit, Tag::Find]),
                // TCP because nothing else crosses the WSL boundary.
                link: HostLink::Tcp,
                control_link: false,
                starting_default: false,
                missing_system_libs: Vec::new,
                download_note: "
Not included: WebKit runs inside WSL, which needs a distro named Ubuntu with xvfb-run and the WebKitGTK libraries installed.",
                profile_folder: None,
                prepare: prepare_plain,
                color: egui::Color32::from_rgb(26, 188, 156),
                tier: crate::view_info::ViewTier::Limited,
                pros: &[
                    "A third rendering engine -- real engine diversity for cross-engine testing",
                    "Catches Safari/WebKit-specific site behavior the other three can't show you",
                ],
                cons: &[
                    "No native Windows WebKit exists -- runs inside a WSL2 Ubuntu VM, relayed over TCP \
                     (no shared memory, higher latency)",
                    "Slowest to start (a cold WSL2 boot can take up to 45s); needs WSL2 + Ubuntu + several Linux \
                     packages preinstalled",
                ],
                picker_rank: 3,
            },
            ViewKind::Webview2 => ViewDesc {
                code: 4,
                host: &manifold_hosts::WEBVIEW2,
                label: "WebView2",
                tags: TagSet::of(&[Tag::Blink, Tag::Bgra, Tag::Jars, Tag::DevTools, Tag::Find, Tag::Print]),
                link: HostLink::PipesShm,
                control_link: false,
                starting_default: true,
                missing_system_libs: Vec::new,
                download_note: "",
                profile_folder: Some("webview2"),
                prepare: prepare_webview2,
                // Windows/Edge blue -- distinct enough from CEF's Chromium blue to tell the two apart at a glance
                // despite both being Blink under the hood.
                color: egui::Color32::from_rgb(0, 120, 212),
                tier: crate::view_info::ViewTier::Recommended,
                pros: &[
                    "Uses the OS's own Edge runtime -- no separate browser binary for this app to ship or update",
                ],
                cons: &[
                    "Requires the WebView2 Runtime to be installed (usually already is, on Windows 10 1803+/11)",
                    "Tied to whatever Edge version is installed system-wide, not pinned by this app",
                ],
                picker_rank: 1,
            },
        }
    }

    /// Case-insensitive, so the headless `SPLIT` argument and the stored
    /// lowercase names share one parser.
    pub(crate) fn from_name(name: &str) -> Option<ViewKind> {
        Self::ALL.into_iter().find(|k| k.desc().host.id.eq_ignore_ascii_case(name))
    }

    pub(crate) fn from_code(code: u64) -> Option<ViewKind> {
        Self::ALL.into_iter().find(|k| k.desc().code == code)
    }
}

/// `ViewKind` itself has no reason to derive serde (it's an internal
/// process-management type) — a small manual string mapping instead, written
/// by the two independent persistence formats that each need to store one
/// (`settings.rs`'s default-starting-engine, `session.rs`'s per-tab engine).
/// Serialize only: each format reads it back its own way (settings, leniently).
pub(crate) mod view_kind_serde {
    use super::ViewKind;
    use serde::{Serialize, Serializer};

    pub fn serialize<S: Serializer>(kind: &ViewKind, s: S) -> Result<S::Ok, S::Error> {
        kind.desc().host.id.serialize(s)
    }
}

/// A running view-host child process plus the control channel
/// manifold talks to it on. `manifold` is the process manager: it
/// owns spawning, tearing down, and (from M2 on) swapping the engine
/// backing a tab.
pub struct ViewTab {
    pub kind: ViewKind,
    /// The id naming this host's control pipes and frame files: fresh per spawn (`fresh_socket_id`), so a respawn of
    /// the same tab never meets its predecessor's pipe or frame file; WebKit's TCP host uses the tab id (it has
    /// neither). manifold's own bookkeeping (the `TabNode` map, UI) keys off the tab id, never this; only low-level
    /// socket/shared-memory lookups (e.g. `SharedFrameBuffer`) need it.
    pub socket_id: String,
    /// Sends to the view-host off the UI thread (`view_io::Writer`), over its local pipe or, for the WSL2-hosted
    /// WebKit, its TCP connection (frames then travel inline in `FrameReady`).
    writer: view_io::Writer,
    pub events_rx: mpsc::Receiver<ViewToHost>,
    /// The newest frame its reader saw (`view_io::FrameSlot`), taken by `take_frame`.
    frame: view_io::FrameSlot,
    /// The mapping of the engine's current frame file (`view_io::FrameMap`), used by `frame_pixels`.
    frame_map: view_io::FrameMap,
    /// The process behind this tab; `None` only for a test fake (`end` then only shuts the writer). The reaper takes
    /// it (`Ending`) and releases it, which ends the process once no tab holds it.
    host: Option<HostRef>,
    /// The visibility last sent (`set_visible`); `true` at first, as every host starts.
    shown: bool,
    /// The size and scale last sent (`App::sync_pane_sizes`); none to a new host.
    pub(crate) sent_size: Option<(u32, u32, f64)>,
    /// The size of the newest frame the app drew for this tab (`App::upload_frames`): how much of the page is painted.
    pub(crate) painted: Option<(u32, u32)>,
    /// Whether the loaded page's frames have settled into the one its card keeps (`App::tab_visible`).
    pub(crate) first_frame: FirstFrame,
    /// The settings this host was last given (at spawn, then `set_settings`).
    settings: HostSettings,
    /// The cursor the page last reported (`ViewToHost::Cursor`); `Default` until it does.
    pub(crate) cursor: PageCursor,
    /// The point (in its pane) of the last move sent to this tab; `None` once something may have changed what lies
    /// under the pointer (`App::sync_page_pointer`).
    pub(crate) hover: Option<(f64, f64)>,
    /// See `Reenter`.
    pub(crate) reenter: Reenter,
    /// The engine's open asks (`asks`), in arrival order; the front one is shown.
    pub(crate) asks: std::collections::VecDeque<PendingAsk>,
    /// The host window's `HWND`, once it has sent `ViewToHost::Window` (`App::tab_of_hwnd`).
    pub(crate) hwnd: Option<u64>,
    /// The jar this host was spawned with and what its engine is believed to hold (`jar::HostJar`): set when it
    /// lands (`App::seed_landed_host`) for a tab that has a jar, else `None`. Its pulls merge through it.
    pub(crate) jar: Option<crate::jar::HostJar>,
    /// The persistent profile this host holds (`site_data::ProfileLease`), ending with it; `None` for a throwaway one.
    pub(crate) lease: Option<site_data::ProfileLease>,
    /// The page print in flight on this host (`App::print_tab`); it ends with the host.
    pub(crate) printing: Option<crate::print::Printing>,
    /// Set by `end` (`reaper`), so a second call and the drop after it do nothing.
    ended: bool,
}

impl ViewTab {
    /// Whether `end` has run: the host is gone or going, though the tab's card may still show it (a quit).
    pub(crate) fn has_ended(&self) -> bool {
        self.ended
    }

    /// Queues `msg` for the engine and returns at once; true when it was queued or merged. A run of pointer moves,
    /// resizes or wheel steps the engine has not read yet merges into one (`view_io::coalesce`). Dropped when the
    /// engine has stopped reading and its queue is full (the tab then reads as unresponsive), and after `Shutdown`.
    pub fn send(&self, msg: &HostToView) -> bool {
        self.writer.send(msg)
    }

    /// Whether the app last sent this host `SetVisible(true)`: a new host starts shown, and `sync_tab_visibility`
    /// corrects it each frame.
    pub(crate) fn shown(&self) -> bool {
        self.shown
    }

    /// Tells the host whether to capture and send frames (`HostToView::SetVisible`), if that changed; only
    /// `App::sync_tab_visibility` decides it.
    pub fn set_visible(&mut self, visible: bool) {
        if self.shown != visible {
            self.shown = visible;
            if !visible {
                self.clear_hover();
            }
            self.send(&HostToView::SetVisible(visible));
        }
    }

    /// Tells the host the app's settings (`HostToView::SetSettings`), if they differ from what it was last given; only
    /// `App::sync_host_settings` decides them.
    pub fn set_settings(&mut self, settings: &HostSettings) {
        if self.settings != *settings {
            self.settings = settings.clone();
            self.send(&HostToView::SetSettings(settings.clone()));
        }
    }

    /// The newest frame since the last call, if any.
    pub(crate) fn take_frame(&self) -> Option<view_io::Frame> {
        self.frame.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
    }

    /// The pixels of the engine's frame file of `generation` (`view_io::FrameMap::pixels`).
    pub(crate) fn frame_pixels(&mut self, generation: u32, width: u32, height: u32) -> std::io::Result<&[u8]> {
        self.frame_map.pixels(&self.socket_id, generation, width, height)
    }

    /// The engine has stopped reading: a send was refused while a write had been blocked for
    /// `view_io::REFUSED_BLOCKED_AFTER`, or one write has been stuck for `view_io::UNRESPONSIVE_AFTER` (the card
    /// badge and the menu's Restart and End rows).
    pub(crate) fn is_unresponsive(&self, now: std::time::Instant) -> bool {
        self.writer.is_unresponsive(now)
    }

    /// `is_unresponsive`, true once per stall (the toast).
    pub(crate) fn take_newly_unresponsive(&self, now: std::time::Instant) -> bool {
        self.writer.take_newly_unresponsive(now)
    }

    /// Makes a fake tab unresponsive: fills its queue (its peer must never be read).
    #[cfg(test)]
    pub(crate) fn wedge(&self) {
        self.writer.wedge();
    }

    /// A live tab for unit tests: no process, its control channel a loopback TCP connection. The returned peer
    /// reads what the app sends it (`HostToView`), timing out after 200 ms when nothing more comes; the sender
    /// feeds the tab's events as its reader would.
    #[cfg(test)]
    pub(crate) fn fake_fed(kind: ViewKind) -> (ViewTab, FakePeer, mpsc::Sender<ViewToHost>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback");
        let host = std::net::TcpStream::connect(listener.local_addr().expect("local addr")).expect("connect");
        let (peer, _) = listener.accept().expect("accept");
        peer.set_read_timeout(Some(Duration::from_millis(200))).expect("read timeout");
        let (feed, events_rx) = mpsc::channel();
        let tab = ViewTab {
            kind,
            socket_id: String::new(),
            writer: view_io::Writer::spawn(transport::RemoteTransport::new(host), "engine writer (fake)"),
            events_rx,
            frame: view_io::FrameSlot::default(),
            frame_map: view_io::FrameMap::default(),
            host: None,
            shown: true,
            sent_size: None,
            painted: None,
            first_frame: FirstFrame::Waiting,
            settings: HostSettings::default(),
            cursor: PageCursor::default(),
            hover: None,
            reenter: Reenter::Idle,
            asks: Default::default(),
            hwnd: None,
            jar: None,
            lease: None,
            printing: None,
            ended: false,
        };
        let writer = tab.writer.clone();
        (tab, FakePeer { channel: manifold_view_protocol::MessageChannel::new(peer), writer }, feed)
    }

    /// `fake_fed` without the feed: its events channel is closed and empty.
    #[cfg(test)]
    pub(crate) fn fake(kind: ViewKind) -> (ViewTab, FakePeer) {
        let (tab, peer, _) = Self::fake_fed(kind);
        (tab, peer)
    }
}

/// The engine end of a `fake_fed` tab: its channel, plus the tab's writer to know when everything sent has arrived.
#[cfg(test)]
pub(crate) struct FakePeer {
    channel: manifold_view_protocol::MessageChannel<std::net::TcpStream>,
    writer: view_io::Writer,
}

#[cfg(test)]
impl FakePeer {
    /// Everything the app has sent so far: waits for the writer thread to get it all out (under load it can lag
    /// further behind than the channel's 200 ms read timeout), then reads until nothing more comes.
    pub(crate) fn sent(&mut self) -> Vec<manifold_view_protocol::HostToView> {
        assert!(self.writer.wait_idle(Duration::from_secs(10)), "the writer never went idle");
        std::iter::from_fn(|| self.channel.recv().ok()).collect()
    }
}

#[cfg(test)]
impl std::ops::Deref for FakePeer {
    type Target = manifold_view_protocol::MessageChannel<std::net::TcpStream>;
    fn deref(&self) -> &Self::Target {
        &self.channel
    }
}

#[cfg(test)]
impl std::ops::DerefMut for FakePeer {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.channel
    }
}

/// Why `spawn_tab` failed.
#[derive(Debug)]
pub enum SpawnError {
    /// The engine's runtime isn't on disk; nothing was launched.
    ViewMissing(ViewKind),
    /// The engine's runtime is out of date (Update needed); nothing was launched.
    ViewOutdated(ViewKind),
    /// The engine's state is Unavailable (the reason is the state's), so nothing was launched.
    ViewUnavailable(ViewKind, String),
    Io(std::io::Error),
}

impl std::fmt::Display for SpawnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SpawnError::ViewMissing(kind) => {
                write!(f, "{} is not installed", crate::view_info::view_label(*kind))
            }
            SpawnError::ViewOutdated(kind) => {
                write!(f, "{} needs an update", crate::view_info::view_label(*kind))
            }
            SpawnError::ViewUnavailable(kind, reason) => {
                f.write_str(&crate::view_info::PickOutcome::unavailable_toast(*kind, reason))
            }
            SpawnError::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for SpawnError {}

impl From<std::io::Error> for SpawnError {
    fn from(e: std::io::Error) -> Self {
        SpawnError::Io(e)
    }
}

/// Where the host runs from when a custom CEF directory is in use: a copy of the host exe inside it.
///
/// Windows resolves the host's implicit `libcef.dll` from the exe's own directory before `PATH`, so the
/// only way to make the host load the custom runtime is for the host to live there. (A PATH entry would
/// lose to any `libcef.dll` beside the original host, and a clean machine has no host beside a bring-your-own
/// runtime at all.)
fn custom_host_path(custom_dir: &Path, host_exe: &Path) -> PathBuf {
    custom_dir.join(host_exe.file_name().unwrap_or_default())
}

/// Spawns run on their own threads, so two can reach `ensure_host_copy` at once; one copy at a time.
static HOST_COPY: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Makes `custom_host_path` hold the current host exe: copied when missing, replaced when the source's
/// size or modification time differs, left alone otherwise. Returns the path to launch.
///
/// The copy goes to a uniquely named file in the same directory and is renamed into place, under a
/// process-wide lock, so a launching host never sees a half-written exe and concurrent spawns copy once.
/// A destination that already matches is current even when a running host has it locked.
fn ensure_host_copy(custom_dir: &Path, host_exe: &Path) -> std::io::Result<PathBuf> {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let _guard = HOST_COPY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let source = std::fs::metadata(host_exe).map_err(|e| {
        std::io::Error::new(e.kind(), format!("the CEF host {} was not found: {e}", host_exe.display()))
    })?;
    let dest = custom_host_path(custom_dir, host_exe);
    let same = std::fs::metadata(&dest)
        .map(|m| m.len() == source.len() && m.modified().ok() == source.modified().ok())
        .unwrap_or(false);
    if !same {
        let wrap = |e: std::io::Error| {
            std::io::Error::new(e.kind(), format!("could not copy the CEF host into {}: {e}", custom_dir.display()))
        };
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let temp = custom_dir.join(format!(
            "{}.{}-{n}.tmp",
            dest.file_name().unwrap_or_default().to_string_lossy(),
            std::process::id()
        ));
        std::fs::copy(host_exe, &temp).map_err(wrap)?;
        // `fs::copy` carries no mtime on every platform; set it so the next launch can skip.
        if let Ok(modified) = source.modified() {
            if let Ok(file) = std::fs::OpenOptions::new().write(true).open(&temp) {
                let _ = file.set_modified(modified);
            }
        }
        if let Err(e) = std::fs::rename(&temp, &dest) {
            let _ = std::fs::remove_file(&temp);
            return Err(wrap(e));
        }
    }
    Ok(dest)
}

/// The CEF host exe to copy next to a runtime that has no host: beside `manifold.exe` in a packaged build, else the
/// `cef-runtime/` copy a dev build keeps, else the one `view_install::unpack::install_host` downloaded into
/// `engine-hosts/`.
fn shipped_cef_host() -> PathBuf {
    sibling_host(ViewKind::Cef)
        .or_else(|| view_hosts_dir().map(|dir| CEF.installed_in(Os::here(), &dir)).filter(|path| path.exists()))
        .unwrap_or_else(cef_sibling_exe)
}

/// The directory a CEF host copy must live in (see `custom_host_path`), or None to run the host as
/// `view_binary_path` finds it. A custom directory wins; a dev build's own `cef-runtime/` already holds
/// its host; otherwise the downloaded runtime, which holds libcef but never a host, so it gets a copy too.
fn host_home(custom: Option<&Path>, dev_runtime_has_host: bool, downloaded: Option<PathBuf>) -> Option<PathBuf> {
    match custom {
        Some(dir) => Some(dir.to_path_buf()),
        None if dev_runtime_has_host => None,
        None => downloaded,
    }
}

/// Refuses to launch an engine whose state (from disk alone) isn't Installed or Custom: by its reason when
/// Unavailable (no host and nothing pinned to download, or a host speaking another protocol), as needing an update
/// when Update needed, else as not installed.
fn check_spawnable(
    kind: ViewKind,
    plan: &Result<Plan, String>,
    on_disk: OnDisk,
    custom: Option<&Path>,
) -> Result<(), SpawnError> {
    match view_availability(kind, plan, on_disk, None, None, custom) {
        ViewStatus::Installed | ViewStatus::Custom(_) => Ok(()),
        ViewStatus::Unavailable(reason) => Err(SpawnError::ViewUnavailable(kind, reason)),
        ViewStatus::UpdateNeeded { .. } => Err(SpawnError::ViewOutdated(kind)),
        _ => Err(SpawnError::ViewMissing(kind)),
    }
}

/// The spawn refusal for an engine this OS cannot run, from the same `platform_unavailable_reason` the
/// engine lists show, so a spawn fails by name instead of a bare "file not found".
fn unsupported_on(os: Os, kind: ViewKind) -> Option<String> {
    platform_unavailable_reason(os, kind).map(|reason| crate::view_info::PickOutcome::unavailable_toast(kind, &reason))
}

fn per_tab_log_files(tab_id: NodeId) -> std::io::Result<(std::fs::File, std::fs::File)> {
    // Explicit per-tab log file rather than relying on inherited
    // stdout/stderr: when manifold itself is launched with its stdio
    // redirected (e.g. `manifold.exe > file` from bash), that redirection
    // does not reliably propagate to a grandchild process spawned from
    // inside it, so an inherited view-host produces no visible output at
    // all even though it runs fine.
    let mut stdout_file = open_capped_log(&per_tab_log_path(tab_id), MAX_TAB_LOG_BYTES)?;
    // Appended, not truncated: truncating would let a second manifold, or a respawn racing the old
    // host's last writes, wipe the log that explains a crash.
    use std::io::Write as _;
    let _ = writeln!(stdout_file, "{}", spawn_header(tab_id));
    let stderr_file = stdout_file.try_clone()?;
    Ok((stdout_file, stderr_file))
}

/// Opens `path` for appending, emptying it first if it is over `cap` bytes (a verbose engine respawned for weeks
/// would otherwise fill %TEMP%).
fn open_capped_log(path: &Path, cap: u64) -> std::io::Result<std::fs::File> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > cap) {
        let _ = std::fs::remove_file(path);
    }
    std::fs::OpenOptions::new().create(true).append(true).open(path)
}

fn per_tab_log_path(tab_id: NodeId) -> PathBuf {
    std::env::temp_dir().join(per_tab_log_name(tab_id, std::process::id()))
}

/// `manifold-<tab>-<manifold pid>.log`: two manifolds on one document spawn hosts for the same tab ids, and a shared
/// file would interleave their lines, so a failed spawn could quote the other's host. Respawns within one manifold
/// still append to its file.
fn per_tab_log_name(tab_id: NodeId, pid: u32) -> String {
    format!("manifold-{tab_id}-{pid}.log")
}

/// The settings a host that runs as `runtime` acts on: `dark`, and `folder` as that host sees it
/// (`HostRuntime::host_path`; `None` when it cannot see it, so its downloads are refused).
pub(crate) fn host_settings(runtime: HostRuntime, dark: bool, folder: Option<&Path>) -> HostSettings {
    HostSettings { dark, download_dir: folder.and_then(|folder| runtime.host_path(folder)) }
}

/// Same-machine (CEF/Servo) equivalent of `WEBKIT_CONNECT_TIMEOUT`, much
/// shorter since there's no cold-VM-boot equivalent to wait out here — a
/// same-machine child that hasn't connected within a few seconds of
/// spawning has failed (crashed, or a missing/mismatched binary), not
/// merely slow to start.
const LOCAL_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// One spawn request: the whole of what `spawn_tab` needs to start a host for a tab.
pub(crate) struct HostSpawn {
    pub kind: ViewKind,
    pub tab_id: NodeId,
    /// `fresh_socket_id`, made once per spawn before `prepare`, which reads it.
    pub socket_id: String,
    pub initial_url: String,
    pub custom_cef: Option<PathBuf>,
    pub settings: HostSettings,
    pub owner_hwnd: Option<u64>,
    pub wake: view_io::Wake,
    /// The persistent profile this host was seated on (`App::seat_for`); `None` for a throwaway one.
    pub profile: Option<site_data::PersistentProfile>,
    /// For a CEF spawn whose lease is `Join`: the jar's cookies as a merge `Seed` (`tabs::jar_pull::process_seed`),
    /// which a start sends on its process's control link before its first browser opens (D2). A joiner never sends it.
    pub process_seed: Option<String>,
}

/// Each spawn's counter in `fresh_socket_id`.
static SOCKET_ID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A socket id no other spawn of this process uses, `{tab_id}-{pid}-{n}`: a respawn never waits on its
/// predecessor's pipe, and a frame-file removal by the bare tab id never matches it (`remove_unused_frame_files`).
pub(crate) fn fresh_socket_id(tab_id: NodeId) -> String {
    let n = SOCKET_ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{tab_id}-{}-{n}", std::process::id())
}

/// Spawns a view host for `kind`, wires up its control channel(s), and
/// returns a handle the process manager (and the tab-swap logic) can drive.
///
/// `tab_id`/`initial_url` are passed via env vars, not argv, for
/// manifold-view-cef specifically — see that crate's main.rs for why (CEF
/// parses this process's own argv as its own command line). We do the same
/// for the other engines too, for one consistent spawn path.
///
/// `custom_cef` is a validated bring-your-own CEF directory: it satisfies the availability check, and the
/// host runs from a copy inside it so Windows loads that directory's `libcef.dll` (`ensure_host_copy`).
///
/// `settings` is what the host acts on from the start (`App::host_settings`).
///
/// `owner_hwnd` is the app window's handle (`None` headless): a WebView2 host creates its window owned by it
/// (`ENV_OWNER_HWND`); no other engine reads it.
///
/// `wake` is called by the tab's reader thread after each engine message (`event_loop::view_wake`).
pub(crate) fn spawn_tab(mut spawn: HostSpawn) -> Result<ViewTab, SpawnError> {
    let (kind, tab_id) = (spawn.kind, spawn.tab_id);
    let desc = kind.desc();
    if let Some(reason) = unsupported_on(Os::here(), kind) {
        return Err(SpawnError::Io(std::io::Error::new(std::io::ErrorKind::Unsupported, reason)));
    }
    spawn.custom_cef = spawn.custom_cef.take().filter(|_| desc.host.runtime.is_some());
    let on_disk = view_on_disk_fresh(kind);
    check_spawnable(kind, &plan_for(kind), on_disk, spawn.custom_cef.as_deref())?;
    // A host that came from a download, not a host in place, is hashed again here: the folder it sits in is
    // writable, and the on-disk poll that said Ready only read a marker.
    if downloads(kind) && sibling_host(kind).is_none() {
        if let Some(dir) = view_hosts_dir() {
            verify_installed_host(&dir, host_components(kind)).map_err(|_| {
                let reason = format!("{} host changed on disk; reinstall", crate::view_info::view_label(kind));
                SpawnError::Io(std::io::Error::other(reason))
            })?;
        }
    }
    if desc.link == HostLink::Tcp {
        let runtime = HostRuntime::of(kind).ok_or_else(|| std::io::Error::from(std::io::ErrorKind::Unsupported))?;
        return Ok(spawn_webkit_tab(runtime, tab_id, &spawn.initial_url, &spawn.settings, spawn.wake)?);
    }

    if desc.control_link {
        return cef_hosts::spawn_cef_tab(spawn);
    }
    // The pair the child dials, named by `ENV_SOCKET_ID`.
    let listeners = transport::listen_local_pair(&spawn.socket_id)?;
    let socket_id = spawn.socket_id.clone();
    let (process, lease) = start_process(&mut spawn, &socket_id)?;
    // From here every exit releases the process: a `?` drops `host`, which ends it (`end_process`).
    let host = HostRef::new(process);
    // The child connects to its sockets right after spawning -- bounded by LOCAL_CONNECT_TIMEOUT rather than an
    // unbounded accept() (see its own doc comment, and accept_remote's, for why an unbounded wait here would strand the
    // tab on its "starting" card; this runs on a spawn worker thread (`App::spawn_tab_async`), not the UI thread). On
    // timeout, or the host crashing or exiting before connecting (e.g. missing runtime DLLs), `connect_host` returns
    // its error naming the exit code and last log lines, and dropping `host` ends the process. Same cleanup
    // `spawn_webkit_tab`'s own accept-timeout path does.
    let (to_view, from_view) = connect_host(&listeners, host.process(), LOCAL_CONNECT_TIMEOUT)?;
    Ok(tab_on(spawn, host, lease, to_view, from_view))
}

/// Starts `spawn`'s host process, which dials the pair named `first_id`: its log, its engine's `prepare`, the command
/// and the child, in the view job and, for a control-link engine on Windows, in a job of its own (`HostProcess::tree`).
/// Also returns the persistent profile's lease `prepare` took, which the tab holds. A failure after the child exists
/// ends it first, then drops the lease.
fn start_process(
    spawn: &mut HostSpawn,
    first_id: &str,
) -> Result<(HostProcess, Option<site_data::ProfileLease>), SpawnError> {
    let (kind, tab_id) = (spawn.kind, spawn.tab_id);
    let desc = kind.desc();
    let (stdout_file, stderr_file) = per_tab_log_files(tab_id)?;
    let prepared = (desc.prepare)(spawn)?;

    let mut command = Command::new(&prepared.exe);
    command
        .env(host_env::ENV_SOCKET_ID, first_id)
        // A host never reads manifold's stdin (the debug-command pipe); `wsl.exe` would, and take commands from it.
        .stdin(Stdio::null())
        .stdout(stdout_file)
        .stderr(stderr_file);
    command.env(host_env::ENV_SETTINGS, spawn.settings.to_hex());
    if let Some(owner) = spawn.owner_hwnd {
        command.env(host_env::ENV_OWNER_HWND, owner.to_string());
    }
    if !desc.control_link {
        command.env(host_env::ENV_INITIAL_URL, &spawn.initial_url);
        // Jar engines wait for the jar (`Seed`, sent when the tab lands: `seed_landed_host`) before their first
        // navigation. A control-link host waits per browser instead (`OpenBrowser`, then its `Seed`).
        if desc.tags.has(Tag::Jars) {
            command.env(host_env::ENV_AWAIT_COOKIES, "1");
        }
    }
    for (key, value) in &prepared.env {
        command.env(key, value);
    }
    let spawned = if prepared.fresh { embedded_host::spawn_fresh(&mut command) } else { command.spawn() };
    let child = match spawned {
        Ok(child) => child,
        Err(e) => {
            if let Some(n) = prepared.profile_slot {
                free_webview2_slot(n);
            }
            return Err(e.into());
        }
    };
    assign_to_view_job(&child);
    let Prepared { cache_dir, profile_slot, lease, .. } = prepared;
    #[cfg_attr(not(windows), allow(unused_mut, reason = "only the Windows host tree below mutates it"))]
    let mut process = HostProcess::new(child, per_tab_log_path(tab_id), cache_dir, profile_slot);
    // On Windows a control-link process gets a job of the app's own for its whole tree (`HostProcess::tree`); without
    // it a restart on its root is no longer safe, so a process that cannot have one is a failed start.
    #[cfg(windows)]
    if desc.control_link {
        if let Err(e) = process.make_tree() {
            end_process(process);
            return Err(e.into());
        }
    }
    Ok((process, lease))
}

/// The tab of `spawn` on `host`, whose pair of connections is `to_view` and `from_view`.
fn tab_on(
    spawn: HostSpawn,
    host: HostRef,
    lease: Option<site_data::ProfileLease>,
    to_view: LocalTransport,
    from_view: LocalTransport,
) -> ViewTab {
    let frame = view_io::FrameSlot::default();
    // A pipe-linked host runs natively (`runtime::tests::a_wsl_host_speaks_tcp`).
    let events_rx = spawn_reader_thread(from_view, Arc::clone(&frame), HostRuntime::Native, spawn.wake, None)
        .expect("a tab's reader keeps its channel");

    let writer = view_io::Writer::spawn(to_view, &format!("engine writer {}", spawn.socket_id));
    let frame_map = view_io::FrameMap::default();
    ViewTab {
        kind: spawn.kind,
        socket_id: spawn.socket_id,
        writer,
        events_rx,
        frame,
        frame_map,
        host: Some(host),
        shown: true,
        sent_size: None,
        painted: None,
        first_frame: FirstFrame::Waiting,
        settings: spawn.settings,
        cursor: PageCursor::default(),
        hover: None,
        reenter: Reenter::Idle,
        asks: Default::default(),
        hwnd: None,
        jar: None,
        lease,
        printing: None,
        ended: false,
    }
}

mod asks;
pub(crate) use asks::{AskOrigin, AskUi, Choice, LaunchUi, PasskeyUi, PendingAsk, PermissionUi, SignInUi, Verifying};
mod availability;
mod cef_hosts;
mod connect;
use connect::{connect_host, spawn_header, spawn_reader_thread};
#[cfg(test)]
use connect::{host_fatal, in_app_terms, log_tail_lines};
mod first_frame;
pub(crate) use first_frame::FirstFrame;
mod host_process;
#[cfg(windows)]
use host_process::end_process;
use host_process::{HostProcess, HostRef};
mod job;
mod prepare;
pub(crate) use prepare::Prepared;
use prepare::{prepare_cef, prepare_plain, prepare_webview2};
pub(crate) mod profiles;
mod reaper;
mod reenter;
pub(crate) mod site_data;
pub(crate) use reenter::Reenter;
pub(crate) mod runtime;
pub(crate) mod view_io;
mod webkit;
#[cfg(test)]
use crate::view_install::host_platform;
#[cfg(test)]
use availability::{
    availability_with, on_disk_cached, pick_webkit_host, read_on_disk_at, run_in_place_from, stamp_cached, OnDiskCache,
    StampCache, ON_DISK_CHECK_TTL,
};
use availability::{
    cef_sibling_exe, platform_unavailable_reason, run_in_place, sibling_host, view_binary_path, view_on_disk_fresh,
    webkit_host_path,
};
pub(crate) use availability::{
    forget_on_disk, platform_default_view_kind, view_availability, view_hosts_dir, view_on_disk, view_runtime_dir,
};
use job::assign_to_view_job;
#[cfg(all(test, windows))]
use profiles::clear_webview2_slot;
use profiles::{
    cef_cache_root, claim_webview2_slot, free_webview2_slot, remove_cache_dir, webview2_profile_dir,
    webview2_profile_name, webview2_user_data, CEF_CACHE_COUNTER, MAX_TAB_LOG_BYTES,
};
#[cfg(test)]
use profiles::{claim_slot, sweep_view_logs_in, WEBVIEW2_PROFILE_POOL};
pub use profiles::{
    finish_cache_removals, sweep_ask_files, sweep_cef_cache, sweep_frame_files, sweep_view_logs,
    sweep_webview2_profiles,
};
pub(crate) use reaper::{join_reapers, Ended};
use runtime::{HostLink, HostRuntime};
use webkit::spawn_webkit_tab;
#[cfg(test)]
use webkit::{webkit_env, webkit_shell_command};
#[cfg(test)]
mod tests;

/// The PDF view exe: in place beside `manifold.exe` when built there (dev trees, the gate; `run_in_place`), else the
/// copy embedded in this build, extracted on first use (`view_install::embedded_host::ensure`). `None` when neither
/// exists.
pub(crate) fn pdf_view_exe() -> std::io::Result<Option<std::path::PathBuf>> {
    if let Some(exe) = run_in_place(&manifold_hosts::PDFIUM) {
        return Ok(Some(exe));
    }
    match view_hosts_dir() {
        Some(dir) => embedded_host::ensure(&manifold_hosts::PDFIUM, &dir),
        None => Ok(None),
    }
}

/// Puts a spawned view process in the kill-on-close job, so it dies with manifold.
pub(crate) fn contain_view_process(child: &std::process::Child) {
    assign_to_view_job(child);
}
