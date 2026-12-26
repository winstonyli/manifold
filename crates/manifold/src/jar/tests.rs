use super::*;
use crate::card_id::testutil::node;
use crate::store::model::{ActorId, NodeId};
use crate::store::testutil::temp_dir;

/// A fixed jar id for tests that need one jar; its file is `000000000000000d-1.json`.
fn d() -> NodeId {
    NodeId { actor: ActorId(0xd), counter: 1 }
}

fn c(name: &str, value: &str) -> Cookie {
    Cookie {
        name: name.into(),
        value: value.into(),
        domain: "example.com".into(),
        path: "/".into(),
        expires: None,
        secure: false,
        http_only: true,
        same_site: SameSite::Lax,
    }
}

/// Wave 2 (Jar H3): one save of a 3000-cookie jar (serialize, DPAPI on Windows, temp file, rename). Timing,
/// not correctness, so ignored: `cargo test --release -j 8 -p manifold --bins jar_save_cost -- --ignored --nocapture`.
#[test]
#[ignore]
fn jar_save_cost() {
    use crate::store::testutil::{report, timed};
    let dir = temp_dir("jar-save-cost");
    let cookies = (0..3000).map(|i| c(&format!("n{i}"), &format!("value-{i}-0123456789abcdef"))).collect();
    let jar = Jar { cookies, ..Jar::default() };
    report("save, 3000 cookies", timed(40, || jar.save(&dir, d()).unwrap()));
}

fn key(name: &str) -> Key {
    (name.into(), "example.com".into(), "/".into())
}

/// `merge` as it was before the index (4b833af), the reference the indexed one must match.
fn merge_reference(jar: &mut Vec<Cookie>, pulled: Vec<Cookie>, tab: &mut TabCookies) -> bool {
    let before = jar.clone();
    let t = now();
    let pulled_keys: HashSet<Key> = pulled.iter().map(Cookie::key).collect();
    for gone in tab.reported.difference(&pulled_keys) {
        jar.retain(|c| c.key() != *gone);
    }
    for p in &pulled {
        let k = p.key();
        if tab.baseline.get(&k).is_some_and(|b| b.same_as(p)) {
            continue;
        }
        match jar.iter_mut().position(|c| c.key() == k) {
            _ if p.expired(t) => jar.retain(|c| c.key() != k),
            Some(i) if jar[i].same_as(p) => {}
            Some(i) => jar[i] = p.clone(),
            None => jar.push(p.clone()),
        }
    }
    jar.retain(|c| !c.expired(t));
    let reported = std::mem::replace(&mut tab.reported, pulled_keys);
    tab.baseline.retain(|k, _| !reported.contains(k));
    tab.baseline.extend(pulled.into_iter().map(|p| (p.key(), p)));
    *jar != before
}

/// Pulls hold one cookie per key, as an engine's dump does. Every fourth starting jar repeats keys, which no code
/// path writes but a hand-edited or legacy file could hold: the index must match the reference there too.
#[test]
fn the_indexed_merge_matches_the_reference() {
    let mut rng = crate::store::testutil::XorShift(11);
    let cookie = |rng: &mut crate::store::testutil::XorShift| {
        let mut x = c(&format!("n{}", rng.below(12)), &format!("v{}", rng.below(3)));
        x.expires = match rng.below(4) {
            0 => Some(1.0),
            1 => Some(4_000_000_000.0),
            _ => None,
        };
        x
    };
    let unique = |v: Vec<Cookie>| {
        let mut seen = HashSet::new();
        v.into_iter().filter(|x| seen.insert(x.key())).collect::<Vec<_>>()
    };
    for round in 0..500 {
        let raw: Vec<Cookie> = (0..rng.below(10)).map(|_| cookie(&mut rng)).collect();
        let start = if round % 4 == 0 { raw } else { unique(raw) };
        let mut tab = TabCookies::seeded(&start);
        let (mut jar, mut reference) = (Jar { cookies: start.clone(), ..Jar::default() }, start.clone());
        let mut ref_tab = TabCookies::seeded(&start);
        for _ in 0..3 {
            let pulled = unique((0..rng.below(10)).map(|_| cookie(&mut rng)).collect());
            let got = jar.merge(pulled.clone(), &mut tab);
            let want = merge_reference(&mut reference, pulled, &mut ref_tab);
            assert_eq!((got, &jar.cookies), (want, &reference), "round {round}");
            assert_eq!(tab, ref_tab, "round {round}");
        }
    }
}

#[test]
fn a_pulled_cookie_replaces_the_stored_one_with_the_same_key() {
    let mut jar = Jar { cookies: vec![c("sid", "old")], ..Jar::default() };
    let mut tab = TabCookies::seeded(&jar.cookies);
    assert!(jar.merge(vec![c("sid", "new")], &mut tab));
    assert_eq!(jar.cookies, vec![c("sid", "new")]);
}

#[test]
fn a_cookie_missing_from_the_pull_is_deleted_only_if_the_tab_reported_it() {
    let mut jar = Jar { cookies: vec![c("sid", "1"), c("fresh", "2")], ..Jar::default() };
    let mut tab = TabCookies { reported: [key("sid")].into(), ..TabCookies::default() };
    assert!(jar.merge(vec![], &mut tab));
    assert_eq!(jar.cookies, vec![c("fresh", "2")], "sid was a logout; fresh was never seen by the engine");
}

#[test]
fn an_expired_pulled_cookie_deletes_the_stored_one_with_its_key() {
    let mut jar = Jar { cookies: vec![c("sid", "1"), c("other", "2")], ..Jar::default() };
    let mut gone = c("sid", "1");
    gone.expires = Some(1.0);
    assert!(jar.merge(vec![gone], &mut TabCookies::default()), "the engine's own expiry wins");
    assert_eq!(jar.cookies, vec![c("other", "2")]);
}

#[test]
fn a_stale_idle_tab_does_not_overwrite_a_rotated_token() {
    let mut jar = Jar { cookies: vec![c("sid", "v1")], ..Jar::default() };
    let mut active = TabCookies::seeded(&jar.cookies);
    let mut idle = TabCookies::seeded(&jar.cookies);
    assert!(jar.merge(vec![c("sid", "v2")], &mut active), "the site rotated sid in the active tab");
    assert!(!jar.merge(vec![c("sid", "v1")], &mut idle), "the idle tab's v1 is what it was seeded with");
    assert_eq!(jar.cookies, vec![c("sid", "v2")]);
    assert!(!jar.merge(vec![c("sid", "v1")], &mut idle), "nor on its later pulls");
    assert_eq!(jar.cookies, vec![c("sid", "v2")]);
}

#[test]
fn a_seeded_cookie_the_tab_never_reported_survives_a_pull_without_it() {
    let mut jar = Jar { cookies: vec![c("sid", "1"), c("pref", "2")], ..Jar::default() };
    let mut tab = TabCookies::seeded(&jar.cookies);
    // The engine rejected sid's seed: its first pull has only pref.
    assert!(!jar.merge(vec![c("pref", "2")], &mut tab));
    assert_eq!(jar.cookies, vec![c("sid", "1"), c("pref", "2")]);
    assert!(!jar.merge(vec![c("pref", "2")], &mut tab), "still not a logout on the next pull");
    assert_eq!(jar.cookies.len(), 2);
}

#[test]
fn a_cookie_one_pull_confirmed_and_the_next_lacks_is_deleted() {
    let mut jar = Jar { cookies: vec![c("sid", "1")], ..Jar::default() };
    let mut tab = TabCookies::seeded(&jar.cookies);
    assert!(!jar.merge(vec![c("sid", "1")], &mut tab));
    assert!(jar.merge(vec![], &mut tab), "the tab held sid and now does not: a logout");
    assert!(jar.cookies.is_empty());
    assert!(tab.baseline.is_empty() && tab.reported.is_empty());
}

#[test]
fn an_empty_pull_from_a_tab_that_never_reported_deletes_nothing() {
    let mut jar = Jar { cookies: vec![c("sid", "1")], ..Jar::default() };
    let mut tab = TabCookies::seeded(&jar.cookies);
    assert!(!jar.merge(vec![], &mut tab));
    assert_eq!(jar.cookies, vec![c("sid", "1")]);
}

fn expiring(name: &str, value: &str, expires: f64) -> Cookie {
    Cookie { expires: Some(expires), ..c(name, value) }
}

#[test]
fn expiries_within_a_millisecond_are_the_same_cookie() {
    let e = 4_102_444_800.123_456;
    assert!(expiring("sid", "1", e).same_as(&expiring("sid", "1", e + 0.000_001)), "a conversion wobble");
    assert!(!expiring("sid", "1", e).same_as(&expiring("sid", "1", e + 0.01)));
    assert!(!expiring("sid", "1", e).same_as(&expiring("sid", "2", e)), "the value still counts");
    assert!(!expiring("sid", "1", e).same_as(&c("sid", "1")), "a session cookie is not a persistent one");
    assert!(c("sid", "1").same_as(&c("sid", "1")));
}

#[test]
fn an_expiry_wobble_is_ignored_and_a_real_expiry_change_wins() {
    let e = 4_102_444_800.123_456;
    let mut jar = Jar { cookies: vec![expiring("sid", "v1", e)], ..Jar::default() };
    let mut active = TabCookies::seeded(&jar.cookies);
    let mut idle = TabCookies::seeded(&jar.cookies);
    assert!(jar.merge(vec![expiring("sid", "v2", e + 3600.0)], &mut active), "rotated, with a new Max-Age");
    // The idle tab's copy of v1 came back through its engine a microsecond off: still its seed, not a change.
    assert!(!jar.merge(vec![expiring("sid", "v1", e + 0.000_001)], &mut idle));
    assert_eq!(jar.cookies, vec![expiring("sid", "v2", e + 3600.0)]);
    // The active tab's own copy wobbles too: no change, so no save.
    assert!(!jar.merge(vec![expiring("sid", "v2", e + 3_600.000_001)], &mut active));
    // A real expiry change (a sliding session) wins.
    assert!(jar.merge(vec![expiring("sid", "v2", e + 7200.0)], &mut active));
    assert_eq!(jar.cookies, vec![expiring("sid", "v2", e + 7200.0)]);
}

#[test]
fn an_unseeded_tab_reporting_the_jars_cookie_with_a_wobble_changes_nothing() {
    let e = 4_102_444_800.5;
    let mut jar = Jar { cookies: vec![expiring("sid", "1", e)], ..Jar::default() };
    assert!(!jar.merge(vec![expiring("sid", "1", e - 0.000_001)], &mut TabCookies::default()));
    assert_eq!(jar.cookies, vec![expiring("sid", "1", e)]);
}

#[test]
fn debug_never_prints_a_cookie_value() {
    let jar = Jar { cookies: vec![c("sid", "TOP-SECRET")], ..Jar::default() };
    let text = format!("{jar:?} {:?}", c("sid", "TOP-SECRET"));
    assert!(!text.contains("TOP-SECRET") && text.contains("<redacted>") && text.contains("sid"), "{text}");
}

#[test]
fn merging_the_same_cookies_changes_nothing() {
    let mut jar = Jar { cookies: vec![c("sid", "1")], ..Jar::default() };
    let mut tab = TabCookies::seeded(&jar.cookies);
    assert!(!jar.merge(vec![c("sid", "1")], &mut tab));
}

#[test]
fn an_expired_cookie_is_dropped_on_merge() {
    let mut gone = c("old", "x");
    gone.expires = Some(1.0);
    let mut jar = Jar::default();
    assert!(!jar.merge(vec![gone], &mut TabCookies::default()), "nothing was added, so nothing changed");
    assert!(jar.cookies.is_empty());
}

#[test]
fn the_jar_round_trips_through_its_file() {
    let dir = temp_dir("jar-roundtrip");
    let jar = Jar { cookies: vec![c("sid", "1")], ..Jar::default() };
    jar.save(&dir, d()).unwrap();
    assert_eq!(Jar::load(&dir, d()), jar);
}

fn asides(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("000000000000000d-1.json.unreadable-"))
        .collect();
    v.sort();
    v
}

#[test]
fn a_second_failure_keeps_the_first_aside() {
    let dir = temp_dir("jar-two-asides");
    std::fs::write(Jar::path(&dir, d()), "first").unwrap();
    Jar::load(&dir, d());
    std::fs::write(Jar::path(&dir, d()), "second").unwrap();
    Jar::load(&dir, d());
    let a = asides(&dir);
    assert_eq!(a.len(), 2);
    let mut contents: Vec<_> = a.iter().map(|p| std::fs::read(p).unwrap()).collect();
    contents.sort();
    assert_eq!(contents, vec![b"first".to_vec(), b"second".to_vec()]);
}

#[test]
fn a_header_only_or_truncated_file_goes_aside() {
    let dir = temp_dir("jar-header-only");
    std::fs::write(Jar::path(&dir, d()), b"MJR1").unwrap();
    assert_eq!(Jar::load(&dir, d()), Jar::default());
    assert_eq!(asides(&dir).len(), 1);
    Jar { cookies: vec![c("sid", "1")], ..Jar::default() }.save(&dir, d()).unwrap();
    let bytes = std::fs::read(Jar::path(&dir, d())).unwrap();
    std::fs::write(Jar::path(&dir, d()), &bytes[..bytes.len() / 2]).unwrap();
    assert_eq!(Jar::load(&dir, d()), Jar::default());
    assert_eq!(asides(&dir).len(), 2);
}

#[test]
fn an_unreadable_path_locks_the_jar_and_save_leaves_it_alone() {
    let dir = temp_dir("jar-locked");
    // A directory where the file should be: reading it fails with something other than NotFound.
    std::fs::create_dir(Jar::path(&dir, d())).unwrap();
    let jar = Jar::load(&dir, d());
    assert!(jar.locked);
    Jar { cookies: vec![c("sid", "1")], ..jar }.save(&dir, d()).unwrap();
    assert!(Jar::path(&dir, d()).is_dir());
}

#[cfg(windows)]
#[test]
fn a_failed_aside_rename_locks_the_jar_and_the_file_survives() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = temp_dir("jar-rename-fails");
    std::fs::write(Jar::path(&dir, d()), "not json").unwrap();
    // Opened without FILE_SHARE_DELETE, so the rename fails while it is held (read allowed).
    let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(Jar::path(&dir, d())).unwrap();
    let jar = Jar::load(&dir, d());
    assert!(jar.locked);
    jar.save(&dir, d()).unwrap();
    drop(held);
    assert_eq!(std::fs::read(Jar::path(&dir, d())).unwrap(), b"not json");
}

#[test]
fn load_leaves_a_live_instances_tmp_alone_and_save_leaves_no_tmp() {
    let dir = temp_dir("jar-tmp");
    // This test's own process stands in for another running instance mid-save.
    let live = dir.join(format!("000000000000000d-1.json.{}.tmp", std::process::id()));
    std::fs::write(&live, "theirs").unwrap();
    Jar::load(&dir, d());
    assert_eq!(std::fs::read(&live).unwrap(), b"theirs", "a live instance may be mid-save");
    std::fs::remove_file(&live).unwrap();
    Jar { cookies: vec![c("sid", "1")], ..Jar::default() }.save(&dir, d()).unwrap();
    let names: Vec<String> =
        std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(names, ["000000000000000d-1.json"], "the save's own temp file is gone");
}

#[test]
fn load_deletes_a_tmp_whose_process_is_gone() {
    let dir = temp_dir("jar-dead-tmp");
    // A pid no process has (Windows pids are multiples of 4; Linux caps them far below this).
    let dead = dir.join("000000000000000d-1.json.4294967295.tmp");
    let other = dir.join("000000000000000d-1.json.notapid.tmp");
    std::fs::write(&dead, "crashed save").unwrap();
    std::fs::write(&other, "x").unwrap();
    Jar::load(&dir, d());
    assert!(!dead.exists(), "a crashed save's copy of the jar");
    assert!(other.exists(), "only 000000000000000d-1.json.<pid>.tmp files are touched");
    assert!(process_alive(std::process::id()) && !process_alive(4_294_967_295));
}

#[test]
fn a_dead_counter_form_tmp_is_deleted_too() {
    let dir = temp_dir("jar-dead-tmp-n");
    let dead = dir.join("000000000000000d-1.json.4294967295-3.tmp");
    std::fs::write(&dead, "crashed save").unwrap();
    Jar::load(&dir, d());
    assert!(!dead.exists());
}

#[test]
fn only_the_five_newest_unreadable_files_are_kept() {
    let dir = temp_dir("jar-aside-cap");
    for i in 0..7 {
        std::fs::write(Jar::path(&dir, d()), format!("bad{i}")).unwrap();
        Jar::load(&dir, d());
    }
    let mut kept: Vec<_> = asides(&dir).iter().map(|p| std::fs::read_to_string(p).unwrap()).collect();
    kept.sort();
    assert_eq!(kept, ["bad2", "bad3", "bad4", "bad5", "bad6"]);
}

#[test]
fn a_missing_file_loads_as_an_empty_jar() {
    assert_eq!(Jar::load(&temp_dir("jar-missing"), d()), Jar::default());
}

#[test]
fn a_corrupt_file_loads_empty_and_is_moved_aside() {
    let dir = temp_dir("jar-corrupt");
    std::fs::write(Jar::path(&dir, d()), "not json").unwrap();
    assert_eq!(Jar::load(&dir, d()), Jar::default());
    assert!(!Jar::path(&dir, d()).exists());
    assert_eq!(std::fs::read(&asides(&dir)[0]).unwrap(), b"not json");
}

#[test]
fn protect_and_unprotect_round_trip() {
    let plain = b"{\"cookies\":[]} some bytes";
    let blob = protect(plain).unwrap();
    assert_eq!(unprotect(&blob).unwrap(), plain);
}

#[test]
fn a_saved_jar_is_protected_on_disk() {
    let dir = temp_dir("jar-protected");
    let jar = Jar { cookies: vec![c("sid", "SECRET123")], ..Jar::default() };
    jar.save(&dir, d()).unwrap();
    let bytes = std::fs::read(Jar::path(&dir, d())).unwrap();
    assert!(bytes.starts_with(b"MJR1"));
    if cfg!(windows) {
        assert!(!String::from_utf8_lossy(&bytes).contains("SECRET123"), "the value must not appear on disk");
    }
    assert_eq!(Jar::load(&dir, d()), jar);
}

#[test]
fn a_legacy_plaintext_jar_loads_and_the_next_save_protects_it() {
    let dir = temp_dir("jar-legacy");
    let jar = Jar { cookies: vec![c("sid", "1")], ..Jar::default() };
    std::fs::write(Jar::path(&dir, d()), serde_json::to_vec(&jar).unwrap()).unwrap();
    assert_eq!(Jar::load(&dir, d()), jar);
    jar.save(&dir, d()).unwrap();
    assert!(std::fs::read(Jar::path(&dir, d())).unwrap().starts_with(b"MJR1"));
}

#[test]
fn a_tampered_protected_file_loads_empty_and_is_kept_aside() {
    let dir = temp_dir("jar-tamper");
    Jar { cookies: vec![c("sid", "1")], ..Jar::default() }.save(&dir, d()).unwrap();
    let mut bytes = std::fs::read(Jar::path(&dir, d())).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(Jar::path(&dir, d()), &bytes).unwrap();
    assert_eq!(Jar::load(&dir, d()), Jar::default());
    assert_eq!(std::fs::read(&asides(&dir)[0]).unwrap(), bytes);
    // A save after the failed load writes a fresh file and leaves the aside copy alone.
    Jar::default().save(&dir, d()).unwrap();
    assert_eq!(asides(&dir).len(), 1);
}

#[test]
fn a_jar_file_is_named_by_its_node_id() {
    let dir = temp_dir("jar-named-file");
    let named = NodeId { actor: ActorId(0xab), counter: 3 };
    assert_eq!(Jar::path(&dir, d()), dir.join("000000000000000d-1.json"));
    assert_eq!(Jar::path(&dir, named), dir.join("00000000000000ab-3.json"));
    let a = Jar { cookies: vec![c("sid", "alice")], ..Jar::default() };
    let b = Jar { cookies: vec![c("sid", "bob")], ..Jar::default() };
    a.save(&dir, d()).unwrap();
    b.save(&dir, named).unwrap();
    assert_eq!(Jar::load(&dir, d()), a);
    assert_eq!(Jar::load(&dir, named), b);
    Jar::delete_files(&dir, named).unwrap();
    assert!(!Jar::path(&dir, named).exists());
    Jar::delete_files(&dir, named).unwrap(); // already gone: fine
    assert_eq!(Jar::load(&dir, d()), a, "the default jar is untouched");
}

/// Every copy of a deleted jar goes, and only that jar's: `…-12` shares `…-1`'s prefix.
#[test]
fn delete_files_takes_only_that_jars_copies() {
    let dir = temp_dir("jar-delete-files");
    let one = NodeId { actor: ActorId(7), counter: 1 };
    let twelve = NodeId { actor: ActorId(7), counter: 12 };
    let (a, b) = (file_name(one), file_name(twelve));
    let gone = [a.clone(), format!("{a}.unreadable-5"), format!("{a}.unreadable-5-1"), format!("{a}.4294967295.tmp")];
    let kept =
        [format!("{a}.{}.tmp", std::process::id()), b.clone(), format!("{b}.unreadable-5"), "default.json".into()];
    for name in gone.iter().chain(&kept) {
        std::fs::write(dir.join(name), "x").unwrap();
    }
    Jar::delete_files(&dir, one).unwrap();
    for name in &gone {
        assert!(!dir.join(name).exists(), "{name}");
    }
    for name in &kept {
        assert!(dir.join(name).exists(), "{name}");
    }
}

#[test]
fn an_unreadable_named_jar_goes_aside_under_its_own_name() {
    let dir = temp_dir("jar-named-aside");
    let named = NodeId { actor: ActorId(1), counter: 2 };
    std::fs::write(Jar::path(&dir, named), "garbage").unwrap();
    assert!(Jar::load(&dir, named).cookies.is_empty());
    let names: Vec<String> =
        std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert!(names.iter().any(|n| n.starts_with("0000000000000001-2.json.unreadable-")), "{names:?}");
    assert!(asides(&dir).is_empty(), "no aside for the other jar");
}

#[test]
fn view_json_parses_into_cookies() {
    let json = r#"{"cookies":[{"name":"a","value":"b","domain":"x.com","path":"/","expires":null,"secure":true,"http_only":false,"same_site":"Strict"}]}"#;
    let body = pulled_from_json(json).unwrap();
    assert_eq!(body.cookies[0].same_site, SameSite::Strict);
    assert!(body.storage.is_none());
    assert!(pulled_from_json("nope").is_err());
    assert!(pulled_from_json("[]").is_err(), "the bare array is no body");
}

/// M3: a dump that doesn't parse says where, never what. serde's own message would quote the input ("unknown
/// variant `SECRET`"), and a cookie value is a credential. It stays all or nothing: a cookie skipped from a pull
/// would read as a logout and be deleted from the jar.
#[test]
fn a_bad_dump_reports_where_without_echoing_a_value() {
    let good = r#"{"name":"a","value":"b","domain":"x.com","path":"/","expires":null,"secure":true,"http_only":false,"same_site":"Strict"}"#;
    let bad = r#"{"name":"sid","value":"SECRET","domain":"a","path":"/","expires":null,"secure":true,"http_only":true,"same_site":"SECRET"}"#;
    let err = pulled_from_json(&format!(r#"{{"cookies":[{bad}]}}"#)).map(|_| ()).unwrap_err();
    assert!(err.contains("line 1"), "{err}");
    assert!(!err.contains("SECRET"), "{err}");
    assert!(pulled_from_json(&format!(r#"{{"cookies":[{good},{bad}]}}"#)).is_err(), "all or nothing");
    assert_eq!(pulled_from_json(&format!(r#"{{"cookies":[{good}]}}"#)).map(|b| b.cookies.len()), Ok(1));
}

#[test]
fn cookie_state_forget_drops_one_tabs_entries_and_returns_its_hold() {
    let now = std::time::Instant::now();
    let mut state = CookieState::default();
    for (id, kind) in [(node(1), crate::ViewKind::Webview2), (node(2), crate::ViewKind::Cef)] {
        state.cookie_holds.insert(id, (now, crate::tabs::Held::Snapshot(kind)));
        state.jar_pulls.insert(id, crate::tabs::PullOut { at: now, deep: false });
        state.jar_silent.insert(id, 1);
    }
    state.jar_dirty.insert(d(), now);
    state.jar_last_pull = Some(now);

    let held = state.forget(node(1));

    assert!(matches!(held, Some((_, crate::tabs::Held::Snapshot(crate::ViewKind::Webview2)))));
    assert!(!state.cookie_holds.contains_key(&node(1)));
    assert!(!state.jar_pulls.contains_key(&node(1)) && !state.jar_silent.contains_key(&node(1)));
    assert!(state.cookie_holds.contains_key(&node(2)));
    assert!(state.jar_pulls.contains_key(&node(2)) && state.jar_silent.contains_key(&node(2)));
    assert!(state.jar_dirty.len() == 1 && state.jar_last_pull.is_some(), "jar-wide state stays");
    assert!(state.forget(node(3)).is_none());
}

const SID: &str = r#"[{"name":"sid","value":"1","domain":"a.com","path":"/","expires":null,"secure":false,"http_only":true,"same_site":"Lax"}]"#;

/// The binding a pull merges through lives on the host's own `ViewTab`, not in a side table.
#[test]
fn pull_merges_through_the_hosts_own_binding() {
    let mut app = crate::App::default();
    let jar = crate::session_sync::tests::default_jar_id(&mut app);
    let _peer = bound_tab(&mut app, node(1), jar);

    assert!(app.apply_pulled_cookies(node(1), test_cookies(SID)));

    assert_eq!(app.cookies.jars[&jar].cookies.len(), 1);
    let bound = app.nodes.get(&node(1)).and_then(|n| n.as_tab()).and_then(|t| t.tab.jar.as_ref());
    assert!(bound.is_some_and(|h| h.key.jar == jar && h.cookies.reported.len() == 1), "no hold: the binding stays");
    // Every field of the per-jar state, so a side table of hosts cannot come back unnoticed.
    let CookieState { jars: _, site: _, cookie_holds: _, jar_last_pull: _, jar_pulls: _, jar_silent: _, jar_dirty: _ } =
        &app.cookies;
}

#[test]
fn pull_on_a_tab_without_a_binding_is_ignored() {
    let mut app = crate::App::default();
    let jar = crate::session_sync::tests::default_jar_id(&mut app);
    app.ensure_jar_loaded(jar);
    let _peer = crate::session_sync::tests::live_tab_at(&mut app, node(1), crate::ViewKind::Webview2, "https://a/");

    assert!(!app.apply_pulled_cookies(node(1), test_cookies(SID)));

    assert!(app.cookies.jars[&jar].cookies.is_empty());
    assert!(app.nodes.get(&node(1)).and_then(|n| n.as_tab()).is_some_and(|t| t.tab.jar.is_none()));
}

/// A live WebView2 tab `id` bound to `jar` at its current generation, as its landing leaves it.
fn bound_tab(app: &mut crate::App, id: NodeId, jar: NodeId) -> crate::session_sync::tests::Peer {
    let peer = crate::session_sync::tests::live_tab_at(app, id, crate::ViewKind::Webview2, "https://a/");
    let key = ProfileKey { jar, gen: app.cookies.site.gens.current(jar) };
    let host = HostJar { key, cookies: TabCookies::default(), tab: id };
    app.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).unwrap().tab.jar = Some(host);
    peer
}

fn binding(app: &crate::App, id: NodeId) -> HostJar {
    app.nodes.get(&id).and_then(|n| n.as_tab()).and_then(|t| t.tab.jar.clone()).expect("a bound tab")
}

/// An App whose site data is a temp folder, so generations persist as they do in a profile.
fn site_app(name: &str) -> crate::App {
    let mut app = crate::App::default();
    app.cookies.site = crate::process_manager::site_data::SiteData::for_test(temp_dir(name));
    app
}

#[test]
fn last_pull_from_before_a_clear_is_dropped() {
    let mut app = site_app("gen-last-pull");
    let jar = crate::session_sync::tests::default_jar_id(&mut app);
    let _peer = bound_tab(&mut app, node(1), jar);
    let mut host = binding(&app, node(1));
    app.clear_site_data(jar);
    let dirty = app.cookies.jar_dirty.clone();

    assert_eq!(app.merge_pull(&mut host, test_cookies(SID)), None, "a pull from the old generation");

    assert!(app.cookies.jars[&jar].cookies.is_empty());
    assert_eq!(app.cookies.jar_dirty, dirty, "the pull marks nothing");
}

/// A host's last pull, merged once its reaper is joined (`App::apply_done`).
fn ended_with(host: HostJar, array: &str) -> crate::process_manager::Ended {
    crate::process_manager::Ended { last: Some((host, test_pulled(array))), lease: None }
}

#[test]
fn last_pull_reaches_the_jar_through_apply_done() {
    let mut app = site_app("gen-done-merge");
    let jar = crate::session_sync::tests::default_jar_id(&mut app);
    let _peer = bound_tab(&mut app, node(1), jar);
    let host = binding(&app, node(1));

    app.apply_done(vec![ended_with(host, SID)]);

    assert_eq!(app.cookies.jars[&jar].cookies.len(), 1);
    assert!(app.cookies.jar_dirty.contains_key(&jar), "marked for the next save");
}

/// An app with a jars folder and persistent site data, its Default jar, and the ended states of hosts seated
/// together on the jar's folder, which exists: one per entry of `lasts`, each that host's last pull or none (it
/// never answered).
fn ended_on_folder(name: &str, lasts: &[Option<&str>]) -> (crate::App, ProfileKey, Vec<crate::process_manager::Ended>) {
    use crate::process_manager::site_data::{profile_dir, Claim, ProfileId, SiteData};
    let dir = temp_dir(name);
    let mut app = crate::session_sync::tests::app_on(&dir.join("session.mnf"), 1);
    let jar = crate::session_sync::tests::default_jar_id(&mut app);
    app.ensure_jar_loaded(jar);
    app.cookies.site = SiteData::for_test(dir.join("site-data"));
    app.jars_dir_override = Some(dir.join("jars"));
    let key = ProfileKey { jar, gen: 0 };
    let leases: Vec<_> = lasts
        .iter()
        .map(|_| match app.cookies.site.claim(crate::ViewKind::Webview2, Some(key), false) {
            Claim::Seat(profile) => profile.lease,
            _ => panic!("a seat"),
        })
        .collect();
    std::fs::create_dir_all(profile_dir(&dir.join("site-data"), ProfileId::webview2(key))).unwrap();
    let ended = leases
        .into_iter()
        .zip(lasts)
        .map(|(lease, last)| {
            let (mut tab, _peer) = crate::process_manager::ViewTab::fake(crate::ViewKind::Webview2);
            tab.lease = Some(lease);
            let mut ended = tab.end_for_test();
            ended.last =
                last.map(|array| (HostJar { key, cookies: TabCookies::default(), tab: node(1) }, test_pulled(array)));
            ended
        })
        .collect();
    (app, key, ended)
}

fn synced(app: &crate::App, key: ProfileKey) -> bool {
    use crate::process_manager::site_data::{profile_dir, ProfileId, SYNCED};
    profile_dir(app.cookies.site.root.as_deref().unwrap(), ProfileId::webview2(key)).join(SYNCED).exists()
}

/// h1: once a last host's last pull is in the jar and the jar is on disk, its folder holds nothing the jar lacks.
#[test]
fn a_merged_and_saved_last_pull_marks_the_folder_synced() {
    let (mut app, key, ended) = ended_on_folder("synced-mark", &[Some(SID)]);
    app.apply_done(ended);
    assert!(synced(&app, key));
    assert!(!app.cookies.jar_dirty.contains_key(&key.jar), "saved at once");
}

/// A host that never answered its last pull, or a jar whose file was not written (locked), leaves the folder possibly
/// newer than the jar file: no mark, so the next first host merges.
#[test]
fn a_missing_last_pull_or_an_unsaved_jar_leaves_the_folder_unmarked() {
    let (mut app, key, ended) = ended_on_folder("synced-no-pull", &[None]);
    app.apply_done(ended);
    assert!(!synced(&app, key), "no last pull");
    let (mut app, key, ended) = ended_on_folder("synced-locked", &[Some(SID)]);
    app.cookies.jars.insert(key.jar, crate::jar::Jar::locked_empty("a test"));
    app.apply_done(ended);
    assert!(!synced(&app, key), "a locked jar writes nothing");
}

/// A last pull whose body does not parse is no merged pull: it writes no mark and changes nothing in the jar.
#[test]
fn a_garbled_last_pull_writes_no_mark() {
    let (mut app, key, mut ended) = ended_on_folder("synced-garbled", &[None]);
    ended[0].last = Some((HostJar { key, cookies: TabCookies::default(), tab: node(1) }, "not json".into()));
    app.apply_done(ended);
    assert!(!synced(&app, key), "an unreadable last pull may have missed anything: the next first host merges");
    assert!(app.cookies.jars[&key.jar].cookies.is_empty());
    assert!(!app.cookies.jar_dirty.contains_key(&key.jar));
}

/// Two hosts on one folder end in one batch and only one answers: the other may have set cookies after the answer's
/// dump, so the folder is not marked (review of h1).
#[test]
fn one_unanswered_host_of_a_batch_leaves_its_folder_unmarked() {
    let (mut app, key, ended) = ended_on_folder("synced-sibling", &[Some(SID), None]);
    app.apply_done(ended);
    assert!(!synced(&app, key));
    let (mut app, key, ended) = ended_on_folder("synced-both", &[Some(SID), Some(SID)]);
    app.apply_done(ended);
    assert!(synced(&app, key), "both answered");
}

#[test]
fn last_pull_from_before_a_clear_is_dropped_by_apply_done() {
    let mut app = site_app("gen-done-clear");
    let jar = crate::session_sync::tests::default_jar_id(&mut app);
    let _peer = bound_tab(&mut app, node(1), jar);
    let host = binding(&app, node(1));
    app.clear_site_data(jar);
    let dirty = app.cookies.jar_dirty.clone();

    app.apply_done(vec![ended_with(host, SID)]);

    assert!(app.cookies.jars[&jar].cookies.is_empty());
    assert_eq!(app.cookies.jar_dirty, dirty, "the pull marks nothing");
}

#[test]
fn running_hosts_pull_after_a_clear_is_dropped_and_it_switches() {
    let mut app = site_app("gen-running");
    let jar = crate::session_sync::tests::default_jar_id(&mut app);
    let _peer = bound_tab(&mut app, node(1), jar);
    app.clear_site_data(jar);

    assert!(app.cookies.site.gens.is_cleared(binding(&app, node(1)).key));
    assert!(!app.apply_pulled_cookies(node(1), test_cookies(SID)));
    assert!(app.cookies.jars[&jar].cookies.is_empty());
    assert!(app.will_switch(node(1)), "it still holds the cleared data");
}

#[test]
fn ephemeral_on_bumps_gen_and_drops_old_pulls_but_does_not_switch() {
    let mut app = site_app("gen-ephemeral");
    let work = crate::session_sync::tests::add_jar(&mut app, "Work");
    let _peer = bound_tab(&mut app, node(1), work);
    app.set_jar_edge(node(1), Some(work));
    app.set_jar_ephemeral(work, true);

    assert_eq!(app.cookies.site.gens.current(work), 1);
    assert!(!app.apply_pulled_cookies(node(1), test_cookies(SID)), "a pull from before the toggle");
    assert!(!app.will_switch(node(1)), "making a jar ephemeral restarts no tab");
}

fn signal_jar() -> Jar {
    Jar {
        passkeys: vec![
            test_passkey("a1", "a.test", "u1"),
            test_passkey("a2", "a.test", "u1"),
            test_passkey("b1", "a.test", "u2"),
            test_passkey("c1", "c.test", "u1"),
        ],
        ..Jar::default()
    }
}

fn ids(jar: &Jar) -> Vec<&str> {
    jar.passkeys.iter().map(|p| p.id.as_str()).collect()
}

#[test]
fn a_jar_with_passkeys_round_trips_and_hides_keys_on_disk() {
    let dir = temp_dir("jar-passkeys-round-trip");
    let mut hidden = test_passkey("a2", "a.test", "u1");
    hidden.hidden = true;
    let jar = Jar {
        cookies: vec![c("sid", "1")],
        passkeys: vec![test_passkey("a1", "a.test", "u1"), hidden],
        ..Jar::default()
    };
    jar.save(&dir, d()).unwrap();
    let bytes = std::fs::read(Jar::path(&dir, d())).unwrap();
    if cfg!(windows) {
        assert!(!String::from_utf8_lossy(&bytes).contains("PRIVATEKEY"), "the key must not appear on disk");
    }
    assert_eq!(Jar::load(&dir, d()), jar);
    let json = serde_json::to_string(&jar).unwrap();
    assert_eq!(json.matches("\"hidden\"").count(), 1, "false is not written: {json}");
    let none = serde_json::to_string(&Jar::default()).unwrap();
    assert!(!none.contains("passkeys"), "an empty list is not written: {none}");
    let old: Jar = serde_json::from_str(r#"{"cookies":[]}"#).unwrap();
    assert!(old.passkeys.is_empty(), "a file without the field loads");
}

#[test]
fn debug_hides_the_key() {
    let p = test_passkey("a1", "a.test", "u1");
    let shown = format!("{p:?} {:?}", Jar { passkeys: vec![p.clone()], ..Jar::default() });
    assert!(!shown.contains("PRIVATEKEY"), "{shown}");
    assert!(shown.contains("bytes"), "{shown}");
}

#[test]
fn an_unknown_signal_deletes() {
    let mut jar = signal_jar();
    let unknown = |rp: &str, id: &str| PasskeySignal::Unknown { rp: rp.into(), id: id.into() };
    assert!(jar.apply_signal(&unknown("a.test", "a2")));
    assert_eq!(ids(&jar), ["a1", "b1", "c1"]);
    assert!(!jar.apply_signal(&unknown("a.test", "a2")), "already gone");
    assert!(!jar.apply_signal(&unknown("c.test", "a1")), "that id belongs to another rp");
    assert_eq!(ids(&jar), ["a1", "b1", "c1"]);
}

#[test]
fn an_accepted_signal_hides_and_restores() {
    let mut jar = signal_jar();
    let accepted = |ids: &[&str]| PasskeySignal::Accepted {
        rp: "a.test".into(),
        user_id: "u1".into(),
        ids: ids.iter().map(|s| (*s).to_owned()).collect(),
    };
    assert!(jar.apply_signal(&accepted(&["a1"])));
    let hidden: Vec<_> = jar.passkeys.iter().map(|p| p.hidden).collect();
    assert_eq!(hidden, [false, true, false, false], "a2 is not listed; the other user and rp are untouched");
    assert!(!jar.apply_signal(&accepted(&["a1"])), "the same list again changes nothing");
    assert!(jar.apply_signal(&accepted(&["a1", "a2"])));
    assert!(jar.passkeys.iter().all(|p| !p.hidden), "listed again: restored");
    assert!(jar.apply_signal(&accepted(&[])));
    assert_eq!(jar.passkeys.iter().filter(|p| p.hidden).count(), 2, "an empty list hides both of the user's");
}

#[test]
fn a_details_signal_renames() {
    let mut jar = signal_jar();
    let details = |user: &str, name: &str| PasskeySignal::Details {
        rp: "a.test".into(),
        user_id: user.into(),
        name: name.into(),
    };
    assert!(jar.apply_signal(&details("u1", "Alice B")));
    let names: Vec<_> = jar.passkeys.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Alice B", "Alice B", "alice", "alice"]);
    assert!(!jar.apply_signal(&details("u1", "Alice B")), "the same name again changes nothing");
}

#[test]
fn a_signal_for_another_rp_changes_nothing() {
    let mut jar = signal_jar();
    let before = jar.clone();
    let other = "other.test".to_owned();
    for signal in [
        PasskeySignal::Unknown { rp: other.clone(), id: "a1".into() },
        PasskeySignal::Accepted { rp: other.clone(), user_id: "u1".into(), ids: vec![] },
        PasskeySignal::Details { rp: other, user_id: "u1".into(), name: "x".into() },
    ] {
        assert!(!jar.apply_signal(&signal));
    }
    assert_eq!(jar, before);
}

#[test]
fn merge_passkeys_adds_only_absent_ids() {
    let mut jar = signal_jar();
    let mut changed = test_passkey("a1", "a.test", "u1");
    changed.name = "other".into();
    jar.merge_passkeys(vec![changed, test_passkey("n1", "n.test", "u1")]);
    assert_eq!(ids(&jar), ["a1", "a2", "b1", "c1", "n1"]);
    assert_eq!(jar.passkeys[0].name, "alice", "the jar's own copy wins");
}

#[test]
fn put_grant_replaces_and_forget_removes() {
    use manifold_view_protocol::PermissionKind::{Camera, Microphone};
    let mut jar = Jar::default();
    assert_eq!(jar.grant_for("https://a.test", Camera), None);
    jar.put_grant("https://a.test", Camera, true);
    jar.put_grant("https://a.test", Microphone, false);
    jar.put_grant("https://b.test", Camera, false);
    assert_eq!(jar.grant_for("https://a.test", Camera), Some(true));
    jar.put_grant("https://a.test", Camera, false);
    assert_eq!(jar.grant_for("https://a.test", Camera), Some(false), "replaced");
    assert_eq!(jar.grants.len(), 3, "not doubled");
    jar.forget_grant("https://a.test", Camera);
    assert_eq!(jar.grant_for("https://a.test", Camera), None);
    assert_eq!(jar.grant_for("https://a.test", Microphone), Some(false), "other kind kept");
    assert_eq!(jar.grant_for("https://b.test", Camera), Some(false), "other origin kept");
    jar.forget_grant("https://a.test", Camera); // nothing to forget: no panic
}

/// The jar file as the code before `GrantKind` wrote it: a grant's `kind` was a bare permission name. A file that stops
/// parsing is set aside whole, cookies included, so this must keep reading.
#[test]
fn an_old_jar_files_grants_still_read() {
    use manifold_view_protocol::PermissionKind::Camera;
    let dir = crate::store::testutil::temp_dir("jar-old-grants");
    let old = r#"{"cookies":[{"name":"sid","value":"v","domain":"a.test","path":"/","expires":null,"secure":true,"http_only":true,"same_site":"Lax"}],"grants":[{"origin":"https://a.test","kind":"Camera","allow":true}]}"#;
    std::fs::write(Jar::path(&dir, d()), old).unwrap();
    let jar = Jar::load(&dir, d());
    assert!(!jar.is_locked());
    assert_eq!(jar.grant_for("https://a.test", Camera), Some(true));
    assert_eq!(jar.grants.len(), 1);
    assert_eq!(jar.cookies.len(), 1, "the cookie in the same file survives");
    assert_eq!((jar.cookies[0].name.as_str(), jar.cookies[0].value.as_str()), ("sid", "v"));
    let aside =
        std::fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains("unreadable"));
    assert!(!aside, "the file was not set aside");
}

#[test]
fn a_launch_grant_round_trips_beside_a_permission() {
    use manifold_view_protocol::PermissionKind::Camera;
    let dir = crate::store::testutil::temp_dir("jar-launch-grant");
    let mut jar = Jar::default();
    jar.put_grant("https://a.test", Camera, true);
    jar.put_grant("https://a.test", GrantKind::Launch("zoommtg".into()), false);
    jar.put_grant("https://a.test", GrantKind::Launch("zoommtg".into()), true);
    assert_eq!(jar.grants.len(), 2, "replaced, not doubled");
    let json = serde_json::to_string(&jar).unwrap();
    assert!(json.contains(r#""kind":"Camera""#) && json.contains(r#""kind":"zoommtg""#), "{json}");
    jar.save(&dir, d()).unwrap();
    let back = Jar::load(&dir, d());
    assert_eq!(back.grants, jar.grants);
    assert_eq!(back.grant_for("https://a.test", GrantKind::Launch("zoommtg".into())), Some(true));
    assert_eq!(back.grant_for("https://a.test", GrantKind::Launch("mailto".into())), None, "per scheme");
    // `FORGETGRANT` reads its word the same way: a permission's name or a scheme.
    let word = |w: &str| serde_json::from_value::<GrantKind>(w.into()).unwrap();
    assert_eq!((word("Camera"), word("zoommtg")), (GrantKind::Permission(Camera), GrantKind::Launch("zoommtg".into())));
    let mut back = back;
    back.forget_grant("https://a.test", GrantKind::Launch("zoommtg".into()));
    assert_eq!(back.grants.len(), 1, "only the launch grant went");
}
