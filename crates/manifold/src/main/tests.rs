use super::*;
use crate::card_id::testutil::{card, node};
use crate::session_sync::tests::{add_jar, default_jar_id};
use manifold_view_protocol::HostToView;

const SID: &str = r#"[{"name":"sid","value":"1","domain":"a.com","path":"/","expires":null,"secure":false,"http_only":true,"same_site":"Lax"}]"#;

/// C1: everything `forget_id` owns goes for the forgotten id, and only for it.
#[test]
fn forget_id_clears_every_id_keyed_table() {
    let mut app = App::default();
    let now = std::time::Instant::now();
    let (t, u) = (node(1), node(2));
    let (tc, uc) = (card(1), card(2));
    app.spawns.skip_convert.insert(t, true);
    app.scoped
        .pending_sleeps
        .insert(t, tabs::sleep::state::PendingSleep { why: tabs::sleep::state::SleepWhy::Manual, sent: now });
    // `PageState` is the hold `cancel_held` would act on: forgetting must leave no pending sleep behind.
    let state =
        manifold_view_protocol::PageState { scroll_x: 0.0, scroll_y: 0.0, dirty_form: false, leave_guard: None };
    app.cookies.cookie_holds.insert(t, (now, tabs::Held::PageState(state)));
    app.cookies.jar_pulls.insert(t, crate::tabs::PullOut { at: now, deep: false });
    app.cookies.jar_silent.insert(t, 1);
    app.scoped.saved_scroll.insert(t, tabs::sleep::state::SavedScroll::new(0.0, 1.0));
    app.scoped.saved_scroll.insert(u, tabs::sleep::state::SavedScroll::new(0.0, 1.0));
    app.scoped.nav_history.insert(t, trail::history::NavHistory::default());
    for _ in 0..page_tab_gate::POPUP_BURST {
        app.page_tab_gate.admit(t, true, now);
    }
    app.spawns.tab_crashes.insert(t, vec![now]);
    app.interaction.selected.extend([tc, uc]);
    app.scoped.naming_jar = Some((t, String::new()));
    app.scoped.renaming_group = Some((t, String::new()));
    app.menus.node_menu.open(t, egui::Pos2::ZERO);
    app.spawns.pending_respawn_focus = Some(t);
    app.interaction.peek_suppressed = Some(tc);
    app.interaction.dragging = Some(tc);
    app.link.connecting = Some((t, crate::caps::LINK));
    app.link.connect_drag = Some(t);
    app.interaction.hovered = Some(tc);

    app.doc.hidden_local.insert(t, crate::local_state::LocalNode::default());
    app.doc.hidden_local.insert(u, crate::local_state::LocalNode::default());
    app.scoped.level_views.insert(Some(t), crate::local_state::LevelView::default());
    app.scoped.level_views.insert(Some(u), crate::local_state::LevelView::default());
    app.forget_id(t);

    assert!(app.spawns.skip_convert.is_empty() && app.scoped.pending_sleeps.is_empty());
    assert!(app.cookies.cookie_holds.is_empty());
    assert!(app.cookies.jar_pulls.is_empty() && app.cookies.jar_silent.is_empty());
    assert!(
        !app.scoped.saved_scroll.contains_key(&t) && app.scoped.saved_scroll.contains_key(&u),
        "only t's entry goes"
    );
    assert!(app.scoped.nav_history.is_empty() && app.spawns.tab_crashes.is_empty());
    assert_eq!(app.page_tab_gate.admit(t, true, now), page_tab_gate::Admit::Open, "t's popup burst count went");
    assert_eq!(app.interaction.selected, HashSet::from([uc]));
    assert!(
        app.scoped.naming_jar.is_none() && app.scoped.renaming_group.is_none() && app.menus.node_menu.open.is_none()
    );
    assert!(app.spawns.pending_respawn_focus.is_none() && app.interaction.peek_suppressed.is_none());
    assert!(app.interaction.dragging.is_none() && app.link.connecting.is_none() && app.link.connect_drag.is_none());
    assert!(app.interaction.hovered.is_none());
    assert!(
        !app.doc.hidden_local.contains_key(&t) && app.doc.hidden_local.contains_key(&u),
        "only t's hidden state goes"
    );
    assert!(
        !app.scoped.level_views.contains_key(&Some(t)) && app.scoped.level_views.contains_key(&Some(u)),
        "only t's view goes"
    );
}

/// App fields whose type names a node or card id that `forget_id` does not name, each with why. Groups that own
/// id-keyed state are not here: their `forget` destructures `Self` exhaustively (`SpawnTracker::forget`, ...).
const EXCUSED: &[(&str, &str)] = &[
    ("node_order", "removed with `nodes` by each caller (kind-specific order); `unshow` takes it"),
    ("layout", "pruned to live nodes at every save (`layout.retain`)"),
    ("current_group", "`take_out` switches level"),
    ("focused", "`unshow`'s focus, split and view-mode logic"),
    ("split_tab", "`unshow`'s focus, split and view-mode logic"),
    ("viewed_image", "`unshow` clears it with the Item view; `image_view` resets when the image is gone"),
];

/// C1: a new `App` field whose type mentions a node or card id must be decided: named in `forget_id`'s body (a
/// group's `forget` call counts: the group destructures itself) or excused in `EXCUSED` with why. The scan sees
/// only `App`'s direct fields; a new group struct whose type hides its ids is the destructures' job, and stays
/// until ARC7 groups the loose item-view fields.
#[test]
fn every_id_field_of_app_is_forgotten_or_excused() {
    fn block<'a>(source: &'a str, header: &str, end: &str) -> Vec<&'a str> {
        source.lines().skip_while(|l| !l.trim_start().starts_with(header)).skip(1).take_while(|l| *l != end).collect()
    }
    let names_an_id = |ty: &str| {
        ty.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|word| word == "NodeId" || word == "CardId")
    };
    let app = block(include_str!("../main.rs"), "struct App {", "}");
    let fields: Vec<(&str, &str)> = app
        .iter()
        .map(|l| l.trim().trim_start_matches("pub(crate) "))
        .filter(|l| !l.starts_with("//") && !l.starts_with('#'))
        .filter_map(|l| l.split_once(": "))
        .collect();
    assert!(fields.len() > 50, "App's fields were found ({})", fields.len());
    let body = block(include_str!("../node_store.rs"), "pub(crate) fn forget_id(", "    }");
    let body = body.into_iter().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    assert!(body.contains("self.scoped"), "forget_id's body was found");
    let named = |name: &str| {
        let needle = format!("self.{name}");
        body.match_indices(&needle).any(|(at, _)| {
            !body[at + needle.len()..].chars().next().is_some_and(|c| c == '_' || c.is_ascii_alphanumeric())
        })
    };
    let undecided: Vec<String> = fields
        .iter()
        .filter(|(_, ty)| names_an_id(ty))
        .filter_map(|(name, _)| {
            let (forgotten, excused) = (named(name), EXCUSED.iter().any(|&(n, _)| n == *name));
            (forgotten == excused)
                .then(|| format!("{name}: {}", if excused { "both forgotten and excused" } else { "neither" }))
        })
        .collect();
    assert!(undecided.is_empty(), "decide each App field: {undecided:?}");
    for &(name, _) in EXCUSED {
        assert!(
            fields.iter().any(|(n, ty)| *n == name && names_an_id(ty)),
            "EXCUSED lists {name}, which is not an id field"
        );
    }
}

#[test]
fn window_geometry_is_saved_after_a_quiet_spell_not_per_event() {
    let mut app = App::default();
    let t0 = std::time::Instant::now();
    app.note_settings_changed();
    assert!(!app.flush_settings_if_due(t0), "not at once");
    app.note_settings_changed();
    assert!(app.flush_settings_if_due(t0 + SETTINGS_SAVE_DELAY * 2));
    assert!(!app.flush_settings_if_due(t0 + SETTINGS_SAVE_DELAY * 3), "flushed once");
    app.note_settings_changed();
    app.save_settings();
    assert!(!app.flush_settings_if_due(t0 + SETTINGS_SAVE_DELAY * 4), "an immediate save covers a pending one");
}

fn sid_key() -> jar::Key {
    ("sid".into(), "a.com".into(), "/".into())
}

fn on_default(app: &mut App, tab: NodeId) {
    let default = default_jar_id(app);
    bind(app, tab, default, jar::TabCookies::default());
}

/// Binds tab `tab` to `jar` at its current generation, believed to hold `cookies`, as its landing does; a missing tab
/// becomes a live fake WebView2 host first.
fn bind(app: &mut App, tab: NodeId, jar: NodeId, cookies: jar::TabCookies) {
    if app.nodes.get(&tab).and_then(|n| n.as_tab()).is_none() {
        drop(crate::session_sync::tests::live_tab_at(app, tab, process_manager::ViewKind::Webview2, "https://a/"));
    }
    let host = jar::HostJar { key: jar::ProfileKey { jar, gen: app.cookies.site.gens.current(jar) }, cookies, tab };
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).expect("a live tab").tab.jar = Some(host);
}

/// Tab `tab`'s jar binding, if it is live and has one.
fn binding(app: &App, tab: NodeId) -> Option<&jar::HostJar> {
    app.nodes.get(&tab).and_then(|n| n.as_tab()).and_then(|t| t.tab.jar.as_ref())
}

/// Tab `tab`'s host ended (closed, slept or replaced): its binding goes with it.
fn unbind(app: &mut App, tab: NodeId) {
    if let Some(t) = app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()) {
        t.tab.jar = None;
    }
}

fn default_jar(app: &App) -> &jar::Jar {
    &app.cookies.jars[&app.default_jar().expect("on_default made the Default")]
}

#[test]
fn pulled_cookies_reach_the_jar_and_a_logout_removes_them() {
    let mut app = App::default();
    on_default(&mut app, node(1));
    assert!(app.apply_pulled_cookies(node(1), jar::test_cookies(SID)));
    assert_eq!(default_jar(&app).cookies.len(), 1);
    // A body that does not parse is dropped by the `Pulled` arm before any merge: were it read as an empty dump, it
    // would log sid out.
    app.handle_view_message(
        node(1),
        manifold_view_protocol::ViewToHost::Pulled { last: false, json: "not json".into() },
    );
    assert_eq!(default_jar(&app).cookies.len(), 1, "a garbled pull changes nothing");
    app.handle_view_message(
        node(1),
        manifold_view_protocol::ViewToHost::Pulled { last: false, json: r#"{"cookies":[]}"#.into() },
    );
    assert!(default_jar(&app).cookies.is_empty(), "sid was known to a, so its absence is a logout");
}

#[test]
fn a_tab_that_never_saw_a_cookie_cannot_delete_it() {
    let mut app = App::default();
    // Tab b was opened before a logged in, so it was seeded with nothing.
    on_default(&mut app, node(1));
    on_default(&mut app, node(2));
    assert!(app.apply_pulled_cookies(node(1), jar::test_cookies(SID)));
    assert!(!app.apply_pulled_cookies(node(2), vec![]), "b never saw sid: its pull must not delete it");
    assert_eq!(default_jar(&app).cookies.len(), 1);
    assert!(app.apply_pulled_cookies(node(1), vec![]), "a logout seen by a (sid in a's known) does delete it");
    assert!(default_jar(&app).cookies.is_empty());
}

#[test]
fn a_seeded_tab_deletes_a_cookie_only_once_it_has_reported_it() {
    let mut app = App::default();
    on_default(&mut app, node(1));
    app.apply_pulled_cookies(node(1), jar::test_cookies(SID));
    let seeded = jar::TabCookies::seeded(&default_jar(&app).cookies);
    let default = app.default_jar().unwrap();
    bind(&mut app, node(2), default, seeded);
    assert!(!app.apply_pulled_cookies(node(2), vec![]), "the seed may have failed: an empty first pull is no logout");
    assert_eq!(default_jar(&app).cookies.len(), 1);
    assert!(!app.apply_pulled_cookies(node(2), jar::test_cookies(SID)), "b now holds sid, unchanged from its seed");
    assert!(binding(&app, node(2)).unwrap().cookies.reported.contains(&sid_key()));
    assert!(app.apply_pulled_cookies(node(2), vec![]), "b held sid and lost it: a logout");
    assert!(default_jar(&app).cookies.is_empty());
}

#[test]
fn a_pull_merges_into_the_jar_the_tab_was_spawned_with() {
    let mut app = App::default();
    let work = add_jar(&mut app, "Work");
    app.ensure_jar_loaded(work);
    bind(&mut app, node(1), work, jar::TabCookies::default());
    assert!(app.apply_pulled_cookies(node(1), jar::test_cookies(SID)));
    assert_eq!(app.cookies.jars[&work].cookies.len(), 1);
    let default = default_jar_id(&mut app);
    assert!(app.cookies.jars.get(&default).is_none_or(|j| j.cookies.is_empty()), "default untouched");
}

#[test]
fn a_pull_with_no_entry_or_a_deleted_jar_is_dropped() {
    let mut app = App::default();
    assert!(!app.apply_pulled_cookies(node(9), jar::test_cookies(SID)), "no binding: dropped");
    let work = add_jar(&mut app, "Work");
    bind(&mut app, node(1), work, jar::TabCookies::default());
    app.remove_remotely_deleted(work);
    assert!(!app.apply_pulled_cookies(node(1), jar::test_cookies(SID)), "its jar was deleted while it ran: dropped");
    assert!(app.cookies.jars.values().all(|j| j.cookies.is_empty()));
}

#[test]
fn resolve_jar_falls_back_to_default_and_flags_a_missing_jar() {
    let mut app = App::default();
    let work = add_jar(&mut app, "Work");
    let gone = store::model::NodeId { actor: store::model::ActorId(5), counter: 5 };
    let pick = |jar| app.resolve_jar(jar, None);
    assert_eq!(pick(None), None, "no Default yet");
    let default = default_jar_id(&mut app);
    let pick = |jar| app.resolve_jar(jar, None);
    assert_eq!(pick(None), Some((default, false)));
    assert_eq!(pick(Some(work)), Some((work, false)));
    assert_eq!(pick(Some(gone)), Some((default, true)));
}

#[test]
fn an_ephemeral_jar_never_writes_a_file() {
    let dir = store::testutil::temp_dir("jar-ephemeral");
    let mut app = App { jars_dir_override: Some(dir.clone()), ..App::default() };
    let tmp = add_jar(&mut app, "Throwaway");
    app.set_jar_ephemeral(tmp, true);
    app.ensure_jar_loaded(tmp);
    bind(&mut app, node(1), tmp, jar::TabCookies::default());
    assert!(app.apply_pulled_cookies(node(1), jar::test_cookies(SID)));
    assert!(!jar::Jar::path(&dir, tmp).exists());
    app.set_jar_ephemeral(tmp, false);
    assert!(jar::Jar::path(&dir, tmp).exists(), "turned off: saved");
    app.set_jar_ephemeral(tmp, true);
    assert!(!jar::Jar::path(&dir, tmp).exists(), "turned on: file deleted");
    assert_eq!(app.cookies.jars[&tmp].cookies.len(), 1, "cookies kept in memory until quit");
}

#[test]
fn closing_a_jar_keeps_its_file_and_clearing_empties_it() {
    let dir = store::testutil::temp_dir("jar-delete-clear");
    let mut app = App { jars_dir_override: Some(dir.clone()), ..App::default() };
    let work = add_jar(&mut app, "Work");
    let key = work;
    app.ensure_jar_loaded(key);
    bind(&mut app, node(1), key, jar::TabCookies::default());
    app.apply_pulled_cookies(node(1), jar::test_cookies(SID));
    app.flush_dirty_jars(None); // the round ends
    assert!(jar::Jar::path(&dir, key).exists());
    app.clear_site_data(key);
    assert!(app.cookies.jars[&key].cookies.is_empty());
    assert!(jar::Jar::load(&dir, key).cookies.is_empty(), "cleared on disk too");
    app.close_node(work);
    assert!(jar::Jar::path(&dir, key).exists(), "closing never wipes credentials");
    assert!(!app.cookies.jars.contains_key(&key));
}

/// A jar `Work` whose file holds one cookie, saved by an earlier run: this run has not loaded it.
fn jar_saved_earlier(name: &str) -> (std::path::PathBuf, App, store::model::NodeId) {
    let dir = store::testutil::temp_dir(name);
    let mut app = App { jars_dir_override: Some(dir.clone()), ..App::default() };
    let work = add_jar(&mut app, "Work");
    let mut jar = jar::Jar::default();
    jar.cookies = jar::test_cookies(SID);
    jar.save(&dir, work).unwrap();
    (dir, app, work)
}

/// Ephemeral on, then off, for a jar not loaded this run must not lose its saved logins: on
/// loads them first (they stay in memory until quit), off saves them back.
#[test]
fn ephemeral_on_then_off_keeps_an_unloaded_jars_cookies() {
    let (dir, mut app, work) = jar_saved_earlier("jar-ephemeral-unloaded");
    let key = work;
    app.set_jar_ephemeral(work, true);
    assert!(!jar::Jar::path(&dir, key).exists(), "on: the file goes");
    assert_eq!(app.cookies.jars[&key].cookies.len(), 1, "but its cookies were loaded first");
    app.set_jar_ephemeral(work, false);
    assert_eq!(jar::Jar::load(&dir, key).cookies.len(), 1, "off: saved back");
}

/// A locked jar's unreadable file (and its earlier copies) is never touched, ephemeral or not.
#[test]
fn ephemeral_on_leaves_a_locked_jars_files_alone() {
    let dir = store::testutil::temp_dir("jar-ephemeral-locked");
    let mut app = App { jars_dir_override: Some(dir.clone()), ..App::default() };
    let work = add_jar(&mut app, "Work");
    let key = work;
    // A directory where the file should be: reading it fails, so the jar loads locked.
    std::fs::create_dir(jar::Jar::path(&dir, key)).unwrap();
    let aside = dir.join(format!("{}.json.unreadable-100", key));
    std::fs::write(&aside, "x").unwrap();
    app.set_jar_ephemeral(work, true);
    assert!(app.jar_defs()[&work].ephemeral);
    assert!(jar::Jar::path(&dir, key).is_dir() && aside.exists());
    app.set_jar_ephemeral(work, false);
    assert!(jar::Jar::path(&dir, key).is_dir() && aside.exists(), "off saves nothing over it");
}

/// Settings asks before making a jar with saved logins ephemeral; one without, or turning it
/// off, acts at once.
#[test]
fn ephemeral_on_asks_first_only_when_the_jar_has_a_saved_file() {
    let (dir, mut app, work) = jar_saved_earlier("jar-ephemeral-confirm");
    app.request_jar_ephemeral(work, true);
    assert_eq!(app.confirm, Some(popups::Confirm::Jar(jar::defs::JarConfirm::Ephemeral(work))));
    assert!(!app.jar_defs()[&work].ephemeral, "nothing happens until confirmed");
    assert!(jar::Jar::path(&dir, work).exists());
    let (title, detail, button) = app.jar_confirm_text(jar::defs::JarConfirm::Ephemeral(work)).unwrap();
    assert_eq!((title.as_str(), button), ("Make Work ephemeral?", "Make Ephemeral"));
    assert!(detail.contains("deleted from disk now") && detail.contains("until Manifold quits"), "{detail}");
    app.confirm = None;
    let home = add_jar(&mut app, "Home");
    app.request_jar_ephemeral(home, true);
    assert!(app.confirm.is_none() && app.jar_defs()[&home].ephemeral, "no file: nothing to lose");
    app.request_jar_ephemeral(home, false);
    assert!(!app.jar_defs()[&home].ephemeral);
    app.set_jar_ephemeral(work, true);
    assert!(app.jar_confirm_text(jar::defs::JarConfirm::Ephemeral(work)).is_none(), "already ephemeral");
}

fn jar_saves(app: &App) -> usize {
    app.jar_saves.load(std::sync::atomic::Ordering::Relaxed)
}

/// Fifteen tabs pull a rotating cookie into one jar. They are saved once, when the round ends.
#[test]
fn a_burst_of_pulls_saves_the_jar() {
    let dir = store::testutil::temp_dir("jar-burst");
    let mut app = App { jars_dir_override: Some(dir.clone()), ..App::default() };
    let work = add_jar(&mut app, "Work");
    let key = work;
    app.ensure_jar_loaded(key);
    let before = jar_saves(&app);
    for t in 0..15u64 {
        let tab = node(100 + t);
        bind(&mut app, tab, key, jar::TabCookies::default());
        let dump = SID.replace(r#""value":"1""#, &format!(r#""value":"v{t}""#));
        assert!(app.apply_pulled_cookies(tab, jar::test_cookies(&dump)), "pull {t} changed the jar");
    }
    assert_eq!(jar_saves(&app) - before, 0, "nothing is written until the round ends");
    app.flush_dirty_jars(None);
    assert_eq!(jar_saves(&app) - before, 1, "then the jar is saved once");
    assert_eq!(jar::Jar::load(&dir, key).cookies[0].value, "v14", "the file holds the last value");
}

/// A dirty jar is saved once no pull is pending, or once it has waited `JAR_FLUSH_AFTER`. A pull
/// that timed out unanswered keeps its entry but holds nothing back.
#[test]
fn a_dirty_jar_is_saved_when_its_pull_round_ends() {
    use std::time::{Duration, Instant};
    let dir = store::testutil::temp_dir("jar-flush-round");
    let mut app = App { jars_dir_override: Some(dir.clone()), ..App::default() };
    on_default(&mut app, node(1));
    let t0 = Instant::now();
    app.cookies.jar_pulls.insert(node(2), crate::tabs::PullOut { at: t0, deep: false }); // b's pull is still out
    assert!(app.apply_pulled_cookies(node(1), jar::test_cookies(SID)));
    // Deadlines from the jar's own dirty mark, not from `t0`: a loaded machine can take any time between the two.
    let dirty = *app.cookies.jar_dirty.values().next().expect("the pull marked the jar dirty");
    app.flush_dirty_jars(Some(dirty + Duration::from_millis(500)));
    assert_eq!(jar_saves(&app), 0, "b's pull is pending and the jar is not due yet");
    app.flush_dirty_jars(Some(dirty + tabs::JAR_FLUSH_AFTER));
    assert_eq!(jar_saves(&app), 1, "due: saved although b's pull is pending");
    app.flush_dirty_jars(Some(dirty + tabs::JAR_FLUSH_AFTER * 2));
    assert_eq!(jar_saves(&app), 1, "saved jars are clean");

    // The round ends before the jar is due (500 ms after its mark): first with b's pull timed out, then with none.
    assert!(app.apply_pulled_cookies(node(1), vec![]));
    let dirty = *app.cookies.jar_dirty.values().next().expect("the pull marked the jar dirty");
    let timed_out = dirty.checked_sub(tabs::JAR_PULL_TIMEOUT).expect("the clock reaches back 10 s");
    app.cookies.jar_pulls.insert(node(2), crate::tabs::PullOut { at: timed_out, deep: false });
    app.flush_dirty_jars(Some(dirty + Duration::from_millis(500)));
    assert!(app.cookies.jar_pulls.contains_key(&node(2)), "a timed-out pull keeps its entry");
    assert_eq!(jar_saves(&app), 2, "but it is not pending: the round is over");

    assert!(app.apply_pulled_cookies(node(1), jar::test_cookies(SID)));
    let dirty = *app.cookies.jar_dirty.values().next().expect("the pull marked the jar dirty");
    app.cookies.jar_pulls.remove(&node(2)); // b answered
    app.flush_dirty_jars(Some(dirty + Duration::from_millis(500)));
    assert_eq!(jar_saves(&app), 3, "no pull is out: the round is over");
}

/// A jar whose first login is not on disk yet still asks before ephemeral deletes it.
#[test]
fn ephemeral_on_asks_first_for_a_jar_whose_cookies_are_not_saved_yet() {
    let dir = store::testutil::temp_dir("jar-ephemeral-dirty");
    let mut app = App { jars_dir_override: Some(dir.clone()), ..App::default() };
    let work = add_jar(&mut app, "Work");
    let key = work;
    app.ensure_jar_loaded(key);
    bind(&mut app, node(1), key, jar::TabCookies::default());
    assert!(app.apply_pulled_cookies(node(1), jar::test_cookies(SID)));
    app.request_jar_ephemeral(work, true);
    assert_eq!(app.confirm, Some(popups::Confirm::Jar(jar::defs::JarConfirm::Ephemeral(work))));
}

#[test]
fn a_sleeping_tab_never_needs_a_switch_and_a_deleted_jar_switches_to_default() {
    let mut app = App::default();
    let work = add_jar(&mut app, "Work");
    let t = crate::session_sync::tests::add(
        &mut app,
        crate::store::model::Kind::Tab,
        crate::session_sync::tests::sleeping_tab("https://a/", "A"),
    );
    // Asleep it has no host, so no binding (`ViewTab::jar`), whatever jar it ran on before.
    app.set_jar_edge(t, Some(work));
    assert!(!app.will_switch(t), "asleep: it spawns into the new jar");
    app.clear_site_data(work);
    assert!(!app.will_switch(t), "asleep: it spawns into the cleared jar anyway");
    assert!(app.scoped.pending_sleeps.is_empty(), "the sweeps after each jar change asked nothing of it");
    // A host spawned with Work whose jar is then deleted must head for Default.
    app.remove_remotely_deleted(work);
    let default = default_jar_id(&mut app);
    assert_eq!(app.effective_jar(t).map(|r| r.0), Some(default));
}

#[test]
fn clearing_a_jar_switches_its_running_tabs() {
    let mut app = App::default();
    let default = default_jar_id(&mut app);
    bind(&mut app, node(1), default, jar::TabCookies::default());
    let work = add_jar(&mut app, "Work");
    bind(&mut app, node(2), work, jar::TabCookies::default());
    app.set_jar_edge(node(2), Some(work));
    app.clear_site_data(default);
    assert!(app.will_switch(node(1)));
    assert!(!app.will_switch(node(2)), "another jar's tab keeps its host");
    bind(&mut app, node(1), default, jar::TabCookies::default()); // its replacement landed on the new generation
    assert!(!app.will_switch(node(1)));
}

/// Lands a fake host of `kind` for tab `id` on `jar`; returns everything it was sent.
fn land(app: &mut App, id: NodeId, jar: Option<NodeId>, kind: process_manager::ViewKind) -> Vec<HostToView> {
    let key = jar.map(|jar| jar::ProfileKey { jar, gen: app.cookies.site.gens.current(jar) });
    land_key(app, id, key, kind)
}

/// `land` with the key its spawn read when it started.
fn land_key(
    app: &mut App,
    id: NodeId,
    key: Option<jar::ProfileKey>,
    kind: process_manager::ViewKind,
) -> Vec<HostToView> {
    let (mut tab, mut peer) = process_manager::ViewTab::fake(kind);
    app.seed_landed_host(id, key, (&crate::tabs::SpawnPurpose::New, None), None, &mut tab);
    crate::session_sync::tests::insert_live_tab(app, id, tab, "https://a/");
    peer.sent()
}

/// The cookies in `sent`'s first message, which must be a seed.
fn seed_in(sent: &[HostToView]) -> Vec<jar::Cookie> {
    match sent.first() {
        Some(HostToView::Seed(json)) => {
            let body: manifold_view_protocol::SeedBody<jar::Cookie> = serde_json::from_str(json).unwrap();
            assert!(body.replace, "every host is seeded with replace");
            body.cookies
        }
        _ => panic!("the host's first message is not a seed"),
    }
}

/// The seed is read when the host lands, not when its spawn started: a pull in between is in it, and in the baseline.
#[test]
fn a_host_lands_seeded_with_its_jar_as_it_is_then() {
    let mut app = App::default();
    let key = default_jar_id(&mut app);
    app.ensure_jar_loaded(key);
    on_default(&mut app, node(1));
    assert!(app.apply_pulled_cookies(node(1), jar::test_cookies(SID)));
    let sent = land(&mut app, node(2), Some(key), process_manager::ViewKind::Cef);
    assert_eq!(seed_in(&sent).len(), 1);
    assert!(binding(&app, node(2)).unwrap().cookies.baseline.contains_key(&sid_key()));
}

/// A Clear Site Data while a host starts leaves it on the generation its spawn read: it is seeded empty (the seed
/// reads the jar when it lands), its pulls are dropped, and it switches when out of sight. Landing needs no check.
#[test]
fn a_clear_during_a_spawn_leaves_the_host_on_the_old_generation() {
    let mut app = App::default();
    let key = default_jar_id(&mut app);
    on_default(&mut app, node(1));
    app.apply_pulled_cookies(node(1), jar::test_cookies(SID));
    unbind(&mut app, node(1)); // its host ended
    let spawned = jar::ProfileKey { jar: key, gen: app.cookies.site.gens.current(key) };
    app.clear_site_data(key);
    let sent = land_key(&mut app, node(3), Some(spawned), process_manager::ViewKind::Cef);
    assert!(seed_in(&sent).is_empty());
    assert!(!app.apply_pulled_cookies(node(3), jar::test_cookies(SID)), "its generation was cleared: dropped");
    assert!(default_jar(&app).cookies.is_empty());
    assert!(app.will_switch(node(3)));
}

/// A jar engine waits for its seed, so one with no jar is still sent an empty one.
#[test]
fn a_jar_engine_with_no_jar_is_seeded_empty() {
    let mut app = App::default();
    let sent = land(&mut app, node(1), None, process_manager::ViewKind::Webview2);
    assert!(seed_in(&sent).is_empty());
    assert!(binding(&app, node(1)).is_none());
}

/// Cookie values do not travel to an engine with no use for them, and it starts believed to hold none.
#[test]
fn an_engine_without_jars_is_not_seeded() {
    let mut app = App::default();
    let key = default_jar_id(&mut app);
    on_default(&mut app, node(1));
    assert!(app.apply_pulled_cookies(node(1), jar::test_cookies(SID)));
    assert!(land(&mut app, node(2), Some(key), process_manager::ViewKind::Servo).is_empty());
    assert_eq!(
        binding(&app, node(2)),
        Some(&jar::HostJar {
            key: jar::ProfileKey { jar: key, gen: 0 },
            cookies: jar::TabCookies::default(),
            tab: node(2)
        })
    );
}

#[test]
fn a_jar_deleted_during_a_spawn_seeds_empty() {
    let mut app = App::default();
    let work = add_jar(&mut app, "Work");
    app.ensure_jar_loaded(work);
    bind(&mut app, node(1), work, jar::TabCookies::default());
    assert!(app.apply_pulled_cookies(node(1), jar::test_cookies(SID)));
    app.remove_remotely_deleted(work);
    let sent = land(&mut app, node(2), Some(work), process_manager::ViewKind::Cef);
    assert!(seed_in(&sent).is_empty());
}

/// The pull `request_sleep` (or a timed pull, or one already in flight) sends a reseed tab still returns the
/// cookies its engine was seeded with; they must not refill the jar the user just cleared.
#[test]
fn a_cleared_jar_is_not_refilled_by_its_old_tabs_pulls() {
    let mut app = App::default();
    on_default(&mut app, node(1));
    let default = default_jar_id(&mut app);
    app.clear_site_data(default);
    assert!(
        !app.apply_pulled_cookies(node(1), jar::test_cookies(SID)),
        "a host still holding the old cookies: dropped"
    );
    assert!(default_jar(&app).cookies.is_empty());
    app.clear_cookie_state(node(1)); // its replacement host landed
    on_default(&mut app, node(1));
    assert!(app.apply_pulled_cookies(node(1), jar::test_cookies(SID)), "the new host's pulls count again");
}

#[test]
fn a_pending_pull_blocks_another_until_it_times_out() {
    use std::time::{Duration, Instant};
    let now = Instant::now();
    let pulls: HashMap<NodeId, tabs::PullOut> = [(node(3), tabs::PullOut { at: now, deep: false })].into();
    assert!(tabs::pull_pending(&pulls, node(3), now + Duration::from_secs(1)));
    assert!(!tabs::pull_pending(&pulls, node(3), now + Duration::from_secs(11)), "a silent host is asked again");
    assert!(!tabs::pull_pending(&pulls, node(8), now));
}

fn sleep_answer() -> tabs::Held {
    tabs::Held::PageState(manifold_view_protocol::PageState {
        scroll_x: 0.0,
        scroll_y: 0.0,
        dirty_form: false,
        leave_guard: None,
    })
}

fn swap_answer() -> tabs::Held {
    tabs::Held::Snapshot(process_manager::ViewKind::Cef)
}

#[test]
fn a_second_hold_cancels_the_first_so_the_latest_request_wins() {
    let mut app = App::default();
    app.cookies.jar_pulls.insert(node(3), crate::tabs::PullOut { at: std::time::Instant::now(), deep: false });
    // Sleep, then swap: only the swap stays parked, and the sleep's pending entry is gone (no timeout sleep).
    app.scoped.pending_sleeps.insert(
        node(3),
        tabs::sleep::state::PendingSleep { why: tabs::sleep::state::SleepWhy::Manual, sent: std::time::Instant::now() },
    );
    assert!(app.hold_for_cookies(node(3), sleep_answer()).is_none());
    assert!(app.hold_for_cookies(node(3), swap_answer()).is_none());
    assert!(matches!(app.cookies.cookie_holds[&node(3)].1, tabs::Held::Snapshot(..)));
    assert!(app.scoped.pending_sleeps.is_empty(), "the cancelled sleep left nothing behind");
    // Swap, then sleep: only the sleep stays parked.
    assert!(app.hold_for_cookies(node(3), sleep_answer()).is_none());
    assert!(matches!(app.cookies.cookie_holds[&node(3)].1, tabs::Held::PageState(..)));
    assert_eq!(app.cookies.cookie_holds.len(), 1);
}

#[test]
fn a_respawn_drops_a_held_answer_meant_for_the_old_host() {
    let mut app = App::default();
    app.cookies.jar_pulls.insert(node(3), crate::tabs::PullOut { at: std::time::Instant::now(), deep: false });
    app.scoped.pending_sleeps.insert(
        node(3),
        tabs::sleep::state::PendingSleep { why: tabs::sleep::state::SleepWhy::Manual, sent: std::time::Instant::now() },
    );
    assert!(app.hold_for_cookies(node(3), sleep_answer()).is_none());
    app.clear_cookie_state(node(3)); // what a spawn result for the same id does first
    assert!(
        app.cookies.cookie_holds.is_empty() && app.cookies.jar_pulls.is_empty() && app.scoped.pending_sleeps.is_empty()
    );
    app.release_expired_cookie_holds();
    app.release_cookie_hold(node(3)); // nothing left to run against the new host
}

#[test]
fn closing_a_tab_clears_its_cookie_bookkeeping() {
    use crate::session_sync::tests::{add, sleeping_tab};
    use crate::store::model::Kind;
    let mut app = App::default();
    let tab = add(&mut app, Kind::Tab, sleeping_tab("https://x.test/", "A"));
    app.cookies.jar_pulls.insert(tab, crate::tabs::PullOut { at: std::time::Instant::now(), deep: false });
    app.cookies.jar_silent.insert(tab, 2);
    app.cookies
        .cookie_holds
        .insert(tab, (std::time::Instant::now(), tabs::Held::Snapshot(process_manager::ViewKind::Cef)));
    app.remove_tab(tab);
    assert!(
        !app.cookies.jar_pulls.contains_key(&tab)
            && !app.cookies.jar_silent.contains_key(&tab)
            && !app.cookies.cookie_holds.contains_key(&tab)
    );
}

#[test]
fn a_host_that_never_answers_is_given_up_on_after_three_pulls() {
    use std::time::{Duration, Instant};
    let (mut pulls, mut silent) = (HashMap::new(), HashMap::new());
    let t0 = Instant::now();
    assert!(tabs::start_pull(&mut pulls, &mut silent, node(3), t0, false));
    assert!(!tabs::start_pull(&mut pulls, &mut silent, node(3), t0 + Duration::from_secs(1), false), "pending");
    assert!(tabs::start_pull(&mut pulls, &mut silent, node(3), t0 + Duration::from_secs(30), false), "second ask");
    assert!(tabs::start_pull(&mut pulls, &mut silent, node(3), t0 + Duration::from_secs(60), false), "third ask");
    assert!(
        !tabs::start_pull(&mut pulls, &mut silent, node(3), t0 + Duration::from_secs(90), false),
        "three silences: stop"
    );
    assert!(!pulls.contains_key(&node(3)), "so no hold waits on it");
    assert!(!tabs::start_pull(&mut pulls, &mut silent, node(3), t0 + Duration::from_secs(300), false));
    silent.clear(); // a reply (or a respawn) resets it
    assert!(tabs::start_pull(&mut pulls, &mut silent, node(3), t0 + Duration::from_secs(400), false));
}

#[test]
fn a_sleep_answer_is_held_for_a_pending_pull_and_released_by_it() {
    let mut app = App::default();
    let state =
        || manifold_view_protocol::PageState { scroll_x: 0.0, scroll_y: 0.0, dirty_form: false, leave_guard: None };
    assert!(app.hold_for_cookies(node(3), tabs::Held::PageState(state())).is_some(), "no pull pending: act now");
    app.cookies.jar_pulls.insert(node(3), crate::tabs::PullOut { at: std::time::Instant::now(), deep: false });
    assert!(app.hold_for_cookies(node(3), tabs::Held::PageState(state())).is_none());
    assert!(app.cookies.cookie_holds.contains_key(&node(3)));
    app.release_cookie_hold(node(3));
    assert!(app.cookies.cookie_holds.is_empty());
}

#[test]
fn remove_from_group_moves_up_one_level() {
    let mut app = App::default();
    use crate::store::model::Kind;
    let group = || (Kind::Group, Runtime::None);
    let note = || (Kind::Note, Runtime::Note(NotePayload { text: String::new(), editing: false }));
    let (outer, inner, deep, shallow) = (node(1), node(2), node(3), node(4));
    for (id, group, (kind, payload)) in [
        (outer, None, group()),
        (inner, Some(outer), group()),
        (deep, Some(inner), note()),
        (shallow, Some(outer), note()),
    ] {
        app.test_node(id, kind, payload);
        app.edit_group(id, group);
    }

    app.remove_from_group(deep);
    assert_eq!(app.doc.mirror.group(deep), Some(outer));
    app.remove_from_group(shallow);
    assert_eq!(app.doc.mirror.group(shallow), None);
    app.remove_from_group(shallow);
    assert_eq!(app.doc.mirror.group(shallow), None);
}

const A: NodeId = NodeId { actor: store::model::ActorId(1), counter: 1 };
const B: NodeId = NodeId { actor: store::model::ActorId(1), counter: 2 };
const S: NodeId = NodeId { actor: store::model::ActorId(1), counter: 3 };

/// Groups `a` and `b` inside each other in the mirror, plus group `s` outside them: the cycle two replicas'
/// racing moves can leave there until the next save aligns it with the document.
fn mirror_group_cycle() -> App {
    let mut app = App::default();
    for id in [A, B, S] {
        app.test_node(id, crate::store::model::Kind::Group, Runtime::None);
    }
    app.edit_group(A, Some(B));
    app.edit_group(B, Some(A));
    app
}

#[test]
fn a_merge_into_a_group_cycle_is_refused() {
    let mut app = mirror_group_cycle();
    app.merge_groups(S, A);
    assert!(app.nodes.contains_key(&S), "the merge is refused, so the source stays");
}

#[test]
fn destroying_a_group_in_a_cycle_ends() {
    let mut app = mirror_group_cycle();
    app.destroy_group(A);
    assert!(!app.nodes.contains_key(&A) && !app.nodes.contains_key(&B), "both go");
    assert!(app.nodes.contains_key(&S));
}

/// Two concurrent re-parents can make a parent cycle: the store doesn't cycle-check `parent`.
#[test]
fn a_parent_cycle_counts_as_a_cycle() {
    let mut app = App::default();
    let (x, y, z) = (node(1), node(2), node(3));
    app.edit_parent(x, Some(y));
    app.edit_parent(y, Some(x));
    assert!(app.would_create_cycle(z, x));
}

#[test]
fn node_ids_without_a_store_are_unique_store_ids() {
    let mut app = App::default();
    let a = app.alloc_node_id();
    let b = app.alloc_node_id();
    assert_ne!(a, b);
    assert_eq!((a.actor, a.counter + 1), (b.actor, b.counter));
}

#[test]
fn a_new_group_takes_the_smallest_free_number() {
    let mut app = App::default();
    let add = |app: &mut App, name: &str| {
        app.place_group(None, name, Placement { group: None, pos: egui::Vec2::ZERO });
    };
    assert_eq!(app.default_group_name(), "Group 1");
    add(&mut app, "Group 1");
    add(&mut app, "Group 3");
    assert_eq!(app.default_group_name(), "Group 2", "a dissolved group's number is reused, never duplicated");
    add(&mut app, "Group 2");
    assert_eq!(app.default_group_name(), "Group 4");
}

/// Save As (Settings or headless `SAVESESSIONAS`) with nothing left of the name does nothing; before, the headless
/// path skipped `sanitize_session_name`.
#[test]
fn save_as_with_nothing_left_of_the_name_does_nothing() {
    let mut app = App::default();
    app.save_named_session("\u{200B} ..");
    assert!(app.toasts.save_toast_queue.is_empty(), "{:?}", app.toasts.save_toast_queue);
    app.save_named_session("Trip");
    assert_eq!(app.toasts.save_toast_queue.len(), 1, "under test there is no session file");
}

/// A toast shows a long URL's start and an ellipsis, cut on a character boundary.
#[test]
fn a_toast_url_is_cut_to_eighty_characters() {
    assert_eq!(App::toast_url("https://a/"), "https://a/");
    let long = format!("data:text/plain,{}", "é".repeat(500));
    let shown = App::toast_url(&long);
    assert_eq!(shown.chars().count(), 81);
    assert!(shown.starts_with("data:text/plain,é") && shown.ends_with("é\u{2026}"), "{shown}");
    assert_eq!(App::toast_url(&"x".repeat(80)), "x".repeat(80));
}

/// Save As while startup's personal state is unread carries none into the copy; once read, it carries this
/// profile's.
#[test]
fn save_as_while_personal_state_is_unread_carries_none() {
    let mut app = App::default();
    assert!(app.local_state_for_copy().is_some());
    app.doc.local_persist.local_unread =
        Some(session_sync::LocalUnread { retry_at: std::time::Instant::now(), fresh: false });
    assert_eq!(app.local_state_for_copy(), None);
}

/// Review fix: a Windows device name survives `sanitize_session_name` but can't be a file; Save As says so
/// instead of "No session file".
#[test]
fn save_as_a_device_name_says_why() {
    let mut app = App::default();
    app.save_named_session("Con");
    assert_eq!(Vec::from(app.toasts.save_toast_queue.clone()), ["Not a session name: Con"]);
}
