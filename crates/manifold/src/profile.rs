//! `%APPDATA%\manifold`, the one folder the app keeps its files in:
//! `settings.json`, `replica` (`replica_id`), `bookmarks.json`, `history.json`, `tab-history.json`, the session store,
//! the named sessions, fetched content (`content_dir`), persistent engine profiles (`site_data_dir`) and CEF's
//! throwaway cache dirs, under `cef-cache`. Every path into it starts from `dir()`
//! or, for engines, `view_data_dir()`. The user folders outside it come from Windows' Known Folders: Downloads
//! (`downloads_dir()`, the default download folder) and Pictures (`pictures_dir()`, the screenshot folder).

use std::path::{Path, PathBuf};

/// `None` when there is no `%APPDATA%`, and always under `cargo test`: a
/// test must never read or write the real profile, and loading a corrupt
/// file there renames it aside. Every caller already treats `None` as
/// "nothing saved", so tests start from defaults. A test that needs files
/// uses `store::testutil::temp_dir` and passes the path in.
///
/// `--profile-dir <dir>` or `--profile-dir=<dir>` names the folder itself
/// instead (for a run that can't set `APPDATA`, like one started by the
/// elevated `Samply` task). Read once per run.
pub fn dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let args: Vec<String> = std::env::args().collect();
        dir_from(&args, std::env::var_os("APPDATA"))
    })
    .clone()
}

fn dir_from(args: &[String], appdata: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let flag = args.iter().enumerate().find_map(|(i, a)| match a.strip_prefix("--profile-dir") {
        Some("") => args.get(i + 1).cloned(),
        Some(rest) => rest.strip_prefix('=').map(str::to_string),
        None => None,
    });
    match flag {
        Some(dir) => Some(PathBuf::from(dir)),
        None => Some(PathBuf::from(appdata?).join("manifold")),
    }
}

/// The user's Downloads folder (Windows' Known Folder; `~/Downloads` elsewhere): where downloads go when the
/// Download folder setting is empty or not a full path. Read once per run. `None` when the OS has none, and always
/// under `cargo test`, like `dir()`.
pub fn downloads_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| user_folder(UserFolder::Downloads)).clone()
}

/// The user's Pictures folder (Windows' Known Folder; `~/Pictures` elsewhere), where the toolbar's Screenshot saves.
/// `None` like `downloads_dir()`.
pub fn pictures_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    user_folder(UserFolder::Pictures)
}

/// The user folders the app reads (`user_folder`).
#[derive(Clone, Copy)]
enum UserFolder {
    Downloads,
    Pictures,
}

#[cfg(windows)]
fn user_folder(folder: UserFolder) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_Downloads, FOLDERID_Pictures};
    known_folder(match folder {
        UserFolder::Downloads => &FOLDERID_Downloads,
        UserFolder::Pictures => &FOLDERID_Pictures,
    })
}

/// A Known Folder's path, wherever the user moved it (`SHGetKnownFolderPath`); `None` when Windows has none. Not
/// checked for existence (`KF_FLAG_DONT_VERIFY`): the check can wait on a network folder, on the UI thread, and fails
/// for a deleted folder, which the first download (or screenshot) makes again.
#[cfg(windows)]
fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DONT_VERIFY};
    // Safety: on success the string is Windows' allocation, ours to free once, after it is copied.
    let raw = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None) }.ok()?;
    let path = PathBuf::from(std::ffi::OsString::from_wide(unsafe { raw.as_wide() }));
    unsafe { CoTaskMemFree(Some(raw.as_ptr() as *const _)) };
    Some(path)
}

#[cfg(not(windows))]
fn user_folder(folder: UserFolder) -> Option<PathBuf> {
    let name = match folder {
        UserFolder::Downloads => "Downloads",
        UserFolder::Pictures => "Pictures",
    };
    Some(PathBuf::from(std::env::var_os("HOME")?).join(name))
}

/// Where CEF engine-hosts keep their browser data: one throwaway
/// subdirectory per engine process (see `process_manager::spawn_tab`).
/// `None` like `dir()`.
pub fn cef_cache_dir() -> Option<PathBuf> {
    Some(dir()?.join("cef-cache"))
}

/// Where WebView2 engine-hosts keep their browser data: one user-data folder per manifold process, shared by its
/// WebView2 hosts (see `process_manager::webview2_user_data`). `None` like `dir()`.
pub fn webview2_data_dir() -> Option<PathBuf> {
    Some(dir()?.join("webview2"))
}

/// This profile's replica id: a random nonzero `u64`, generated once and kept in the `replica` file of `dir()`, so it
/// names this installation across launches (the `closed` field's value, which `Ctrl+Shift+T` matches to find what
/// this replica closed; the per-launch `ActorId` cannot). Two instances on one profile are one replica. Without a
/// profile folder (and always under `cargo test`, like `dir()`) it is fresh per call: a test owner is its own
/// replica.
pub fn replica_id() -> u64 {
    match dir() {
        Some(dir) => replica_id_in(&dir),
        None => random_replica(),
    }
}

fn random_replica() -> u64 {
    loop {
        let id = getrandom::u64().expect("the OS random source failed");
        if id != 0 {
            return id;
        }
    }
}

/// `replica_id` for the profile folder `dir`: the id its `replica` file holds (16 hex digits), else a new one,
/// written there (a write that fails leaves this launch's id unsaved, as a profile that cannot be written is).
fn replica_id_in(dir: &Path) -> u64 {
    let file = dir.join("replica");
    if let Some(id) = std::fs::read_to_string(&file).ok().and_then(|s| u64::from_str_radix(s.trim(), 16).ok()) {
        if id != 0 {
            return id;
        }
    }
    let id = random_replica();
    let _ = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&file, format!("{id:016x}\n")));
    id
}

/// Where `FaviconFetcher` keeps each origin's favicon between launches.
/// `None` like `dir()`.
pub fn favicon_cache_dir() -> Option<PathBuf> {
    Some(dir()?.join("favicons"))
}

/// Where content fetched from the web lives: each file is named
/// `<node id>.<ext>` (see `content`). `None` like `dir()`.
pub fn content_dir() -> Option<PathBuf> {
    Some(dir()?.join("content"))
}

/// Where cookie jars live (`jar::Jar`). `None` like `dir()`.
pub fn jars_dir() -> Option<PathBuf> {
    Some(dir()?.join("jars"))
}

/// Where persistent engine profiles live, one folder per jar generation, with `gens.json` and the `lock` that makes
/// one Manifold their owner (`process_manager::site_data::SiteData`).
pub(crate) fn site_data_dir() -> Option<PathBuf> {
    Some(dir()?.join("site-data"))
}

/// Where the page text log and search files live (`search`). `None` like `dir()`.
pub fn search_dir() -> Option<PathBuf> {
    Some(dir()?.join("search"))
}

/// The per-user data directory (Known Folders on Windows, which puts it at
/// `%APPDATA%\manifold\manifold\data`; XDG on Linux; Application Support on
/// macOS) where `process_manager::view_binary_path` looks for an engine
/// that isn't next to `manifold.exe`. `None` with no home directory, and
/// always under `cargo test`, like `dir()`.
pub fn view_data_dir() -> Option<PathBuf> {
    use etcetera::{app_strategy::AppStrategyArgs, choose_app_strategy, AppStrategy};
    if cfg!(test) {
        return None;
    }
    let args =
        AppStrategyArgs { top_level_domain: "io".into(), author: "manifold".into(), app_name: "manifold".into() };
    Some(choose_app_strategy(args).ok()?.data_dir())
}

pub(crate) mod file;

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn the_replica_id_is_made_once_and_kept_in_the_profile() {
        let dir = crate::store::testutil::temp_dir("profile-replica");
        let first = super::replica_id_in(&dir);
        assert_ne!(first, 0);
        assert_eq!(super::replica_id_in(&dir), first, "the next launch reads it back");
        std::fs::write(dir.join("replica"), "garbage").unwrap();
        assert_ne!(super::replica_id_in(&dir), 0, "an unreadable file is replaced");
        assert_ne!(super::replica_id(), super::replica_id(), "no profile (a test): fresh each call");
    }

    #[test]
    fn tests_have_no_profile_dir() {
        assert_eq!(super::dir(), None);
        assert_eq!(super::view_data_dir(), None);
        assert_eq!(super::cef_cache_dir(), None);
        assert_eq!(super::webview2_data_dir(), None);
        assert_eq!(super::content_dir(), None);
        assert_eq!(super::jars_dir(), None);
        assert_eq!(super::site_data_dir(), None);
        assert_eq!(super::pictures_dir(), None);
        assert_eq!(super::downloads_dir(), None);
    }

    #[test]
    fn profile_dir_accepts_the_equals_form() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let appdata = Some(std::ffi::OsString::from("A"));
        assert_eq!(super::dir_from(&args(&["m", "--profile-dir=P"]), appdata.clone()), Some("P".into()));
        // `cli::validate` refuses this before `profile::dir` is read; `dir_from` alone still ignores it.
        assert_eq!(
            super::dir_from(&args(&["m", "--profile-directory", "X"]), appdata),
            Some(Path::new("A").join("manifold")),
            "only the exact flag"
        );
    }

    #[test]
    fn profile_dir_flag_beats_appdata() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let appdata = Some(std::ffi::OsString::from("A"));
        assert_eq!(super::dir_from(&args(&["m", "--profile-dir", "P"]), appdata.clone()), Some("P".into()));
        assert_eq!(super::dir_from(&args(&["m", "--profile-dir", "P"]), None), Some("P".into()));
        assert_eq!(super::dir_from(&args(&["m"]), appdata.clone()), Some(Path::new("A").join("manifold")));
        // `cli::validate` refuses a bare `--profile-dir` first; this is `dir_from`'s own fallback.
        assert_eq!(super::dir_from(&args(&["m", "--profile-dir"]), appdata), Some(Path::new("A").join("manifold")));
        assert_eq!(super::dir_from(&args(&["m"]), None), None);
    }

    /// `App::load()` loads settings, bookmarks and history; `App::default()` reads no file. Under test
    /// it must reach no real profile file, which holds as long as no other
    /// source file looks up `%APPDATA%` or an `etcetera` directory itself.
    #[test]
    fn app_default_touches_no_profile_file() {
        let app = crate::App::default();
        assert_eq!(app.settings.fingerprint, None);

        let needles =
            ["\"APPDATA\"", "\"LOCALAPPDATA\"", "\"USERPROFILE\"", "\"HOME\"", "etcetera", "dirs::", "known_folder"];
        let offenders = crate::src_scan::offenders(&needles, "profile.rs");
        assert_eq!(offenders, Vec::<String>::new(), "look up the profile folder with profile::dir()");
    }
}
