//! What each `ViewToHost` message does to the host.

use super::*;
use crate::store::model::NodeId;

impl App {
    /// Applies one message from tab `tab_id`'s engine (see
    /// `drain_tab_events`, which uploads frames itself). Messages that
    /// update the tab do nothing once it's gone, e.g. after a crash earlier
    /// in the same drain. Returns whether something worth saving the
    /// session for happened: the tab's settled url changed (title/history-
    /// only changes and a same-url reload don't count), or a download
    /// completed (the store keeps completed downloads).
    pub(crate) fn handle_view_message(&mut self, tab_id: NodeId, msg: ViewToHost) -> bool {
        match msg {
            ViewToHost::FrameReady { .. } => {}
            // A reply to a close's probe (`Some`) is the close's, ahead of the cookie hold; sleep's carries `None`.
            ViewToHost::PageState(manifold_view_protocol::PageState { leave_guard: Some(guard), .. }) => {
                self.page_state_for_close(tab_id, guard)
            }
            ViewToHost::PageState(state) => {
                if let Some(Held::PageState(state)) = self.hold_for_cookies(tab_id, Held::PageState(state)) {
                    self.finish_sleep(tab_id, state);
                }
            }
            ViewToHost::PageText { text } => self.accept_page_text(tab_id, text),
            // The host's seed wait ended: spawns deferred behind this profile's first host may join it.
            ViewToHost::Seeded => self.on_seeded(tab_id),
            ViewToHost::PasskeySignal(signal) => self.passkey_signal(tab_id, signal),
            ViewToHost::Pulled { json, .. } => self.on_pulled(tab_id, &json),
            // The old engine's reports of every change it made before `GetState` have arrived (the host sends them
            // first): the swap restarts where they left the tab (`finish_swap`).
            ViewToHost::StateSnapshot => {
                let target =
                    self.nodes.get_mut(&tab_id).and_then(|n| n.as_tab_mut()).and_then(|t| t.swap_target.take());
                if let Some(target) = target {
                    if let Some(Held::Snapshot(target)) = self.hold_for_cookies(tab_id, Held::Snapshot(target)) {
                        self.finish_swap(tab_id, target);
                    }
                }
            }
            ViewToHost::NavigationStateChanged { url, title, can_go_back, can_go_forward, loading, .. } => {
                if !self.nodes.get(&tab_id).is_some_and(|n| n.as_tab().is_some()) {
                    return false;
                }
                let trail = self.scoped.nav_history.entry(tab_id).or_default();
                let shown = trail.cursor_url().map(str::to_owned);
                let stale = trail.observe(&url, &title, loading, can_go_forward, std::time::Instant::now());
                // A visit is the trail's cursor reaching another page: an arrival, never a page only sent or one the
                // tab returns to after a sent page never came (a 204).
                let visited = trail.cursor_url().filter(|&now| shown.as_deref() != Some(now)).map(str::to_owned);
                let Some(node) = self.nodes.get_mut(&tab_id).and_then(|n| n.as_tab_mut()) else {
                    return false;
                };
                let (url, title) = if stale { (node.url.clone(), node.title.clone()) } else { (url, title) };
                let url_changed = node.url != url;
                let skip = skip_convert_after(self.spawns.skip_convert.get(&tab_id).copied(), url_changed, loading);
                match skip {
                    Some(settled) => self.spawns.skip_convert.insert(tab_id, settled),
                    None => self.spawns.skip_convert.remove(&tab_id),
                };
                if let Some(url) = visited {
                    self.history.push(history::HistoryEntry { title: title.clone(), url });
                    if self.history.len() > history::MAX_HISTORY_ENTRIES {
                        self.history.remove(0);
                    }
                    self.list_popups.history_dirty = true;
                    self.list_popups.history_matches_cache = None;
                }
                // A new document lands under the pointer: clear the tab's hover so the next frame re-enters it.
                let (old, new) =
                    (crate::url_parts::UrlParts::parse(&node.url), crate::url_parts::UrlParts::parse(&url));
                let moved = (old.address, old.query) != (new.address, new.query);
                if !loading && (moved || node.loading) {
                    node.tab.clear_hover();
                }
                node.url = url.clone();
                node.title = title;
                node.can_go_back = can_go_back;
                node.can_go_forward = can_go_forward;
                let load_ended = node.loading && !loading;
                node.loading = loading;
                // The origin is known as soon as the url is, without waiting for the page to finish loading
                // (`favicon_fetch` guesses `/favicon.ico`); a typed navigation asks in `navigate_tab`.
                if url_changed {
                    self.request_favicons([url.as_str()]);
                }
                let now = std::time::Instant::now();
                self.note_tab_loading(tab_id, loading, now);
                if !loading {
                    self.note_settled(tab_id, &url, load_ended, now);
                }
                let restore = self.scoped.saved_scroll.get_mut(&tab_id).is_some_and(|s| s.on_loading(loading));
                if restore {
                    if let Some(s) = self.scoped.saved_scroll.remove(&tab_id) {
                        if let Some(tab) = self.nodes.get_mut(&tab_id).and_then(|n| n.as_tab_mut()) {
                            tab.tab.send(&HostToView::RestoreScroll { x: s.x, y: s.y });
                        }
                    }
                }
                return url_changed;
            }
            ViewToHost::Crashed { reason } => {
                let Some(spawn) = self.restart_spawn(tab_id) else { return false };
                // A host that cannot start (or speaks another protocol) would fail
                // the same way again, and a page or install that crashes on every
                // start would loop forever; each is left as a failed card instead.
                let times = self.spawns.tab_crashes.entry(tab_id).or_default();
                match crate::tabs::after_crash(&reason, times, std::time::Instant::now()) {
                    AfterCrash::Restart => {}
                    AfterCrash::GiveUp => {
                        eprintln!("view-host for {tab_id} crashed ({reason}); not restarting");
                        self.leave_failed_card(tab_id, &reason, LeftClosed::KeepsCrashing);
                        return false;
                    }
                    AfterCrash::CannotStart(why) => {
                        eprintln!("view-host for {tab_id} could not start ({why}); not restarting");
                        self.leave_failed_card(tab_id, why, LeftClosed::CannotStart);
                        return false;
                    }
                }
                let url = &spawn.url;
                // The origin only (`redacted_url`): a path or query can carry a token.
                eprintln!(
                    "view-host crashed ({reason}) for {tab_id}, restarting at {}",
                    crash_report::redacted_url(url)
                );
                // The console log alone leaves a user with no terminal open unaware that a tab crashed and
                // quietly came back, e.g. mid-navigation with unsaved page state lost.
                // Reuses the same toast infrastructure "Saved <path>" already
                // has (generalized to a plain message, see `save_toast`'s own
                // doc comment) rather than a second, separate notification
                // mechanism.
                self.queue_toast(format!("Tab crashed, restarted: {}", Self::toast_url(url)));
                self.restart_with(tab_id, spawn);
            }
            // Page-triggered new tab (target=_blank/window.open()/ctrl+click,
            // intercepted by CEF/WebKit/WebView2 - see ViewToHost::OpenTabRequested's
            // doc comment): a child of whichever tab requested it, staying in
            // the current view rather than auto-focusing, same as an explicit
            // "+ New Tab" click. Only web/internal schemes, only with a user
            // gesture, and only a few per source tab (`page_tab_gate.rs`). The WebView2 and CEF hosts raise an outside
            // link (`mailto:`) as an `Ask::Launch` instead; this drop is for the engines that send it here.
            ViewToHost::OpenTabRequested { url, user_gesture } => {
                if !crate::page_tab_gate::page_tab_url_allowed(&url) {
                    match crate::page_tab_gate::scheme_for_log(&url) {
                        Some(scheme) => eprintln!("popup to a disallowed scheme dropped: {scheme}:"),
                        None => eprintln!("popup to a url with no scheme dropped"),
                    }
                } else {
                    match self.page_tab_gate.admit(tab_id, user_gesture, std::time::Instant::now()) {
                        crate::page_tab_gate::Admit::Open => {
                            self.spawn_tab_from(tab_id, &url, None);
                        }
                        crate::page_tab_gate::Admit::Drop { toast } => {
                            if toast {
                                self.queue_toast("Blocked pop-ups from this page".to_string());
                            }
                        }
                    }
                }
            }
            ViewToHost::FindResult { count, active_index } => {
                // Ignore a result from a tab that isn't the one the find bar
                // is currently searching — shouldn't normally happen
                // (`close_find_bar` sends `FindStop` on every focus change),
                // but a stray late result from just before a switch is cheap
                // to guard against.
                if self.focused == Some(tab_id) {
                    self.find.result = Some((count, active_index));
                }
            }
            ViewToHost::Cursor { cursor } => {
                if let Some(tab) = self.nodes.get_mut(&tab_id).and_then(|n| n.as_tab_mut()) {
                    tab.tab.cursor = cursor;
                }
            }
            ViewToHost::Ask { id, ask } => self.ask_arrived(tab_id, id, ask, std::time::Instant::now()),
            ViewToHost::AskWithdrawn { id } => {
                if let Some(tab) = self.nodes.get_mut(&tab_id).and_then(|n| n.as_tab_mut()) {
                    tab.tab.withdraw_ask(id);
                }
            }
            ViewToHost::Window { hwnd } => {
                if let Some(tab) = self.nodes.get_mut(&tab_id).and_then(|n| n.as_tab_mut()) {
                    tab.tab.hwnd = Some(hwnd);
                }
            }
            // Only the foreground host sends these; they replay into the next frame (`NativeHost::drain_app_keys`), so
            // the chord is input like a key on the app window (`mark_active`): an idle loop must not hold it to its
            // tick.
            ViewToHost::AppKey { key, modifiers, pressed, repeat } => {
                self.page_input
                    .native
                    .app_keys
                    .extend(crate::native_host::app_key_event(key, modifiers, pressed, repeat));
                self.wake_for_input();
            }
            ViewToHost::AudioPlayingChanged { playing } => {
                if let Some(tab) = self.nodes.get_mut(&tab_id).and_then(|n| n.as_tab_mut()) {
                    tab.audio_playing = playing;
                }
            }
            ViewToHost::Capture { video, audio } => {
                if let Some(tab) = self.nodes.get_mut(&tab_id).and_then(|n| n.as_tab_mut()) {
                    tab.capture = crate::node::Capture { video, audio };
                }
            }
            ViewToHost::Printed { path, error } => {
                self.printed(tab_id, &path, error, crate::profile::content_dir().as_deref());
            }
            ViewToHost::PrintRequested { frame } => self.print_requested(tab_id, frame),
            ViewToHost::Refused(refusal) => self.queue_toast_once(
                match refusal {
                    manifold_view_protocol::Refusal::Picker => {
                        "This kind of file picker isn't supported in this engine yet"
                    }
                    manifold_view_protocol::Refusal::ScreenShare => "Screen sharing isn't supported yet",
                }
                .to_owned(),
            ),
            // The engine's own in-memory page text, already sent over IPC --
            // saved and converted right away, same as any other content
            // kind. Written on the UI thread, unlike every other kind's
            // fetch: it's already in hand, so there's nothing to background.
            ViewToHost::JsonBody { body } => {
                let url = self.nodes.get(&tab_id).and_then(|n| n.as_tab()).map(|tab| tab.url.clone());
                if self.spawns.skip_convert.contains_key(&tab_id) {
                    return false;
                }
                if let (Some(url), Some(dir)) = (url, crate::profile::content_dir()) {
                    let node_id = self.alloc_node_id();
                    if let Some(web) =
                        crate::redirect_fetch::save(&dir, node_id, crate::content::ContentKind::Json, body.into_bytes())
                    {
                        self.redirect_tab_to_content(tab_id, node_id, url, web);
                    }
                }
            }
            // See `manifold_view_protocol::ViewToHost::RedirectableContent`'s own doc
            // comment -- kicks off `manifold`'s own independent fetch of this
            // tab's current url; the actual tab-to-node conversion happens
            // once that completes, in `redirect_fetcher`'s own `tick()` drain
            // in `drain_tab_events`, not here.
            ViewToHost::RedirectableContent { content_type } => {
                use crate::content::ContentKind as K;
                if self.spawns.skip_convert.contains_key(&tab_id) {
                    return false;
                }
                let url = self.nodes.get(&tab_id).and_then(|n| n.as_tab()).map(|t| t.url.clone());
                let kind = crate::content::kind_of(&content_type);
                if let (Some(url), K::Image | K::Pdf | K::Json | K::Note) = (url, kind) {
                    let node_id = self.alloc_node_id();
                    let target = FetchTarget::Tab(tab_id);
                    self.workers.redirect_fetcher.request(FetchJob { target, node_id, url, kind });
                }
            }
            ViewToHost::ContextMenuLink { x, y, href } => {
                let ppp = self.ppp() as f32;
                // Content-area coordinates -> window point space.
                // The engine echoes back the same physical-pixel
                // surface coordinates the right-click was sent in
                // (see `manifold_view_protocol::InputEvent`'s doc comment), so
                // this is the one place that has to divide out the
                // DPI scale: egui lays out in logical points. Then
                // shifted down past the toolbar, since Tab view's
                // content starts below it (see
                // `CHROME_HEIGHT_POINTS`'s other call sites). Only
                // meaningful for the tab currently on screen.
                if self.focused == Some(tab_id) {
                    self.menus.context_menu.open =
                        Some(ContextMenuState { x: x as f32 / ppp, y: y as f32 / ppp + CHROME_HEIGHT_POINTS, href });
                }
            }
            ViewToHost::DownloadStarted { path, total_bytes, url } => {
                self.insert_download_node(tab_id, path, total_bytes, url);
            }
            // Each finds its node with `in_flight_download_id`: the in-flight
            // one this tab started, never a finished one with the same path.
            ViewToHost::DownloadProgress { path, bytes_received } => {
                if let Some(id) = self.in_flight_download_id(tab_id, &path) {
                    if let Some(dl) = self.nodes.get_mut(&id).and_then(|n| n.as_download_mut()) {
                        dl.bytes_received = bytes_received;
                    }
                }
            }
            ViewToHost::DownloadFailed { path, failure } => {
                self.queue_toast(crate::download_failure::toast(&path, failure.kind));
                if let Some(id) = self.in_flight_download_id(tab_id, &path) {
                    if let Some(dl) = self.nodes.get_mut(&id).and_then(|n| n.as_download_mut()) {
                        dl.state = crate::node::DownloadState::Failed(failure);
                    }
                }
            }
            ViewToHost::DownloadCompleted { path } => {
                self.queue_toast(format!("Saved {path}"));
                if let Some(id) = self.in_flight_download_id(tab_id, &path) {
                    if let Some(dl) = self.nodes.get_mut(&id).and_then(|n| n.as_download_mut()) {
                        dl.state = crate::node::DownloadState::Completed;
                        return true;
                    }
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::store::model::{ActorId, NodeId};
    use manifold_view_protocol::{DownloadFailure, FailureKind};

    const N: NodeId = NodeId { actor: ActorId(1), counter: 1 };

    #[test]
    fn a_cursor_report_is_stored_on_the_tab_and_dropped_without_one() {
        use crate::node::TabPayload;
        use crate::process_manager::{ViewKind, ViewTab};
        use manifold_view_protocol::PageCursor;
        let mut app = App::default();
        let (tab, _peer, feed) = ViewTab::fake_fed(ViewKind::Servo);
        let payload = TabPayload {
            tab,
            url: "https://a/".into(),
            title: String::new(),
            can_go_back: false,
            can_go_forward: false,
            loading: false,
            audio_playing: false,
            capture: Default::default(),
            muted: false,
            zoom_factor: 1.0,
            swap_target: None,
            turn: crate::turn::Turn::new(false),
        };
        app.test_node(N, crate::store::model::Kind::Tab, crate::node::Runtime::Tab(Box::new(payload)));
        let cursor_of = |app: &App| app.nodes.get(&N).and_then(|n| n.as_tab()).map(|t| t.tab.cursor);
        assert_eq!(cursor_of(&app), Some(PageCursor::Default));
        feed.send(ViewToHost::Cursor { cursor: PageCursor::Pointer }).unwrap();
        app.drain_view_ipc();
        assert_eq!(cursor_of(&app), Some(PageCursor::Pointer));
        // A report for a node with no live tab changes nothing.
        app.handle_view_message(A, ViewToHost::Cursor { cursor: PageCursor::Text });
        assert_eq!(cursor_of(&app), Some(PageCursor::Pointer));
        assert!(!app.nodes.contains_key(&A));
    }
    const A: NodeId = NodeId { actor: ActorId(1), counter: 2 };
    const B: NodeId = NodeId { actor: ActorId(1), counter: 3 };

    #[test]
    fn a_failed_download_is_marked_and_no_longer_in_flight() {
        let mut app = App::default();
        app.insert_note_at(N, None);
        app.insert_download_node(N, "f.zip".into(), Some(10), None);
        let in_flight = |app: &App| app.nodes.values().any(|n| n.as_download().is_some_and(|d| d.in_flight()));
        assert!(in_flight(&app));
        let failure = DownloadFailure::new(FailureKind::Network, "");
        app.handle_view_message(N, ViewToHost::DownloadFailed { path: "f.zip".into(), failure: failure.clone() });
        let download = app.nodes.values().find_map(|n| n.as_download()).unwrap();
        assert_eq!(download.failure(), Some(&failure));
        assert!(!download.is_completed());
        assert!(!in_flight(&app));
    }

    /// The toast keeps the path and adds the short reason (`download_failure::toast`).
    #[test]
    fn a_failed_downloads_toast_says_why() {
        let mut app = App::default();
        app.insert_note_at(N, None);
        app.insert_download_node(N, "f.zip".into(), Some(10), None);
        let failure = DownloadFailure::new(FailureKind::Network, "");
        app.handle_view_message(N, ViewToHost::DownloadFailed { path: "f.zip".into(), failure });
        assert_eq!(
            app.toasts.save_toast_queue.back().map(String::as_str),
            Some("Download failed: f.zip (Network error)")
        );
    }

    /// Review Focus 4: the same file started again after its card failed gets a card of its own; the failed one stays
    /// failed.
    #[test]
    fn a_redownload_after_a_failure_gets_its_own_card() {
        let mut app = App::default();
        app.insert_note_at(N, None);
        let started = || ViewToHost::DownloadStarted { path: "f.zip".into(), total_bytes: Some(10), url: None };
        app.handle_view_message(N, started());
        let failure = DownloadFailure::new(FailureKind::Server, "");
        app.handle_view_message(N, ViewToHost::DownloadFailed { path: "f.zip".into(), failure: failure.clone() });
        app.handle_view_message(N, started());
        app.handle_view_message(N, ViewToHost::DownloadProgress { path: "f.zip".into(), bytes_received: 4 });
        let downloads: Vec<_> = app.node_order.iter().filter_map(|id| app.nodes[id].as_download()).collect();
        assert_eq!(downloads.len(), 2);
        assert_eq!(downloads[0].failure(), Some(&failure), "the failed card stays failed");
        assert!(downloads[1].in_flight() && downloads[1].bytes_received == 4);
    }

    #[test]
    fn a_redownload_updates_the_new_node_not_the_finished_one() {
        let mut app = App::default();
        app.insert_note_at(N, None);
        app.insert_download_node(N, "f.zip".into(), Some(10), None);
        app.handle_view_message(N, ViewToHost::DownloadCompleted { path: "f.zip".into() });
        app.insert_download_node(N, "f.zip".into(), Some(20), None);
        app.handle_view_message(N, ViewToHost::DownloadProgress { path: "f.zip".into(), bytes_received: 7 });
        let downloads: Vec<_> = app.node_order.iter().filter_map(|id| app.nodes[id].as_download()).collect();
        assert_eq!(downloads.len(), 2);
        assert!(downloads[0].is_completed() && downloads[0].bytes_received == 0, "the old node is untouched");
        assert_eq!(downloads[1].bytes_received, 7);
    }

    /// WebView2 starts a download whose transfer broke again as a new download of the same path (runs
    /// 2026-10-27-dl-probe-*): the tab's card restarts, no second card appears.
    #[test]
    fn a_restarted_download_restarts_its_card() {
        let mut app = App::default();
        app.insert_note_at(N, None);
        let started = || ViewToHost::DownloadStarted { path: "f.zip".into(), total_bytes: Some(10), url: None };
        app.handle_view_message(N, started());
        app.handle_view_message(N, ViewToHost::DownloadProgress { path: "f.zip".into(), bytes_received: 7 });
        app.handle_view_message(N, started());
        let downloads: Vec<_> = app.nodes.values().filter_map(|n| n.as_download()).collect();
        assert_eq!(downloads.len(), 1);
        assert_eq!(downloads[0].bytes_received, 0);
    }

    #[test]
    fn same_named_downloads_from_two_tabs_stay_apart() {
        let mut app = App::default();
        app.insert_note_at(A, None);
        app.insert_note_at(B, None);
        app.insert_download_node(A, "f.zip".into(), None, None);
        app.insert_download_node(B, "f.zip".into(), None, None);
        app.handle_view_message(
            A,
            ViewToHost::DownloadFailed {
                path: "f.zip".into(),
                failure: DownloadFailure::new(FailureKind::Network, ""),
            },
        );
        let by_parent = |p: NodeId| {
            app.nodes
                .iter()
                .find(|(id, _)| app.opened_from(**id) == Some(p))
                .and_then(|(_, n)| n.as_download())
                .unwrap()
                .failure()
                .is_some()
        };
        assert!(by_parent(A) && !by_parent(B));
    }

    #[test]
    fn window_message_fills_the_tab_hwnd() {
        use crate::node::TabPayload;
        use crate::process_manager::{ViewKind, ViewTab};
        let mut app = App::default();
        let (tab, _peer, feed) = ViewTab::fake_fed(ViewKind::Servo);
        let payload = TabPayload {
            tab,
            url: "https://a/".into(),
            title: String::new(),
            can_go_back: false,
            can_go_forward: false,
            loading: false,
            audio_playing: false,
            capture: Default::default(),
            muted: false,
            zoom_factor: 1.0,
            swap_target: None,
            turn: crate::turn::Turn::new(false),
        };
        app.test_node(N, crate::store::model::Kind::Tab, crate::node::Runtime::Tab(Box::new(payload)));
        let hwnd_of = |app: &App| app.nodes.get(&N).and_then(|n| n.as_tab()).and_then(|t| t.tab.hwnd);
        assert_eq!(hwnd_of(&app), None);
        assert_eq!(app.tab_of_hwnd(0x77), None);
        feed.send(ViewToHost::Window { hwnd: 0x77 }).unwrap();
        app.drain_view_ipc();
        assert_eq!(hwnd_of(&app), Some(0x77));
        assert_eq!(app.tab_of_hwnd(0x77), Some(N));
        assert_eq!(app.tab_of_hwnd(0x78), None);
        // A message for a node with no live tab changes nothing.
        app.handle_view_message(A, ViewToHost::Window { hwnd: 0x99 });
        assert_eq!(app.tab_of_hwnd(0x99), None);
    }

    #[test]
    fn an_app_key_wakes_an_idle_loop_like_real_input() {
        use super::super::pacing::{tests::quiet_app, WARM_UP_FRAMES};
        use manifold_view_protocol::{modifiers::CONTROL, KeyCode};
        let later = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut app = quiet_app(WARM_UP_FRAMES);
        app.pacing.next_idle_frame = later;
        assert!(app.is_idle());
        app.handle_view_message(
            N,
            ViewToHost::AppKey { key: KeyCode::KeyK, modifiers: CONTROL, pressed: true, repeat: false },
        );
        assert!(!app.is_idle(), "a replayed chord is input: the loop leaves idle");
        assert!(app.pacing.next_idle_frame <= std::time::Instant::now(), "and the next frame is due now");
        assert_eq!(app.page_input.native.app_keys.len(), 1);
    }
}
