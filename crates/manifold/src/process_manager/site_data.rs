//! Persistent engine profiles: the site-data root and its lock, each jar's generation (`gens.json`), and the
//! leases that seat hosts on a jar generation's folder. The stale-folder sweep is in `sweep.rs`.

use super::cef_hosts::KeySlot;
use super::*;
use crate::jar::ProfileKey;
use std::collections::HashMap;
use std::sync::Mutex;

mod sweep;
pub(crate) use sweep::{start_sweep, SweepInput};

/// Takes the site-data lock: `dir/lock`, held for as long as the returned file lives. `None` when another Manifold
/// holds it, or when the folder or file cannot be made (logged).
pub(crate) fn take_lock_at(dir: &Path) -> Option<std::fs::File> {
    let file = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("lock")));
    let file = match file {
        Ok(file) => file,
        Err(e) => {
            eprintln!("site data: could not open {}: {e}", dir.join("lock").display());
            return None;
        }
    };
    match file.try_lock() {
        Ok(()) => Some(file),
        Err(std::fs::TryLockError::WouldBlock) => None,
        Err(std::fs::TryLockError::Error(e)) => {
            eprintln!("site data: could not lock {}: {e}", dir.join("lock").display());
            None
        }
    }
}

/// Each jar's profile generation (`ProfileKey::gen`). `gen` is persisted in `gens.json` under the site-data root and
/// only grows: a Clear Site Data or a Make Ephemeral moves the jar to a new, empty generation, and a host's pull from
/// an older one is dropped (`App::merge_pull`). `cleared` (memory only) is the floor below which a running host still
/// holds cleared data, so it switches (`App::will_switch`); an ephemeral toggle bumps without raising it.
#[derive(Default, Clone, Debug)]
pub(crate) struct Gens {
    gen: std::collections::HashMap<NodeId, u64>,
    cleared: std::collections::HashMap<NodeId, u64>,
}

impl Gens {
    const FILE: &str = "gens.json";

    /// The generations saved under `root`, each raised to its jar's highest profile folder there: a `bump` whose write
    /// failed left its new folder above the saved number, and a later bump onto that folder would revive its storage.
    /// Empty when there is no root.
    pub(crate) fn load(root: Option<&Path>) -> Gens {
        let Some(root) = root else { return Gens::default() };
        let path = root.join(Self::FILE);
        let mut gen: std::collections::HashMap<NodeId, u64> = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                eprintln!("site data: {} does not read ({e}); generations restart at 0", path.display());
                std::collections::HashMap::new()
            }),
            Err(_) => std::collections::HashMap::new(),
        };
        for id in profile_folders_in(root) {
            let at = gen.entry(id.key.jar).or_insert(0);
            *at = (*at).max(id.key.gen);
        }
        Gens { gen, cleared: std::collections::HashMap::new() }
    }

    pub(crate) fn current(&self, jar: NodeId) -> u64 {
        self.gen.get(&jar).copied().unwrap_or(0)
    }

    /// Whether a host on `key` still holds data its jar's Clear Site Data removed.
    pub(crate) fn is_cleared(&self, key: crate::jar::ProfileKey) -> bool {
        key.gen < self.cleared.get(&key.jar).copied().unwrap_or(0)
    }

    /// Moves `jar` to a new generation and saves the table under `root` (none: memory only).
    pub(crate) fn bump(&mut self, jar: NodeId, root: Option<&Path>) {
        *self.gen.entry(jar).or_insert(0) += 1;
        let Some(root) = root else { return };
        let path = root.join(Self::FILE);
        let written = serde_json::to_vec(&self.gen)
            .map_err(std::io::Error::other)
            .and_then(|bytes| crate::store::atomic::replace(&path, &bytes));
        if let Err(e) = written {
            eprintln!("site data: could not save {}: {e}", path.display());
        }
    }

    /// `bump`, and every host below the new generation holds cleared data.
    pub(crate) fn clear(&mut self, jar: NodeId, root: Option<&Path>) {
        self.bump(jar, root);
        self.cleared.insert(jar, self.current(jar));
    }
}

/// The site-data root and what it holds (`CookieState::site`). Persistent iff `root` is `Some`, which needs the lock:
/// a second Manifold on the same profile gets `root: None` and reads and writes nothing there.
#[derive(Default)]
pub(crate) struct SiteData {
    pub(crate) root: Option<PathBuf>,
    _lock: Option<std::fs::File>,
    pub(crate) gens: Gens,
    /// Which persistent profiles have hosts, running or still ending (`claim`).
    pub(crate) leases: Registry,
}

impl SiteData {
    /// Locks `dir` and loads its generations. `Some(notice)` when a dir was given and its lock was not taken.
    pub(crate) fn open(dir: Option<PathBuf>) -> (SiteData, Option<String>) {
        let Some(dir) = dir else { return (SiteData::default(), None) };
        let Some(lock) = take_lock_at(&dir) else {
            let notice =
                "Sign-ins are not saved in this window: another Manifold holds the profile, or it cannot be locked.";
            return (SiteData::default(), Some(notice.to_owned()));
        };
        let gens = Gens::load(Some(&dir));
        (SiteData { root: Some(dir), _lock: Some(lock), gens, leases: Registry::default() }, None)
    }

    #[cfg(test)]
    pub(crate) fn for_test(root: PathBuf) -> SiteData {
        SiteData { root: Some(root), _lock: None, gens: Gens::default(), leases: Registry::default() }
    }

    /// `key` on `kind`'s profile folder, when a spawn of `kind` on it gets a persistent profile: an engine with a
    /// `profile_folder`, a locked site-data root and a jar that is not `ephemeral`. Every other spawn is throwaway.
    pub(crate) fn persists(&self, kind: ViewKind, key: Option<ProfileKey>, ephemeral: bool) -> Option<ProfileId> {
        let folder = kind.desc().profile_folder?;
        key.filter(|_| !ephemeral && self.root.is_some()).map(|key| ProfileId { folder, key })
    }

    /// The seat decision and its lease, under one registry lock (plan D5): a profile with a running host is joined; one
    /// only ending (a host still exiting, or the sweep deleting it) is waited for; an idle one gets its first host,
    /// which replaces the folder's cookies if the folder is new or it takes the folder's `SYNCED` mark (`Seed`).
    pub(crate) fn claim(&self, kind: ViewKind, key: Option<ProfileKey>, ephemeral: bool) -> Claim {
        let (Some(id), Some(root)) = (self.persists(kind, key, ephemeral), self.root.as_deref()) else {
            return Claim::Throwaway;
        };
        let dir = profile_dir(root, id);
        let mut leases = lock(&self.leases);
        let live = leases.live.entry(id).or_default();
        let seed = if live.running > 0 {
            Seed::Join
        } else if live.ending > 0 {
            return Claim::Defer;
        } else if !dir.exists() || std::fs::remove_file(dir.join(SYNCED)).is_ok() {
            Seed::Replace
        } else {
            Seed::Merge
        };
        live.running += 1;
        // A control-link engine shares one process per root: its leases carry the root's slot (`cef_hosts`).
        let slot = kind.desc().control_link.then(|| Arc::clone(&live.slot));
        leases.taken += 1;
        let lease = ProfileLease { registry: Arc::clone(&self.leases), id, ending: false, seed, slot };
        Claim::Seat(PersistentProfile { dir, lease })
    }

    /// Marks `id`'s folder as holding nothing its jar lacks (`SYNCED`), so its next first host may replace its
    /// cookies with the jar's: `App::apply_done` calls it once a last pull is merged and the jar saved. Not while a
    /// host holds the folder, nor into a folder that is gone (a write error is only logged: the folder then merges).
    pub(crate) fn mark_synced(&self, id: ProfileId) {
        let Some(root) = self.root.as_deref() else { return };
        // Held across the write: a claim, which takes the mark, waits for it.
        let leases = lock(&self.leases);
        if leases.live.contains_key(&id) {
            return;
        }
        let dir = profile_dir(root, id);
        if dir.is_dir() {
            if let Err(e) = std::fs::write(dir.join(SYNCED), b"") {
                eprintln!("site data: could not mark {} synced: {e}", dir.display());
            }
        }
    }

    /// `id`'s (running, ending) hosts.
    pub(crate) fn live(&self, id: ProfileId) -> (usize, usize) {
        lock(&self.leases).live.get(&id).map_or((0, 0), |l| (l.running, l.ending))
    }
}

/// A persistent profile's hosts: `running` until each ends (`ProfileLease::end`), then `ending` until its reaper's
/// result is applied (`App::apply_done`).
#[derive(Default, Debug)]
pub(crate) struct Live {
    pub(crate) running: usize,
    pub(crate) ending: usize,
    /// The root's process slot, made with the entry and gone with it: the entry outlives its process, since the last
    /// lease drops only once the process has ended.
    pub(crate) slot: Arc<KeySlot>,
}

/// Every persistent profile with a host, and how many claims were ever made (the stale sweep's staleness check).
#[derive(Default, Debug)]
pub(crate) struct Leases {
    pub(crate) live: HashMap<ProfileId, Live>,
    pub(crate) taken: u64,
}

/// Shared with every lease, which may end and drop on a reaper thread.
pub(crate) type Registry = Arc<Mutex<Leases>>;

fn lock(registry: &Registry) -> std::sync::MutexGuard<'_, Leases> {
    registry.lock().unwrap_or_else(|e| e.into_inner())
}

/// A profile folder's mark that it holds nothing its jar lacks: written by `SiteData::mark_synced`, taken by the next
/// first host's claim. Its absence on a folder that exists (a host crashed, its last pull was lost or the jar not
/// saved) makes that host merge the jar into the folder instead of replacing the folder's cookies, which may be newer
/// (h1). A folder that does not exist yet holds nothing the jar lacks, so it needs no mark (`claim`).
pub(crate) const SYNCED: &str = "manifold-synced";

/// How a host's landing seeds its folder (`App::seed_landed_host`), fixed at its claim.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Seed {
    /// The first host on a folder that is new or marked `SYNCED`: the folder's cookies are replaced by the jar's.
    Replace,
    /// The first host on an existing, unmarked folder: the jar's cookies the folder lacks are added, then it is pulled
    /// at once.
    Merge,
    /// Another host runs on the folder: it joins it as it is and is pulled at once.
    Join,
}

/// One host's hold on a persistent profile, counted in its `Live` until dropped.
pub(crate) struct ProfileLease {
    registry: Registry,
    id: ProfileId,
    ending: bool,
    pub(crate) seed: Seed,
    /// The root's process slot, for an engine whose hosts share one process per root (`ViewDesc::control_link`);
    /// `None` for every other engine and for the sweep's deleting lease.
    pub(crate) slot: Option<Arc<KeySlot>>,
}

impl ProfileLease {
    /// A stale profile's deletion, counted as one more `ending` on `id` until dropped (so a spawn defers and a second
    /// deletion refuses, `remove_if_stale`). Made under the lock that checked `id` was idle; `taken` is untouched, so
    /// a deletion never looks like a lease taken since a sweep's snapshot.
    fn deleting(registry: &Registry, leases: &mut Leases, id: ProfileId) -> ProfileLease {
        leases.live.entry(id).or_default().ending += 1;
        ProfileLease { registry: Arc::clone(registry), id, ending: true, seed: Seed::Merge, slot: None }
    }

    pub(crate) fn id(&self) -> ProfileId {
        self.id
    }

    /// The host is ending: counted as `ending`, not `running`, until the lease drops. Once only.
    pub(crate) fn end(&mut self) {
        if std::mem::replace(&mut self.ending, true) {
            return;
        }
        if let Some(live) = lock(&self.registry).live.get_mut(&self.id) {
            live.running -= 1;
            live.ending += 1;
        }
    }
}

impl Drop for ProfileLease {
    fn drop(&mut self) {
        let mut leases = lock(&self.registry);
        let Some(live) = leases.live.get_mut(&self.id) else { return };
        let count = if self.ending { &mut live.ending } else { &mut live.running };
        *count -= 1;
        if live.running == 0 && live.ending == 0 {
            leases.live.remove(&self.id);
        }
    }
}

/// One persistent profile: an engine's folder under the site-data root (`ViewDesc::profile_folder`) and the jar
/// generation in it. Seating, leases and the synced mark are keyed by it, so a jar's folders for two engines are
/// separate profiles.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct ProfileId {
    pub folder: &'static str,
    pub key: ProfileKey,
}

#[cfg(test)]
impl ProfileId {
    /// `key` in WebView2's folder.
    pub(crate) fn webview2(key: ProfileKey) -> ProfileId {
        ProfileId { folder: "webview2", key }
    }

    /// `key` in CEF's folder.
    pub(crate) fn cef(key: ProfileKey) -> ProfileId {
        ProfileId { folder: "cef", key }
    }
}

/// A persistent profile's folder: `root/<engine folder>/<jar>-<gen>`.
pub(crate) fn profile_dir(root: &Path, id: ProfileId) -> PathBuf {
    root.join(id.folder).join(format!("{}-{}", id.key.jar, id.key.gen))
}

/// The profile folder name `name` (`profile_dir`) stands for in `folder`; `None` for any other name.
pub(crate) fn parse_profile_name(folder: &'static str, name: &str) -> Option<ProfileId> {
    let (jar, gen) = name.rsplit_once('-')?;
    let key = ProfileKey { jar: jar.parse().ok()?, gen: gen.parse().ok()? };
    // Only `profile_dir`'s own spelling: `x-07` is no folder Manifold made, and must not raise or sweep anything.
    (format!("{}-{}", key.jar, key.gen) == name).then_some(ProfileId { folder, key })
}

/// Every engine folder in the table (`ViewDesc::profile_folder`).
fn profile_folders() -> impl Iterator<Item = &'static str> {
    ViewKind::ALL.into_iter().filter_map(|kind| kind.desc().profile_folder)
}

/// The profiles that have a folder under `root`, in every engine's folder (names that are no profile are skipped).
pub(crate) fn profile_folders_in(root: &Path) -> impl Iterator<Item = ProfileId> + '_ {
    profile_folders().flat_map(move |folder| {
        let entries = std::fs::read_dir(root.join(folder)).into_iter().flatten().flatten();
        entries
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(move |e| parse_profile_name(folder, &e.file_name().to_string_lossy()))
    })
}

/// A seat on a persistent profile: its folder and the lease that holds it.
pub(crate) struct PersistentProfile {
    pub dir: PathBuf,
    pub lease: ProfileLease,
}

/// What `SiteData::claim` decided for one spawn.
pub(crate) enum Claim {
    /// No persistent profile: a per-host folder that goes with the host.
    Throwaway,
    /// The profile is only ending: wait for it.
    Defer,
    Seat(PersistentProfile),
}

#[cfg(test)]
mod tests;
