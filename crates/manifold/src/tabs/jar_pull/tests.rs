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
        indexed: Some(IdbDump { dbs: dbs(tag), left: vec!["big".into()], unread: false }),
    }
}

/// One carried database, `d`, holding `tag`.
fn dbs(tag: &str) -> StorageArea {
    let text = format!(r#"[{{"name":"d","version":1,"stores":[],"tag":"{tag}"}}]"#);
    serde_json::from_str(&text).unwrap()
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
    assert!(seed_storage(carry(), before).is_some(), "the same key carries");
    // A jar switch and Switch Jar Now both land the tab on another jar.
    assert!(seed_storage(carry(), key_of(&app, other)).is_none(), "jar switch");
    app.clear_site_data(jar);
    let cleared = key_of(&app, jar);
    assert!(seed_storage(carry(), cleared).is_none(), "Clear Site Data");
    app.set_jar_ephemeral(jar, true);
    let ephemeral = key_of(&app, jar);
    assert!(
        ephemeral != cleared
            && seed_storage(Some(StorageCarry { key: cleared, body: body("v1") }), ephemeral).is_none(),
        "turned ephemeral"
    );
    let old = ProfileKey { jar, gen: ephemeral.gen - 1 };
    assert!(
        seed_storage(Some(StorageCarry { key: old, body: body("v1") }), ephemeral).is_none(),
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
    let seeded = land(&mut app).expect("the swap went ahead");
    assert!(seeded.local.is_none() && seeded.session == StorageArea::of(&[]), "without storage");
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
    // A sleep's stash, then a crash restart with no swap in flight that claims `Replace`.
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    assert!(app.request_sleep(ID, SleepWhy::Manual));
    app.handle_view_message(ID, pulled(Some(body("v1"))));
    assert!(carry(&app, ID).is_some(), "stashed, so the restart proves something");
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

/// The toasts about site data a swap left behind queued so far.
fn offline_toasts(app: &App) -> Vec<String> {
    let left = |t: &&String| t.starts_with("Offline data") || t.starts_with("Saved data");
    app.toasts.save_toast_queue.iter().filter(left).cloned().collect()
}

/// A swap of tab `ID` to `target` whose old host answers with `storage`, up to its snapshot (not landed).
fn swap_to(app: &mut App, target: ViewKind, storage: Option<StorageBody>) {
    app.start_swap_to(ID, target);
    app.handle_view_message(ID, pulled(storage));
    app.handle_view_message(ID, ViewToHost::StateSnapshot);
}

/// The toast is decided where the swap lands, naming the old engine: a fresh folder wrote the carry, so only the
/// databases the read left are named.
#[test]
fn a_swap_names_what_stayed_on_the_old_engine_once_it_lands() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    swap_to(&mut app, ViewKind::Cef, Some(body("v1")));
    assert!(offline_toasts(&app).is_empty(), "nothing is known until the landing");
    land(&mut app);
    let want = body("v1").left_toast(view_label(ViewKind::Webview2), true).expect("a database was left");
    assert!(want.ends_with(": big"), "{want}");
    assert_eq!(offline_toasts(&app), [want]);
}

/// A landing that cannot write the carry (here an engine without jars; a shared folder alike) names every database
/// the swap brought, not only the ones the read left.
#[test]
fn a_landing_that_drops_the_carry_names_every_database() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    swap_to(&mut app, ViewKind::Servo, Some(body("v1")));
    land(&mut app);
    let want = body("v1").left_toast(view_label(ViewKind::Webview2), false).expect("databases stayed");
    assert!(want.ends_with(": d, big"), "{want}");
    assert_eq!(offline_toasts(&app), [want]);
}

#[test]
fn no_offline_toast_without_a_swap_landing_on_its_own_jar() {
    // A sleep and its wake.
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    assert!(app.request_sleep(ID, SleepWhy::Manual));
    app.handle_view_message(ID, pulled(Some(body("v1"))));
    app.finish_sleep(ID, state());
    app.wake_tab(ID, ViewKind::Webview2);
    land(&mut app);
    assert!(offline_toasts(&app).is_empty());

    // Clear Site Data before the landing: the data was not meant to survive it.
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    swap_to(&mut app, ViewKind::Cef, Some(body("v1")));
    app.clear_site_data(jar);
    land(&mut app);
    assert!(offline_toasts(&app).is_empty());

    // A failed swap falls back to the old engine, which still holds everything, read or not.
    for storage in [Some(body("v1")), None] {
        let mut app = App::default();
        let jar = default_jar_id(&mut app);
        let _peer = live_on(&mut app, jar);
        swap_to(&mut app, ViewKind::Cef, storage);
        let (spawn, generation) = app.test_spawns.pop().expect("the swap's spawn");
        let err = crate::process_manager::SpawnError::ViewMissing(ViewKind::Cef);
        app.handle_tab_spawn_result(TabSpawnOutcome { spawn, generation, result: Err(err), jar: None });
        land(&mut app);
        assert!(offline_toasts(&app).is_empty());
    }
}

/// A host that crashes after answering its swap's pull restarts on the target engine (`restart_spawn`): the swap's
/// stash rides that landing, which names what stayed behind as a swap's would.
#[test]
fn a_crash_after_the_swap_reply_still_hands_the_stash_on() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    app.start_swap_to(ID, ViewKind::Cef);
    app.handle_view_message(ID, pulled(Some(body("v1"))));
    app.handle_view_message(ID, ViewToHost::Crashed { reason: "gone".into() });
    assert!(land(&mut app) == Some(body("v1")), "the carry rides the restart");
    let want = body("v1").left_toast(view_label(ViewKind::Webview2), true).expect("a database was left");
    assert_eq!(offline_toasts(&app), [want]);
}

/// A landing that joins a folder another host already runs on still writes the whole carry: it was read from the engine
/// the user just left, so it is newer than the folder's copy (q2: a signed-in Discord, its token in `local`, swapped
/// CEF -> WebView2 beside other WebView2 tabs used to land signed out). Only the databases the carry left behind are
/// named.
#[test]
fn a_joining_landing_writes_the_whole_carry() {
    use crate::process_manager::site_data::{Claim, Seed, SiteData};
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    swap_to(&mut app, ViewKind::Cef, Some(body("v1")));
    let (spawn, generation) = app.test_spawns.pop().expect("the swap's spawn");
    let (key, _) = app.spawn_key(&spawn);
    let site = SiteData::for_test(crate::store::testutil::temp_dir("join-landing"));
    let Claim::Seat(_first) = site.claim(ViewKind::Cef, key, false) else { panic!("a first seat") };
    let Claim::Seat(joiner) = site.claim(ViewKind::Cef, key, false) else { panic!("a joiner seat") };
    assert_eq!(joiner.lease.seed, Seed::Join);
    let (mut tab, mut host) = crate::process_manager::ViewTab::fake(spawn.kind);
    tab.lease = Some(joiner.lease);
    app.handle_tab_spawn_result(TabSpawnOutcome { spawn, generation, result: Ok(tab), jar: key });
    let seeded = host.sent().into_iter().find_map(|m| match m {
        HostToView::Seed(json) => serde_json::from_str::<SeedBody<serde_json::Value>>(&json).ok()?.storage,
        _ => None,
    });
    assert!(seeded == Some(body("v1")), "local and indexed land with session");
    let want = body("v1").left_toast(view_label(ViewKind::Webview2), true).expect("one database stayed");
    assert!(want.ends_with(": big"), "{want}");
    assert_eq!(offline_toasts(&app), [want]);
}

/// y1: a swap that starts behind a periodic (shallow) pull takes its reply, then asks again deep, so its carry has
/// IndexedDB, and holds the old host for that answer: whether the shallow reply came before or after the snapshot,
/// and whether its read ran out (no storage) or not.
#[test]
fn a_swap_behind_a_shallow_pull_asks_again_deep() {
    for (snapshot_first, first) in [(false, Some(shallow("v1"))), (true, None)] {
        let mut app = App::default();
        let jar = default_jar_id(&mut app);
        let mut peer = live_on(&mut app, jar);
        app.pull_cookies(ID, false);
        app.start_swap_to(ID, ViewKind::Cef);
        assert_eq!(pulls_sent(&mut peer), [false], "the swap stacks no pull on the pending one");
        if snapshot_first {
            app.handle_view_message(ID, ViewToHost::StateSnapshot);
        }
        app.handle_view_message(ID, pulled(first));
        assert_eq!(pulls_sent(&mut peer), [true], "its reply fell short: the swap asks deep");
        if !snapshot_first {
            app.handle_view_message(ID, ViewToHost::StateSnapshot);
        }
        assert!(app.test_spawns.is_empty(), "the old host waits for the deep answer");
        app.handle_view_message(ID, pulled(Some(body("v2"))));
        assert!(land(&mut app) == Some(body("v2")), "snapshot first {snapshot_first}");
    }
}

/// y1: a swap whose own pull went out deep asks nothing more.
#[test]
fn a_swap_with_its_own_deep_pull_asks_once() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let mut peer = live_on(&mut app, jar);
    app.start_swap_to(ID, ViewKind::Cef);
    app.handle_view_message(ID, pulled(None));
    app.handle_view_message(ID, ViewToHost::StateSnapshot);
    assert_eq!(pulls_sent(&mut peer), [true], "one deep pull, not repeated when it found no storage");
}

const SAVED_LEFT: &str = "Saved data for a.test could not be read before the switch; any it had stayed on WebView2";

/// A page too busy to answer the swap's storage read, or a host that never answered at all: the landing says so, and
/// writes nothing over what the new engine holds.
#[test]
fn a_swap_whose_storage_was_never_read_says_so() {
    for answered in [true, false] {
        let mut app = App::default();
        let jar = default_jar_id(&mut app);
        let _peer = live_on(&mut app, jar);
        app.start_swap_to(ID, ViewKind::Cef);
        if answered {
            app.handle_view_message(ID, pulled(None));
        }
        app.handle_view_message(ID, ViewToHost::StateSnapshot);
        if !answered {
            app.release_cookie_hold(ID); // as its deadline does
        }
        assert!(offline_toasts(&app).is_empty(), "nothing is said until the landing");
        let seeded = land(&mut app).expect("the seed names the origin");
        assert!(seeded.local.is_none() && seeded.session == StorageArea::of(&[]), "nothing to clear or write");
        assert_eq!(offline_toasts(&app), [SAVED_LEFT], "answered {answered}");
    }
}

/// Web storage from a periodic pull rides, but the deep read behind it ran out: its IndexedDB stayed.
#[test]
fn a_swap_left_with_a_shallow_carry_names_its_offline_data() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    app.pull_cookies(ID, false);
    app.start_swap_to(ID, ViewKind::Cef);
    app.handle_view_message(ID, pulled(Some(shallow("v1"))));
    app.handle_view_message(ID, pulled(None));
    app.handle_view_message(ID, ViewToHost::StateSnapshot);
    let seeded = land(&mut app).expect("the web storage rides");
    assert!(seeded.local == shallow("v1").local && seeded.session == shallow("v1").session);
    let want = "Offline data for a.test could not be read before the switch and stayed on WebView2";
    assert_eq!(offline_toasts(&app), [want]);
}

/// Nothing to leave behind, or not a swap that would have carried it: no toast.
#[test]
fn an_unread_swap_is_silent_without_site_data_of_its_own_to_leave() {
    // A page with no storage origin.
    for url in ["about:blank", "file:///C:/a.html"] {
        let mut app = App::default();
        let jar = default_jar_id(&mut app);
        let _peer = live_on(&mut app, jar);
        app.nodes.get_mut(&ID).and_then(|n| n.as_tab_mut()).unwrap().url = url.into();
        swap_to(&mut app, ViewKind::Cef, None);
        assert!(land(&mut app).is_none(), "{url}");
        assert!(offline_toasts(&app).is_empty(), "{url}");
    }

    // An old engine without jars.
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    app.nodes.get_mut(&ID).and_then(|n| n.as_tab_mut()).unwrap().tab.kind = ViewKind::Servo;
    app.finish_swap(ID, ViewKind::Cef);
    land(&mut app);
    assert!(offline_toasts(&app).is_empty());

    // Moved to another jar while the swap waits: this one's data was not meant for it.
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    let other = add_jar(&mut app, "Work");
    app.start_swap_to(ID, ViewKind::Cef);
    app.set_jar_edge(ID, Some(other));
    app.handle_view_message(ID, pulled(None));
    app.handle_view_message(ID, ViewToHost::StateSnapshot);
    assert!(land(&mut app).is_none());
    assert!(offline_toasts(&app).is_empty());

    // Clear Site Data before the landing.
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    swap_to(&mut app, ViewKind::Cef, None);
    app.clear_site_data(jar);
    land(&mut app);
    assert!(offline_toasts(&app).is_empty());

    // A crash restart on the same engine.
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    app.handle_view_message(ID, ViewToHost::Crashed { reason: "gone".into() });
    land(&mut app);
    assert!(offline_toasts(&app).is_empty());
}

/// A host that crashes before it answers its swap's pull restarts on the target engine, its storage unread.
#[test]
fn a_crash_before_the_swap_reply_says_its_storage_stayed() {
    let mut app = App::default();
    let jar = default_jar_id(&mut app);
    let _peer = live_on(&mut app, jar);
    app.start_swap_to(ID, ViewKind::Cef);
    app.handle_view_message(ID, ViewToHost::Crashed { reason: "gone".into() });
    land(&mut app);
    assert_eq!(offline_toasts(&app), [SAVED_LEFT]);
}
