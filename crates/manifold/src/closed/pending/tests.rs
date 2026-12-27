use super::*;
use crate::process_manager::{AskOrigin, FakePeer, ViewKind};
use crate::session_sync::tests::{add_group, add_note, app_on, closed_ids, live_tab, sleeping_tab};
use crate::view_modes::ViewMode;
use manifold_view_protocol::{Ask, DialogKind, PageState, ViewToHost};
use std::time::Duration;

fn app(name: &str) -> App {
    app_on(&store::testutil::temp_dir(name).join("session.mnf"), 1)
}

/// A live tab in an app whose first tab is focused in Tab view.
fn tab(app: &mut App, url: &str) -> (NodeId, FakePeer) {
    live_tab(app, ViewKind::Servo, url)
}

fn reply(app: &mut App, tab: NodeId, guard: Option<bool>) {
    let state = PageState { scroll_x: 0.0, scroll_y: 0.0, dirty_form: false, leave_guard: guard };
    app.handle_view_message(tab, ViewToHost::PageState(state));
}

fn probes(peer: &mut FakePeer) -> usize {
    peer.sent().iter().filter(|m| matches!(m, HostToView::QueryPageState { leave_guard: true })).count()
}

fn shutdowns(peer: &mut FakePeer) -> usize {
    peer.sent().iter().filter(|m| matches!(m, HostToView::Shutdown)).count()
}

fn leave() -> Ask {
    Ask::Dialog { message: String::new(), kind: DialogKind::Leave, origin: None }
}

fn asks_close(app: &App, id: NodeId) -> bool {
    app.nodes.get(&id).and_then(|n| n.as_tab()).is_some_and(|t| t.tab.has_close_question())
}

fn advance(app: &mut App) {
    app.advance_pending_closes(Instant::now());
}

#[test]
fn a_close_with_no_live_tab_closes_at_once() {
    let mut app = app("close-no-live");
    let note = add_note(&mut app, "kept");
    let group = add_group(&mut app, "G");
    app.close_nodes([note, group]);
    let mut closed = closed_ids(&app);
    closed.sort();
    let mut want = vec![note, group];
    want.sort();
    assert_eq!(closed, want);
    assert!(app.scoped.pending_closes.is_empty());
}

#[test]
fn a_close_probes_each_live_tab_and_waits() {
    let mut app = app("close-probes");
    let (a, mut pa) = tab(&mut app, "https://a/");
    app.close_node(a);
    assert_eq!(probes(&mut pa), 1, "the host got the guard query");
    assert!(app.nodes.contains_key(&a), "the card is still there");
    assert!(closed_ids(&app).is_empty());
    reply(&mut app, a, Some(false));
    advance(&mut app);
    assert!(!app.nodes.contains_key(&a));
    assert_eq!(closed_ids(&app), [a]);
}

#[test]
fn an_unanswered_probe_closes_after_the_timeout() {
    let mut app = app("close-timeout");
    let (a, _pa) = tab(&mut app, "https://a/");
    app.close_node(a);
    let sent = app.scoped.pending_closes[0].waiting[&a];
    app.advance_pending_closes(sent + PENDING_TIMEOUT - Duration::from_millis(1));
    assert!(app.nodes.contains_key(&a), "still waiting");
    app.advance_pending_closes(sent + PENDING_TIMEOUT);
    assert!(!app.nodes.contains_key(&a));
    assert_eq!(closed_ids(&app), [a]);
}

#[test]
fn a_tab_holding_an_engine_dialog_is_ready_at_once() {
    let mut app = app("close-dialog");
    let (a, mut pa) = tab(&mut app, "https://a/");
    let alert = Ask::Dialog { message: "m".into(), kind: DialogKind::Alert, origin: None };
    app.nodes.get_mut(&a).and_then(|n| n.as_tab_mut()).unwrap().tab.receive_ask(1, alert, "");
    app.close_node(a);
    assert_eq!(probes(&mut pa), 0, "no query sent");
    assert_eq!(closed_ids(&app), [a]);
}

#[test]
fn a_guarded_tab_is_asked_and_opened() {
    let mut app = app("close-guarded");
    let (a, _pa) = tab(&mut app, "https://a/");
    let (b, _pb) = tab(&mut app, "https://b/");
    app.view_mode = ViewMode::Graph;
    app.focused = Some(a);
    app.close_node(b);
    reply(&mut app, b, Some(true));
    advance(&mut app);
    let front = app.nodes.get(&b).and_then(|n| n.as_tab()).unwrap().tab.asks.front().unwrap();
    assert_eq!((front.origin, &front.ask), (AskOrigin::Close, &leave()));
    assert_eq!(app.focused, Some(b));
    assert!(app.showing_tab_view(), "opened in Tab view");
    assert!(app.nodes.contains_key(&b), "nothing closed before the answer");
    app.close_answered(b, true);
    assert!(!app.nodes.contains_key(&b));
    assert_eq!(closed_ids(&app), [b]);
}

#[test]
fn stay_on_any_question_abandons_the_whole_close() {
    let mut app = app("close-stay");
    let (a, mut pa) = tab(&mut app, "https://a/");
    let (b, mut pb) = tab(&mut app, "https://b/");
    let note = add_note(&mut app, "n");
    app.close_nodes([a, b, note]);
    for t in [a, b] {
        reply(&mut app, t, Some(true));
    }
    advance(&mut app);
    let (first, second) = if a < b { (a, b) } else { (b, a) };
    app.close_answered(first, true);
    assert!(asks_close(&app, second), "the second is asked next");
    app.close_answered(second, false);
    for id in [a, b, note] {
        assert!(app.nodes.contains_key(&id));
    }
    assert!(app.scoped.pending_closes.is_empty());
    assert!(closed_ids(&app).is_empty());
    assert!(!asks_close(&app, first) && !asks_close(&app, second));
    assert_eq!(shutdowns(&mut pa) + shutdowns(&mut pb), 0, "no engine was told to go");
}

#[test]
fn questions_come_one_at_a_time_in_sorted_order() {
    let mut app = app("close-sorted");
    let (a, _pa) = tab(&mut app, "https://a/");
    let (b, _pb) = tab(&mut app, "https://b/");
    app.close_nodes([a, b]);
    let (first, second) = if a < b { (a, b) } else { (b, a) };
    reply(&mut app, second, Some(true));
    reply(&mut app, first, Some(true));
    advance(&mut app);
    assert!(asks_close(&app, first) && !asks_close(&app, second));
    advance(&mut app);
    assert!(!asks_close(&app, second), "still one at a time");
    app.close_answered(first, true);
    assert!(asks_close(&app, second) && !asks_close(&app, first));
}

#[test]
fn a_reply_with_no_close_or_none_goes_on_as_today() {
    let mut app = app("close-none");
    let (a, _pa) = tab(&mut app, "https://a/");
    reply(&mut app, a, Some(true));
    assert!(app.nodes.contains_key(&a) && app.scoped.pending_closes.is_empty(), "no close: ignored");
    app.scoped.pending_sleeps.insert(
        a,
        crate::tabs::sleep::state::PendingSleep {
            why: crate::tabs::sleep::state::SleepWhy::Manual,
            sent: Instant::now(),
        },
    );
    reply(&mut app, a, None);
    assert!(app.scoped.pending_sleeps.is_empty(), "None reached finish_sleep");
}

#[test]
fn closing_again_merges_into_the_pending_close() {
    let mut app = app("close-again");
    let g = add_group(&mut app, "G");
    let (a, mut pa) = tab(&mut app, "https://a/");
    let (b, mut pb) = tab(&mut app, "https://b/");
    app.edit_group(a, Some(g));
    app.edit_group(b, Some(g));
    app.close_node(a);
    reply(&mut app, a, Some(true));
    advance(&mut app);
    assert!(asks_close(&app, a));
    app.view_mode = ViewMode::Graph;
    app.close_node(g);
    assert_eq!(app.scoped.pending_closes.len(), 1, "one close");
    assert_eq!(probes(&mut pa), 1, "a was probed once");
    assert_eq!(probes(&mut pb), 1, "only the new tab was probed");
    assert!(app.showing_tab_view() && app.focused == Some(a), "the question shows again");
}

#[test]
fn a_host_that_goes_while_its_leave_shows_counts_as_ready() {
    let mut app = app("close-host-gone");
    let (a, _pa) = tab(&mut app, "https://a/");
    app.close_node(a);
    reply(&mut app, a, Some(true));
    advance(&mut app);
    assert!(asks_close(&app, a));
    app.nodes.get_mut(&a).unwrap().runtime = sleeping_tab("https://a/", "");
    advance(&mut app);
    assert!(app.scoped.pending_closes.is_empty());
    assert_eq!(closed_ids(&app), [a]);
}

#[test]
fn a_dialog_that_arrives_while_waiting_makes_the_tab_ready() {
    let mut app = app("close-dialog-late");
    let (a, _pa) = tab(&mut app, "https://a/");
    let (b, _pb) = tab(&mut app, "https://b/");
    app.close_nodes([a, b]);
    let (first, second) = if a < b { (a, b) } else { (b, a) };
    for t in [first, second] {
        reply(&mut app, t, Some(true));
    }
    advance(&mut app);
    assert!(asks_close(&app, first));
    let alert = Ask::Dialog { message: "m".into(), kind: DialogKind::Alert, origin: None };
    app.nodes.get_mut(&first).and_then(|n| n.as_tab_mut()).unwrap().tab.receive_ask(9, alert, "");
    advance(&mut app);
    assert!(!asks_close(&app, first), "its question went");
    assert!(asks_close(&app, second), "the next one is asked");
    assert_eq!(app.scoped.pending_closes[0].guarded, [second]);
}

#[test]
fn an_abandoned_close_removes_its_question() {
    let mut app = app("close-abandoned");
    let (a, _pa) = tab(&mut app, "https://a/");
    app.close_node(a);
    reply(&mut app, a, Some(true));
    advance(&mut app);
    assert!(asks_close(&app, a));
    app.scoped.pending_closes.clear();
    advance(&mut app);
    assert!(!asks_close(&app, a));
    assert!(app.nodes.contains_key(&a));
}

#[test]
fn finishing_shuts_the_tabs_down_once() {
    let mut app = app("close-finish");
    let (a, mut pa) = tab(&mut app, "https://a/");
    let (b, mut pb) = tab(&mut app, "https://b/");
    app.close_nodes([b, a]);
    for t in [a, b] {
        reply(&mut app, t, Some(false));
    }
    advance(&mut app);
    for peer in [&mut pa, &mut pb] {
        let sent = peer.sent();
        assert_eq!(sent.iter().filter(|m| matches!(m, HostToView::Shutdown)).count(), 1);
        assert!(matches!(sent.last(), Some(HostToView::Shutdown)), "nothing after it");
    }
    assert_eq!(closed_ids(&app).len(), 2);
}

#[test]
fn a_reply_while_a_cookie_pull_is_pending_still_reaches_the_close() {
    let mut app = app("close-cookies");
    let (a, _pa) = live_tab(&mut app, ViewKind::Webview2, "https://a/");
    app.pull_cookies(a, false);
    app.close_node(a);
    reply(&mut app, a, Some(false));
    assert!(app.cookies.cookie_holds.is_empty(), "not held for the pull");
    advance(&mut app);
    assert!(!app.nodes.contains_key(&a));
}

#[test]
fn a_selected_group_and_its_member_close_as_one() {
    let mut app = app("close-group-member");
    let g = add_group(&mut app, "G");
    let (a, mut pa) = tab(&mut app, "https://a/");
    app.edit_group(a, Some(g));
    app.close_nodes([a, g]);
    assert_eq!(probes(&mut pa), 1);
    reply(&mut app, a, Some(false));
    advance(&mut app);
    assert_eq!(closed_ids(&app), [g], "only the group has a closed root");
    app.reopen_node(g);
    assert!(app.nodes.contains_key(&a), "the member comes back with its group: nothing closed or destroyed it twice");
}

/// A root that was removed while its close waited is skipped, not closed: `close_node_now` on it would still flush the
/// creates that are pending (a save the finished close has no business making).
#[test]
fn a_root_unlinked_while_the_close_waits_is_skipped_at_finishing() {
    let mut app = app("close-unlinked");
    let (a, _pa) = tab(&mut app, "https://a/");
    app.save_session();
    app.close_node(a);
    app.remove_node(a);
    let fresh = add_note(&mut app, "made this tick");
    assert!(app.doc.writes.has_creates(), "{fresh} is waiting to be saved");
    advance(&mut app);
    assert!(app.scoped.pending_closes.is_empty());
    assert!(app.doc.writes.has_creates(), "nothing was closed, so nothing was flushed");
}

/// A new tab splits off, still starting, and Ctrl+W closes it: its pane goes at once, and its engine when it lands.
#[test]
fn a_tab_still_starting_closes_at_once_and_stays_closed_when_it_lands() {
    for store in [true, false] {
        let mut app = if store { app("close-starting") } else { App::default() };
        let (a, _pa) = tab(&mut app, "https://a/");
        app.focus_tab(a);
        app.split_in(a, crate::panes::Axis::Row, ViewKind::Servo);
        let new = app.focused.unwrap();
        assert!(!app.nodes.contains_key(&new), "still starting");
        app.close_focused_tab_shortcut();
        assert_eq!((app.shown_panes(), app.focused), (vec![a], Some(a)), "store: {store}");
        assert!(app.showing_tab_view() && !app.layouts.contains(new));
        let _peers = crate::session_sync::tests::land_spawns(&mut app);
        assert!(!app.nodes.contains_key(&new), "it does not come back");
        assert_eq!((app.focused, app.camera.reveal), (Some(a), None));
        if store {
            assert_eq!(closed_ids(&app), [new], "reopened like any other");
            app.reopen_node(new);
            assert!(app.nodes.contains_key(&new));
        }
    }
}

#[test]
fn a_reconnecting_pane_closes_at_once() {
    let mut app = app("close-reconnecting");
    let (a, _pa) = tab(&mut app, "https://a/");
    let (b, _pb) = tab(&mut app, "https://b/");
    app.layouts.place(a, crate::panes::Axis::Row, b);
    app.focus_tab(b);
    assert!(app.restart_view(b));
    app.close_focused_tab_shortcut();
    assert_eq!((app.shown_panes(), app.focused), (vec![a], Some(a)));
    let _peers = crate::session_sync::tests::land_spawns(&mut app);
    assert!(!app.nodes.contains_key(&b));
    assert_eq!(closed_ids(&app), [b]);
}

/// The question is answered from the keyboard, so its pane takes the focus even when it is already on screen.
#[test]
fn a_question_in_another_pane_takes_the_focus() {
    let mut app = app("close-other-pane");
    let (a, _pa) = tab(&mut app, "https://a/");
    let (b, _pb) = tab(&mut app, "https://b/");
    app.layouts.place(a, crate::panes::Axis::Row, b);
    app.focus_tab(a);
    app.sync_tab_visibility(false, Instant::now());
    app.close_node(b);
    reply(&mut app, b, Some(true));
    advance(&mut app);
    assert!(app.tab_shows_ask(b));
    assert_eq!((app.focused, app.shown_panes()), (Some(b), vec![a, b]));
}
