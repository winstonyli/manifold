//! The storage carry (plan D4): stashed from the pull a swap or sleep waits on, handed to the next landing of the
//! same jar and generation, and dropped on every other path.

use super::*;
use crate::card_id::testutil::node;
use crate::jar::{HostJar, ProfileKey, TabCookies};
use crate::session_sync::tests::{add_jar, default_jar_id, live_tab_at, Peer};
use crate::tabs::sleep::state::SleepWhy;
use manifold_view_protocol::{PageState, StorageArea, StorageBody, ViewToHost};

const ID: NodeId = node(1);

fn body(tag: &str) -> StorageBody {
    StorageBody {
        origin: "https://a.test".into(),
        local: Some(StorageArea::of(&[["l", tag]])),
        session: StorageArea::of(&[["k", tag]]),
    }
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
        Some(HostJar { key, cookies: TabCookies::default() });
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
        assert!(app.cookies.storage_stash.is_empty(), "handed on, not kept");
    }
}

#[test]
fn a_joiner_or_merge_gets_session_only() {
    let key = ProfileKey { jar: node(9), gen: 0 };
    let carry = || Some(StorageCarry { key, body: body("v1") });
    let seeded = seed_storage(carry(), key, false).expect("session still rides");
    assert!(seeded.local.is_none() && seeded.session == body("v1").session);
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
    assert!(app.cookies.storage_stash.contains_key(&ID), "the entry outlives the host");
    app.wake_tab(ID, ViewKind::Webview2);
    let seeded = land(&mut app).expect("session rides the wake");
    assert!(seeded.local.is_none() && seeded.session == body("v1").session);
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
    assert!(app.cookies.cookie_holds.is_empty() && app.cookies.storage_stash.is_empty());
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
    assert!(app.cookies.storage_stash.is_empty());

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
    assert!(app.cookies.storage_stash[&ID].body == body("v1"), "local kept: a swap is in flight");
}

#[test]
fn stash_drops_local_for_a_sleep_and_keeps_nothing_without_storage() {
    let key = ProfileKey { jar: node(9), gen: 0 };
    assert!(stash(key, None, false).is_none());
    assert!(stash(key, Some(body("v1")), true).unwrap().body.local.is_none());
    assert!(stash(key, Some(body("v1")), false).unwrap().body == body("v1"));
}
