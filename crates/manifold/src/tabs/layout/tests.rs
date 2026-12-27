//! Layouts on App: what is shown, woken and focused as panes come and go.

use super::*;
use crate::card_id::testutil::node;
use crate::panes::Axis::{Column, Row};
use crate::session_sync::tests::{add, app_on, live_tab, sleeping_tab, Peer};
use crate::store::model::Kind;
use crate::store::testutil::temp_dir;
use crate::tabs::{LeftClosed, SleepWhy};

fn live(app: &mut App, url: &str) -> (NodeId, Peer) {
    live_tab(app, ViewKind::Webview2, url)
}

/// `n` live tabs side by side in Tab view, the first focused.
fn row_of(app: &mut App, n: usize) -> Vec<NodeId> {
    let tabs: Vec<NodeId> = (0..n).map(|i| live(app, &format!("https://{i}/")).0).collect();
    for pair in tabs.windows(2) {
        app.layouts.place(pair[0], Row, pair[1]);
    }
    app.focus_tab(tabs[0]);
    tabs
}

fn failed(app: &App, id: NodeId) -> bool {
    app.nodes[&id].as_unloaded().is_some_and(|t| matches!(t.state, UnloadedState::Failed(_)))
}

fn spawned(app: &App) -> Vec<NodeId> {
    app.test_spawns.iter().map(|(s, _)| s.id).collect()
}

/// Lands every parked spawn as a failure.
fn fail_all(app: &mut App) {
    for (spawn, generation) in std::mem::take(&mut app.test_spawns) {
        let result = Err(std::io::Error::other("no engine").into());
        app.handle_tab_spawn_result(TabSpawnOutcome { spawn, generation, result, jar: Default::default() });
    }
}

#[test]
fn showing_a_layout_wakes_its_sleeping_tabs_and_not_a_failed_one() {
    let mut app = App::default();
    let (a, _peer) = live(&mut app, "https://a/");
    let asleep = add(&mut app, Kind::Tab, sleeping_tab("https://b/", "B"));
    let broken = add(&mut app, Kind::Tab, sleeping_tab("https://c/", "C"));
    app.wake_tab(broken, ViewKind::Webview2);
    fail_all(&mut app);
    app.layouts.place(a, Row, asleep);
    app.layouts.place(asleep, Column, broken);
    app.view_mode = ViewMode::Graph;
    app.wake_shown();
    assert!(spawned(&app).is_empty(), "the graph shows no pane");
    app.focus_tab(a);
    app.wake_shown();
    app.wake_shown();
    assert_eq!(spawned(&app), [asleep]);
    assert!(failed(&app, broken));
}

#[test]
fn closing_the_focused_pane_focuses_the_next_and_stays_in_tab_view() {
    let mut app = App::default();
    let tabs = row_of(&mut app, 3);
    app.focus_tab(tabs[1]);
    app.close_pane();
    assert_eq!((app.focused, app.view_mode), (Some(tabs[2]), ViewMode::Item));
    assert_eq!(app.shown_panes(), [tabs[0], tabs[2]]);
    assert!(app.nodes.contains_key(&tabs[1]), "it stays a card");

    // Closing the tab itself does the same, and removes the card.
    app.destroy_tab(tabs[2]);
    assert_eq!((app.focused, app.view_mode), (Some(tabs[0]), ViewMode::Item));
    app.destroy_tab(tabs[0]);
    assert_eq!((app.focused, app.view_mode), (None, ViewMode::Graph), "the last tab of Tab view");
}

#[test]
fn closing_one_of_two_panes_leaves_a_lone_tab() {
    let mut app = App::default();
    let tabs = row_of(&mut app, 2);
    app.close_pane();
    assert_eq!(app.shown_panes(), [tabs[1]]);
    assert!(!app.layouts.contains(tabs[1]), "one pane is no layout");
    app.close_pane();
    assert_eq!((app.focused, app.view_mode), (Some(tabs[1]), ViewMode::Item), "nothing to close");
}

#[test]
fn opening_another_tab_keeps_the_layout_for_later() {
    let mut app = App::default();
    let tabs = row_of(&mut app, 2);
    let (other, _peer) = live(&mut app, "https://other/");
    app.focus_tab(other);
    assert_eq!(app.shown_panes(), [other]);
    app.focus_tab(tabs[1]);
    assert_eq!(app.shown_panes(), tabs);
    app.leave_to_graph();
    assert!(app.shown_panes().is_empty(), "leaving");
    app.transition = None;
    app.view_mode = ViewMode::Graph;
    app.focus_tab(tabs[0]);
    assert_eq!(app.shown_panes(), tabs);
}

#[test]
fn graph_arrows_leave_layouts_alone() {
    let mut app = App::default();
    let tabs = row_of(&mut app, 2);
    let (other, _peer) = live(&mut app, "https://other/");
    for (i, id) in [tabs[0], tabs[1], other].into_iter().enumerate() {
        app.layout.insert(id, egui::vec2(i as f32 * 500.0, 0.0));
    }
    let before = app.layouts.clone();
    app.view_mode = ViewMode::Graph;
    app.move_graph_focus(egui::vec2(1.0, 0.0));
    app.move_graph_focus(egui::vec2(1.0, 0.0));
    assert_eq!(app.focused, Some(other));
    assert_eq!(app.layouts, before);
}

#[test]
fn a_crashed_pane_keeps_its_place() {
    let mut app = App::default();
    let tabs = row_of(&mut app, 2);
    assert!(app.restart_view(tabs[1]));
    assert_eq!(app.shown_panes(), tabs, "while it restarts");
    fail_all(&mut app);
    assert!(failed(&app, tabs[1]));
    assert_eq!(app.shown_panes(), tabs, "and when it could not");
    app.leave_failed_card(tabs[0], "keeps crashing", LeftClosed::KeepsCrashing);
    assert_eq!(app.shown_panes(), tabs);
}

#[test]
fn a_shown_pane_is_not_put_to_sleep() {
    let mut app = App::default();
    let tabs = row_of(&mut app, 2);
    let on_screen =
        |app: &App| app.tab_idle_views().into_iter().filter(|v| v.on_screen).map(|v| v.id).collect::<Vec<_>>();
    assert!(!app.request_sleep(tabs[1], SleepWhy::Manual));
    assert_eq!(on_screen(&app).len(), 2);
    app.leave_to_graph();
    assert!(!app.request_sleep(tabs[1], SleepWhy::Manual), "nor while its layout leaves for the graph");
    app.transition = None;
    app.view_mode = ViewMode::Graph;
    assert!(on_screen(&app).is_empty(), "the graph holds no pane awake");
    assert!(app.request_sleep(tabs[1], SleepWhy::Manual));
}

#[test]
fn closing_a_pane_does_not_retry_a_failed_neighbour() {
    for close in [App::close_pane, |app: &mut App| app.destroy_tab(app.focused.unwrap())] {
        let mut app = App::default();
        let tabs = row_of(&mut app, 2);
        app.leave_failed_card(tabs[1], "keeps crashing", LeftClosed::KeepsCrashing);
        close(&mut app);
        app.wake_shown();
        assert_eq!(app.focused, Some(tabs[1]));
        assert!(spawned(&app).is_empty());
    }
}

/// A duplicate failed card is deleted, but not one that holds a place in a layout: neither the one that just failed
/// nor the one it duplicates.
#[test]
fn a_failed_new_pane_is_kept_though_its_twin_exists() {
    let mut app = app_on(&temp_dir("failed-pane-twin").join("session.mnf"), 1);
    let (a, _peer) = live(&mut app, "https://a/");
    app.spawn_tab_at("https://b/", egui::Vec2::ZERO, None, None);
    fail_all(&mut app);
    // The new pane fails beside a card already failed for the same page.
    let pane = app.spawn_tab_at("https://b/", egui::Vec2::ZERO, None, None);
    app.layouts.place(a, Row, pane);
    app.focus_tab(a);
    fail_all(&mut app);
    assert!(failed(&app, pane));
    assert_eq!(app.shown_panes(), [a, pane]);

    // Another tab for that page lands: the lone card goes, the pane stays.
    let landed = app.spawn_tab_at("https://b/", egui::Vec2::ZERO, None, None);
    let (spawn, generation) = app.test_spawns.pop().unwrap();
    let (tab, _peer) = crate::process_manager::ViewTab::fake(spawn.kind);
    app.handle_tab_spawn_result(TabSpawnOutcome { spawn, generation, result: Ok(tab), jar: Default::default() });
    let mut left: Vec<NodeId> = app.nodes.keys().copied().collect();
    left.sort();
    assert_eq!(left, [a, pane, landed]);

    // A live tab for that page crashes for good: the pane still stays.
    app.leave_failed_card(landed, "keeps crashing", LeftClosed::KeepsCrashing);
    assert!(failed(&app, pane) && failed(&app, landed));
}

/// The new pane opens the focused page, in its group and jar, on the engine asked for, and becomes the focused pane
/// before its engine has started.
#[test]
fn a_split_opens_the_page_again_beside_itself() {
    let mut app = App::default();
    let (a, _peer) = live(&mut app, "https://a/");
    app.focus_tab(a);
    app.split_in(Row, ViewKind::Cef);
    let (spawn, _) = app.test_spawns.last().expect("a spawn");
    assert_eq!((spawn.url.as_str(), spawn.kind, spawn.parent), ("https://a/", ViewKind::Cef, Some(a)));
    let new = spawn.id;
    assert_eq!((app.focused, app.view_mode), (Some(new), ViewMode::Item));
    assert_eq!(app.shown_panes(), [a, new]);
    fail_all(&mut app);
    assert_eq!(app.shown_panes(), [a, new], "a failed pane keeps its place");
}

/// A pane with no page yet (or no more) splits on the address it has, in the same group and jar.
#[test]
fn a_dead_pane_splits_with_its_address() {
    let mut app = App::default();
    let broken = add(&mut app, Kind::Tab, sleeping_tab("https://b/", "B"));
    app.focus_tab(broken);
    fail_all(&mut app);
    app.split_in(Row, ViewKind::Cef);
    let starting = app.focused.unwrap();
    assert_eq!(app.shown_panes(), [broken, starting]);
    // The new pane has no card before its engine starts, only the spawn to copy from.
    let (group, jar) = (node(70), node(71));
    let snapshot = app.spawns.spawning.get_mut(&starting).unwrap();
    snapshot.group = Some(group);
    snapshot.fields.insert(crate::store::model::field::JAR, crate::store::model::FieldValue::Id(Some(jar)));
    app.split_in(Column, ViewKind::Servo);
    let (spawn, _) = app.test_spawns.last().unwrap();
    assert_eq!((spawn.url.as_str(), spawn.group, spawn.jar), ("https://b/", Some(group), Some(jar)));
    assert_eq!(app.shown_panes(), [broken, starting, spawn.id]);
}

#[test]
fn a_split_needs_a_tab() {
    let mut app = App::default();
    app.split_in(Row, ViewKind::Cef);
    app.focused = Some(node(9));
    app.split_in(Row, ViewKind::Cef);
    assert!(app.test_spawns.is_empty());
}
