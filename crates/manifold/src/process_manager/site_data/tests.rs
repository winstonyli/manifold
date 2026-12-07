use super::*;
use crate::card_id::testutil::node;
use crate::jar::ProfileKey;
use crate::store::testutil::temp_dir;

#[test]
fn bump_persists_and_reloads() {
    let dir = temp_dir("gens-bump");
    let mut gens = Gens::default();
    gens.bump(node(1), Some(&dir));
    gens.bump(node(1), Some(&dir));
    assert_eq!(gens.current(node(1)), 2);
    assert!(!gens.is_cleared(ProfileKey { jar: node(1), gen: 0 }), "a bump leaves the floor alone");
    gens.clear(node(1), Some(&dir));
    let reloaded = Gens::load(Some(&dir));
    assert_eq!(reloaded.current(node(1)), 3);
    assert_eq!(reloaded.current(node(2)), 0, "an unknown jar is at 0");
    assert!(!reloaded.is_cleared(ProfileKey { jar: node(1), gen: 0 }), "the floor is memory only");
}

/// A bump whose `gens.json` write failed left a folder above the saved generation: loading must not start below it,
/// or a later Clear would bump back onto that folder and revive its storage (final review #3).
#[test]
fn load_starts_no_lower_than_a_folder_on_disk() {
    let dir = temp_dir("gens-floor");
    let mut gens = Gens::default();
    gens.bump(node(1), Some(&dir));
    std::fs::create_dir_all(profile_dir(&dir, ProfileId::webview2(ProfileKey { jar: node(1), gen: 3 }))).unwrap();
    std::fs::create_dir_all(profile_dir(&dir, ProfileId::webview2(ProfileKey { jar: node(2), gen: 2 }))).unwrap();
    std::fs::create_dir_all(profile_dir(&dir, ProfileId::webview2(ProfileKey { jar: node(4), gen: 0 }))).unwrap();
    let reloaded = Gens::load(Some(&dir));
    assert_eq!(reloaded.current(node(1)), 3, "the folder above the saved generation");
    assert_eq!(reloaded.current(node(2)), 2, "a jar with a folder and no saved entry");
    assert_eq!(reloaded.current(node(4)), 0);
    std::fs::create_dir_all(profile_dir(&dir, ProfileId::webview2(ProfileKey { jar: node(1), gen: 0 }))).unwrap();
    assert_eq!(Gens::load(Some(&dir)).current(node(1)), 3, "a folder below never lowers it");
    // Not folders Manifold makes: a file, and a name that is not `profile_dir`'s own spelling (review of h1/i1).
    std::fs::write(dir.join("webview2").join(format!("{}-9", node(4))), b"").unwrap();
    std::fs::create_dir_all(dir.join("webview2").join(format!("{}-07", node(4)))).unwrap();
    assert_eq!(Gens::load(Some(&dir)).current(node(4)), 0, "a stray file or a non-canonical name counts for nothing");
}

#[test]
fn clear_raises_the_floor_bump_does_not() {
    let mut gens = Gens::default();
    gens.bump(node(1), None);
    assert!(!gens.is_cleared(ProfileKey { jar: node(1), gen: 0 }));
    gens.clear(node(1), None);
    assert_eq!(gens.current(node(1)), 2);
    assert!(gens.is_cleared(ProfileKey { jar: node(1), gen: 1 }));
    assert!(!gens.is_cleared(ProfileKey { jar: node(1), gen: 2 }), "the new generation is clean");
    assert!(!gens.is_cleared(ProfileKey { jar: node(2), gen: 0 }), "per jar");
}

#[test]
fn second_lock_on_one_dir_is_refused() {
    let dir = temp_dir("site-data-lock");
    let first = take_lock_at(&dir);
    assert!(first.is_some());
    assert!(take_lock_at(&dir).is_none(), "held");
    drop(first);
    assert!(take_lock_at(&dir).is_some(), "released with its file");
}

#[test]
fn open_without_the_lock_is_throwaway_with_one_notice() {
    let dir = temp_dir("site-data-open");
    let _held = take_lock_at(&dir).expect("lock");
    let (site, notice) = SiteData::open(Some(dir.clone()));
    assert!(site.root.is_none() && notice.is_some());
    let (site, notice) = SiteData::open(None);
    assert!(site.root.is_none() && notice.is_none());
    drop(_held);
    let (site, notice) = SiteData::open(Some(dir.clone()));
    assert_eq!((site.root.as_deref(), notice), (Some(dir.as_path()), None));
}

#[test]
fn profile_dir_is_root_webview2_jar_gen() {
    let root = std::path::Path::new("site");
    let key = ProfileKey { jar: node(4), gen: 2 };
    assert_eq!(profile_dir(root, ProfileId::webview2(key)), root.join("webview2").join(format!("{}-2", node(4))));
}

/// A lease counts as running, then as ending once its host ends, and leaves no entry once dropped.
#[test]
fn lease_moves_from_running_to_ending_and_clears_on_drop() {
    let site = SiteData::for_test(temp_dir("lease-states"));
    let key = ProfileKey { jar: node(1), gen: 0 };
    let Claim::Seat(mut first) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a first seat") };
    assert_ne!(first.lease.seed, Seed::Join);
    assert_eq!(first.dir, first_dir(&site, key));
    let Claim::Seat(joiner) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a joiner seat") };
    assert_eq!(joiner.lease.seed, Seed::Join, "running > 0 at the claim");
    assert_eq!(site.live(ProfileId::webview2(key)), (2, 0));
    first.lease.end();
    first.lease.end();
    assert_eq!(site.live(ProfileId::webview2(key)), (1, 1), "a second end changes nothing");
    drop(joiner);
    assert!(matches!(site.claim(ViewKind::Webview2, Some(key), false), Claim::Defer), "only ending: defer");
    assert_eq!(site.live(ProfileId::webview2(key)), (0, 1), "a deferral takes no lease");
    drop(first);
    assert_eq!(site.live(ProfileId::webview2(key)), (0, 0));
    assert!(site.leases.lock().unwrap().live.is_empty(), "no zero entry is left");
    assert_eq!(site.leases.lock().unwrap().taken, 2, "claims only");
}

#[test]
fn ephemeral_engine_without_a_profile_folder_and_lockless_claims_are_throwaway() {
    let site = SiteData::for_test(temp_dir("lease-throwaway"));
    let key = Some(ProfileKey { jar: node(1), gen: 0 });
    assert!(matches!(site.claim(ViewKind::Webview2, key, true), Claim::Throwaway));
    assert!(matches!(site.claim(ViewKind::Cef, key, true), Claim::Throwaway), "an ephemeral jar's CEF stays off disk");
    assert!(matches!(site.claim(ViewKind::Servo, key, false), Claim::Throwaway));
    assert!(matches!(site.claim(ViewKind::Webview2, None, false), Claim::Throwaway));
    assert!(matches!(SiteData::default().claim(ViewKind::Webview2, key, false), Claim::Throwaway));
    assert_eq!(site.leases.lock().unwrap().taken, 0);
}

/// h1: a first host replaces its folder's cookies only when the folder was left in sync with the jar (`mark_synced`);
/// the claim takes the mark, so a host that then crashes leaves a folder the next first host merges into.
#[test]
fn a_first_seat_replaces_only_a_folder_marked_synced_and_takes_the_mark() {
    let site = SiteData::for_test(temp_dir("seed-mark"));
    let key = ProfileKey { jar: node(1), gen: 0 };
    std::fs::create_dir_all(first_dir(&site, key)).unwrap();
    let Claim::Seat(first) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a first seat") };
    assert_eq!(first.lease.seed, Seed::Merge, "no mark: the folder may hold cookies the jar lacks");
    let Claim::Seat(joiner) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a joiner seat") };
    assert_eq!(joiner.lease.seed, Seed::Join);
    drop((first, joiner));
    std::fs::create_dir_all(first_dir(&site, key)).unwrap();
    site.mark_synced(ProfileId::webview2(key));
    assert!(first_dir(&site, key).join(SYNCED).exists());
    let Claim::Seat(first) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a first seat") };
    assert_eq!(first.lease.seed, Seed::Replace, "marked synced: the jar is the truth");
    assert!(!first_dir(&site, key).join(SYNCED).exists(), "the claim takes the mark");
    drop(first);
    let Claim::Seat(first) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a first seat") };
    assert_eq!(first.lease.seed, Seed::Merge, "a host ended with no mark written: merge");
}

/// D9: a folder that does not exist yet holds nothing the jar lacks, so its first host replaces; an existing folder
/// needs the mark. The check comes before the mark, and a joiner or a deferral is decided as before.
#[test]
fn a_new_folder_is_claimed_as_replace() {
    let site = SiteData::for_test(temp_dir("seed-new"));
    let key = ProfileKey { jar: node(1), gen: 0 };
    let Claim::Seat(first) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a first seat") };
    assert_eq!(first.lease.seed, Seed::Replace, "no folder");
    let Claim::Seat(joiner) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a joiner seat") };
    assert_eq!(joiner.lease.seed, Seed::Join, "a running host: join, whatever the folder");
    drop((first, joiner));
    std::fs::create_dir_all(first_dir(&site, key)).unwrap();
    let Claim::Seat(first) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a first seat") };
    assert_eq!(first.lease.seed, Seed::Merge, "an existing folder with no mark");
    drop(first);
    std::fs::write(first_dir(&site, key).join(SYNCED), b"").unwrap();
    let Claim::Seat(first) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a first seat") };
    assert_eq!(first.lease.seed, Seed::Replace, "a marked folder");
    drop(first);
    std::fs::remove_dir_all(first_dir(&site, key)).unwrap();
    let Claim::Seat(first) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a first seat") };
    assert_eq!(first.lease.seed, Seed::Replace, "a folder the sweep removed is new again");
}

/// CEF persists since it has a profile folder: a rooted claim seats, in `cef/`, and its leases of one root share the
/// root's process slot (`cef_hosts`); WebView2's carry none.
#[test]
fn a_rooted_cef_claim_seats_in_its_own_folder_with_the_roots_slot() {
    let site = SiteData::for_test(temp_dir("lease-cef"));
    let key = ProfileKey { jar: node(1), gen: 0 };
    let Claim::Seat(first) = site.claim(ViewKind::Cef, Some(key), false) else { panic!("a CEF seat") };
    assert_eq!(first.dir, site.root.as_deref().unwrap().join("cef").join(format!("{}-0", node(1))));
    assert_eq!(first.lease.id(), ProfileId::cef(key));
    let Claim::Seat(joiner) = site.claim(ViewKind::Cef, Some(key), false) else { panic!("a CEF joiner") };
    assert_eq!(joiner.lease.seed, Seed::Join);
    let (a, b) = (first.lease.slot.as_ref().unwrap(), joiner.lease.slot.as_ref().unwrap());
    assert!(Arc::ptr_eq(a, b), "one slot per root");
    let Claim::Seat(other_root) = site.claim(ViewKind::Cef, Some(ProfileKey { jar: node(2), gen: 0 }), false) else {
        panic!("another root")
    };
    assert!(!Arc::ptr_eq(a, other_root.lease.slot.as_ref().unwrap()), "another root, another slot");
    let Claim::Seat(web) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a WebView2 seat") };
    assert!(web.lease.slot.is_none());
}

/// A jar's folders for two engines are two profiles: each claim is the first on its own, and a synced mark is one
/// folder's.
#[test]
fn two_folders_of_one_jar_lease_apart() {
    let site = SiteData::for_test(temp_dir("lease-two-folders"));
    let key = ProfileKey { jar: node(1), gen: 0 };
    let Claim::Seat(web) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a WebView2 seat") };
    let Claim::Seat(cef) = site.claim(ViewKind::Cef, Some(key), false) else { panic!("a CEF seat") };
    assert_eq!((web.lease.seed, cef.lease.seed), (Seed::Replace, Seed::Replace), "each is the first on its folder");
    assert_eq!(site.live(ProfileId::webview2(key)), (1, 0));
    assert_eq!(site.live(ProfileId::cef(key)), (1, 0));
    drop((web, cef));
    let root = site.root.as_deref().unwrap();
    for id in [ProfileId::webview2(key), ProfileId::cef(key)] {
        std::fs::create_dir_all(profile_dir(root, id)).unwrap();
    }
    site.mark_synced(ProfileId::cef(key));
    assert!(profile_dir(root, ProfileId::cef(key)).join(SYNCED).exists());
    assert!(!profile_dir(root, ProfileId::webview2(key)).join(SYNCED).exists(), "only the CEF folder is marked");
}

/// The mark is written only while no host holds the folder, and only into a folder that exists.
#[test]
fn mark_synced_skips_a_held_or_missing_folder() {
    let site = SiteData::for_test(temp_dir("seed-mark-held"));
    let key = ProfileKey { jar: node(1), gen: 0 };
    site.mark_synced(ProfileId::webview2(key));
    assert!(!first_dir(&site, key).exists(), "no folder is made for the mark");
    let Claim::Seat(running) = site.claim(ViewKind::Webview2, Some(key), false) else { panic!("a seat") };
    std::fs::create_dir_all(first_dir(&site, key)).unwrap();
    site.mark_synced(ProfileId::webview2(key));
    assert!(!first_dir(&site, key).join(SYNCED).exists(), "a running host may change the folder");
    drop(running);
    site.mark_synced(ProfileId::webview2(key));
    assert!(first_dir(&site, key).join(SYNCED).exists());
}

fn first_dir(site: &SiteData, key: ProfileKey) -> std::path::PathBuf {
    profile_dir(site.root.as_deref().unwrap(), ProfileId::webview2(key))
}
