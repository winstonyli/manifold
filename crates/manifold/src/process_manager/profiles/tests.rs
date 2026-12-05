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
