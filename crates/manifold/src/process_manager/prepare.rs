//! Per-engine spawn preparation: the exe, environment and profile folder of one `Local` host.

use super::*;

/// What `ViewDesc::prepare` took for one `Local` host: the exe to run, the environment its engine reads, the folder
/// the tab deletes when it goes (`ViewTab::cache_dir`) and the WebView2 profile slot freed after that.
pub(crate) struct Prepared {
    pub(super) exe: PathBuf,
    pub(super) env: Vec<(&'static str, std::ffi::OsString)>,
    pub(super) cache_dir: Option<PathBuf>,
    pub(super) profile_slot: Option<usize>,
    /// A persistent profile's lease (`HostSpawn::profile`), which the tab then holds (`ViewTab::lease`).
    pub(super) lease: Option<site_data::ProfileLease>,
    /// The exe was just extracted from the copy embedded in `manifold.exe`
    /// (`view_install::embedded_host::spawn_fresh`).
    pub(super) fresh: bool,
}

/// An engine that runs as found: Servo's host.
pub(super) fn prepare_plain(spawn: &mut HostSpawn) -> Result<Prepared, SpawnError> {
    let kind = spawn.kind;
    Ok(Prepared {
        exe: view_binary_path(kind),
        env: Vec::new(),
        cache_dir: None,
        profile_slot: None,
        lease: None,
        fresh: false,
    })
}

/// CEF: the host runs from a copy beside the runtime it loads (`host_home`). A host seated on a persistent profile
/// (`HostSpawn::profile`) gets that profile's folder as its root (`ENV_CEF_PROFILE_DIR`, `cache_path` and
/// `root_cache_path` alike), which stays when it goes. Any other host process gets its own throwaway cache dir, so it
/// shares no cookies or logins and keeps none across a restart (see manifold-view-cef's main.rs for why they can't
/// share one).
pub(super) fn prepare_cef(spawn: &mut HostSpawn) -> Result<Prepared, SpawnError> {
    let (kind, custom) = (spawn.kind, spawn.custom_cef.as_deref());
    let exe = match host_home(custom, cef_sibling_exe().exists(), view_runtime_dir(kind)) {
        Some(dir) => ensure_host_copy(&dir, &shipped_cef_host())?,
        None => view_binary_path(kind),
    };
    if let Some(site_data::PersistentProfile { dir, lease }) = spawn.profile.take() {
        return Ok(Prepared {
            env: vec![(host_env::ENV_CEF_PROFILE_DIR, dir.into_os_string())],
            cache_dir: None,
            profile_slot: None,
            lease: Some(lease),
            fresh: false,
            exe,
        });
    }
    let n = CEF_CACHE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let cache_dir = cef_cache_root().join(format!("{}-{n}", std::process::id()));
    let env = vec![(host_env::ENV_CEF_CACHE_DIR, cache_dir.clone().into_os_string())];
    Ok(Prepared { exe, env, cache_dir: Some(cache_dir), profile_slot: None, lease: None, fresh: false })
}

/// WebView2: an embedded host is put in place before its path is used. A sibling host wins as it does everywhere
/// else; a build that embeds nothing extracts nothing. A host seated on a persistent profile (`HostSpawn::profile`)
/// gets that profile's folder as its user-data folder and no profile name, so it runs `Persistent`, and the folder
/// stays when it goes. Any other host shares this manifold's user-data folder (`webview2_user_data`), and gets a
/// throwaway profile name of its own among the live hosts, reused once a host is gone.
pub(super) fn prepare_webview2(spawn: &mut HostSpawn) -> Result<Prepared, SpawnError> {
    let kind = spawn.kind;
    let extracted = match view_hosts_dir() {
        Some(dir) if sibling_host(kind).is_none() => embedded_host::ensure(kind.desc().host, &dir)?,
        _ => None,
    };
    let exe = view_binary_path(kind);
    if let Some(site_data::PersistentProfile { dir, lease }) = spawn.profile.take() {
        return Ok(Prepared {
            env: vec![(host_env::ENV_WEBVIEW2_USER_DATA, dir.into_os_string())],
            cache_dir: None,
            profile_slot: None,
            lease: Some(lease),
            fresh: extracted.is_some(),
            exe,
        });
    }
    let udf = webview2_user_data();
    let slot = claim_webview2_slot(&udf);
    Ok(Prepared {
        env: vec![
            (host_env::ENV_WEBVIEW2_PROFILE, webview2_profile_name(slot).into()),
            (host_env::ENV_WEBVIEW2_USER_DATA, udf.clone().into_os_string()),
        ],
        cache_dir: Some(webview2_profile_dir(&udf, slot)),
        profile_slot: Some(slot),
        lease: None,
        fresh: extracted.is_some(),
        exe,
    })
}

#[cfg(test)]
mod tests;
