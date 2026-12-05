//! The stale-profile sweep: deletes a jar generation's folder once no session keeps its jar or a newer generation
//! is current, and no host holds it.

use super::*;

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
    super::super::profiles::on_removal_thread(move || sweep(input));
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
    super::super::profiles::remove_while_busy(&profile_dir(root, key))
}

#[cfg(test)]
mod tests;
