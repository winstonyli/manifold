use std::time::Instant;

use super::*;
use crate::card_id::testutil::node;
use crate::popups::popup_start_rect;
use crate::session_sync::tests::{add, add_group, app_on, live_tab, sleeping_tab, Peer};
use crate::store::journal::Journal;
use crate::store::model::ActorId;
use crate::store::ops::OpBody;
use crate::store::testutil::{set_readonly, temp_dir};
use crate::theme::testutil::key_event as key;
use crate::trail::history::NavHistory;

/// Tab `child` (live, focused, a one-page trail) opened from tab `parent` (asleep), both at the top level.
fn opened_from(path: &std::path::Path) -> (App, NodeId, NodeId, Peer) {
    let mut app = app_on(path, 1);
    let parent = add(&mut app, Kind::Tab, sleeping_tab("https://p/", "P"));
    let (child, peer) = live_tab(&mut app, ViewKind::Webview2, "https://c/");
    app.edit_parent(child, Some(parent));
    assert!(app.save_session());
    app.scoped.nav_history.insert(child, NavHistory::visited(&["https://c/"]));
    app.focus_tab(child);
    (app, parent, child, peer)
}

fn session(name: &str) -> std::path::PathBuf {
    temp_dir(name).join("session.mnf")
}

#[test]
fn back_at_the_root_focuses_the_parent_and_forward_returns() {
    let (mut app, parent, child, _peer) = opened_from(&session("trail-back-forward"));
    assert_eq!(app.trail_enabled(child), (true, false));
    app.navigate_history(child, Dir::Back);
    assert_eq!(app.focused, Some(parent));
    assert_eq!(app.scoped.nav_history.get(&parent).and_then(|h| h.left_to()), Some(child));
    assert_eq!(app.trail_enabled(parent), (false, true));
    app.navigate_history(parent, Dir::Forward);
    assert_eq!(app.focused, Some(child));
}

#[test]
fn back_goes_to_a_parent_on_another_level() {
    let (mut app, parent, child, _peer) = opened_from(&session("trail-back-level"));
    let g = add_group(&mut app, "G");
    app.edit_group(parent, Some(g));
    assert!(app.save_session());
    app.navigate_history(child, Dir::Back);
    assert_eq!((app.focused, app.current_group), (Some(parent), Some(g)));
}

#[test]
fn back_to_a_note_leaves_the_item_view_and_selects_it() {
    let mut app = app_on(&session("trail-back-note"), 1);
    let note = add(&mut app, Kind::Note, Runtime::Note(NotePayload { text: "n".into(), editing: false }));
    let (child, _peer) = live_tab(&mut app, ViewKind::Webview2, "https://c/");
    app.edit_parent(child, Some(note));
    assert!(app.save_session());
    app.focus_tab(child);
    app.navigate_history(child, Dir::Back);
    assert!(app.transition.is_some(), "on its way to the Graph view");
    assert!(app.interaction.selected.len() == 1 && app.interaction.selected.contains(&CardId::from(note)));
    assert!(!app.scoped.nav_history.contains_key(&note), "a non-tab parent gets no trail");
}

#[test]
fn back_reopens_a_parent_hidden_in_nested_closed_groups() {
    let (mut app, parent, child, _peer) = opened_from(&session("trail-back-closed"));
    let g = add_group(&mut app, "G");
    app.edit_group(parent, Some(g));
    assert!(app.save_session());
    app.close_node(parent);
    app.close_node(g);
    assert!(!app.nodes.contains_key(&parent) && !app.nodes.contains_key(&g));
    assert!(app.trail_enabled(child).0, "a hidden parent is still live");
    app.navigate_history(child, Dir::Back);
    assert!(app.nodes.contains_key(&g) && app.nodes.contains_key(&parent), "both reopened, outermost first");
    assert_eq!((app.focused, app.current_group), (Some(parent), Some(g)));
}

#[test]
fn back_skips_a_deleted_parent_and_is_disabled_when_no_ancestor_is_left() {
    let (mut app, parent, child, _peer) = opened_from(&session("trail-back-deleted"));
    let grand = add(&mut app, Kind::Tab, sleeping_tab("https://g/", "G"));
    app.edit_parent(parent, Some(grand));
    assert!(app.save_session());
    app.destroy_node(parent);
    assert!(app.save_session());
    assert_eq!(app.trail_parent(child), Some(grand), "a delete hands the child up");
    app.navigate_history(child, Dir::Back);
    assert_eq!(app.focused, Some(grand));
    app.focus_tab(child);
    app.destroy_node(grand);
    assert!(app.save_session());
    assert!(!app.trail_enabled(child).0);
}

/// Plan D16: a remote delete leaves the child's `PARENT` naming the deleted node, whose fields the delete cleared
/// (`store/ops.rs`, `OpBody::Delete`), so the walk ends there.
#[test]
fn a_remote_delete_of_the_parent_disables_back() {
    let path = session("trail-remote-delete");
    let (mut app, parent, child, _peer) = opened_from(&path);
    let grand = add(&mut app, Kind::Tab, sleeping_tab("https://g/", "G"));
    app.edit_parent(parent, Some(grand));
    assert!(app.save_session());
    let mut other = Journal::open(&path, ActorId(2)).unwrap();
    app.close_node(parent);
    assert!(app.save_session());
    other.begin().unwrap().commit(vec![OpBody::Delete { node: parent }]).unwrap();
    assert!(app.save_session());
    assert!(!app.nodes.contains_key(&parent));
    assert!(!app.trail_enabled(child).0);
}

/// A reopen that does not take (the append fails on a read-only file) must end the reopen loop with a toast, not
/// spin or focus a card that is still hidden.
#[test]
fn a_reopen_that_does_not_take_toasts_and_focuses_nothing() {
    let path = session("trail-reopen-stuck");
    let (mut app, parent, child, _peer) = opened_from(&path);
    app.close_node(parent);
    assert!(!app.nodes.contains_key(&parent));
    set_readonly(&path, true);
    app.navigate_history(child, Dir::Back);
    set_readonly(&path, false);
    assert!(app.toasts.save_toast_queue.iter().any(|t| t.contains("Couldn't reopen")), "toasted");
    assert!(!app.nodes.contains_key(&parent), "still closed");
    assert_eq!(app.focused, Some(child), "the press focused nothing");
    assert_eq!(app.spawns.pending_trail_focus, None, "and waits for nothing");
}

/// Back from a tab whose parent was closed reopens the parent; the reopen must keep the `left_to` Back just
/// recorded there, so Forward returns to the child.
#[test]
fn forward_after_back_to_a_closed_parent_returns_to_the_child() {
    let (mut app, parent, child, _peer) = opened_from(&session("trail-back-closed-forward"));
    app.close_node(parent);
    app.navigate_history(child, Dir::Back);
    assert_eq!(app.focused, Some(parent), "the parent reopened");
    assert_eq!(app.scoped.nav_history.get(&parent).and_then(|h| h.left_to()), Some(child), "left_to survived");
    assert_eq!(app.trail_enabled(parent), (false, true));
    app.navigate_history(parent, Dir::Forward);
    assert_eq!(app.focused, Some(child));
}

#[test]
fn forward_on_the_parent_reopens_a_closed_child() {
    let mut app = app_on(&session("trail-forward-closed"), 1);
    let parent = add(&mut app, Kind::Tab, sleeping_tab("https://p/", "P"));
    let child = add(&mut app, Kind::Tab, sleeping_tab("https://c/", "C"));
    app.edit_parent(child, Some(parent));
    assert!(app.save_session());
    app.scoped.nav_history.entry(parent).or_default().set_left_to(Some(child));
    app.close_node(child);
    assert!(app.trail_enabled(parent).1, "a closed child is still live");
    app.navigate_history(parent, Dir::Forward);
    assert!(app.nodes.contains_key(&child));
    assert_eq!(app.focused, Some(child));
}

#[test]
fn the_parents_own_forward_wins_over_left_to() {
    let mut app = app_on(&session("trail-own-forward"), 1);
    let (parent, mut peer) = live_tab(&mut app, ViewKind::Webview2, "https://p1/");
    let child = add(&mut app, Kind::Tab, sleeping_tab("https://c/", "C"));
    app.edit_parent(child, Some(parent));
    assert!(app.save_session());
    let now = Instant::now();
    let mut h = NavHistory::visited(&["https://p1/", "https://p2/"]);
    assert_eq!(h.go(Dir::Back, false, false, now), NavAction::Navigate("https://p1/".into()));
    h.observe("https://p1/", "", false, false, now);
    h.set_left_to(Some(child));
    app.scoped.nav_history.insert(parent, h);
    app.focus_tab(parent);
    app.navigate_history(parent, Dir::Forward);
    assert_eq!(app.focused, Some(parent), "stays on the parent");
    assert!(peer.sent().iter().any(|m| matches!(m, HostToView::Navigate { url, .. } if url == "https://p2/")));
}

#[test]
fn a_stale_left_to_is_cleared() {
    let (mut app, parent, child, _peer) = opened_from(&session("trail-stale-left-to"));
    app.navigate_history(child, Dir::Back);
    app.edit_parent(child, None);
    assert!(app.save_session());
    assert!(!app.trail_enabled(parent).1, "the child no longer names this parent");
    app.navigate_history(parent, Dir::Forward);
    assert_eq!(app.scoped.nav_history.get(&parent).and_then(|h| h.left_to()), None);
    assert_eq!(app.focused, Some(parent));
}

#[test]
fn a_focus_waits_for_its_node_to_appear() {
    let mut app = app_on(&session("trail-pending-focus"), 1);
    let tab = add(&mut app, Kind::Tab, sleeping_tab("https://t/", "T"));
    assert!(app.save_session());
    app.close_node(tab);
    app.spawns.pending_trail_focus = Some(tab);
    app.poll_trail_focus();
    assert_eq!(app.spawns.pending_trail_focus, Some(tab), "hidden but live: keep waiting");
    app.reopen_node(tab);
    app.poll_trail_focus();
    assert_eq!((app.spawns.pending_trail_focus, app.focused), (None, Some(tab)));
    app.spawns.pending_trail_focus = Some(node(9999));
    app.poll_trail_focus();
    assert_eq!(app.spawns.pending_trail_focus, None, "a node that is gone is not waited for");
}

/// A live tab whose trail is a -> {b, c}, at c: Back's branch list holds b (entry 1).
fn tab_with_a_sibling(name: &str) -> (App, NodeId, Peer) {
    let mut app = app_on(&session(name), 1);
    let (tab, peer) = live_tab(&mut app, ViewKind::Webview2, "https://c/");
    assert!(app.save_session());
    let now = Instant::now();
    let mut h = NavHistory::visited(&["https://a/", "https://b/"]);
    assert_eq!(h.go(Dir::Back, true, false, now), NavAction::GoBack);
    h.observe("https://a/", "", false, true, now);
    h.observe("https://c/", "", false, false, now);
    app.scoped.nav_history.insert(tab, h);
    (app, tab, peer)
}

#[test]
fn a_branch_pick_navigates_the_tab() {
    let (mut app, tab, mut peer) = tab_with_a_sibling("trail-pick");
    app.trail_pick(tab, 1);
    assert!(peer.sent().iter().any(|m| matches!(m, HostToView::Navigate { url, .. } if url == "https://b/")));
}

/// Runs one frame of the global shortcuts with `key` pressed under `modifiers`.
fn shortcut_frame(app: &mut App, key: egui::Key, modifiers: egui::Modifiers) {
    let ctx = app.egui_ctx.clone();
    let event = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    let input = egui::RawInput { events: vec![event], ..Default::default() };
    let mut output = ctx.run_ui(input, |ui| app.handle_global_shortcuts(ui));
    output.textures_delta.clear();
}

#[test]
fn the_mouse_back_button_goes_back_on_the_focused_tab() {
    let (mut app, tab, mut peer) = tab_with_a_sibling("trail-side-buttons");
    app.focused = Some(tab);
    app.side_button_nav(WinitMouseButton::Middle);
    assert!(peer.sent().is_empty(), "only buttons 4 and 5 navigate");
    app.side_button_nav(WinitMouseButton::Back);
    let sent = peer.sent();
    assert!(
        sent.iter().any(|m| matches!(m, HostToView::GoBack))
            || sent.iter().any(|m| matches!(m, HostToView::Navigate { url, .. } if url == "https://a/")),
        "button 4 steps the tab back to a: {sent:?}"
    );
}

#[test]
fn alt_left_goes_back_and_alt_right_goes_forward_on_the_focused_tab() {
    let (mut app, tab, mut peer) = tab_with_a_sibling("trail-alt-keys");
    app.focused = Some(tab);
    shortcut_frame(&mut app, egui::Key::ArrowLeft, egui::Modifiers::NONE);
    assert!(peer.sent().is_empty(), "a plain arrow is not Back");
    shortcut_frame(&mut app, egui::Key::ArrowLeft, egui::Modifiers::ALT);
    let sent = peer.sent();
    assert!(
        sent.iter().any(|m| matches!(m, HostToView::GoBack))
            || sent.iter().any(|m| matches!(m, HostToView::Navigate { url, .. } if url == "https://a/")),
        "Alt+Left steps the tab back to a: {sent:?}"
    );
    // The engine reports the arrival; Forward is now offered and Alt+Right takes it.
    let h = app.scoped.nav_history.get_mut(&tab).unwrap();
    h.observe("https://a/", "", false, true, Instant::now() + std::time::Duration::from_secs(1));
    shortcut_frame(&mut app, egui::Key::ArrowRight, egui::Modifiers::ALT);
    let sent = peer.sent();
    assert!(
        sent.iter().any(|m| matches!(m, HostToView::GoForward))
            || sent.iter().any(|m| matches!(m, HostToView::Navigate { url, .. } if url == "https://c/")),
        "Alt+Right steps forward to c: {sent:?}"
    );
}

#[test]
fn a_plain_move_records_what_navigate_tab_records() {
    let (mut app, tab, _peer) = tab_with_a_sibling("trail-pick-books");
    app.trail_pick(tab, 1);
    assert_eq!(app.nodes.get(&tab).and_then(|n| n.as_tab()).map(|n| n.url.as_str()), Some("https://b/"));
    assert!(app.scoped.nav_history[&tab].move_pending(Instant::now()), "the trail's own move, not a typed one");
    assert_eq!(app.doc.mirror.url(tab), "https://b/", "the url is edited, so it is shared");
}

/// A move the engine never answers (a download, a 204) ends at its deadline with the tab back on the page it shows,
/// shared; a loading tab waits.
#[test]
fn a_move_with_no_report_reverts_the_tab_at_its_deadline() {
    let (mut app, tab, _peer) = tab_with_a_sibling("trail-move-expires");
    let now = Instant::now();
    app.trail_pick(tab, 1);
    app.expire_trail_moves(now);
    assert_eq!(tab_url(&app, tab), "https://b/", "inside its window");
    let late = now + std::time::Duration::from_secs(31);
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().loading = true;
    app.expire_trail_moves(late);
    assert_eq!(tab_url(&app, tab), "https://b/", "a loading tab waits");
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().loading = false;
    app.expire_trail_moves(late);
    assert_eq!((tab_url(&app, tab), app.doc.mirror.url(tab)), ("https://c/", "https://c/"));
    assert!(!app.scoped.nav_history[&tab].move_pending(late));
}

/// Urls in the browsing history, oldest first.
fn history_urls(app: &App) -> Vec<&str> {
    app.history.iter().map(|e| e.url.as_str()).collect()
}

/// A move's page goes into the browsing history when the engine reports it, not when it is sent.
#[test]
fn a_move_adds_its_history_row_when_it_arrives() {
    let (mut app, tab, _peer) = tab_with_a_sibling("trail-move-arrives-history");
    app.trail_pick(tab, 1);
    assert_eq!(history_urls(&app), Vec::<&str>::new(), "sent, not reached");
    report(&mut app, tab, "https://b/", false);
    assert_eq!(history_urls(&app), ["https://b/"]);
}

/// A move that never arrives, by its deadline, adds no row.
#[test]
fn a_reverted_move_leaves_no_history_row() {
    let (mut app, tab, _peer) = tab_with_a_sibling("trail-move-expires-history");
    app.trail_pick(tab, 1);
    app.expire_trail_moves(Instant::now() + std::time::Duration::from_secs(31));
    assert_eq!(history_urls(&app), Vec::<&str>::new());
}

/// A typed url replaced before it arrives adds no row; the one that arrives does.
#[test]
fn a_replaced_typed_url_leaves_no_history_row() {
    let (mut app, tab, _peer) = tab_with_a_sibling("trail-typed-replaced-history");
    app.navigate_tab(tab, "https://first/".into());
    app.navigate_tab(tab, "https://second/".into());
    report(&mut app, tab, "https://second/", false);
    assert_eq!(history_urls(&app), ["https://second/"]);
}

/// A typed url whose load ends where it began (an attachment, a 204) adds no row: not for itself, and not for the page
/// the tab never left.
#[test]
fn a_typed_url_that_ends_where_it_began_leaves_no_row() {
    let (mut app, tab, _peer) = tab_with_a_sibling("trail-typed-204-history");
    app.navigate_tab(tab, "https://file/".into());
    report(&mut app, tab, "https://c/", true);
    report(&mut app, tab, "https://c/", false);
    assert_eq!((tab_url(&app, tab), history_urls(&app)), ("https://c/", Vec::<&str>::new()));
}

/// Lands the parked spawn of `id` on a fake host.
fn land_spawn(app: &mut App, id: NodeId) -> Peer {
    let at = app.test_spawns.iter().position(|(spawn, _)| spawn.id == id).expect("the spawn is parked");
    let (spawn, generation) = app.test_spawns.remove(at);
    let (tab, peer) = crate::process_manager::ViewTab::fake(spawn.kind);
    let result = Ok(tab);
    app.handle_tab_spawn_result(crate::tabs::TabSpawnOutcome { spawn, generation, result, jar: Default::default() });
    peer
}

/// A new tab's first page is a visit: it goes into the browsing history when the engine reports it.
#[test]
fn a_new_tabs_first_page_adds_a_history_row() {
    let mut app = app_on(&session("trail-new-tab-history"), 1);
    let tab = app.spawn_tab_at("https://new/", egui::Vec2::ZERO, None, None);
    let _peer = land_spawn(&mut app, tab);
    report(&mut app, tab, "https://new/", true);
    report(&mut app, tab, "https://new/", false);
    assert_eq!(history_urls(&app), ["https://new/"]);
}

/// A tab woken on the page it already showed visits nothing: a one-page trail is not saved, so its trail is empty.
#[test]
fn a_woken_tabs_page_adds_no_history_row() {
    let mut app = app_on(&session("trail-wake-history"), 1);
    let tab = add(&mut app, Kind::Tab, sleeping_tab("https://slept/", "S"));
    app.wake_tab(tab, ViewKind::Webview2);
    let _peer = land_spawn(&mut app, tab);
    report(&mut app, tab, "https://slept/", true);
    report(&mut app, tab, "https://slept/", false);
    assert_eq!(history_urls(&app), Vec::<&str>::new());
}

/// A sent page whose engine is replaced before it reports is still a visit when the new engine reports it.
#[test]
fn a_sent_page_whose_engine_is_replaced_before_it_reports_adds_its_row() {
    let (mut app, tab, _peer) = tab_with_a_sibling("trail-typed-respawn-history");
    app.navigate_tab(tab, "https://typed/".into());
    app.handle_view_message(tab, ViewToHost::Crashed { reason: "boom".into() });
    let _new = land_spawn(&mut app, tab);
    report(&mut app, tab, "https://typed/", true);
    report(&mut app, tab, "https://typed/", false);
    assert_eq!(history_urls(&app), ["https://typed/"]);
}

/// A new tab whose engine is replaced before its first report: that report is still the first page's visit.
#[test]
fn a_new_tab_respawned_before_its_first_report_adds_its_row() {
    let mut app = app_on(&session("trail-new-tab-respawn-history"), 1);
    let tab = app.spawn_tab_at("https://new/", egui::Vec2::ZERO, None, None);
    let _peer = land_spawn(&mut app, tab);
    app.handle_view_message(tab, ViewToHost::Crashed { reason: "boom".into() });
    let _new = land_spawn(&mut app, tab);
    report(&mut app, tab, "https://new/", true);
    report(&mut app, tab, "https://new/", false);
    assert_eq!(history_urls(&app), ["https://new/"]);
}

/// `NavigationStateChanged` for `tab` at `url`.
fn report(app: &mut App, tab: NodeId, url: &str, loading: bool) {
    let msg = ViewToHost::NavigationStateChanged {
        url: url.into(),
        title: String::new(),
        can_go_back: true,
        can_go_forward: false,
        loading,
        user_started: None,
    };
    app.handle_view_message(tab, msg);
}

fn tab_url(app: &App, tab: NodeId) -> &str {
    app.nodes.get(&tab).and_then(|n| n.as_tab()).map_or("", |n| n.url.as_str())
}

/// The engine's leftover reports of the page a typed url left keep the typed url in the bar, and add nothing to the
/// global history; the arrival shows.
#[test]
fn a_typed_url_survives_the_origins_leftover_reports() {
    let (mut app, tab, _peer) = tab_with_a_sibling("trail-typed-leftover");
    app.navigate_tab(tab, "https://typed/".into());
    let history = app.history.len();
    report(&mut app, tab, "https://c/", false);
    report(&mut app, tab, "https://c/", true);
    assert_eq!((tab_url(&app, tab), app.history.len()), ("https://typed/", history));
    report(&mut app, tab, "https://typed/", false);
    assert_eq!(app.scoped.nav_history[&tab].entry_url(3), Some("https://typed/"));
}

/// A woken engine reports the page it woke at about 6 s after the move (`2026-11-07-navlog-back`): that's still stale.
#[test]
fn a_new_engines_report_of_the_url_a_move_left_is_stale_for_longer() {
    let (mut app, tab, _peer) = tab_with_a_sibling("trail-woken-origin");
    app.scoped.nav_history.get_mut(&tab).unwrap().view_reset("https://c/", Instant::now());
    app.trail_pick(tab, 1);
    let late = Instant::now() + std::time::Duration::from_secs(6);
    assert!(app.scoped.nav_history.get_mut(&tab).unwrap().observe("https://c/", "", true, false, late));
}

#[test]
fn an_idle_engines_report_of_the_url_a_move_left_is_real_after_the_window() {
    let (mut app, tab, _peer) = tab_with_a_sibling("trail-idle-origin");
    app.trail_pick(tab, 1);
    // Past the 30 s a move waits for its first report (`history::LOADING_WINDOW`).
    let late = Instant::now() + std::time::Duration::from_secs(31);
    assert!(!app.scoped.nav_history.get_mut(&tab).unwrap().observe("https://c/", "", true, false, late));
}

#[test]
fn open_as_card_opens_a_child_tab_and_leaves_the_trail() {
    let (mut app, tab, _peer) = tab_with_a_sibling("trail-promote");
    let before = app.scoped.nav_history[&tab].branches(Dir::Back);
    app.open_branch_as_card(tab, 1, None);
    let spawn = &app.test_spawns.last().unwrap().0;
    assert_eq!((spawn.url.as_str(), spawn.parent), ("https://b/", Some(tab)));
    assert_eq!(app.scoped.nav_history[&tab].branches(Dir::Back), before);
}

/// Every leaf shape in `output`, flattened.
fn leaves(output: &egui::FullOutput) -> Vec<egui::Shape> {
    fn walk(s: &egui::Shape, out: &mut Vec<egui::Shape>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            other => out.push(other.clone()),
        }
    }
    let mut out = Vec::new();
    output.shapes.iter().for_each(|s| walk(&s.shape, &mut out));
    out
}

fn anchor() -> egui::Rect {
    egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(20.0, 20.0))
}

/// One frame of the Back popup over `tab`; returns what it drew.
fn popup_run(app: &mut App, tab: NodeId, events: Vec<egui::Event>) -> egui::FullOutput {
    let ctx = app.egui_ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.build_trail_branches_popup(ui, Dir::Back, anchor(), tab, 1.0));
    output.textures_delta.clear();
    output
}

/// The popup's scene area in screen points: the area's rect inside the frame's 5-point margin.
fn scene_min(app: &App) -> egui::Pos2 {
    let id = egui::Id::new(("trail_branches_popup", AnchoredPopup::BackBranches));
    app.egui_ctx.memory(|m| m.area_rect(id)).expect("the popup's area").min + egui::vec2(5.0, 5.0)
}

fn open_back_popup(name: &str) -> (App, NodeId, Peer) {
    let (mut app, tab, peer) = tab_with_a_sibling(name);
    app.menus.open_popup = Some(AnchoredPopup::BackBranches);
    for _ in 0..3 {
        popup_run(&mut app, tab, vec![]); // measure, draw, settle the recentred camera
    }
    (app, tab, peer)
}

fn primary(at: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn the_branch_popup_draws_the_strips_cards_edges_and_grid() {
    let (mut app, tab, _peer) = open_back_popup("trail-popup-draw");
    let output = popup_run(&mut app, tab, vec![]);
    let shapes = leaves(&output);
    let accent = egui::epaint::ColorMode::Solid(crate::theme::accent(&app.egui_ctx.global_style().visuals));
    let curves = shapes.iter().filter(|s| matches!(s, egui::Shape::CubicBezier(_))).count();
    let on_path =
        shapes.iter().filter(|s| matches!(s, egui::Shape::CubicBezier(b) if b.stroke.color == accent)).count();
    let dots = shapes.iter().filter(|s| matches!(s, egui::Shape::Circle(_))).count();
    assert!(curves > 0, "the tree's lines are the level's bezier edges");
    assert!(on_path > 0, "the path to the cursor is drawn in the accent, as in the strip");
    assert!(dots > 0, "the graph's dot grid is behind the tree");
    let cards = crate::trail::strip::trail_cards(&app, tab, egui::Pos2::ZERO);
    let id = cards[1].id.widget();
    assert!(app.egui_ctx.read_response(id).is_some(), "a page is a real graph card");
    assert_eq!(app.menus.open_popup, Some(AnchoredPopup::BackBranches), "no click: it stays open");
}

#[test]
fn clicking_a_page_moves_the_tab_and_closes_the_popup() {
    let (mut app, tab, mut peer) = open_back_popup("trail-popup-click");
    let cards = crate::trail::strip::trail_cards(&app, tab, egui::Pos2::ZERO);
    let camera = app.menus.trail_canvas.as_ref().expect("the popup's camera").1.rect;
    // Scale 1 (the viewport is the camera's size): screen = scene origin + (world - camera origin).
    let at = scene_min(&app) + (cards[1].rect.center() - camera.min);
    popup_run(&mut app, tab, vec![egui::Event::PointerMoved(at)]);
    popup_run(&mut app, tab, vec![primary(at, true), primary(at, false)]);
    assert_eq!(app.menus.open_popup, None, "a pick closes the popup");
    assert!(peer.sent().iter().any(|m| matches!(m, HostToView::Navigate { url, .. } if url == "https://b/")));
    // The engine reports the arrival: the cursor is at b, so c is now its sibling.
    let h = app.scoped.nav_history.get_mut(&tab).unwrap();
    h.observe("https://b/", "", false, false, Instant::now() + std::time::Duration::from_secs(1));
    assert_eq!(h.branches(Dir::Back), [(2, "https://c/".to_string())]);
}

#[test]
fn dragging_empty_canvas_pans_the_popup_and_does_not_carry_a_page() {
    let (mut app, tab, _peer) = open_back_popup("trail-popup-pan");
    let before = app.menus.trail_canvas.as_ref().unwrap().1.rect.center();
    let start = scene_min(&app) + egui::vec2(3.0, 3.0); // inside the 8-point padding: empty canvas
    popup_run(&mut app, tab, vec![egui::Event::PointerMoved(start), primary(start, true)]);
    for step in 1..=4 {
        let at = start + egui::vec2(8.0 * step as f32, 0.0);
        popup_run(&mut app, tab, vec![egui::Event::PointerMoved(at)]);
    }
    popup_run(&mut app, tab, vec![primary(start + egui::vec2(32.0, 0.0), false)]);
    let after = app.menus.trail_canvas.as_ref().unwrap().1.rect.center();
    assert!(after.x < before.x - 10.0, "dragging right pans the view left: {before:?} -> {after:?}");
    assert!(app.interaction.dragging.is_none(), "nothing was carried");
}

#[test]
fn dragging_from_a_page_pans_the_popup_and_does_not_carry_it() {
    let (mut app, tab, _peer) = open_back_popup("trail-popup-pan-page");
    let before = app.menus.trail_canvas.as_ref().unwrap().1.rect.center();
    let start = page_centre(&app, tab, 1);
    popup_run(&mut app, tab, vec![egui::Event::PointerMoved(start), primary(start, true)]);
    for step in 1..=4 {
        let at = start + egui::vec2(8.0 * step as f32, 0.0);
        popup_run(&mut app, tab, vec![egui::Event::PointerMoved(at)]);
        assert!(app.interaction.dragging.is_none(), "no page is carried while dragging");
    }
    popup_run(&mut app, tab, vec![primary(start + egui::vec2(32.0, 0.0), false)]);
    let after = app.menus.trail_canvas.as_ref().unwrap().1.rect.center();
    assert!(after.x < before.x - 10.0, "a drag that starts on a page pans: {before:?} -> {after:?}");
}

#[test]
fn the_popup_recentres_on_every_opening_and_not_in_between() {
    let (mut app, tab, _peer) = open_back_popup("trail-popup-recentre");
    let first = app.menus.trail_canvas.as_ref().unwrap().1.rect;
    app.menus.trail_canvas.as_mut().unwrap().1.rect = first.translate(egui::vec2(40.0, 0.0)); // the user panned
    popup_run(&mut app, tab, vec![]);
    assert_ne!(app.menus.trail_canvas.as_ref().unwrap().1.rect.center(), first.center(), "later frames keep the pan");
    app.menus.open_popup = None;
    popup_run(&mut app, tab, vec![]);
    app.menus.open_popup = Some(AnchoredPopup::BackBranches);
    popup_run(&mut app, tab, vec![]);
    assert_eq!(app.menus.trail_canvas.as_ref().unwrap().1.rect, first, "reopened: back to the start");
}

#[test]
fn a_one_page_trail_opens_a_small_valid_popup() {
    let mut app = app_on(&session("trail-popup-one"), 1);
    let (tab, _peer) = live_tab(&mut app, ViewKind::Webview2, "https://a/");
    app.scoped.nav_history.insert(tab, NavHistory::visited(&["https://a/"]));
    app.menus.open_popup = Some(AnchoredPopup::BackBranches);
    for _ in 0..3 {
        popup_run(&mut app, tab, vec![]);
    }
    let id = egui::Id::new(("trail_branches_popup", AnchoredPopup::BackBranches));
    let rect = app.egui_ctx.memory(|m| m.area_rect(id)).expect("the popup's area");
    assert!(rect.width() >= 160.0 && rect.height() >= 60.0, "{rect:?}");
}

#[test]
fn a_long_trail_clamps_the_popup_and_starts_on_the_cursor_page() {
    let mut app = app_on(&session("trail-popup-long"), 1);
    let (tab, _peer) = live_tab(&mut app, ViewKind::Webview2, "https://0/");
    let urls: Vec<String> = (0..12).map(|i| format!("https://example.test/page-{i}")).collect();
    let refs: Vec<&str> = urls.iter().map(String::as_str).collect();
    app.scoped.nav_history.insert(tab, NavHistory::visited(&refs));
    app.menus.open_popup = Some(AnchoredPopup::BackBranches);
    for _ in 0..3 {
        popup_run(&mut app, tab, vec![]);
    }
    let id = egui::Id::new(("trail_branches_popup", AnchoredPopup::BackBranches));
    let rect = app.egui_ctx.memory(|m| m.area_rect(id)).expect("the popup's area");
    assert!(rect.width() <= 480.0 + 20.0 && rect.height() <= 240.0 + 20.0, "{rect:?}");
    let cards = crate::trail::strip::trail_cards(&app, tab, egui::Pos2::ZERO);
    let camera = app.menus.trail_canvas.as_ref().unwrap().1.rect;
    assert!(camera.contains(cards.last().unwrap().rect.center()), "the cursor page (the last) is in view");
    assert!(!camera.contains(cards[0].rect.center()), "the first page is off screen");
}

#[test]
fn the_trail_changing_under_an_open_popup_redraws_its_cards() {
    let (mut app, tab, _peer) = open_back_popup("trail-popup-changes");
    let old = crate::trail::strip::trail_cards(&app, tab, egui::Pos2::ZERO);
    let old_page = old[1].id.widget();
    assert!(app.egui_ctx.read_response(old_page).is_some(), "the old trail's page is registered");
    app.menus.trail_menu = Some((old[1].id, egui::pos2(50.0, 50.0)));
    // A replaced history is a new trail: its slot is new, so every old id names nothing.
    let urls: Vec<String> = (0..52).map(|i| format!("https://example.test/p{i}")).collect();
    let refs: Vec<&str> = urls.iter().map(String::as_str).collect();
    app.scoped.nav_history.insert(tab, NavHistory::visited(&refs));
    let cards = crate::trail::strip::trail_cards(&app, tab, egui::Pos2::ZERO);
    assert_eq!(cards.len(), 50);
    assert_ne!(cards[1].id, old[1].id, "the new trail has its own slot, so the old ids are retired");
    for _ in 0..2 {
        popup_run(&mut app, tab, vec![]);
    }
    let drawn = |c: &&crate::level::CardEntry| app.egui_ctx.read_response(c.id.widget()).is_some();
    assert!(cards.iter().any(|c| drawn(&c)), "the new trail's pages are registered");
    assert!(app.menus.trail_menu.is_none(), "a menu on a retired page closes");
}

#[test]
fn the_popup_start_rect_centres_a_fitting_tree_and_the_cursor_of_a_long_one() {
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 80.0));
    let view = egui::vec2(200.0, 100.0);
    let cursor = egui::Rect::from_min_size(egui::pos2(900.0, 0.0), egui::vec2(10.0, 10.0));
    assert_eq!(popup_start_rect(bounds, Some(cursor), view).center(), bounds.center(), "fits: the whole tree");
    let long = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 80.0));
    assert_eq!(popup_start_rect(long, Some(cursor), view).center(), cursor.center(), "does not fit: the cursor");
    assert_eq!(popup_start_rect(long, None, view).center(), long.center(), "no cursor: the middle");
    assert_eq!(popup_start_rect(long, Some(cursor), view).size(), view);
}

/// A secondary press and release at `at`.
fn right_click(at: egui::Pos2) -> Vec<egui::Event> {
    let secondary = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    vec![egui::Event::PointerMoved(at), secondary(true), secondary(false)]
}

fn page_centre(app: &App, tab: NodeId, entry: usize) -> egui::Pos2 {
    let cards = crate::trail::strip::trail_cards(app, tab, egui::Pos2::ZERO);
    let camera = app.menus.trail_canvas.as_ref().expect("the popup's camera").1.rect;
    scene_min(app) + (cards[entry].rect.center() - camera.min)
}

#[test]
fn a_right_click_on_a_page_opens_its_menu_in_tab_view_and_keeps_the_popup_open() {
    let (mut app, tab, _peer) = open_back_popup("trail-popup-menu");
    app.view_mode = crate::ViewMode::Item; // the popup lives in Tab view, where no strip hosts the menu
    let at = page_centre(&app, tab, 1);
    popup_run(&mut app, tab, vec![egui::Event::PointerMoved(at)]);
    popup_run(&mut app, tab, right_click(at));
    let (id, _) = app.menus.trail_menu.expect("the page's menu is open");
    assert!(crate::trail::strip::is_page_id(id), "{id}");
    for _ in 0..3 {
        popup_run(&mut app, tab, vec![]);
    }
    assert!(app.menus.trail_menu.is_some(), "the popup keeps the menu alive in Tab view");
    assert_eq!(app.menus.open_popup, Some(AnchoredPopup::BackBranches));
}

#[test]
fn a_click_that_closes_the_menu_from_outside_does_not_also_close_the_popup() {
    let (mut app, tab, _peer) = open_back_popup("trail-popup-menu-outside");
    app.view_mode = crate::ViewMode::Item;
    let at = page_centre(&app, tab, 1);
    popup_run(&mut app, tab, vec![egui::Event::PointerMoved(at)]);
    popup_run(&mut app, tab, right_click(at));
    for _ in 0..2 {
        popup_run(&mut app, tab, vec![]);
    }
    let away = egui::pos2(700.0, 500.0);
    popup_run(&mut app, tab, vec![egui::Event::PointerMoved(away), primary(away, true), primary(away, false)]);
    assert!(app.menus.trail_menu.is_none(), "the click closed the menu");
    assert_eq!(app.menus.open_popup, Some(AnchoredPopup::BackBranches), "and only the menu");
    popup_run(&mut app, tab, vec![egui::Event::PointerMoved(away), primary(away, true), primary(away, false)]);
    assert_eq!(app.menus.open_popup, None, "the next click outside closes the popup");
}

#[test]
fn the_popup_centres_the_cursor_page_once_per_opening_not_every_frame() {
    let ctx = egui::Context::default();
    let which = AnchoredPopup::BackBranches;
    assert!(popup_centres_cursor(&ctx, which, true), "the first frame open");
    assert!(!popup_centres_cursor(&ctx, which, true), "later frames leave the user's scrolling alone");
    assert!(!popup_centres_cursor(&ctx, which, false), "closed");
    assert!(popup_centres_cursor(&ctx, which, true), "opened again");
}

#[test]
fn the_page_menu_draws_over_the_popups_pages() {
    let (mut app, tab, _peer) = open_back_popup("trail-popup-layers");
    app.view_mode = crate::ViewMode::Item;
    let at = page_centre(&app, tab, 1);
    popup_run(&mut app, tab, vec![egui::Event::PointerMoved(at)]);
    popup_run(&mut app, tab, right_click(at));
    for _ in 0..2 {
        popup_run(&mut app, tab, vec![]);
    }
    let top = app.egui_ctx.layer_id_at(at + egui::vec2(6.0, 6.0)).expect("a layer under the menu");
    assert_eq!(top.id, egui::Id::new("trail_page_menu"), "the menu is the topmost layer, not the scene: {top:?}");
}

#[test]
fn a_scroll_over_the_popup_moves_its_camera() {
    let (mut app, tab, _peer) = open_back_popup("trail-popup-scroll");
    let before = app.menus.trail_canvas.as_ref().unwrap().1.rect;
    let at = page_centre(&app, tab, 1);
    popup_run(&mut app, tab, vec![egui::Event::PointerMoved(at)]);
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        phase: egui::TouchPhase::Move,
        delta: egui::vec2(0.0, -30.0),
        modifiers: egui::Modifiers::NONE,
    };
    popup_run(&mut app, tab, vec![wheel]);
    let after = app.menus.trail_canvas.as_ref().unwrap().1.rect;
    assert_ne!(after, before, "the popup took the scroll");
}

#[test]
fn closing_the_popup_over_a_hovered_page_leaves_no_stale_hover() {
    let (mut app, tab, _peer) = open_back_popup("trail-popup-hover");
    let at = page_centre(&app, tab, 1);
    popup_run(&mut app, tab, vec![egui::Event::PointerMoved(at)]);
    popup_run(&mut app, tab, vec![]);
    assert!(app.interaction.hovered.is_some_and(crate::trail::strip::is_page_id), "hovering");
    app.menus.open_popup = None;
    for _ in 0..3 {
        popup_run(&mut app, tab, vec![]);
    }
    assert_eq!(app.interaction.hovered, None, "the closed popup's page is no longer hovered");
}

/// One frame of the whole UI with `events`.
fn ui_frame(app: &mut App, events: Vec<egui::Event>) {
    let ctx = app.egui_ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.build_ui(ui));
    output.textures_delta.clear();
}

#[test]
fn escape_closes_an_open_page_menu_and_leaves_the_popup() {
    let (mut app, tab, _peer) = open_back_popup("trail-popup-escape");
    app.view_mode = crate::ViewMode::Item;
    let at = page_centre(&app, tab, 1);
    popup_run(&mut app, tab, vec![egui::Event::PointerMoved(at)]);
    popup_run(&mut app, tab, right_click(at));
    // the full UI hosts no popup here: this tests only build_ui's guard
    ui_frame(&mut app, vec![key(egui::Key::Escape)]);
    assert!(app.menus.trail_menu.is_none(), "Escape closed the menu");
    assert_eq!(app.menus.open_popup, Some(AnchoredPopup::BackBranches), "and only the menu");
    ui_frame(&mut app, vec![key(egui::Key::Escape)]);
    assert_eq!(app.menus.open_popup, None, "the next Escape closes the popup");
}

#[test]
fn a_page_menu_nothing_draws_is_dropped() {
    let (mut app, tab, _peer) = open_back_popup("trail-popup-stale-menu");
    app.view_mode = crate::ViewMode::Item;
    let id = crate::trail::strip::trail_cards(&app, tab, egui::Pos2::ZERO)[1].id;
    app.menus.open_popup = None;
    app.menus.trail_menu = Some((id, egui::pos2(50.0, 50.0)));
    ui_frame(&mut app, vec![]);
    assert!(app.menus.trail_menu.is_none(), "no strip and no popup drew it, so it must not wait for the next one");
}

#[test]
fn the_popup_recentres_when_the_trail_is_renumbered_under_it() {
    let (mut app, tab) = long_trail_popup("trail-popup-recentre-epoch");
    let urls: Vec<String> = (0..52).map(|i| format!("https://example.test/p{i}")).collect();
    let refs: Vec<&str> = urls.iter().map(String::as_str).collect();
    app.scoped.nav_history.insert(tab, NavHistory::visited(&refs));
    for _ in 0..3 {
        popup_run(&mut app, tab, vec![]);
    }
    let cards = crate::trail::strip::trail_cards(&app, tab, egui::Pos2::ZERO);
    let camera = app.menus.trail_canvas.as_ref().unwrap().1.rect;
    assert!(camera.contains(cards.last().unwrap().rect.center()), "the cursor page is in view again");
}

fn long_trail_popup(name: &str) -> (App, NodeId) {
    let mut app = app_on(&session(name), 1);
    let (tab, _peer) = live_tab(&mut app, ViewKind::Webview2, "https://0/");
    let urls: Vec<String> = (0..12).map(|i| format!("https://example.test/page-{i}")).collect();
    let refs: Vec<&str> = urls.iter().map(String::as_str).collect();
    app.scoped.nav_history.insert(tab, NavHistory::visited(&refs));
    app.menus.open_popup = Some(AnchoredPopup::BackBranches);
    for _ in 0..3 {
        popup_run(&mut app, tab, vec![]);
    }
    (app, tab)
}

fn card_id(app: &App, tab: NodeId, entry: usize) -> egui::Id {
    let cards = crate::trail::strip::trail_cards(app, tab, egui::Pos2::ZERO);
    cards[entry].id.widget()
}

#[test]
fn tab_steps_through_the_popups_pages_and_pans_an_off_screen_one_into_view() {
    let (mut app, tab) = long_trail_popup("trail-popup-tab");
    let (first, second) = (card_id(&app, tab, 0), card_id(&app, tab, 1));
    app.egui_ctx.memory_mut(|m| m.request_focus(first));
    popup_run(&mut app, tab, vec![]);
    assert!(app.egui_ctx.memory(|m| m.has_focus(first)), "the first page holds focus");
    popup_run(&mut app, tab, vec![key(egui::Key::Tab)]);
    assert!(app.egui_ctx.memory(|m| m.has_focus(second)), "Tab moved to the next page");
    popup_run(&mut app, tab, vec![]);
    let camera = &app.menus.trail_canvas.as_ref().unwrap().1;
    assert!(
        camera.tween.is_some()
            || camera.rect.contains(crate::trail::strip::trail_cards(&app, tab, egui::Pos2::ZERO)[1].rect.center()),
        "the off-screen page is panned into view"
    );
}

#[test]
fn enter_on_a_focused_page_picks_it_and_shift_f10_opens_its_menu() {
    let (mut app, tab) = long_trail_popup("trail-popup-enter");
    app.view_mode = crate::ViewMode::Item;
    let second = card_id(&app, tab, 1);
    app.egui_ctx.memory_mut(|m| m.request_focus(second));
    popup_run(&mut app, tab, vec![]);
    let shift_f10 = egui::Event::Key {
        key: egui::Key::F10,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::SHIFT,
    };
    popup_run(&mut app, tab, vec![shift_f10]);
    assert!(app.menus.trail_menu.is_some(), "Shift+F10 opens the page menu");
    app.menus.trail_menu = None;
    popup_run(&mut app, tab, vec![key(egui::Key::Enter)]);
    assert_eq!(app.menus.open_popup, None, "Enter picked the page and closed the popup");
}

/// Back, forward and a plain move are the user's loads: each renews the page's turn, and a move that goes nowhere
/// does not.
#[test]
fn a_history_move_renews_the_turn() {
    use crate::trail::history::NavAction;
    let (mut app, tab, _peer) = tab_with_a_sibling("trail-move-turn");
    let spent = |app: &mut App| {
        let page = app.committed_url(tab);
        app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().turn.spend(&page, Instant::now())
    };
    assert_eq!(spent(&mut app), None);
    for (what, action) in [
        ("back", NavAction::GoBack),
        ("forward", NavAction::GoForward),
        ("a plain move", NavAction::Navigate("https://x/".into())),
    ] {
        app.send_nav_action(tab, action);
        assert_eq!(spent(&mut app), Some(false), "{what}");
    }
    app.send_nav_action(tab, NavAction::None);
    assert_eq!(spent(&mut app), None, "a move that goes nowhere");
}
