use super::*;
use crate::card_id::testutil::node;
use crate::jar::ProfileKey;
use crate::store::testutil::temp_dir;
use std::collections::HashSet;

/// A profile folder for `key` under `root`, with one file in it.
fn make_profile(root: &std::path::Path, key: ProfileKey) -> std::path::PathBuf {
    let dir = profile_dir(root, ProfileId::webview2(key));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Cookies"), b"x").unwrap();
    dir
}

/// A `sweep` input over `root` that keeps `kept` jars, at `gens`, with `site`'s registry and its current `taken`.
fn sweep_input(site: &SiteData, kept: &[NodeId], gens: Gens) -> SweepInput {
    SweepInput {
        root: site.root.clone().unwrap(),
        base_keep: kept.iter().map(|j| j.to_string()).collect(),
        named_dir: None,
        gens,
        live: Arc::clone(&site.leases),
        taken: site.leases.lock().unwrap().taken,
    }
}

/// `dir/name` opened with no sharing, so nothing can delete it (or its folder) while the handle lives.
#[cfg(windows)]
fn hold_open(dir: &std::path::Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join("Cookies")).unwrap()
}

#[test]
fn sweep_lists_every_engine_folder() {
    let site = SiteData::for_test(temp_dir("sweep-engines"));
    let root = site.root.clone().unwrap();
    let (stale, live, other) = (node(1), node(2), node(3));
    let cef_dir = |jar, gen| profile_dir(&root, ProfileId::cef(ProfileKey { jar, gen }));
    for dir in [cef_dir(stale, 0), cef_dir(live, 0)] {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Cookies"), b"x").unwrap();
    }
    let junk = root.join("cef").join("notes");
    std::fs::create_dir_all(&junk).unwrap();
    let web = make_profile(&root, ProfileKey { jar: other, gen: 1 });
    // A live host holds `cef/<live>-0`; the other jars are not kept by the session.
    let Claim::Seat(held) = site.claim(ViewKind::Cef, Some(ProfileKey { jar: live, gen: 0 }), false) else {
        panic!("a CEF seat")
    };
    let mut listed: Vec<_> = profile_folders_in(&root).map(|id| (id.folder, id.key.jar)).collect();
    listed.sort_by_key(|(folder, jar)| (*folder, jar.to_string()));
    assert_eq!(listed.len(), 3, "the junk name is no profile: {listed:?}");
    sweep(sweep_input(&site, &[], Gens::default()));
    assert!(!cef_dir(stale, 0).exists(), "a stale CEF folder with no host is removed");
    assert!(cef_dir(live, 0).exists(), "a CEF folder with a live host is kept");
    assert!(junk.exists(), "a name that is no profile is left");
    assert!(!web.exists());
    drop(held);
    let mut gens = Gens::load(Some(&root));
    assert_eq!(gens.current(live), 0);
    std::fs::create_dir_all(cef_dir(other, 3)).unwrap();
    std::fs::create_dir_all(profile_dir(&root, ProfileId::webview2(ProfileKey { jar: other, gen: 1 }))).unwrap();
    gens = Gens::load(Some(&root));
    assert_eq!(gens.current(other), 3, "a CEF folder raises its jar's generation as WebView2's does");
}

#[test]
fn profile_name_round_trips_through_the_folder_name() {
    let key = ProfileKey { jar: node(4), gen: 12 };
    let dir = profile_dir(std::path::Path::new("site"), ProfileId::webview2(key));
    assert_eq!(
        parse_profile_name("webview2", &dir.file_name().unwrap().to_string_lossy()),
        Some(ProfileId::webview2(key))
    );
    for name in ["abc", "x-y", &format!("{}-12a", node(4))] {
        assert_eq!(parse_profile_name("webview2", name), None, "{name}");
    }
}

#[test]
fn sweep_deletes_stale_generations_and_unkept_jars_only() {
    let site = SiteData::for_test(temp_dir("sweep-rule"));
    let root = site.root.clone().unwrap();
    let (j, k, m) = (node(1), node(2), node(3));
    let mut gens = Gens::default();
    gens.bump(j, None);
    let j0 = make_profile(&root, ProfileKey { jar: j, gen: 0 });
    let j1 = make_profile(&root, ProfileKey { jar: j, gen: 1 });
    let k0 = make_profile(&root, ProfileKey { jar: k, gen: 0 });
    let m0 = make_profile(&root, ProfileKey { jar: m, gen: 0 });
    let notes = root.join("webview2").join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    sweep(sweep_input(&site, &[j], gens));
    assert!(j1.exists() && notes.exists(), "the current generation of a kept jar, and a name that is no profile");
    assert!(!j0.exists(), "a stale generation");
    assert!(!k0.exists() && !m0.exists(), "both unkept jars: one deletion's lease does not count as taken");
    assert!(site.leases.lock().unwrap().live.is_empty(), "every deletion's lease is gone");
}

#[test]
fn sweep_never_deletes_a_live_profile() {
    let site = SiteData::for_test(temp_dir("sweep-live"));
    let root = site.root.clone().unwrap();
    let mut gens = Gens::default();
    gens.bump(node(1), None);
    let key = ProfileKey { jar: node(1), gen: 0 };
    let dir = make_profile(&root, key);
    let Claim::Seat(_held) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a seat") };
    sweep(sweep_input(&site, &[node(1)], gens));
    assert!(dir.exists(), "stale, but a host holds it");
}

#[test]
fn remove_if_stale_skips_a_profile_that_gained_a_lease() {
    let site = SiteData::for_test(temp_dir("sweep-gained"));
    let root = site.root.clone().unwrap();
    let key = ProfileKey { jar: node(2), gen: 0 };
    let dir = make_profile(&root, key);
    let taken = site.leases.lock().unwrap().taken;
    let Claim::Seat(_held) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a seat") };
    assert!(!remove_if_stale(&root, ProfileId::webview2(key), &HashSet::new(), &Gens::default(), taken, &site.leases));
    assert!(dir.exists());
}

#[test]
fn unkept_jar_is_skipped_when_a_lease_was_taken_after_the_snapshot() {
    let site = SiteData::for_test(temp_dir("sweep-taken"));
    let root = site.root.clone().unwrap();
    let mut gens = Gens::default();
    gens.bump(node(1), None);
    let unkept = ProfileKey { jar: node(2), gen: 0 };
    let stale = ProfileKey { jar: node(1), gen: 0 };
    let (unkept_dir, stale_dir) = (make_profile(&root, unkept), make_profile(&root, stale));
    let taken = site.leases.lock().unwrap().taken;
    let other = ProfileKey { jar: node(9), gen: 0 };
    drop(site.claim(ViewKind::Webview2, Some(other), false));
    let keep: HashSet<String> = [node(1).to_string()].into();
    assert!(!remove_if_stale(&root, ProfileId::webview2(unkept), &keep, &gens, taken, &site.leases));
    assert!(unkept_dir.exists(), "a jar made after the snapshot may be this one: the next sweep decides");
    assert!(remove_if_stale(&root, ProfileId::webview2(stale), &keep, &gens, taken, &site.leases));
    assert!(!stale_dir.exists(), "generations only grow: a stale one needs no such check");
}

#[test]
fn sweep_ignores_names_that_are_not_profiles() {
    let site = SiteData::for_test(temp_dir("sweep-names"));
    let root = site.root.clone().unwrap();
    let names = ["abc", "x-y", &format!("{}-12a", node(4))].map(|n| root.join("webview2").join(n));
    for dir in &names {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(root.join("webview2").join(format!("{}-0", node(5))), b"a file, not a folder").unwrap();
    sweep(sweep_input(&site, &[], Gens::default()));
    assert!(names.iter().all(|d| d.exists()));
}

/// While a removal retries on a busy folder the key reads as ending: a claim defers and a second removal refuses;
/// once it returns, after a success or a give-up, the entry is gone and a claim seats.
#[cfg(windows)]
#[test]
fn remove_if_stale_holds_the_key_as_ending_until_it_returns() {
    let site = SiteData::for_test(temp_dir("sweep-ending"));
    let root = site.root.clone().unwrap();
    let key = ProfileKey { jar: node(2), gen: 0 };
    for give_up in [false, true] {
        let dir = make_profile(&root, key);
        let held = hold_open(&dir);
        let taken = site.leases.lock().unwrap().taken;
        let (r, registry) = (root.clone(), Arc::clone(&site.leases));
        let removal = std::thread::spawn(move || {
            remove_if_stale(&r, ProfileId::webview2(key), &HashSet::new(), &Gens::default(), taken, &registry)
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while site.live(ProfileId::webview2(key)) != (0, 1) {
            assert!(std::time::Instant::now() < deadline, "the removal never took its lease");
            std::thread::yield_now();
        }
        assert!(matches!(site.claim(ViewKind::Webview2, Some(key), false), Claim::Defer));
        assert!(!remove_if_stale(
            &root,
            ProfileId::webview2(key),
            &HashSet::new(),
            &Gens::default(),
            taken,
            &site.leases
        ));
        assert!(dir.exists(), "the second removal left it alone");
        if !give_up {
            drop(held);
            assert!(removal.join().unwrap(), "removed once the file closed");
            assert!(!dir.exists());
        } else {
            assert!(!removal.join().unwrap(), "gave up while busy");
            drop(held);
        }
        assert!(site.leases.lock().unwrap().live.is_empty(), "give_up {give_up}: the entry is gone");
        assert!(matches!(site.claim(ViewKind::Webview2, Some(key), false), Claim::Seat(_)));
    }
}

#[cfg(windows)]
#[test]
fn busy_removal_does_not_block_other_leases() {
    let site = SiteData::for_test(temp_dir("sweep-busy"));
    let root = site.root.clone().unwrap();
    let key = ProfileKey { jar: node(2), gen: 0 };
    let dir = make_profile(&root, key);
    let held = hold_open(&dir);
    let (r, registry) = (root.clone(), Arc::clone(&site.leases));
    let taken = site.leases.lock().unwrap().taken;
    let removal = std::thread::spawn(move || {
        remove_if_stale(&r, ProfileId::webview2(key), &HashSet::new(), &Gens::default(), taken, &registry)
    });
    while site.live(ProfileId::webview2(key)) != (0, 1) {
        std::thread::yield_now();
    }
    let other = ProfileKey { jar: node(3), gen: 0 };
    let started = std::time::Instant::now();
    drop(site.claim(ViewKind::Webview2, Some(other), false));
    assert!(started.elapsed() < std::time::Duration::from_secs(1), "the claim and drop did not wait on the removal");
    drop(held);
    assert!(removal.join().unwrap());
}
