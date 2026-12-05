//! Engine cache and profile folders: where CEF and WebView2 hosts keep them, handing out the WebView2 profile
//! slots, and the startup sweeps that delete what an exited or killed host left behind.

use super::*;
use crate::jar::ProfileKey;
use std::collections::HashMap;
use std::sync::Mutex;

/// Parent of every CEF view-host's own `root_cache_path`. Temp when
/// there's no profile (always under `cargo test`), so CEF never falls back
/// to its machine-wide default, which only one CEF process can use at once.
pub(super) fn cef_cache_root() -> PathBuf {
    crate::profile::cef_cache_dir().unwrap_or_else(|| std::env::temp_dir().join("manifold-cef-cache"))
}

/// Names each CEF engine's cache dir `<manifold pid>-<n>`: unique across
/// manifold instances sharing a profile, and across respawns of one tab,
/// so a swap's new engine never shares a dir the old one's
/// `remove_cache_dir` is still deleting.
pub(super) static CEF_CACHE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Deletes an exited CEF engine's cache dir. Its renderer/GPU subprocesses
/// die with it (its own kill-on-close job) but not instantly, and Windows
/// won't delete files they still hold, so this retries for a few seconds
/// on a background thread. Whatever is left `sweep_cef_cache` removes at
/// the next startup.
///
/// The same for an exited WebView2 host's profile folder, and then its
/// `slot` is freed either way: the shared browser process keeps a closed
/// profile's folder open while it lives, but its InPrivate cookies went with
/// the host (`clear_webview2_slot`).
pub(super) fn remove_cache_dir(dir: PathBuf, slot: Option<usize>) {
    let removal = std::thread::spawn(move || {
        remove_while_busy(&dir);
        if let Some(n) = slot {
            free_webview2_slot(n);
        }
    });
    CACHE_REMOVALS.lock().unwrap_or_else(|e| e.into_inner()).push(removal);
}

/// Deletes `dir`, trying again every 100 ms for up to 5 s while something still holds its files. Whether it is gone.
fn remove_while_busy(dir: &Path) -> bool {
    for _ in 0..50 {
        if std::fs::remove_dir_all(dir).is_ok() || !dir.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// Folder removals and stale-profile sweeps (`start_sweep`), joined at quit by `finish_cache_removals`.
static CACHE_REMOVALS: std::sync::Mutex<Vec<std::thread::JoinHandle<()>>> = std::sync::Mutex::new(Vec::new());

/// Waits for every `remove_cache_dir` so far (host reaps are on `reaper::REAPERS`, joined before this), at most their
/// few seconds each: `main` calls this last, since the process exiting would otherwise cut the deletes short. Loops
/// until the list stays empty, so a thread pushed while earlier ones are joined is waited for too.
pub fn finish_cache_removals() {
    loop {
        let removals = std::mem::take(&mut *CACHE_REMOVALS.lock().unwrap_or_else(|e| e.into_inner()));
        if removals.is_empty() {
            return;
        }
        for removal in removals {
            let _ = removal.join();
        }
    }
}

/// Frame files left by hosts that never got reaped (manifold killed or
/// crashed): any `manifold-frame-*.bin` in temp that no running host holds
/// (mapped on Windows, `flock`ed on Unix; `sweep_stale_frames_in`) and that is
/// over ten minutes old. Another manifold's live files are spared the same way.
pub fn sweep_frame_files() {
    let removed = manifold_view_protocol::sweep_stale_frames_in(&std::env::temp_dir(), Duration::from_secs(600));
    if removed > 0 {
        eprintln!("removed {removed} stale frame buffer file(s)");
    }
}

/// A per-tab engine log over this size is emptied at the next spawn (`per_tab_log_files`).
pub(super) const MAX_TAB_LOG_BYTES: u64 = 8 << 20;
const MAX_TAB_LOG_AGE: Duration = Duration::from_secs(14 * 24 * 3600);
const KEEP_CRASH_REPORTS: usize = 10;

/// Startup sweep of `manifold-*.log` in the temp dir: per-tab engine logs untouched for 14 days go, and of the
/// `manifold-crash-*.log` reports only the newest 10 stay.
pub fn sweep_view_logs() {
    let removed = sweep_view_logs_in(&std::env::temp_dir(), MAX_TAB_LOG_AGE, KEEP_CRASH_REPORTS);
    if removed > 0 {
        eprintln!("removed {removed} old engine log(s) and crash report(s)");
    }
}

pub(super) fn sweep_view_logs_in(dir: &Path, max_age: Duration, keep_crashes: usize) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let (mut crashes, mut logs) = (Vec::new(), Vec::new());
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with("manifold-") && name.ends_with(".log")) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let Ok(modified) = meta.modified() else { continue };
        let list = if name.starts_with("manifold-crash-") { &mut crashes } else { &mut logs };
        list.push((modified, entry.path()));
    }
    crashes.sort_by_key(|c| std::cmp::Reverse(c.0));
    let old = std::time::SystemTime::now().checked_sub(max_age);
    let doomed = crashes.into_iter().skip(keep_crashes).chain(logs.into_iter().filter(|(m, _)| Some(*m) < old));
    doomed.filter(|(_, path)| std::fs::remove_file(path).is_ok()).count()
}

/// Deletes CEF cache dirs left by engines that `remove_cache_dir` never
/// finished (manifold killed or crashed). (`sweep_webview2_profiles` does the
/// same for WebView2's per-host profiles.) Another manifold on the same
/// profile may be using some: Windows won't rename a dir while a running
/// CEF holds files in it, so each is renamed aside first and deleted only
/// if that works. Dirs touched in the last minute are skipped, since their
/// CEF may not have opened its files yet.
pub fn sweep_cef_cache() {
    sweep_cache_dirs(&cef_cache_root(), Duration::from_secs(60));
}

/// What a WebView2 host's profile directory is named: manifold hands each host a profile name `manifold_<slot>`
/// (`VIEW_WEBVIEW2_PROFILE`; manifold-view-webview2's `create_composition_controller`), and WebView2 keeps a named
/// profile in `WV2Profile_<name>` (observed, not documented: runtime 154.0.4258.53, 2026-10-03). InPrivate holds no
/// cookies there, but caches and empty databases (~2 MB) stay behind.
pub(super) const WEBVIEW2_PROFILE_PREFIX: &str = "WV2Profile_manifold_";

/// How many profile names WebView2 hosts take turns with. WebView2 lists every named profile it has seen in its
/// `Local State` (about 1 KB each) and never forgets one, so names are reused rather than made per host. More
/// concurrent WebView2 tabs than this still each get their own name, beyond the pool, and the log says so.
pub(super) const WEBVIEW2_PROFILE_POOL: usize = 8;

pub(super) fn webview2_profile_name(slot: usize) -> String {
    format!("manifold_{slot}")
}

/// Parent of every manifold process's WebView2 user-data folder. Temp when there's no profile (always under `cargo
/// test`), as `cef_cache_root`.
fn webview2_data_root() -> PathBuf {
    crate::profile::webview2_data_dir().unwrap_or_else(|| std::env::temp_dir().join("manifold-webview2"))
}

/// This manifold's WebView2 user-data folder, `<root>/<manifold pid>`, which its hosts get in
/// `VIEW_WEBVIEW2_USER_DATA`: one per process, so two instances, on one profile or two, never share a browser process,
/// its profile names or its `Local State`. WebView2's own default, `<host exe>.WebView2`, was shared by every instance
/// running that host.
pub(super) fn webview2_user_data() -> PathBuf {
    webview2_data_root().join(std::process::id().to_string())
}

pub(super) fn webview2_profile_dir(udf: &Path, slot: usize) -> PathBuf {
    udf.join("EBWebView").join(format!("{WEBVIEW2_PROFILE_PREFIX}{slot}"))
}

/// The profile slots this manifold's WebView2 hosts hold.
static WEBVIEW2_SLOTS: std::sync::Mutex<std::collections::BTreeSet<usize>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Records and returns the lowest slot not in `busy`; a result `>= WEBVIEW2_PROFILE_POOL` is beyond the pool.
pub(super) fn claim_slot(busy: &mut std::collections::BTreeSet<usize>) -> usize {
    (0..).find(|&n| busy.insert(n)).expect("a free slot")
}

/// Deletes slot `n`'s leftover profile folder in `udf` if it can. One that cannot is still open in the browser
/// process all hosts share, which keeps a profile loaded after its last host exits. That does not block reuse: the
/// cookies are InPrivate, in memory, and a new host with the name starts with an empty store (shown by `gate jar`'s
/// reuse run, runtime 154.0.4258.53); while the name is still closing the host tries again (`retry_while_busy`).
pub(super) fn clear_webview2_slot(udf: &Path, n: usize) {
    let _ = std::fs::remove_dir_all(webview2_profile_dir(udf, n));
}

/// The lowest free profile slot for a new WebView2 host in the user-data folder `udf`. Freed by `free_webview2_slot`
/// only once the host process has exited and its folder's deletion has been tried, so a live host's profile is never
/// handed to another.
pub(super) fn claim_webview2_slot(udf: &Path) -> usize {
    let mut slots = WEBVIEW2_SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    let n = claim_slot(&mut slots);
    clear_webview2_slot(udf, n);
    if n >= WEBVIEW2_PROFILE_POOL {
        eprintln!(
            "webview2: all {WEBVIEW2_PROFILE_POOL} pooled profiles are in use; using {} (adds one Local State entry)",
            webview2_profile_name(n)
        );
    }
    n
}

pub(super) fn free_webview2_slot(n: usize) {
    WEBVIEW2_SLOTS.lock().unwrap_or_else(|e| e.into_inner()).remove(&n);
}

/// Deletes the WebView2 user-data folders of manifold processes that are gone (each leaves its own,
/// `webview2_user_data`), as `sweep_cef_cache` does: a live one's browser process holds its files, so it can't be
/// renamed aside. Profiles inside a live folder that `remove_cache_dir` could not delete go when their slot is reused.
pub fn sweep_webview2_profiles() {
    sweep_cache_dirs(&webview2_data_root(), Duration::from_secs(60));
}

/// Sweeps the dirs in `root`.
pub(super) fn sweep_cache_dirs(root: &Path, min_age: Duration) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        if !entry.path().is_dir() {
            continue;
        }
        let path = entry.path();
        // Renamed aside by an earlier sweep that then couldn't finish.
        let aside = if path.extension().is_some_and(|ext| ext == "old") {
            path
        } else {
            let age = entry.metadata().and_then(|meta| meta.modified()).ok().and_then(|time| time.elapsed().ok());
            if age.is_none_or(|age| age < min_age) {
                continue;
            }
            let aside = path.with_extension("old");
            if std::fs::rename(&path, &aside).is_err() {
                continue;
            }
            aside
        };
        let _ = std::fs::remove_dir_all(&aside);
    }
}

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

    /// The generations saved under `root`; empty when there is none or it does not read.
    pub(crate) fn load(root: Option<&Path>) -> Gens {
        let Some(path) = root.map(|r| r.join(Self::FILE)) else { return Gens::default() };
        let gen = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                eprintln!("site data: {} does not read ({e}); generations restart at 0", path.display());
                std::collections::HashMap::new()
            }),
            Err(_) => std::collections::HashMap::new(),
        };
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

    /// `key`, when a spawn of `kind` on it gets a persistent profile: a WebView2 host, a locked site-data root and a
    /// jar that is not `ephemeral`. Every other spawn is throwaway.
    pub(crate) fn persists(&self, kind: ViewKind, key: Option<ProfileKey>, ephemeral: bool) -> Option<ProfileKey> {
        key.filter(|_| kind == ViewKind::Webview2 && !ephemeral && self.root.is_some())
    }

    /// The seat decision and its lease, under one registry lock (plan D5): a profile with a running host is joined; one
    /// only ending (a host still exiting, or the sweep deleting it) is waited for; an idle one gets its first host.
    pub(crate) fn claim(&self, kind: ViewKind, key: Option<ProfileKey>, ephemeral: bool) -> Claim {
        let (Some(key), Some(root)) = (self.persists(kind, key, ephemeral), self.root.as_deref()) else {
            return Claim::Throwaway;
        };
        let mut leases = lock(&self.leases);
        let live = leases.live.entry(key).or_default();
        let joiner = live.running > 0;
        if !joiner && live.ending > 0 {
            return Claim::Defer;
        }
        live.running += 1;
        leases.taken += 1;
        let lease = ProfileLease { registry: Arc::clone(&self.leases), key, ending: false, joiner };
        Claim::Seat(PersistentProfile { dir: profile_dir(root, key), lease })
    }

    /// `key`'s (running, ending) hosts.
    pub(crate) fn live(&self, key: ProfileKey) -> (usize, usize) {
        lock(&self.leases).live.get(&key).map_or((0, 0), |l| (l.running, l.ending))
    }
}

/// A persistent profile's hosts: `running` until each ends (`ProfileLease::end`), then `ending` until its reaper's
/// result is applied (`App::apply_done`).
#[derive(Default, Debug)]
pub(crate) struct Live {
    pub(crate) running: usize,
    pub(crate) ending: usize,
}

/// Every persistent profile with a host, and how many claims were ever made (the stale sweep's staleness check).
#[derive(Default, Debug)]
pub(crate) struct Leases {
    pub(crate) live: HashMap<ProfileKey, Live>,
    pub(crate) taken: u64,
}

/// Shared with every lease, which may end and drop on a reaper thread.
pub(crate) type Registry = Arc<Mutex<Leases>>;

fn lock(registry: &Registry) -> std::sync::MutexGuard<'_, Leases> {
    registry.lock().unwrap_or_else(|e| e.into_inner())
}

/// One host's hold on a persistent profile, counted in its `Live` until dropped.
pub(crate) struct ProfileLease {
    registry: Registry,
    key: ProfileKey,
    ending: bool,
    /// Another host ran on the profile when this one claimed it: it joins the folder, not reseeds it
    /// (`App::seed_landed_host`).
    pub(crate) joiner: bool,
}

impl ProfileLease {
    /// A stale profile's deletion, counted as one more `ending` on `key` until dropped (so a spawn defers and a second
    /// deletion refuses, `remove_if_stale`). Made under the lock that checked `key` was idle; `taken` is untouched, so
    /// a deletion never looks like a lease taken since a sweep's snapshot.
    fn deleting(registry: &Registry, leases: &mut Leases, key: ProfileKey) -> ProfileLease {
        leases.live.entry(key).or_default().ending += 1;
        ProfileLease { registry: Arc::clone(registry), key, ending: true, joiner: false }
    }

    /// The host is ending: counted as `ending`, not `running`, until the lease drops. Once only.
    pub(crate) fn end(&mut self) {
        if std::mem::replace(&mut self.ending, true) {
            return;
        }
        if let Some(live) = lock(&self.registry).live.get_mut(&self.key) {
            live.running -= 1;
            live.ending += 1;
        }
    }
}

impl Drop for ProfileLease {
    fn drop(&mut self) {
        let mut leases = lock(&self.registry);
        let Some(live) = leases.live.get_mut(&self.key) else { return };
        let count = if self.ending { &mut live.ending } else { &mut live.running };
        *count -= 1;
        if live.running == 0 && live.ending == 0 {
            leases.live.remove(&self.key);
        }
    }
}

/// A persistent profile's folder: `root/webview2/<jar>-<gen>`.
pub(crate) fn profile_dir(root: &Path, key: ProfileKey) -> PathBuf {
    root.join("webview2").join(format!("{}-{}", key.jar, key.gen))
}

/// The key a profile folder's name (`profile_dir`) stands for; `None` for any other name.
pub(crate) fn parse_profile_name(name: &str) -> Option<ProfileKey> {
    let (jar, gen) = name.rsplit_once('-')?;
    Some(ProfileKey { jar: jar.parse().ok()?, gen: gen.parse().ok()? })
}

/// What a stale-profile sweep reads, snapshotted on the UI thread (`App::build_sweep`) except the registry, which it
/// reads under its lock before each deletion.
pub(crate) struct SweepInput {
    pub(crate) root: PathBuf,
    /// `App::backing_keep`: the session's backing names, jar ids among them.
    pub(crate) base_keep: std::collections::HashSet<String>,
    pub(crate) named_dir: Option<PathBuf>,
    pub(crate) gens: Gens,
    pub(crate) live: Registry,
    /// `Leases::taken` at the snapshot.
    pub(crate) taken: u64,
}

/// Starts `sweep` on a thread that quit joins (`finish_cache_removals`).
pub(crate) fn start_sweep(input: SweepInput) {
    let sweeping = std::thread::spawn(move || sweep(input));
    CACHE_REMOVALS.lock().unwrap_or_else(|e| e.into_inner()).push(sweeping);
}

/// Deletes every stale profile folder under `root/webview2` (`remove_if_stale`); other names are left alone. Nothing
/// is deleted when a named session cannot be read whole (`fetched::full_keep`).
pub(crate) fn sweep(input: SweepInput) {
    let Some(keep) = crate::fetched::full_keep(input.base_keep, input.named_dir.as_deref()) else {
        eprintln!("site data: a named session couldn't be read whole; not sweeping profiles");
        return;
    };
    let Ok(entries) = std::fs::read_dir(input.root.join("webview2")) else { return };
    for entry in entries.flatten().filter(|e| e.path().is_dir()) {
        if let Some(key) = parse_profile_name(&entry.file_name().to_string_lossy()) {
            remove_if_stale(&input.root, key, &keep, &input.gens, input.taken, &input.live);
        }
    }
}

/// Deletes `key`'s folder iff it is stale (its jar is not in `keep`, or a newer generation is current) and no host
/// holds it, both read under the registry lock, which also refuses an unkept jar when a lease was taken since the
/// snapshot (`taken`): that jar may be new. The deletion holds a `deleting` lease while it retries outside the lock.
/// Whether the folder was deleted; a busy give-up is quiet, and the next sweep tries again.
pub(crate) fn remove_if_stale(
    root: &Path,
    key: ProfileKey,
    keep: &std::collections::HashSet<String>,
    gens: &Gens,
    taken: u64,
    live: &Registry,
) -> bool {
    let stale_gen = key.gen < gens.current(key.jar);
    if !stale_gen && keep.contains(&key.jar.to_string()) {
        return false;
    }
    let _deleting = {
        let mut leases = lock(live);
        if leases.live.contains_key(&key) || (!stale_gen && leases.taken != taken) {
            return false;
        }
        ProfileLease::deleting(live, &mut leases, key)
    };
    remove_while_busy(&profile_dir(root, key))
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
