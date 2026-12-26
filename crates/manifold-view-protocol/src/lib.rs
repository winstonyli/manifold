pub mod ask_table;
pub mod channel;
pub mod chords;
pub mod downloads;
pub mod frame_buffer;
pub mod frame_sink;
pub mod hold;
pub mod host_env;
#[cfg(windows)]
pub mod job;
pub mod messages;
pub mod nav_label;
pub mod nav_state;
pub mod outside_scheme;
pub mod page_cursor;
pub mod passkey;
pub mod render;
mod stamp;
pub mod storage;
pub mod transport;
pub mod wake;
pub mod wheel;

pub use ask_table::AskTable;
pub use channel::MessageChannel;
pub use chords::{app_claims_chord, chord_key, AppChord, APP_CHORDS};
pub use frame_buffer::{frame_path, remove_unused_frame_files, sweep_stale_frames_in, SharedFrameBuffer};
pub use frame_sink::{copy_changed_rows, FrameSink};
pub use hold::Hold;
pub use host_env::{HostEnv, StartupMessages};
pub use messages::{
    buttons, clean_page_text, modifiers, page_state_script, page_text_reply, print_request, queue_print_request,
    restore_scroll_script, select_answer_script, select_message, Answer, Ask, AskPolicy, DialogKind, DownloadFailure,
    FailureKind, HostSettings, HostToView, InputEvent, KeyCode, MouseButton, PageCommand, PageKindReply, PageState,
    Paper, PermissionKind, PulledBody, Rect, Refusal, ScrollDelta, Secret, SeedBody, SelectItem, ViewToHost,
    DRAG_GUARD_SCRIPT, PAGE_KIND_SCRIPT, PAGE_TEXT_SCRIPT, PRINT_SCRIPT, SELECT_SCRIPT, TEXT_CAP_UNITS, URL_CAP,
};
pub use nav_label::GESTURE_WINDOW;
pub use outside_scheme::{outside_scheme, scheme_for_log};
pub use page_cursor::PageCursor;
pub use passkey::{
    b64u, block_fatal, block_reply, no_passkey_script, passkey_answer_script, passkey_post, posting_origin,
    route_passkey, rp_allowed, top_origin, unb64u, Blocker, PasskeyAsk, PasskeyHandle, PasskeyOp, PasskeyPost,
    PasskeySignal, PostLimit, Uv, BLOCKER, BLOCK_IDS, CHALLENGE_MAX, ID_MAX, LIST_MAX, NO_PASSKEY_SCRIPT_ENV,
    PASSKEY_SCRIPT, POST_CAP, PULL_ID_BASE, USER_ID_MAX,
};
pub use stamp::host_protocol;
pub use storage::{
    pull_log_line, storage_apply_script, IdbDump, ReadCall, StorageArea, StorageBody, StorageRead, NO_READ,
};
pub use transport::{LocalTransport, RemoteTransport};

/// Written as the first 4 bytes (u32 LE) of every control stream, before any
/// postcard message. postcard encodes enum variants by position, so a host
/// and engine built from different `messages.rs` would silently misread each
/// other. Bump it on any change to `HostToView`, `ViewToHost` or a type
/// they carry. The `wire_shape_tests` test in `messages/tests.rs` fails when that shape changes without a bump.
/// 2: `ViewToHost::OpenTabRequested` carries `user_gesture`.
/// 3: `InputEvent::MouseDown`/`MouseUp` carry `click_count`; `TabState` drops `zoom`.
/// 4: `ViewToHost::FrameReady` carries `generation` (frame files are named by generation) and drops `frame_id`.
/// 5: `HostToView::SetTheme`.
/// 6: `HostToView::QueryPageText`, `ViewToHost::PageText`.
/// 7: `HostToView::SetSettings` (the theme and the download folder) replaces `SetTheme`.
/// 8: `ViewToHost::DownloadFailed` carries a `DownloadFailure` (why: a `FailureKind` and the engine's or OS's words).
/// 9: `ViewToHost::StateSnapshot` carries nothing (`TabState` is gone: the swap restarts at the tab's url).
/// 10: `InputEvent::Scroll` carries a `ScrollDelta` (notches or pixels) instead of `delta_x`/`delta_y`.
/// 11: `InputEvent::MouseMove` carries `buttons`, the held set of the page's press, so hosts keep no button state.
/// 12: `ViewToHost::Cursor` and `InputEvent::PointerCancel` (page cursor).
/// 13: `InputEvent::ReenterMove`, the first idle move after a clearer.
/// 14: page asks (`Ask`, `AskWithdrawn`, `Answer`); `leave_guard` on `QueryPageState` and `PageState`.
/// 15: `Ask::Dialog` carries `origin`, the calling frame's.
/// 16: nine `KeyCode`s (F1 F2 F5 F12, = -, numpad + - 0), `APP_CHORDS`, `Window`, `AppKey`, `ForegroundToApp`.
/// 17: `Seed` (a JSON `SeedBody` with `replace`), `Pull { last }`, `Pulled { last, json }`, `Seeded`.
/// 18: `Pulled` carries a `PulledBody` (cookies and the top frame's storage), `Seed` an optional `storage`;
///     `OpenBrowser` on a CEF host's control link.
/// 19: `Ask::Passkey`, `Answer::Passkey`, `ViewToHost::PasskeySignal` (passkeys on the jar).
/// 20: `Pull { last, deep }` (a deep pull also reads IndexedDB); `StorageBody` carries an optional `indexed`.
/// 21: `Ask::File`, `Permission` and `SignIn`; `Answer::Files` and `SignIn`; `ViewToHost::Capture` and `Refused`.
/// 22: `HostToView::Revoke`.
/// 23: `HostToView::Print`, `ViewToHost::Printed` (the page as a PDF card), `ViewToHost::PrintRequested`, and the page
///     menu: `Ask::Menu`, `Answer::Do`, `PageCommand` (it replaces `ViewToHost::ContextMenuLink`, which is gone), and
///     outside links: `Ask::Launch`.
pub const PROTOCOL_VERSION: u32 = 23;

/// Starts the one line a view host writes to stderr (its per-tab log) when it cannot start at all and
/// exits before connecting, e.g. a CEF runtime that doesn't support the host's API version. manifold shows the rest
/// of that line as the failure (`process_manager::connect_host`) instead of the raw log tail. A host that fails
/// to start after connecting (WebView2 creating its environment) also sends that line as an `ViewToHost::Crashed`
/// reason, and manifold leaves a failed card naming the rest instead of respawning (`tabs::after_crash`).
/// The app's reader also makes one, with the `Skew` as the rest, for a host that speaks another protocol
/// (`process_manager::spawn_reader_thread`).
pub const HOST_FATAL: &str = "view-host fatal: ";

/// Which protocol a host speaks against the one manifold speaks, when they differ. Built only by `between`, which names
/// both sides, so no caller can swap them. Its `Display` is the one reason text, and it names the side to rebuild.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Skew {
    host: Option<u32>,
    app: u32,
}

impl Skew {
    /// `None` when the host speaks `app`. `host` is `None` for a host that carries no number (`host_protocol`).
    pub fn between(host: Option<u32>, app: u32) -> Option<Skew> {
        (host != Some(app)).then_some(Skew { host, app })
    }

    pub fn host(self) -> Option<u32> {
        self.host
    }

    pub fn app(self) -> u32 {
        self.app
    }
}

impl std::fmt::Display for Skew {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.host {
            None => f.write_str(
                "the view host carries no protocol number (built before hosts were stamped); rebuild the view host",
            ),
            Some(host) => {
                let rebuild = if host < self.app { "the view host" } else { "manifold" };
                write!(f, "the view host speaks protocol {host}, manifold speaks {}; rebuild {rebuild}", self.app)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    /// M0 acceptance test: a `HostToView`/`ViewToHost` round trip over
    /// the real transport each side will use in M1 — `LocalTransport`
    /// (named pipe on Windows) for the control channel.
    #[test]
    fn local_transport_loopback_ping() {
        let tab_id = "test-loopback";
        let listeners = transport::listen_local_pair(tab_id).expect("listen_local_pair");

        let server = thread::spawn(move || {
            let (mut to_view, mut from_view) =
                transport::accept_local_pair(&listeners, std::time::Duration::from_secs(5)).expect("accept_local_pair");
            assert_eq!(from_view.recv_version().expect("engine's version"), PROTOCOL_VERSION);
            to_view
                .send(&HostToView::Navigate { url: "https://example.com".into(), referrer: None })
                .expect("send Navigate");
            let reply: ViewToHost = from_view.recv().expect("recv NavigationStateChanged");
            match reply {
                ViewToHost::NavigationStateChanged { url, .. } => {
                    assert_eq!(url, "https://example.com")
                }
                other => panic!("unexpected reply: {other:?}"),
            }
        });

        // Give the listeners a moment to be ready before the client dials in.
        thread::sleep(std::time::Duration::from_millis(50));

        let (mut from_host, mut to_host) = transport::connect_local_pair(tab_id).expect("connect_local_pair");
        assert_eq!(from_host.recv_version().expect("host's version"), PROTOCOL_VERSION);
        let msg: HostToView = from_host.recv().expect("recv Navigate");
        match msg {
            HostToView::Navigate { url, .. } => assert_eq!(url, "https://example.com"),
            other => panic!("unexpected message: {other:?}"),
        }
        to_host
            .send(&ViewToHost::NavigationStateChanged {
                url: "https://example.com".into(),
                title: "Example".into(),
                can_go_back: false,
                can_go_forward: false,
                loading: false,
                user_started: None,
            })
            .expect("send NavigationStateChanged");

        server.join().unwrap();
    }

    #[test]
    fn a_skew_names_which_side_to_rebuild() {
        assert_eq!(Skew::between(Some(5), 5), None);
        let older = Skew::between(Some(4), 5).unwrap();
        assert_eq!((older.host(), older.app()), (Some(4), 5));
        assert_eq!(older.to_string(), "the view host speaks protocol 4, manifold speaks 5; rebuild the view host");
        assert_eq!(
            Skew::between(Some(6), 5).unwrap().to_string(),
            "the view host speaks protocol 6, manifold speaks 5; rebuild manifold"
        );
        assert_eq!(
            Skew::between(None, 5).unwrap().to_string(),
            "the view host carries no protocol number (built before hosts were stamped); rebuild the view host"
        );
    }
}
