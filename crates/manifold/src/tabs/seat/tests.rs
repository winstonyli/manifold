use super::*;
use crate::jar::ProfileKey;
use crate::process_manager::site_data::{profile_dir, Claim, ProfileId, SiteData};
use crate::process_manager::{FakePeer, ViewKind, ViewTab};
use crate::store::testutil::temp_dir;
use manifold_view_protocol::SeedBody;

const SID: &str = r#"[{"name":"sid","value":"1","domain":"a.com","path":"/","expires":null,"secure":false,"http_only":true,"same_site":"Lax"}]"#;

/// An app whose site data is persistent, and its Default jar, holding one cookie. The jar's generation-0 folder
/// exists, as it does once a host has run there: a first claim on a folder that is new replaces (D9).
fn rig(name: &str) -> (App, NodeId) {
    let mut app = App::default();
    app.cookies.site = SiteData::for_test(temp_dir(name));
    let jar = crate::session_sync::tests::default_jar_id(&mut app);
    app.ensure_jar_loaded(jar);
    app.cookies.jars.get_mut(&jar).expect("loaded").cookies = crate::jar::test_cookies(SID);
    std::fs::create_dir_all(folder(&app, ProfileKey { jar, gen: 0 })).unwrap();
    (app, jar)
}

/// `key`'s WebView2 folder under the app's site-data root.
fn folder(app: &App, key: ProfileKey) -> std::path::PathBuf {
    profile_dir(app.cookies.site.root.as_deref().unwrap(), ProfileId::webview2(key))
}

fn key(app: &App, jar: NodeId) -> ProfileKey {
    ProfileKey { jar, gen: app.cookies.site.gens.current(jar) }
}

/// Starts a spawn of `kind` for a fresh tab on `jar`.
fn spawn_kind(app: &mut App, jar: NodeId, purpose: SpawnPurpose, kind: ViewKind) -> NodeId {
    let id = app.alloc_node_id();
    spawn_id(app, id, jar, purpose, kind);
    id
}

fn spawn(app: &mut App, jar: NodeId, purpose: SpawnPurpose) -> NodeId {
    spawn_kind(app, jar, purpose, ViewKind::Webview2)
}

fn spawn_id(app: &mut App, id: NodeId, jar: NodeId, purpose: SpawnPurpose, kind: ViewKind) {
    let mut spawn = TabSpawn::new(id, "https://a/".into(), kind, egui::Vec2::ZERO, purpose, 1.0);
    spawn.jar = Some(jar);
    app.spawn_tab_async(spawn);
}

fn launched(app: &App) -> Vec<NodeId> {
    app.test_spawns.iter().map(|(s, _)| s.id).collect()
}

fn waiting(app: &App, key: ProfileKey) -> Vec<NodeId> {
    app.spawns
        .seating
        .get(&ProfileId::webview2(key))
        .map(|s| s.waiting.iter().map(|w| w.id).collect())
        .unwrap_or_default()
}

fn joiner(app: &App, id: NodeId) -> bool {
    app.spawns.test_leases.get(&id).expect("the spawn holds a lease").seed
        == crate::process_manager::site_data::Seed::Join
}

fn take(app: &mut App, id: NodeId) -> (TabSpawn, u64) {
    let at = app.test_spawns.iter().position(|(s, _)| s.id == id).expect("the spawn was launched");
    app.test_spawns.remove(at)
}

/// Lands tab `id`'s launched spawn on a fake host holding the lease its seat took, with the key it was seated on.
fn land(app: &mut App, id: NodeId, key: ProfileKey) -> FakePeer {
    let (spawn, generation) = take(app, id);
    let (mut tab, peer) = ViewTab::fake(spawn.kind);
    tab.lease = app.spawns.test_leases.remove(&id);
    app.handle_tab_spawn_result(TabSpawnOutcome { spawn, generation, result: Ok(tab), jar: Some(key) });
    peer
}

/// Tab `id`'s launched spawn fails; its lease goes with it.
fn fail(app: &mut App, id: NodeId, key: ProfileKey) {
    let (spawn, generation) = take(app, id);
    app.spawns.test_leases.remove(&id);
    let result = Err(std::io::Error::other("no engine").into());
    app.handle_tab_spawn_result(TabSpawnOutcome { spawn, generation, result, jar: Some(key) });
}

/// Tab `id`'s host ends; its reaper's result is not applied yet.
fn end(app: &mut App, id: NodeId) -> crate::process_manager::Ended {
    app.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).expect("a live tab").tab.end_for_test()
}

/// Tab `id`'s host ends and its reaper's result is applied.
fn end_applied(app: &mut App, id: NodeId) {
    let ended = end(app, id);
    app.apply_done(vec![ended]);
}

/// The seed (`replace`, cookie count) the host was sent first.
fn seed(sent: &[HostToView]) -> (bool, usize) {
    match sent.first() {
        Some(HostToView::Seed(json)) => {
            let body: SeedBody<crate::jar::Cookie> = serde_json::from_str(json).unwrap();
            (body.replace, body.cookies.len())
        }
        other => panic!("the first message is not a seed: {other:?}"),
    }
}

fn pulled(sent: &[HostToView]) -> bool {
    sent.iter().any(|m| matches!(m, HostToView::Pull { last: false, .. }))
}

#[test]
fn restore_seats_one_first_and_defers_the_rest() {
    let (mut app, jar) = rig("seat-restore");
    let k = key(&app, jar);
    let ids: Vec<NodeId> = (0..3).map(|_| spawn(&mut app, jar, SpawnPurpose::Restore)).collect();
    assert_eq!(launched(&app), [ids[0]]);
    assert!(!joiner(&app, ids[0]), "the first");
    assert_eq!(waiting(&app, k), ids[1..]);
    assert_eq!(app.spawns.tab_spawns_in_flight, 3);
}

/// h1: a folder not marked synced may hold cookies newer than the jar's (a crash, a lost last pull), so its first
/// host adds only what the folder lacks and is pulled at once; a synced folder's first host replaces its cookies.
#[test]
fn a_first_host_merges_into_an_unmarked_folder_and_replaces_a_synced_one() {
    let (mut app, jar) = rig("seat-h1");
    let k = key(&app, jar);
    let a = spawn(&mut app, jar, SpawnPurpose::Restore);
    let sent = land(&mut app, a, k).sent();
    assert_eq!(seed(&sent), (false, 1), "unmarked: merge the jar in");
    assert!(pulled(&sent), "and pull the folder's newer cookies back at once");
    app.on_seeded(a);
    end_applied(&mut app, a);
    std::fs::create_dir_all(folder(&app, k)).unwrap();
    app.cookies.site.mark_synced(ProfileId::webview2(k));
    let b = spawn(&mut app, jar, SpawnPurpose::Restore);
    let sent = land(&mut app, b, k).sent();
    assert_eq!(seed(&sent), (true, 1), "synced: the jar replaces the folder's cookies");
    assert!(!pulled(&sent), "nothing newer to pull");
}

/// D9: a first host on a folder that does not exist yet replaces, with no mark taken.
#[test]
fn a_first_host_on_a_new_folder_replaces() {
    let (mut app, jar) = rig("seat-new-folder");
    let k = key(&app, jar);
    std::fs::remove_dir_all(folder(&app, k)).unwrap();
    let a = spawn(&mut app, jar, SpawnPurpose::Restore);
    let sent = land(&mut app, a, k).sent();
    assert_eq!(seed(&sent), (true, 1), "new: the jar is the whole truth");
    assert!(!pulled(&sent), "and the folder holds nothing to pull back");
}

#[test]
fn seeded_releases_waiters_as_joiners() {
    let (mut app, jar) = rig("seat-released");
    let k = key(&app, jar);
    let ids: Vec<NodeId> = (0..3).map(|_| spawn(&mut app, jar, SpawnPurpose::Restore)).collect();
    let mut first = land(&mut app, ids[0], k);
    assert_eq!(seed(&first.sent()), (false, 1), "the first merges the jar into a folder not marked synced");
    app.on_seeded(ids[0]);
    assert_eq!(launched(&app), ids[1..]);
    assert!(joiner(&app, ids[1]) && joiner(&app, ids[2]));
    assert!(app.spawns.seating.is_empty(), "deferral is over");
    for &id in &ids[1..] {
        let sent = land(&mut app, id, k).sent();
        assert_eq!(seed(&sent), (false, 0), "a joiner adds nothing to the folder its sibling seeded");
        assert!(pulled(&sent), "and is pulled at once");
        let baseline = &app.nodes[&id].as_tab().unwrap().tab.jar.as_ref().unwrap().cookies.baseline;
        assert!(baseline.is_empty(), "its baseline is what it was sent");
    }
    // The joiner's first pull lacks a cookie it was never sent: that is no delete.
    app.apply_pulled_cookies(ids[1], vec![]);
    assert_eq!(app.cookies.jars[&jar].cookies.len(), 1);
}

#[test]
fn spawn_after_seeded_is_a_joiner_at_once() {
    let (mut app, jar) = rig("seat-after-seeded");
    let k = key(&app, jar);
    let first = spawn(&mut app, jar, SpawnPurpose::New);
    drop(land(&mut app, first, k));
    app.on_seeded(first);
    let next = spawn(&mut app, jar, SpawnPurpose::New);
    assert_eq!(launched(&app), [next]);
    assert!(joiner(&app, next));
    assert!(app.spawns.seating.is_empty());
}

#[test]
fn respawn_of_the_first_tab_joins_a_running_sibling() {
    let (mut app, jar) = rig("seat-respawn-first");
    let k = key(&app, jar);
    let a = spawn(&mut app, jar, SpawnPurpose::New);
    let _pa = land(&mut app, a, k);
    app.on_seeded(a);
    let b = spawn(&mut app, jar, SpawnPurpose::New);
    let _pb = land(&mut app, b, k);
    spawn_id(&mut app, a, jar, SpawnPurpose::Respawn, ViewKind::Webview2);
    assert!(joiner(&app, a));
    assert_eq!(seed(&land(&mut app, a, k).sent()), (false, 1), "a respawn adds the jar's cookies the folder lacks");
}

#[test]
fn respawn_waiter_carries_the_jar() {
    let (mut app, jar) = rig("seat-respawn-waiter");
    let k = key(&app, jar);
    let first = spawn(&mut app, jar, SpawnPurpose::Restore);
    let r = spawn(&mut app, jar, SpawnPurpose::Respawn);
    assert_eq!(waiting(&app, k), [r]);
    drop(land(&mut app, first, k));
    app.on_seeded(first);
    assert!(joiner(&app, r));
    assert_eq!(seed(&land(&mut app, r, k).sent()), (false, 1));
}

#[test]
fn first_ending_before_seeded_promotes_the_oldest_waiter() {
    let (mut app, jar) = rig("seat-promote");
    let k = key(&app, jar);
    let ids: Vec<NodeId> = (0..3).map(|_| spawn(&mut app, jar, SpawnPurpose::Restore)).collect();
    drop(land(&mut app, ids[0], k));
    end_applied(&mut app, ids[0]);
    app.seat_sweep();
    assert_eq!(launched(&app), [ids[1]]);
    assert!(!joiner(&app, ids[1]), "promoted to first");
    assert_eq!(waiting(&app, k), [ids[2]]);
    assert_eq!(seed(&land(&mut app, ids[1], k).sent()), (false, 1), "its predecessor left no synced mark");
    app.on_seeded(ids[1]);
    assert_eq!(launched(&app), [ids[2]]);
    assert!(joiner(&app, ids[2]));

    // Second round: the key is ending again when the sweep claims for the oldest waiter.
    let (mut app, jar) = rig("seat-promote-defer");
    let k = key(&app, jar);
    let first = spawn(&mut app, jar, SpawnPurpose::Restore);
    let w = spawn(&mut app, jar, SpawnPurpose::Restore);
    drop(land(&mut app, first, k));
    let ended = end(&mut app, first);
    app.seat_sweep();
    assert!(launched(&app).is_empty(), "the profile is still ending");
    assert_eq!(waiting(&app, k), [w], "back at the front");
    assert_eq!(app.spawns.seating[&ProfileId::webview2(k)].first, None);
    app.apply_done(vec![ended]);
    app.seat_sweep();
    assert_eq!(launched(&app), [w]);
    assert!(!joiner(&app, w));
}

#[test]
fn new_spawn_queues_behind_a_seating_with_no_first() {
    let (mut app, jar) = rig("seat-queue");
    let k = key(&app, jar);
    let first = spawn(&mut app, jar, SpawnPurpose::Restore);
    let older = spawn(&mut app, jar, SpawnPurpose::Restore);
    drop(land(&mut app, first, k));
    let ended = end(&mut app, first);
    app.seat_sweep();
    app.apply_done(vec![ended]);
    assert_eq!(
        (app.spawns.seating[&ProfileId::webview2(k)].first, app.cookies.site.live(ProfileId::webview2(k))),
        (None, (0, 0)),
        "no first, idle key"
    );
    let newer = spawn(&mut app, jar, SpawnPurpose::New);
    assert!(launched(&app).is_empty(), "not seated ahead of the waiter");
    assert_eq!(waiting(&app, k), [older, newer]);
    app.seat_sweep();
    assert_eq!(launched(&app), [older]);
    assert!(!joiner(&app, older));
    assert_eq!(waiting(&app, k), [newer]);
}

#[test]
fn clear_while_a_waiter_is_deferred_relaunches_it_on_the_new_generation() {
    for promoted in [false, true] {
        let (mut app, jar) = rig(if promoted { "seat-clear-promoted" } else { "seat-clear-released" });
        let old = key(&app, jar);
        let first = spawn(&mut app, jar, SpawnPurpose::Restore);
        let w = spawn(&mut app, jar, SpawnPurpose::Restore);
        app.clear_site_data(jar);
        let new = key(&app, jar);
        assert_ne!(old, new);
        drop(land(&mut app, first, old));
        if promoted {
            end_applied(&mut app, first);
            app.seat_sweep();
        } else {
            app.on_seeded(first);
        }
        assert_eq!(launched(&app), [w], "promoted: {promoted}");
        assert!(!joiner(&app, w), "the first on the new generation");
        assert_eq!(app.cookies.site.live(ProfileId::webview2(new)), (1, 0));
        assert_eq!(app.spawns.seating.get(&ProfileId::webview2(new)).and_then(|s| s.first), Some(w));
    }
}

#[test]
fn failed_joiner_then_first_seeds_with_the_jars_cookies() {
    let (mut app, jar) = rig("seat-failed-joiner");
    let k = key(&app, jar);
    let first = spawn(&mut app, jar, SpawnPurpose::New);
    drop(land(&mut app, first, k));
    app.on_seeded(first);
    let j = spawn(&mut app, jar, SpawnPurpose::Restore);
    assert!(joiner(&app, j));
    fail(&mut app, j, k);
    end_applied(&mut app, first);
    spawn_id(&mut app, j, jar, SpawnPurpose::Restore, ViewKind::Webview2);
    assert!(!joiner(&app, j), "seated afresh");
    assert_eq!(seed(&land(&mut app, j, k).sent()), (false, 1), "the first ended with no last pull: merge");
}

#[test]
fn session_replace_drops_deferred_waiters() {
    let (mut app, jar) = rig("seat-replace");
    for _ in 0..3 {
        spawn(&mut app, jar, SpawnPurpose::Restore);
    }
    app.spawns.reset();
    assert!(app.spawns.seating.is_empty());
    assert_eq!(app.spawns.tab_spawns_in_flight, 1, "the two waiters are no longer in flight");
    app.seat_sweep();
    assert_eq!(app.test_spawns.len(), 1, "nothing more launched");
}

#[test]
fn closing_a_waiting_joiner_cancels_its_spawn() {
    let (mut app, jar) = rig("seat-close-waiter");
    let k = key(&app, jar);
    let ids: Vec<NodeId> = (0..3).map(|_| spawn(&mut app, jar, SpawnPurpose::Restore)).collect();
    app.forget_id(ids[1]);
    assert_eq!(waiting(&app, k), [ids[2]]);
    assert_eq!(app.spawns.tab_spawns_in_flight, 2);
    assert!(!app.spawns.spawning.contains_key(&ids[1]));
    drop(land(&mut app, ids[0], k));
    app.on_seeded(ids[0]);
    assert_eq!(launched(&app), [ids[2]]);
}

#[test]
fn spawn_onto_an_ending_profile_waits_for_it() {
    let (mut app, jar) = rig("seat-ending");
    let k = key(&app, jar);
    let Claim::Seat(mut held) = app.cookies.site.claim(ViewKind::Webview2, Some(k), false) else { panic!("a seat") };
    held.lease.end();
    let s = spawn(&mut app, jar, SpawnPurpose::New);
    assert!(launched(&app).is_empty());
    assert_eq!(waiting(&app, k), [s]);
    drop(held);
    app.seat_sweep();
    assert_eq!(launched(&app), [s]);
    assert!(!joiner(&app, s));
}

#[test]
fn spawn_after_a_reaper_finishes_but_before_its_result_applies_is_not_first() {
    let (mut app, jar) = rig("seat-before-apply");
    let k = key(&app, jar);
    let first = spawn(&mut app, jar, SpawnPurpose::New);
    drop(land(&mut app, first, k));
    app.on_seeded(first);
    let mut ended = end(&mut app, first);
    ended.last = Some((app.nodes[&first].as_tab().unwrap().tab.jar.clone().unwrap(), "[]".into()));
    let s = spawn(&mut app, jar, SpawnPurpose::New);
    assert!(launched(&app).is_empty(), "the profile is ending: its last pull is not in the jar yet");
    app.apply_done(vec![ended]);
    app.seat_sweep();
    assert_eq!(launched(&app), [s]);
    assert!(!joiner(&app, s));
}

#[test]
fn ephemeral_non_webview2_and_lockless_tabs_are_throwaway_and_first() {
    let (mut app, jar) = rig("seat-throwaway");
    let e = crate::session_sync::tests::add_jar(&mut app, "E");
    app.set_jar_ephemeral(e, true);
    let a = spawn(&mut app, e, SpawnPurpose::New);
    let b = spawn_kind(&mut app, jar, SpawnPurpose::New, ViewKind::Servo);
    app.cookies.site = SiteData::default();
    let c = spawn(&mut app, jar, SpawnPurpose::New);
    assert_eq!(launched(&app), [a, b, c]);
    assert!(app.spawns.test_leases.is_empty(), "no profile");
    assert!(app.spawns.seating.is_empty());
}

/// The control `Seed` of a CEF start (D2): the jar as a merge, only for a CEF lease that joins (it may find no process
/// to join). Over the pure `process_seed`, since a test `launch` returns before it builds a `HostSpawn`.
#[test]
fn only_a_cef_join_carries_a_process_seed() {
    use crate::process_manager::site_data::Seed;
    let site = SiteData::for_test(temp_dir("process-seed"));
    let key = ProfileKey { jar: crate::card_id::testutil::node(1), gen: 0 };
    let cookie = crate::jar::Cookie {
        name: "sid".into(),
        value: "1".into(),
        domain: "a.com".into(),
        path: "/".into(),
        expires: None,
        secure: false,
        http_only: false,
        same_site: crate::jar::SameSite::Lax,
    };
    let cookies = [cookie];
    let claim = |kind: ViewKind| match site.claim(kind, Some(key), false) {
        Claim::Seat(profile) => profile.lease,
        _ => panic!("a seat"),
    };
    let seed = |kind: ViewKind, lease: Option<&crate::process_manager::site_data::ProfileLease>| {
        crate::tabs::jar_pull::process_seed(&kind.desc(), lease, &cookies)
    };
    let first = claim(ViewKind::Cef);
    assert_eq!(first.seed, Seed::Replace);
    assert_eq!(seed(ViewKind::Cef, Some(&first)), None, "a Replace start's own Seed carries the jar");
    let joiner = claim(ViewKind::Cef);
    assert_eq!(joiner.seed, Seed::Join);
    let json = seed(ViewKind::Cef, Some(&joiner)).expect("a CEF join carries the jar");
    let body: SeedBody<serde_json::Value> = serde_json::from_str(&json).unwrap();
    assert!(!body.replace, "a merge");
    assert_eq!(body.cookies.len(), 1);
    assert_eq!(seed(ViewKind::Cef, None), None, "no lease");
    let web_first = claim(ViewKind::Webview2);
    let web_joiner = claim(ViewKind::Webview2);
    assert_eq!(web_joiner.seed, Seed::Join);
    assert_eq!(seed(ViewKind::Webview2, Some(&web_joiner)), None, "WebView2 has no process to seed");
    drop((first, joiner, web_first, web_joiner));
    std::fs::create_dir_all(profile_dir(site.root.as_deref().unwrap(), ProfileId::cef(key))).unwrap();
    let merge = claim(ViewKind::Cef);
    assert_eq!(merge.seed, Seed::Merge);
    assert_eq!(seed(ViewKind::Cef, Some(&merge)), None, "a Merge start's own Seed carries the jar");
}

/// A close parks "hide it when it lands"; a queued spawn it cancels never lands, so nothing may be left to hide the
/// tab after a reopen.
#[test]
fn a_tab_closed_while_its_wake_is_queued_leaves_nothing_in_flight() {
    use crate::session_sync::tests::{add, app_on, sleeping_tab};
    let mut app = app_on(&temp_dir("seat-close-queued-wake").join("session.mnf"), 1);
    app.cookies.site = SiteData::for_test(temp_dir("seat-close-queued-wake-site"));
    let jar = crate::session_sync::tests::default_jar_id(&mut app);
    let k = key(&app, jar);
    spawn(&mut app, jar, SpawnPurpose::Restore);
    let tab = add(&mut app, crate::store::model::Kind::Tab, sleeping_tab("https://b/", "B"));
    assert!(app.save_session());
    app.wake_tab(tab, ViewKind::Webview2);
    assert_eq!(waiting(&app, k), [tab]);
    app.close_node(tab);
    assert!(waiting(&app, k).is_empty() && !app.nodes.contains_key(&tab));
    app.reopen_node(tab);
    assert!(app.nodes.contains_key(&tab));
    assert!(app.spawns.remote_in_flight.is_empty());
}
