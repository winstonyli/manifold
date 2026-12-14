//! The storage carry (plan D4): stashed from the pull a swap or sleep waits on, handed to the next landing of the
//! same jar and generation, and dropped on every other path.

use super::*;
use crate::card_id::testutil::node;
use crate::jar::{HostJar, ProfileKey, TabCookies};
use crate::session_sync::tests::{add_jar, default_jar_id, live_tab_at, Peer};
use crate::tabs::sleep::state::SleepWhy;
use manifold_view_protocol::{IdbDump, PageState, StorageArea, StorageBody, ViewToHost};

const ID: NodeId = node(1);

fn body(tag: &str) -> StorageBody {
    StorageBody {
        origin: "https://a.test".into(),
        local: Some(StorageArea::of(&[["l", tag]])),
        session: StorageArea::of(&[["k", tag]]),
        indexed: Some(IdbDump { dbs: StorageArea::of(&[["d", tag]]), left: vec!["big".into()], unread: false }),
    }
}

/// `body` as a shallow pull reports it: no IndexedDB asked for.
fn shallow(tag: &str) -> StorageBody {
    StorageBody { indexed: None, ..body(tag) }
}

fn pulled(storage: Option<StorageBody>) -> ViewToHost {
    let json = serde_json::to_string(&PulledBody::<crate::jar::Cookie> { cookies: vec![], storage }).unwrap();
    ViewToHost::Pulled { last: false, json }
}

fn key_of(app: &App, jar: NodeId) -> ProfileKey {
    ProfileKey { jar, gen: app.cookies.site.gens.current(jar) }
}

/// Tab `ID` live on WebView2, bound to `jar` at its current generation, as its landing leaves it.
fn live_on(app: &mut App, jar: NodeId) -> Peer {
    app.ensure_jar_loaded(jar);
    let peer = live_tab_at(app, ID, ViewKind::Webview2, "https://a.test/");
    app.set_jar_edge(ID, Some(jar));
    let key = key_of(app, jar);
    app.nodes.get_mut(&ID).and_then(|n| n.as_tab_mut()).unwrap().tab.jar =
        Some(HostJar { key, cookies: TabCookies::default(), tab: ID });
    peer
}

/// Lands the spawn the app last started (on a fake host of its kind, on the key its spawn would read) and returns the
/// storage its seed carried.
fn land(app: &mut App) -> Option<StorageBody> {
    let (spawn, generation) = app.test_spawns.pop().expect("a spawn started");
    let (key, _) = app.spawn_key(&spawn);
    let (tab, mut peer) = crate::process_manager::ViewTab::fake(spawn.kind);
    app.handle_tab_spawn_result(TabSpawnOutcome { spawn, generation, result: Ok(tab), jar: key });
    peer.sent().into_iter().find_map(|m| match m {
        HostToView::Seed(json) => serde_json::from_str::<SeedBody<serde_json::Value>>(&json).ok()?.storage,
        _ => None,
    })
}

/// Tab `id`'s carry, in whichever loaded jar holds it.
fn carry(app: &App, id: NodeId) -> Option<&StorageCarry> {
    app.cookies.jars.values().find_map(|jar| jar.carries.get(&id))
}

fn state() -> PageState {
    PageState { scroll_x: 0.0, scroll_y: 0.0, dirty_form: false, leave_guard: None }
}

/// A swap of tab `ID` to CEF whose old host answers its pull with `storage` before its snapshot.
fn swap_with(app: &mut App, storage: Option<StorageBody>) -> Option<StorageBody> {
    app.start_swap_to(ID, ViewKind::Cef);
    app.handle_view_message(ID, pulled(storage));
    app.handle_view_message(ID, ViewToHost::StateSnapshot);
    land(app)
}

#[test]
fn a_swap_carries_local_and_session_under_replace() {
    for ephemeral in [false, true] {
        let mut app = App::default();
        let jar = if ephemeral { add_jar(&mut app, "Throwaway") } else { default_jar_id(&mut app) };
        if ephemeral {
            app.set_jar_ephemeral(jar, true);
        }
        let _peer = live_on(&mut app, jar);
        assert!(swap_with(&mut app, Some(body("v1"))) == Some(body("v1")), "ephemeral {ephemeral}");
        assert!(carry(&app, ID).is_none(), "handed on, not kept");
    }
}

#[test]
fn a_joiner_or_merge_gets_session_only() {
    let key = ProfileKey { jar: node(9), gen: 0 };
    let carry = || Some(StorageCarry { key, body: body("v1") });
    let seeded = seed_storage(carry(), key, false).expect("session still rides");
    assert!(seeded.local.is_none() && seeded.indexed.is_none() && seeded.session == body("v1").session);
    assert!(seed_storage(carry(), key, true) == Some(body("v1")));
}

#[test]
fn a_sleep_carries_session_only() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    assert!(app.request_sleep(ID, SleepWhy::Manual));
    app.handle_view_message(ID, pulled(Some(body("v1"))));
    app.finish_sleep(ID, state());
    assert!(app.nodes.get(&ID).is_some_and(|n| n.as_unloaded().is_some()), "asleep");
    app.clear_cookie_state(ID); // its host is forgotten long before the wake
    assert!(carry(&app, ID).is_some(), "the entry outlives the host");
    app.wake_tab(ID, ViewKind::Webview2);
    let seeded = land(&mut app).expect("session rides the wake");
    assert!(seeded.local.is_none() && seeded.indexed.is_none() && seeded.session == body("v1").session);
}

#[test]
fn a_different_jar_or_generation_drops_the_carry() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let other = add_jar(&mut app, "Work");
    let before = key_of(&app, jar);
    let carry = || Some(StorageCarry { key: before, body: body("v1") });
    assert!(seed_storage(carry(), before, true).is_some(), "the same key carries");
    // A jar switch and Switch Jar Now both land the tab on another jar.
    assert!(seed_storage(carry(), key_of(&app, other), true).is_none(), "jar switch");
    app.clear_site_data(jar);
    let cleared = key_of(&app, jar);
    assert!(seed_storage(carry(), cleared, true).is_none(), "Clear Site Data");
    app.set_jar_ephemeral(jar, true);
    let ephemeral = key_of(&app, jar);
    assert!(
        ephemeral != cleared
            && seed_storage(Some(StorageCarry { key: cleared, body: body("v1") }), ephemeral, true).is_none(),
        "turned ephemeral"
    );
    let old = ProfileKey { jar, gen: ephemeral.gen - 1 };
    assert!(
        seed_storage(Some(StorageCarry { key: old, body: body("v1") }), ephemeral, true).is_none(),
        "an older generation's reply"
    );
}

#[test]
fn storage_arriving_before_the_snapshot_is_carried() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    assert!(swap_with(&mut app, Some(body("v1"))) == Some(body("v1")));
}

#[test]
fn storage_arriving_after_the_snapshot_is_carried() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    app.start_swap_to(ID, ViewKind::Cef);
    app.handle_view_message(ID, ViewToHost::StateSnapshot);
    assert!(matches!(app.cookies.cookie_holds.get(&ID), Some((_, Held::Snapshot(_)))), "parked for the pull");
    app.handle_view_message(ID, pulled(Some(body("v1"))));
    assert!(land(&mut app) == Some(body("v1")));
}

#[test]
fn a_pull_without_storage_still_releases_the_hold() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    app.start_swap_to(ID, ViewKind::Cef);
    app.handle_view_message(ID, ViewToHost::StateSnapshot);
    app.handle_view_message(ID, pulled(None));
    assert!(app.cookies.cookie_holds.is_empty() && carry(&app, ID).is_none());
    assert!(land(&mut app).is_none(), "the swap went ahead, without storage");
}

#[test]
fn a_storage_less_reply_keeps_the_stash() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    app.start_swap_to(ID, ViewKind::Cef);
    app.handle_view_message(ID, pulled(Some(body("v1"))));
    app.handle_view_message(ID, pulled(None)); // the periodic pull, answering inside the swap
    app.handle_view_message(ID, ViewToHost::StateSnapshot);
    assert!(land(&mut app) == Some(body("v1")));
}

#[test]
fn a_stale_stash_never_seeds() {
    // An abandoned swap, then a crash restart that claims `Replace`.
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    app.start_swap_to(ID, ViewKind::Cef);
    app.handle_view_message(ID, pulled(Some(body("v1"))));
    app.nodes.get_mut(&ID).and_then(|n| n.as_tab_mut()).unwrap().swap_target = None; // abandoned
    let spawn = app.restart_spawn(ID).unwrap();
    app.restart_with(ID, spawn);
    assert!(land(&mut app).is_none(), "a crash restart hands nothing on");
    assert!(carry(&app, ID).is_none());

    // An abandoned swap, then a sleep whose host never answers: the wake carries nothing.
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    app.start_swap_to(ID, ViewKind::Cef);
    app.handle_view_message(ID, pulled(Some(body("v1"))));
    app.nodes.get_mut(&ID).and_then(|n| n.as_tab_mut()).unwrap().swap_target = None;
    assert!(app.request_sleep(ID, SleepWhy::Manual));
    let long_ago = std::time::Instant::now() - std::time::Duration::from_secs(600);
    app.scoped.pending_sleeps.get_mut(&ID).unwrap().sent = long_ago;
    app.expire_pending_sleeps(std::time::Instant::now());
    assert!(app.nodes.get(&ID).is_some_and(|n| n.as_unloaded().is_some()), "a manual sleep's expiry sleeps the tab");
    app.wake_tab(ID, ViewKind::Webview2);
    assert!(land(&mut app).is_none());
}

#[test]
fn a_swap_during_a_pending_sleep_carries_local() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    assert!(app.request_sleep(ID, SleepWhy::Manual));
    app.start_swap_to(ID, ViewKind::Cef);
    app.handle_view_message(ID, pulled(Some(body("v1"))));
    assert!(carry(&app, ID).is_some_and(|c| c.body == body("v1")), "local kept: a swap is in flight");
}

#[test]
fn stash_drops_local_for_a_sleep_and_keeps_nothing_without_storage() {
    let key = ProfileKey { jar: node(9), gen: 0 };
    assert!(stash(key, None, false).is_none());
    let slept = stash(key, Some(body("v1")), true).unwrap().body;
    assert!(slept.local.is_none() && slept.indexed.is_none() && slept.session == body("v1").session);
    assert!(stash(key, Some(body("v1")), false).unwrap().body == body("v1"));
}

/// Tab `ID`'s host ended by a quit (`end_all_hosts`: the card stays live), its last pull answering with `storage`.
fn quit_with(app: &mut App, storage: Option<StorageBody>) {
    let tab = &mut app.nodes.get_mut(&ID).and_then(|n| n.as_tab_mut()).unwrap().tab;
    let host = tab.jar.clone().expect("bound");
    let mut ended = tab.end_for_test();
    let json = serde_json::to_string(&PulledBody::<crate::jar::Cookie> { cookies: vec![], storage }).unwrap();
    ended.last = Some((host, json));
    app.apply_done(vec![ended]);
}

#[test]
fn a_quit_keeps_each_tabs_session_storage_in_its_jar_and_its_file() {
    let mut app = App::default();
    let dir = crate::store::testutil::temp_dir("quit-carry");
    app.jars_dir_override = Some(dir.clone());
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    quit_with(&mut app, Some(body("v1")));
    let kept = carry(&app, ID).expect("kept as a sleep keeps it").clone();
    assert!(kept.body.local.is_none() && kept.body.indexed.is_none() && kept.body.session == body("v1").session);
    assert!(app.save_jar(jar), "saved");
    let loaded = crate::jar::Jar::load(&dir, jar);
    assert!(loaded.carries.get(&ID) == Some(&kept), "the jar's protected file holds it");
}

#[test]
fn an_ephemeral_jars_carry_never_reaches_a_file() {
    let mut app = App::default();
    let dir = crate::store::testutil::temp_dir("quit-carry-ephemeral");
    app.jars_dir_override = Some(dir.clone());
    let jar = add_jar(&mut app, "Throwaway");
    app.set_jar_ephemeral(jar, true);
    let _peer = live_on(&mut app, jar);
    quit_with(&mut app, Some(body("v1")));
    assert!(carry(&app, ID).is_some(), "kept in memory");
    assert!(!app.save_jar(jar) && !crate::jar::Jar::path(&dir, jar).exists(), "never written");
}

#[test]
fn a_host_that_ended_with_its_card_moved_on_keeps_nothing() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    let tab = &mut app.nodes.get_mut(&ID).and_then(|n| n.as_tab_mut()).unwrap().tab;
    let host = tab.jar.clone().expect("bound");
    // The card shows a new host (a swap or a restart landed): the old one's last pull is not this tab's to carry.
    let (old, _old_peer) = crate::process_manager::ViewTab::fake(ViewKind::Webview2);
    let mut ended = { old }.end_for_test();
    let json = serde_json::to_string(&PulledBody::<crate::jar::Cookie> { cookies: vec![], storage: Some(body("v1")) });
    ended.last = Some((host, json.unwrap()));
    app.apply_done(vec![ended]);
    assert!(carry(&app, ID).is_none());
}

#[test]
fn clear_site_data_drops_the_jars_carries() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    quit_with(&mut app, Some(body("v1")));
    app.clear_site_data(jar);
    assert!(carry(&app, ID).is_none());
}

/// A lone UTF-16 surrogate rides the jar file as the escaped text DevTools gave (`StorageArea` is never decoded).
#[test]
fn a_carry_with_a_lone_surrogate_round_trips_through_the_jar_file() {
    let dir = crate::store::testutil::temp_dir("carry-surrogate");
    let session: StorageArea = serde_json::from_str(r#"[["k","\ud800x"]]"#).unwrap();
    let body = StorageBody { origin: "https://a.test".into(), local: None, session, indexed: None };
    let mut jar = crate::jar::Jar::default();
    jar.carries.insert(ID, StorageCarry { key: ProfileKey { jar: node(9), gen: 2 }, body });
    jar.save(&dir, node(9)).unwrap();
    assert_eq!(crate::jar::Jar::load(&dir, node(9)), jar);
}

/// The `deep` flag of every `Pull` `peer` was sent.
fn pulls_sent(peer: &mut Peer) -> Vec<bool> {
    peer.sent()
        .into_iter()
        .filter_map(|m| match m {
            HostToView::Pull { deep, .. } => Some(deep),
            _ => None,
        })
        .collect()
}

#[test]
fn a_swap_asks_for_a_deep_pull_and_a_periodic_pull_does_not() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let mut peer = live_on(&mut app, jar);
    app.pull_cookies(ID, false);
    assert_eq!(pulls_sent(&mut peer), [false], "a periodic pull");
    app.cookies.jar_pulls.clear();
    app.start_swap_to(ID, ViewKind::Cef);
    assert_eq!(pulls_sent(&mut peer), [true], "a swap's pull");
}

#[test]
fn a_shallow_reply_never_replaces_a_stashed_deep_carry() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    app.start_swap_to(ID, ViewKind::Cef);
    app.handle_view_message(ID, pulled(Some(body("v1"))));
    app.handle_view_message(ID, pulled(Some(shallow("v2")))); // a periodic pull begun after the deep reply
    assert!(carry(&app, ID).is_some_and(|c| c.body == body("v1")), "indexed survives");
}

#[test]
fn a_swap_reply_with_left_databases_queues_one_toast() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    app.start_swap_to(ID, ViewKind::Cef);
    app.handle_view_message(ID, pulled(Some(body("v1"))));
    let want = body("v1").left_toast(view_label(ViewKind::Webview2)).expect("a database was left");
    assert_eq!(app.toasts.save_toast_queue, [want], "one toast, naming the old engine");

    // A shallow reply landing in the same swap queues none.
    app.handle_view_message(ID, pulled(Some(shallow("v2"))));
    assert_eq!(app.toasts.save_toast_queue.len(), 1);

    // A sleep's reply with the same body queues none.
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    assert!(app.request_sleep(ID, SleepWhy::Manual));
    app.handle_view_message(ID, pulled(Some(body("v1"))));
    assert!(app.toasts.save_toast_queue.is_empty());

    // A swap whose only reply is shallow queues none.
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    app.start_swap_to(ID, ViewKind::Cef);
    app.handle_view_message(ID, pulled(Some(shallow("v1"))));
    assert!(app.toasts.save_toast_queue.is_empty());
}
