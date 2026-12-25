//! The cookie jar manifold owns. Engines are seeded from it at tab start and pulled back into it, so a login
//! carries between engines (spec docs/superpowers/specs/2026-10-02-jars-design.md). Pure: no egui, no `App`; it
//! names jars by store `NodeId`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use manifold_view_protocol::{PasskeySignal, PermissionKind};
use serde::{Deserialize, Serialize};

use crate::store::model::NodeId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SameSite {
    Strict,
    Lax,
    None,
    Unspecified,
}

/// The neutral cookie every engine's cookies convert to and from. `expires` is Unix seconds, `None` for a session
/// cookie.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub expires: Option<f64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
}

/// Never prints `value`: a session cookie is a credential, and a stray `{:?}` must not leak it into a log.
impl std::fmt::Debug for Cookie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cookie")
            .field("name", &self.name)
            .field("domain", &self.domain)
            .field("path", &self.path)
            .field("value", &format_args!("<redacted>"))
            .finish_non_exhaustive()
    }
}

/// A passkey a page made in this jar (WebAuthn). `id`, `user_id` and `key` are unpadded base64url (`key` is the
/// private key's PKCS#8 bytes); the key lives in `manifold` only and, like a cookie's value, only in the jar's
/// protected file. `hidden`: the page's `signalAllAcceptedCredentials` no longer lists it, so no ask offers
/// it (it is kept, not deleted, in case the page lists it again).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Passkey {
    pub id: String,
    pub rp: String,
    pub user_id: String,
    pub name: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

/// Never prints `key`: a stray `{:?}` must not leak a private key into a log.
impl std::fmt::Debug for Passkey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let bytes = manifold_view_protocol::unb64u(&self.key).map_or(0, |k| k.len());
        f.debug_struct("Passkey")
            .field("id", &self.id)
            .field("rp", &self.rp)
            .field("user_id", &self.user_id)
            .field("name", &self.name)
            .field("key", &format_args!("{bytes} bytes"))
            .field("hidden", &self.hidden)
            .finish()
    }
}

/// What a `Grant` lets a page do: use a device or an API of the engine's (`Permission`), or open links of one scheme in
/// the program that owns it (`Launch`, a lowercase scheme as `outside_scheme` gives it). Serialized untagged, so a jar
/// file written when a grant's `kind` was a bare `PermissionKind` still reads (a file that fails to parse is set aside
/// whole, cookies included); `Permission` stays first. The two never collide: a scheme is lowercase and a
/// `PermissionKind`'s name is not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GrantKind {
    Permission(PermissionKind),
    Launch(String),
}

impl From<PermissionKind> for GrantKind {
    fn from(kind: PermissionKind) -> Self {
        GrantKind::Permission(kind)
    }
}

/// A permission the user remembered for `origin` in this jar (`UrlParts::origin`): `allow` or refuse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub origin: String,
    pub kind: GrantKind,
    pub allow: bool,
}

/// `(name, domain, path)`: what identifies a cookie.
pub type Key = (String, String, String);

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Jar {
    pub cookies: Vec<Cookie>,
    /// Each sleeping tab's top-frame storage for its next landing (plan D4), by tab: put there by the pull its sleep,
    /// swap or the app's quit waited on (`App::put_carry`), taken by its wake or swap (`App::take_carry_for`), dropped
    /// by any other spawn, its close and Clear Site Data. Kept in the jar's protected file, so a tab restored asleep
    /// wakes with its sessionStorage; an ephemeral jar is never written, so neither is its carry.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) carries: BTreeMap<NodeId, crate::tabs::StorageCarry>,
    /// The passkeys pages made in this jar. They are not site data: Clear Site Data keeps them, and an ephemeral
    /// jar (a flag about cookies) keeps the ones its file held when another device turns it on (`Jar::save`'s
    /// rewrite in `after_jar_ephemeral_changed`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passkeys: Vec<Passkey>,
    /// The permissions remembered for this jar. They are site data like cookies: Clear Site Data and Make Ephemeral
    /// drop them (an ephemeral jar's are never written).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grants: Vec<Grant>,
    /// Set when a jar file exists that could not be read or moved aside: the cookies work for this session, but
    /// `save` writes nothing, so that file is never overwritten.
    #[serde(skip)]
    locked: bool,
}

impl Cookie {
    fn key(&self) -> Key {
        (self.name.clone(), self.domain.clone(), self.path.clone())
    }

    fn expired(&self, now: f64) -> bool {
        self.expires.is_some_and(|e| e <= now)
    }

    /// Equal, with expiries within `EXPIRES_TOLERANCE`: an engine's float conversion of the same expiry is not a
    /// change.
    fn same_as(&self, other: &Cookie) -> bool {
        // Destructured, so a new field is a compile error here rather than a silent miss.
        let Cookie { name, value, domain, path, expires, secure, http_only, same_site } = self;
        let expires_same = match (*expires, other.expires) {
            (Some(a), Some(b)) => (a - b).abs() < EXPIRES_TOLERANCE,
            (a, b) => a == b,
        };
        expires_same
            && *name == other.name
            && *value == other.value
            && *domain == other.domain
            && *path == other.path
            && *secure == other.secure
            && *http_only == other.http_only
            && *same_site == other.same_site
    }
}

/// How far apart two expiries (seconds) may be and still count as one. Engines report microseconds; a real change
/// (a new `Max-Age` or `Expires`) moves an expiry by far more.
const EXPIRES_TOLERANCE: f64 = 0.001;

/// An engine's `Pulled` body (`PulledBody`: its cookie dump and the top frame's storage), as its host serialised it.
/// The error gives the position only: serde's message can quote the input, and a cookie value is a credential.
pub fn pulled_from_json(json: &str) -> Result<manifold_view_protocol::PulledBody<Cookie>, String> {
    serde_json::from_str(json)
        .map_err(|e| format!("{:?} error at line {} column {}", e.classify(), e.line(), e.column()))
}

/// The cookies of a test dump written as a bare JSON array.
#[cfg(test)]
pub(crate) fn test_cookies(array: &str) -> Vec<Cookie> {
    serde_json::from_str(array).unwrap()
}

/// A passkey for `rp` and `user_id`, named "alice", with a made-up key.
#[cfg(test)]
pub(crate) fn test_passkey(id: &str, rp: &str, user_id: &str) -> Passkey {
    Passkey {
        id: id.into(),
        rp: rp.into(),
        user_id: user_id.into(),
        name: "alice".into(),
        key: "PRIVATEKEYb6".into(),
        hidden: false,
    }
}

/// The `Pulled` body JSON for a test dump written as a bare JSON array of cookies.
#[cfg(test)]
pub(crate) fn test_pulled(array: &str) -> String {
    format!(r#"{{"cookies":{array}}}"#)
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// First 4 bytes of a protected jar file. A file without them is a legacy plaintext jar.
const MAGIC: &[u8] = b"MJR1";

/// Error text only (serde's message can quote input, so reduce it to the position).
fn parse(bytes: &[u8]) -> Result<Jar, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("invalid JSON at line {} column {}", e.line(), e.column()))
}

/// Windows: DPAPI for the current user, no extra entropy (so any process of the same Windows user can decrypt; the
/// accepted v1 threat model is other users and offline copies). `CRYPTPROTECT_UI_FORBIDDEN`: never raise UI.
#[cfg(windows)]
fn protect(plain: &[u8]) -> std::io::Result<Vec<u8>> {
    use windows::Win32::Security::Cryptography::{CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(plain.len()).map_err(std::io::Error::other)?,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: `input` borrows `plain` for the call; DPAPI only reads it.
    unsafe {
        CryptProtectData(
            &input,
            windows::core::w!("manifold jar"),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    }
    .map_err(std::io::Error::other)?;
    Ok(take_blob(out))
}

#[cfg(windows)]
fn unprotect(blob: &[u8]) -> std::io::Result<Vec<u8>> {
    use windows::Win32::Security::Cryptography::{CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(blob.len()).map_err(std::io::Error::other)?,
        pbData: blob.as_ptr() as *mut u8,
    };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: as in `protect`.
    unsafe { CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
        .map_err(std::io::Error::other)?;
    Ok(take_blob(out))
}

/// Copies a DPAPI output blob into a `Vec` and frees it with `LocalFree`.
#[cfg(windows)]
fn take_blob(blob: windows::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB) -> Vec<u8> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    // SAFETY: on success DPAPI returned `cbData` bytes at `pbData`, allocated with LocalAlloc. A null pointer or
    // zero length is treated as empty rather than passed to `from_raw_parts`.
    unsafe {
        let v = if blob.pbData.is_null() || blob.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(blob.pbData, blob.cbData as usize).to_vec()
        };
        // The result is ignored on purpose: a failed free only leaks this one blob and there is no recovery.
        let _ = LocalFree(Some(HLOCAL(blob.pbData.cast())));
        v
    }
}

/// Not Windows: no protection. Linux and macOS keyring protection is not in v1.
#[cfg(not(windows))]
fn protect(plain: &[u8]) -> std::io::Result<Vec<u8>> {
    Ok(plain.to_vec())
}

#[cfg(not(windows))]
fn unprotect(blob: &[u8]) -> std::io::Result<Vec<u8>> {
    Ok(blob.to_vec())
}

/// Whether process `pid` is running. When unsure, yes: a live instance's save in progress must not be deleted.
#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
    // SAFETY: plain Win32 calls on a handle this function opens and closes.
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            // No such process is ERROR_INVALID_PARAMETER; a process we may not open still exists.
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let running = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
        CloseHandle(h);
        running
    }
}

#[cfg(not(windows))]
fn process_alive(pid: u32) -> bool {
    let proc = Path::new("/proc");
    !proc.is_dir() || proc.join(pid.to_string()).exists()
}

/// Deletes the `<file>.<pid>[-<n>].tmp` files in `dir` (`file` is a jar's file name, e.g. `3-7.json`) whose process
/// is gone: a save interrupted by a crash, each a full copy of the jar. A live process's file is its save in progress
/// and is left alone.
fn remove_dead_tmps(dir: &Path, file: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(pid) =
            name.to_str().and_then(|n| crate::store::atomic::temp_pid(n.strip_prefix(file)?.strip_prefix('.')?))
        else {
            continue;
        };
        if !process_alive(pid) {
            match std::fs::remove_file(e.path()) {
                Ok(()) => eprintln!("jar: deleted a temp file left by a crashed save (pid {pid})"),
                Err(e) => eprintln!("jar: could not delete a crashed save's temp file (pid {pid}): {e}"),
            }
        }
    }
}

/// How many `<file>.unreadable-*` files are kept per jar. Each holds credentials, so older ones are deleted.
const KEEP_ASIDES: usize = 5;

/// The `<file>.unreadable-<secs>[-<n>]` files in `dir` with their `(secs, n)` (`n` is 0 when absent), which orders
/// them oldest to newest.
fn asides_in(dir: &Path, file: &str) -> Vec<((u64, u64), PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().into_string().ok()?;
            let rest = name.strip_prefix(file)?.strip_prefix(".unreadable-")?;
            let (secs, n) = rest.split_once('-').unwrap_or((rest, "0"));
            Some(((secs.parse().ok()?, n.parse().ok()?), e.path()))
        })
        .collect()
}

/// Jar `id`'s file name, `<node id>.json`: safe as a file name on every OS.
fn file_name(id: NodeId) -> String {
    format!("{id}.json")
}

/// Deletes all but the `KEEP_ASIDES` newest unreadable copies of `file` in `dir`.
fn prune_asides(dir: &Path, file: &str) {
    let mut asides = asides_in(dir, file);
    asides.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, old) in asides.into_iter().skip(KEEP_ASIDES) {
        if let Err(e) = std::fs::remove_file(&old) {
            eprintln!("jar: could not delete an old unreadable jar file: {e}");
        }
    }
}

/// `<file>.unreadable-<unix seconds>`, or, when that second already has one, `-<n>` past its highest `n`, so a new
/// name always sorts newest (a pruned name is never reused for a newer file).
fn unique_aside(dir: &Path, file: &str) -> PathBuf {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut n =
        asides_in(dir, file).iter().filter(|((s, _), _)| *s == secs).map(|((_, n), _)| n + 1).max().unwrap_or(0);
    loop {
        let name = if n == 0 { format!("{file}.unreadable-{secs}") } else { format!("{file}.unreadable-{secs}-{n}") };
        let aside = dir.join(name);
        if !aside.exists() {
            return aside;
        }
        n += 1;
    }
}

impl Jar {
    /// `<dir>/<node id>.json`.
    pub fn path(dir: &Path, id: NodeId) -> PathBuf {
        dir.join(file_name(id))
    }

    /// Removes every file holding jar `id`'s cookies (a deleted or newly ephemeral jar): its file, then
    /// `delete_asides`. A file already gone is fine; the first other failure is returned after trying the rest.
    pub fn delete_files(dir: &Path, id: NodeId) -> std::io::Result<()> {
        let main = match std::fs::remove_file(Self::path(dir, id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
        let rest = Self::delete_asides(dir, id);
        main.and(rest)
    }

    /// Removes jar `id`'s `.unreadable-*` copies and the `.<pid>-<n>.tmp` files of crashed saves, each a full copy of
    /// its credentials, but not its file. A live process's temp file is its save in progress and stays
    /// (`remove_dead_tmps`). The first failure is returned after trying the rest.
    pub fn delete_asides(dir: &Path, id: NodeId) -> std::io::Result<()> {
        let file = file_name(id);
        remove_dead_tmps(dir, &file);
        let mut first = Ok(());
        for (_, path) in asides_in(dir, &file) {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound && first.is_ok() => first = Err(e),
                _ => {}
            }
        }
        first
    }

    /// Jar `id`'s saved jar, or an empty one when its file is missing. A file that exists but cannot be read (wrong
    /// user or machine, tampered, truncated, not JSON) is renamed to `<file>.unreadable-<unix seconds>` (never over
    /// an earlier one; only the `KEEP_ASIDES` newest are kept). If it cannot be read at all, or cannot be moved
    /// aside, the jar is `locked`: usable in memory, but `save` writes nothing, so the file is never overwritten.
    /// Only reasons are logged, never contents. A `<file>.<pid>-<n>.tmp` is deleted only when process `pid` is gone:
    /// a live one may be another running instance's save in progress. Each jar's helpers touch only its own files.
    pub fn load(dir: &Path, id: NodeId) -> Jar {
        let file = file_name(id);
        remove_dead_tmps(dir, &file);
        let path = Self::path(dir, id);
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Jar::default(),
            Err(e) => return Self::locked_empty(&format!("cannot read the jar file ({e})")),
        };
        let parsed = match bytes.strip_prefix(MAGIC) {
            Some(blob) => unprotect(blob).map_err(|e| e.to_string()).and_then(|plain| parse(&plain)),
            None => parse(&bytes),
        };
        match parsed {
            Ok(jar) => jar,
            Err(why) => {
                let aside = unique_aside(dir, &file);
                match std::fs::rename(&path, &aside) {
                    Ok(()) => {
                        eprintln!("jar: cannot read the jar file ({why}); kept it as {}", aside.display());
                        prune_asides(dir, &file);
                        Jar::default()
                    }
                    Err(e) => {
                        Self::locked_empty(&format!("cannot read the jar file ({why}) and cannot move it aside ({e})"))
                    }
                }
            }
        }
    }

    /// Whether this jar's file exists but could not be read or moved aside (`load`): it is never saved over.
    pub fn is_locked(&self) -> bool {
        self.locked
    }

    pub(crate) fn locked_empty(why: &str) -> Jar {
        eprintln!("jar: {why}; the file is left untouched and cookie changes will not be saved this session");
        Jar { locked: true, ..Jar::default() }
    }

    /// Writes beside the target, fsyncs and renames (`store::atomic`), so a crash or power loss mid-write leaves the
    /// old jar. The temp file is new on every call and carries the process id, so two saves at once do not write into
    /// one file, and it is removed when the write or rename fails, so no stray copy of the credentials is left. (They
    /// still overwrite each other's jar: two instances on one profile are not supported in v1.) The file is `MJR1` then
    /// the protected JSON. A locked jar writes nothing (`load` already logged why).
    pub fn save(&self, dir: &Path, id: NodeId) -> std::io::Result<()> {
        if self.locked {
            return Ok(());
        }
        std::fs::create_dir_all(dir)?;
        let mut out = MAGIC.to_vec();
        out.extend(protect(&serde_json::to_vec(self).map_err(std::io::Error::other)?)?);
        crate::store::atomic::replace_private(&Self::path(dir, id), &out)
    }

    /// Applies a page's passkey signal (`signal*`), and whether anything changed. Each touches only passkeys of its own
    /// `rp`: `Unknown` deletes that credential id; `Accepted` hides the user's passkeys the page no longer lists and
    /// shows the ones it does; `Details` renames the user's.
    pub(crate) fn apply_signal(&mut self, signal: &PasskeySignal) -> bool {
        let mut changed = false;
        match signal {
            PasskeySignal::Unknown { rp, id } => {
                let before = self.passkeys.len();
                self.passkeys.retain(|p| !(p.rp == *rp && p.id == *id));
                changed = self.passkeys.len() != before;
            }
            PasskeySignal::Accepted { rp, user_id, ids } => {
                for p in self.passkeys.iter_mut().filter(|p| p.rp == *rp && p.user_id == *user_id) {
                    let hidden = !ids.contains(&p.id);
                    changed |= std::mem::replace(&mut p.hidden, hidden) != hidden;
                }
            }
            PasskeySignal::Details { rp, user_id, name } => {
                for p in self.passkeys.iter_mut().filter(|p| p.rp == *rp && p.user_id == *user_id) {
                    if p.name != *name {
                        p.name.clone_from(name);
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// Adds the passkeys of `from` whose `id` this jar does not have; the jar's own copies win.
    pub(crate) fn merge_passkeys(&mut self, from: Vec<Passkey>) {
        let have: HashSet<String> = self.passkeys.iter().map(|p| p.id.clone()).collect();
        self.passkeys.extend(from.into_iter().filter(|p| !have.contains(&p.id)));
    }

    /// The passkeys an ask for `rp` may offer, in stored order: when `allow` is non-empty, the ones it names, hidden or
    /// not (the site named them); otherwise the ones not hidden.
    pub(crate) fn passkeys_for<'a>(&'a self, rp: &'a str, allow: &'a [String]) -> impl Iterator<Item = &'a Passkey> {
        self.passkeys
            .iter()
            .filter(move |p| p.rp == rp && if allow.is_empty() { !p.hidden } else { allow.contains(&p.id) })
    }

    /// Whether the jar holds a passkey for `rp` with any of `ids`, hidden ones included.
    pub(crate) fn holds_any(&self, rp: &str, ids: &[String]) -> bool {
        self.passkeys.iter().any(|p| p.rp == rp && ids.contains(&p.id))
    }

    /// The passkey a save for `rp` and `user_id` would replace.
    pub(crate) fn replaced_by(&self, rp: &str, user_id: &str) -> Option<&Passkey> {
        self.passkeys.iter().find(|p| p.rp == rp && p.user_id == user_id)
    }

    /// The remembered answer for `origin` and `kind`: `Some(true)` allowed, `Some(false)` refused, `None` unasked.
    pub fn grant_for(&self, origin: &str, kind: impl Into<GrantKind>) -> Option<bool> {
        let kind = kind.into();
        self.grants.iter().find(|g| g.origin == origin && g.kind == kind).map(|g| g.allow)
    }

    /// Remembers `allow` for `origin` and `kind`, replacing any earlier answer for that key.
    pub fn put_grant(&mut self, origin: &str, kind: impl Into<GrantKind>, allow: bool) {
        let kind = kind.into();
        self.forget_grant(origin, kind.clone());
        self.grants.push(Grant { origin: origin.to_owned(), kind, allow });
    }

    /// Drops the remembered answer for `origin` and `kind`, if any.
    pub fn forget_grant(&mut self, origin: &str, kind: impl Into<GrantKind>) {
        let kind = kind.into();
        self.grants.retain(|g| !(g.origin == origin && g.kind == kind));
    }

    /// Adds `p`, first removing the passkey with the same `rp` and `user_id`.
    pub(crate) fn put_passkey(&mut self, p: Passkey) {
        self.passkeys.retain(|q| !(q.rp == p.rp && q.user_id == p.user_id));
        self.passkeys.push(p);
    }

    /// Folds tab `tab`'s cookie dump into the jar and updates what the tab is believed to hold. Returns whether the
    /// jar changed. Only what the tab itself changed is applied, so the last change wins, not the last pull:
    /// - a pulled cookie equal to the tab's `baseline` entry (expiries within `EXPIRES_TOLERANCE`) is unchanged there
    ///   and is ignored (an idle tab's stale copy cannot overwrite a newer value another tab wrote);
    /// - a pulled cookie that differs or is new is a change: it replaces the jar's (an already-expired one deletes it);
    /// - a key the tab reported before (`reported`) and is now missing is a deletion. A seeded key the tab never
    ///   reported is not: the seed may have failed, which is not a logout.
    ///
    /// The jar is indexed by key once per merge, so a pull costs O(jar + pull), not O(jar * pull). The jar's order is
    /// kept: a replacement stays in place, a new cookie goes at the end.
    pub fn merge(&mut self, pulled: Vec<Cookie>, tab: &mut TabCookies) -> bool {
        let t = now();
        let pulled_keys: HashSet<Key> = pulled.iter().map(Cookie::key).collect();
        // Each key's first slot (built back to front, so the first one wins).
        let mut index: HashMap<Key, usize> = self.cookies.iter().enumerate().rev().map(|(i, c)| (c.key(), i)).collect();
        // No code path stores a key twice, but a hand-edited or old file could.
        let repeats = index.len() < self.cookies.len();
        // One slot per jar cookie; `None` is a deletion, compacted at the end.
        let mut slots: Vec<Option<Cookie>> = std::mem::take(&mut self.cookies).into_iter().map(Some).collect();
        let mut changed = false;
        for gone in tab.reported.difference(&pulled_keys) {
            changed |= remove_key(&mut slots, &mut index, gone, repeats);
        }
        for p in &pulled {
            let k = p.key();
            if tab.baseline.get(&k).is_some_and(|b| b.same_as(p)) {
                continue;
            }
            match index.get(&k).copied() {
                _ if p.expired(t) => changed |= remove_key(&mut slots, &mut index, &k, repeats),
                Some(i) if slots[i].as_ref().is_some_and(|c| c.same_as(p)) => {}
                Some(i) => {
                    slots[i] = Some(p.clone());
                    changed = true;
                }
                None => {
                    index.insert(k, slots.len());
                    slots.push(Some(p.clone()));
                    changed = true;
                }
            }
        }
        self.cookies = slots
            .into_iter()
            .flatten()
            .filter(|c| {
                let keep = !c.expired(t);
                changed |= !keep;
                keep
            })
            .collect();
        // Seeded keys the tab has not reported yet stay in the baseline; reported keys now missing leave it.
        let reported = std::mem::replace(&mut tab.reported, pulled_keys);
        tab.baseline.retain(|k, _| !reported.contains(k));
        tab.baseline.extend(pulled.into_iter().map(|p| (p.key(), p)));
        changed
    }
}

/// `merge`'s deletion of key `k`: every copy, as a `retain` by key would. With no `repeats` in the jar, only the
/// indexed slot holds it. Whether anything was removed.
fn remove_key(slots: &mut [Option<Cookie>], index: &mut HashMap<Key, usize>, k: &Key, repeats: bool) -> bool {
    let Some(i) = index.remove(k) else { return false };
    slots[i] = None;
    if repeats {
        for slot in slots.iter_mut().filter(|s| s.as_ref().is_some_and(|c| c.key() == *k)) {
            *slot = None;
        }
    }
    true
}

/// The cookie jars and their runtime bookkeeping (`App::cookies`): the pull rounds and the holds parked for a tab's
/// last cookies. Which jar each host was spawned with lives on the host (`ViewTab::jar`).
#[derive(Default)]
pub(crate) struct CookieState {
    /// The cookie jars WebView2 and CEF tabs share, by jar card id. A jar loads the first time a tab spawns with it
    /// (`ensure_jar_loaded`). An ephemeral jar lives only here.
    pub(crate) jars: BTreeMap<NodeId, Jar>,
    /// The site-data root, its lock and each jar's generation (`process_manager::site_data::SiteData`). A host on an
    /// older generation than its jar's has its pulls dropped (`App::merge_pull`), and one below the cleared floor
    /// switches (`App::will_switch`).
    pub(crate) site: crate::process_manager::site_data::SiteData,
    /// A sleep's `PageState` or a swap's `StateSnapshot` waiting for the tab's `Pulled` reply (or its deadline), so
    /// the host is not dropped before its last cookies arrive.
    pub(crate) cookie_holds: HashMap<NodeId, (std::time::Instant, crate::tabs::Held)>,
    /// When `jar_pull_all` last ran, for the 30 s pull in `about_to_wait`.
    pub(crate) jar_last_pull: Option<std::time::Instant>,
    /// Tabs with a `Pull` in flight, by tab id. A host may never answer, so an entry expires
    /// (`JAR_PULL_TIMEOUT`) instead of blocking the next pull.
    pub(crate) jar_pulls: HashMap<NodeId, crate::tabs::PullOut>,
    /// Consecutive unanswered pulls per tab (`tabs::start_pull`).
    pub(crate) jar_silent: HashMap<NodeId, u8>,
    /// Jars a pull changed and not saved yet, each with when it first changed: saved once the pull round ends
    /// (`flush_dirty_jars`), not once per tab's reply. Memory is current; only the file lags.
    pub(crate) jar_dirty: BTreeMap<NodeId, std::time::Instant>,
}

impl CookieState {
    /// Drops tab `id`'s host from the per-tab tables (it closed, or a new host replaces it): its pull bookkeeping.
    /// Returns the held answer, if any, for the caller to cancel (`App::cancel_held`).
    pub(crate) fn forget(&mut self, id: NodeId) -> Option<(std::time::Instant, crate::tabs::Held)> {
        let Self {
            jar_pulls,
            jar_silent,
            cookie_holds,
            // Keyed by jar, not by tab: `App::forget_jar_memory` saves a dirty jar (file I/O, so it stays an `App`
            // method), then drops it.
            jars: _,
            // Per jar, and outlives any node: a generation must never go back.
            site: _,
            jar_dirty: _,
            // A round timestamp, not per node.
            jar_last_pull: _,
        } = self;
        jar_pulls.remove(&id);
        jar_silent.remove(&id);
        cookie_holds.remove(&id)
    }
}

/// What manifold believes one tab's engine holds, for `Jar::merge`. Per tab, reset when its host closes or is
/// replaced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TabCookies {
    /// The tab's cookies as last seen: its seed, updated by each of its pulls.
    pub baseline: HashMap<Key, Cookie>,
    /// Keys the tab itself returned in its last pull. Starts empty: a seed is not proof the engine holds a cookie.
    pub reported: HashSet<Key>,
}

impl TabCookies {
    /// A tab just seeded with `cookies`, before it has reported anything.
    pub fn seeded(cookies: &[Cookie]) -> TabCookies {
        TabCookies { baseline: cookies.iter().map(|c| (c.key(), c.clone())).collect(), reported: HashSet::new() }
    }
}

/// A jar and its generation: the one pair a host's profile is named by (spawn outcome, host, registry, folder name).
/// `gen` is 0 until generations exist (page-asks phase 1, Task 5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct ProfileKey {
    pub jar: NodeId,
    pub gen: u64,
}

/// A running host's jar binding (`ViewTab::jar`): the jar it was **spawned with** (spec "Live tabs when `jar`
/// changes") and what its engine is believed to hold. Only a cookie the tab itself changed reaches that jar, and only
/// a cookie the tab itself reported can be deleted by its absence.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HostJar {
    pub key: ProfileKey,
    pub cookies: TabCookies,
    /// The tab the host ran for, so its last pull at quit carries that tab's storage (`App::apply_done`).
    pub tab: NodeId,
}

pub(crate) mod defs;

#[cfg(test)]
mod tests;
