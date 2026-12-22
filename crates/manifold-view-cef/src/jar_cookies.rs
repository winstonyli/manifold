//! The cookie jar's seed and pull on the CEF side: neutral JSON (`jar::Cookie` shape) to and from CEF cookies.
//! Never logs cookie values.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cef::*;
use manifold_view_protocol::host_env::EMPTY_PULL_TIMEOUT;
use manifold_view_protocol::{
    block_reply, Blocker, PulledBody, ReadCall, SeedBody, StorageBody, StorageRead, BLOCKER, BLOCK_IDS, NO_READ,
    PULL_ID_BASE,
};
use serde_json::{json, Value};

/// Microseconds between the Windows epoch (1601-01-01), which CEF's `Basetime` counts from, and the Unix epoch.
const WINDOWS_TO_UNIX_MICROS: i64 = 11_644_473_600_000_000;

/// The epoch shift is done in integer microseconds: a Windows-epoch microsecond count (~1.3e16) is past 2^53, so
/// shifting in `f64` would round it and a cookie's expiry would not come back bit for bit. Unix microseconds (~1.8e15)
/// fit an `f64` exactly, so only the edges convert.
fn to_basetime(unix: f64) -> Basetime {
    Basetime { val: ((unix * 1_000_000.0).round() as i64).saturating_add(WINDOWS_TO_UNIX_MICROS) }
}

fn from_basetime(t: &Basetime) -> f64 {
    t.val.saturating_sub(WINDOWS_TO_UNIX_MICROS) as f64 / 1_000_000.0
}

/// A CEF cookie from one neutral cookie, with the URL `set_cookie` needs. `None` when it has no name or domain.
///
/// The neutral `domain` follows Chromium's own form: a leading dot is a domain cookie (sent to subdomains), no dot is
/// host-only. CEF hands a non-empty `domain` to Chromium, which prefixes a dot to it, so a host-only cookie is set
/// with an EMPTY domain and its host in the URL instead; that keeps it host-only and lets a `__Host-` cookie (which
/// must have no Domain attribute) be set at all. The URL is https for a `secure` cookie (`__Secure-` and `__Host-`
/// need it) and carries the cookie's path.
pub fn cookie_from_json(c: &Value) -> Option<(String, Cookie)> {
    let s = |k: &str| c[k].as_str().unwrap_or("").to_string();
    let domain = s("domain");
    let host_only = !domain.starts_with('.');
    let host = domain.trim_start_matches('.');
    if s("name").is_empty() || host.is_empty() {
        return None;
    }
    let secure = c["secure"].as_bool().unwrap_or(false);
    let path = Some(s("path")).filter(|p| p.starts_with('/')).unwrap_or_else(|| "/".to_string());
    let url = format!("http{}://{host}{path}", if secure { "s" } else { "" });
    let expires = c["expires"].as_f64();
    let cookie = Cookie {
        name: s("name").as_str().into(),
        value: s("value").as_str().into(),
        domain: if host_only { "" } else { domain.as_str() }.into(),
        path: path.as_str().into(),
        secure: secure as _,
        httponly: c["http_only"].as_bool().unwrap_or(false) as _,
        creation: to_basetime(0.0),
        last_access: to_basetime(0.0),
        has_expires: expires.is_some() as _,
        expires: to_basetime(expires.unwrap_or(0.0)),
        same_site: match c["same_site"].as_str() {
            Some("Strict") => CookieSameSite::STRICT_MODE,
            Some("Lax") => CookieSameSite::LAX_MODE,
            Some("None") => CookieSameSite::NO_RESTRICTION,
            _ => CookieSameSite::UNSPECIFIED,
        },
        ..Default::default()
    };
    Some((url, cookie))
}

/// One neutral cookie from a CEF cookie. The domain needs no mapping: Chromium reports a host-only cookie by its bare
/// host and a domain cookie with its leading dot, which is the neutral form.
pub fn cookie_to_json(c: &Cookie) -> Value {
    let same_site = match c.same_site {
        CookieSameSite::STRICT_MODE => "Strict",
        CookieSameSite::LAX_MODE => "Lax",
        CookieSameSite::NO_RESTRICTION => "None",
        _ => "Unspecified",
    };
    json!({
        "name": c.name.to_string(),
        "value": c.value.to_string(),
        "domain": c.domain.to_string(),
        "path": c.path.to_string(),
        "expires": if c.has_expires != 0 { json!(from_basetime(&c.expires)) } else { Value::Null },
        "secure": c.secure != 0,
        "http_only": c.httponly != 0,
        "same_site": same_site,
    })
}

/// What `seed` asked of the cookie manager, and how far it has got: the browser's seed wait ends once every call has
/// been issued and answered (`complete`), and a `Pull` queued behind the seed starts once every call is issued
/// (`all_issued`), so its read follows the sets on the manager. Clones share the counts.
#[derive(Clone)]
pub struct SeedCalls {
    /// How many cookies the jar held, set or not: a host seeded with any may hold cookies from then on.
    pub cookies: usize,
    issued: Arc<AtomicBool>,
    unanswered: Arc<AtomicUsize>,
}

impl SeedCalls {
    pub fn new(cookies: usize) -> Self {
        SeedCalls { cookies, issued: Arc::default(), unanswered: Arc::default() }
    }

    /// A call is about to be made: its callback will `answered` it.
    pub fn asking(&self) {
        self.unanswered.fetch_add(1, Ordering::SeqCst);
    }

    /// A call's callback fired, or the call was refused.
    pub fn answered(&self) {
        let _ = self.unanswered.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    }

    /// Every call has been made.
    pub fn issued_all(&self) {
        self.issued.store(true, Ordering::SeqCst);
    }

    pub fn all_issued(&self) -> bool {
        self.issued.load(Ordering::SeqCst)
    }

    /// Every call made and answered.
    pub fn complete(&self) -> bool {
        self.all_issued() && self.unanswered.load(Ordering::SeqCst) == 0
    }
}

wrap_set_cookie_callback! {
    struct SeedSet {
        calls: SeedCalls,
    }

    impl SetCookieCallback {
        fn on_complete(&self, _success: ::std::os::raw::c_int) {
            self.calls.answered();
        }
    }
}

wrap_completion_callback! {
    struct StoreFlushed;

    impl CompletionCallback {
        fn on_complete(&self) {
            eprintln!("jar: cookie store flushed");
        }
    }
}

/// A cookie's identity in a merge: name, lower-case domain and path, in the form `cookie_to_json` reports a stored
/// cookie (a host-only cookie by its bare host, a domain cookie with its dot).
type CookieKey = (String, String, String);

fn key_of(name: &str, domain: &str, path: &str) -> CookieKey {
    let path = if path.starts_with('/') { path } else { "/" };
    (name.to_string(), domain.to_ascii_lowercase(), path.to_string())
}

fn key_of_json(c: &Value) -> CookieKey {
    key_of(c["name"].as_str().unwrap_or(""), c["domain"].as_str().unwrap_or(""), c["path"].as_str().unwrap_or(""))
}

/// The seed's cookies the store lacks, in the seed's order: a merge never overwrites a cookie the store holds (D8).
fn missing_cookies(cookies: &[Value], existing: &[CookieKey]) -> Vec<Value> {
    cookies.iter().filter(|c| !existing.contains(&key_of_json(c))).cloned().collect()
}

/// What the cookie manager's callbacks have reported to a running seed (`Run`). Filled inside the CEF pump, read by
/// `Run::advance` in the loop's next turn.
#[derive(Default)]
pub struct Inbox {
    /// The delete of a `replace` seed completed.
    cleared: bool,
    /// The store's cookies, as the visitor reported them so far.
    seen: Vec<CookieKey>,
    /// The visitor reported the store's last cookie.
    visited: bool,
}

/// The cookie manager as a seed uses it: the three calls, whose answers come back through the `Inbox`.
pub trait CookieStore {
    /// Starts deleting every cookie; `false` when it could not start.
    fn delete_all(&mut self, inbox: &Rc<RefCell<Inbox>>) -> bool;
    /// Starts reading every cookie; `false` when it could not start.
    fn visit_all(&mut self, inbox: &Rc<RefCell<Inbox>>) -> bool;
    /// Queues one cookie's set (its answer is `calls.answered()`); `false` when it was refused or is no cookie.
    fn set(&mut self, cookie: &Value, calls: &SeedCalls) -> bool;
}

/// Where a seed stands.
enum Stage {
    /// Waiting for the delete's callback (a `replace` seed).
    Clearing,
    /// Waiting for the visitor (a merge): since when, and whether the visit could not start.
    Visiting {
        since: Instant,
        failed: bool,
    },
    Done,
}

/// One seed's calls on the cookie manager, in D8's order: a `replace` seed deletes everything and then sets; a merge
/// reads the store and then sets only what is missing; an empty merge does nothing. It never gives up on its order, so
/// a seed that outlives its waiters' deadline still runs its sets after its clear. Driven by `advance`.
pub struct Run {
    cookies: Vec<Value>,
    stage: Stage,
    inbox: Rc<RefCell<Inbox>>,
    store: Box<dyn CookieStore>,
    calls: SeedCalls,
}

impl Run {
    /// Makes the seed's first call. `replace`: clear the store first.
    pub fn start(now: Instant, replace: bool, cookies: Vec<Value>, mut store: Box<dyn CookieStore>) -> Run {
        let calls = SeedCalls::new(cookies.len());
        let inbox = Rc::new(RefCell::new(Inbox::default()));
        let stage = if replace {
            if store.delete_all(&inbox) {
                Stage::Clearing
            } else {
                eprintln!("jar: could not start the cookie clear");
                Stage::Done
            }
        } else if cookies.is_empty() {
            Stage::Done
        } else {
            Stage::Visiting { since: now, failed: !store.visit_all(&inbox) }
        };
        let mut run = Run { cookies, stage, inbox, store, calls };
        if matches!(run.stage, Stage::Done) {
            // No clear to wait for (a merge with nothing to set, or a clear that never started): every set goes now.
            let all = std::mem::take(&mut run.cookies);
            run.issue(if replace { all } else { Vec::new() });
        }
        run
    }

    /// The seed's counts, shared with the waiters.
    pub fn calls(&self) -> SeedCalls {
        self.calls.clone()
    }

    /// Whether the seed has issued everything.
    pub fn is_done(&self) -> bool {
        matches!(self.stage, Stage::Done)
    }

    /// Takes the next step if its answer has come (or its wait is over).
    pub fn advance(&mut self, now: Instant) {
        match self.stage {
            Stage::Done => {}
            Stage::Clearing => {
                if self.inbox.borrow().cleared {
                    let all = std::mem::take(&mut self.cookies);
                    self.issue(all);
                }
            }
            Stage::Visiting { since, failed } => {
                let (visited, seen_any) = {
                    let inbox = self.inbox.borrow();
                    (inbox.visited, !inbox.seen.is_empty())
                };
                // The pull's own rule: a store that stays silent reads as empty (CEF never calls a visitor on one).
                if visited || given_up(failed, seen_any, now.saturating_duration_since(since)) {
                    let existing = std::mem::take(&mut self.inbox.borrow_mut().seen);
                    let missing = missing_cookies(&self.cookies, &existing);
                    self.cookies.clear();
                    self.issue(missing);
                }
            }
        }
    }

    /// Queues the sets, in order, then marks every call issued.
    fn issue(&mut self, list: Vec<Value>) {
        let total = list.len();
        let mut queued = 0;
        for cookie in &list {
            self.calls.asking();
            if self.store.set(cookie, &self.calls) {
                queued += 1;
            } else {
                self.calls.answered();
            }
        }
        self.calls.issued_all();
        self.stage = Stage::Done;
        eprintln!("jar: queued {queued} of {total} cookies");
    }
}

wrap_delete_cookies_callback! {
    struct SeedCleared {
        inbox: Rc<RefCell<Inbox>>,
    }

    impl DeleteCookiesCallback {
        fn on_complete(&self, _num_deleted: ::std::os::raw::c_int) {
            self.inbox.borrow_mut().cleared = true;
        }
    }
}

wrap_cookie_visitor! {
    struct SeedVisitor {
        inbox: Rc<RefCell<Inbox>>,
    }

    impl CookieVisitor {
        fn visit(
            &self,
            cookie: Option<&Cookie>,
            count: ::std::os::raw::c_int,
            total: ::std::os::raw::c_int,
            _delete_cookie: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            let mut inbox = self.inbox.borrow_mut();
            if let Some(c) = cookie {
                inbox.seen.push(key_of(&c.name.to_string(), &c.domain.to_string(), &c.path.to_string()));
            }
            if count + 1 >= total {
                inbox.visited = true;
            }
            1
        }
    }
}

/// The global cookie manager's `CookieStore`.
struct CefStore;

impl CookieStore for CefStore {
    fn delete_all(&mut self, inbox: &Rc<RefCell<Inbox>>) -> bool {
        let Some(manager) = cookie_manager_get_global_manager(None) else { return false };
        manager.delete_cookies(None, None, Some(&mut SeedCleared::new(inbox.clone()))) != 0
    }

    fn visit_all(&mut self, inbox: &Rc<RefCell<Inbox>>) -> bool {
        let Some(manager) = cookie_manager_get_global_manager(None) else { return false };
        manager.visit_all_cookies(Some(&mut SeedVisitor::new(inbox.clone()))) == 1
    }

    fn set(&mut self, cookie: &Value, calls: &SeedCalls) -> bool {
        let Some((url, cookie)) = cookie_from_json(cookie) else { return false };
        let Some(manager) = cookie_manager_get_global_manager(None) else { return false };
        // `set_cookie` reports only that the call was queued, not whether the cookie was accepted.
        manager.set_cookie(Some(&url.as_str().into()), Some(&cookie), Some(&mut SeedSet::new(calls.clone()))) != 0
    }
}

thread_local! {
    /// The seeds that have not issued everything yet, advanced by `advance_pending` each turn of the host's loop.
    static PENDING: RefCell<Vec<Run>> = const { RefCell::new(Vec::new()) };
}

/// What a seed does: whether it clears the store first, and the cookies it sets. A late one merges whatever it says,
/// and one that doesn't parse does nothing.
fn seed_plan(seed_json: &str, late: bool) -> (bool, Vec<Value>) {
    match serde_json::from_str::<SeedBody<Value>>(seed_json) {
        Ok(body) => (body.replace && !late, body.cookies),
        Err(_) => (false, Vec::new()),
    }
}

/// The storage carry a seed brings: its `storage` as the script the renderer runs in the tab's first real document
/// (`storage_apply_script`, plan D5). `None` for a late seed, whose first document has already run the site's scripts,
/// and for a seed without storage.
pub fn seed_carry(seed_json: &str, late: bool) -> Option<String> {
    if late {
        return None;
    }
    let storage = serde_json::from_str::<SeedBody<Value>>(seed_json).ok()?.storage?;
    Some(manifold_view_protocol::storage_apply_script(&storage))
}

/// Starts a seed (a `SeedBody` of neutral cookies) on the global cookie manager and keeps it running until it has
/// issued everything, past any waiter's deadline. `late`: the seed arrived after its browser's wait ended, so it merges
/// whatever it says (a late clear would remove what the page or a sibling set meanwhile). Logs counts only.
pub fn seed(seed_json: &str, late: bool) -> SeedCalls {
    let (replace, cookies) = seed_plan(seed_json, late);
    let run = Run::start(Instant::now(), replace, cookies, Box::new(CefStore));
    let calls = run.calls();
    if !run.is_done() {
        PENDING.with_borrow_mut(|pending| pending.push(run));
    }
    calls
}

/// Takes the next step of every running seed whose answer has come. Called every turn of the host's loop.
pub fn advance_pending(now: Instant) {
    PENDING.with_borrow_mut(|pending| {
        for run in pending.iter_mut() {
            run.advance(now);
        }
        pending.retain(|run| !run.is_done());
    });
}

/// Whether a seed is still running: the loop looks again soon (`SEED_POLL_INTERVAL`), since its answers come inside
/// the pump, which does not wake it.
pub fn has_pending() -> bool {
    PENDING.with_borrow(|pending| !pending.is_empty())
}

/// Asks the global cookie manager to write its store to disk (the control `Shutdown`, D8); the answer is only logged.
pub fn flush_store() {
    if let Some(manager) = cookie_manager_get_global_manager(None) {
        manager.flush_store(Some(&mut StoreFlushed::new()));
    }
}

/// A `Pulled` answer, as the host sends it, with what it logs about it.
#[derive(Debug, PartialEq)]
pub struct Answered {
    /// The `PulledBody` JSON.
    pub json: String,
    pub cookies: usize,
    /// The storage's origin and payload size (`StorageBody::sized`), `None` when the answer carries no storage.
    pub storage: Option<(String, usize)>,
    /// The empty-store answer of a cookie read that never called back (`no_callback_answer`), which the log names.
    pub gave_up: bool,
}

/// The answer for `cookies`, with the top frame's `storage` when the read made it in time.
fn answered(cookies: Vec<Value>, storage: Option<StorageBody>) -> Answered {
    let (n, sized) = (cookies.len(), storage.as_ref().map(|s| (s.origin.clone(), s.payload_bytes())));
    let json = serde_json::to_string(&PulledBody { cookies, storage }).unwrap_or_default();
    Answered { json, cookies: n, storage: sized, gave_up: false }
}

/// Where a `Pull` stands (`JarPull::poll`).
#[derive(Debug, PartialEq)]
pub enum PullState {
    /// No answer yet: poll again.
    Pending,
    /// A complete read: send it as `Pulled`.
    Answer(Answered),
    /// No complete read and none coming: send nothing (manifold's pull times out). Never an empty body, which would
    /// read as "every cookie this tab held is gone".
    Silent,
}

/// The DevTools message id of step `step` (0..4) of pull `seq`'s storage read, numbered from `PULL_ID_BASE` (the
/// blocker's calls took the ids below it), four to a pull since CEF wants every id unique. `pull_of` maps one back.
pub fn pull_id(seq: u32, step: u8) -> i32 {
    PULL_ID_BASE.wrapping_add(seq.wrapping_mul(4).wrapping_add(u32::from(step)) as i32)
}

/// The pull a DevTools message id belongs to. Only a pull's ids come here, since the observer answers the blocker's ids
/// (`BLOCK_IDS`) itself.
fn pull_of(id: i32) -> u32 {
    id.wrapping_sub(PULL_ID_BASE) as u32 / 4
}

/// A browser's latest storage read (D10), filled by its DevTools observer. A reply counts only for the pull it was sent
/// for (`want`), so one that arrives after its pull went without storage never answers a later pull.
#[derive(Default)]
pub struct StorageSlot {
    want: Option<u32>,
    read: Option<StorageRead>,
}

pub type SharedStorage = Rc<RefCell<StorageSlot>>;

impl StorageSlot {
    /// Pull `seq`'s read is going out: its replies are the only ones the slot takes, and any earlier one is forgotten.
    pub fn expect(&mut self, seq: u32, read: StorageRead) {
        self.want = Some(seq);
        self.read = Some(read);
    }

    /// The DevTools reply to message `id`: its result text, `None` for a failed call. The next call to send, as its
    /// message id and full message, if the read goes on.
    pub fn offer(&mut self, id: i32, reply: Option<&str>) -> Option<(i32, String)> {
        let seq = pull_of(id);
        if self.want != Some(seq) {
            return None;
        }
        let call = self.read.as_mut()?.offer(reply)?;
        Some(call_message(seq, &call))
    }

    /// Whether pull `seq`'s read is over: every step answered, or one failed.
    fn finished_for(&self, seq: u32) -> bool {
        self.want == Some(seq) && self.read.as_ref().is_some_and(StorageRead::finished)
    }

    /// Why pull `seq`'s read has no body (`StorageRead::why_empty`), or that a later pull's read replaced it.
    fn why_empty_for(&self, seq: u32) -> String {
        match &self.read {
            Some(read) if self.want == Some(seq) => read.why_empty(),
            Some(_) => "a later pull's read replaced it".to_owned(),
            None => NO_READ.to_owned(),
        }
    }

    /// Pull `seq`'s storage, as far as it has arrived (`StorageRead::body`).
    fn body_for(&self, seq: u32) -> Option<StorageBody> {
        if self.want == Some(seq) {
            self.read.as_ref()?.body()
        } else {
            None
        }
    }
}

/// `call` of pull `seq` as its message id and the DevTools message that carries it.
fn call_message(seq: u32, call: &ReadCall) -> (i32, String) {
    let id = pull_id(seq, call.step);
    (id, format!(r#"{{"id":{id},"method":"{}","params":{}}}"#, call.method, call.params))
}

/// The state of the passkey blocker (`block`), shared between the observer that hears its replies and the browser's
/// turn that reads it.
pub type SharedBlocker = Rc<Cell<Blocker>>;

// `StorageObserver`: a browser's DevTools observer. It hands the media grant's override replies to `media_grant`,
// applies the blocker's replies (ids in `BLOCK_IDS`) to the shared blocker state, and hands every other method result
// to the browser's `StorageSlot`, which keeps only the replies to its current pull's storage read (`pull_id`), and
// sends the read's next call from inside the reply.
wrap_dev_tools_message_observer! {
    pub struct StorageObserver {
        storage: SharedStorage,
        blocker: SharedBlocker,
    }

    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(
            &self,
            browser: Option<&mut Browser>,
            message_id: ::std::os::raw::c_int,
            success: ::std::os::raw::c_int,
            result: Option<&[u8]>,
        ) {
            if crate::media_grant::replied(message_id, success != 0) {
                return;
            }
            if BLOCK_IDS.contains(&message_id) {
                self.blocker.set(block_reply(self.blocker.get(), message_id, success != 0));
                return;
            }
            let text = result.filter(|_| success != 0).map(String::from_utf8_lossy);
            let host = browser.and_then(|browser| browser.host());
            let mut next = self.storage.borrow_mut().offer(message_id, text.as_deref());
            // Each borrow of the slot ends before the next send; a send CEF refuses is a failed step.
            while let Some((id, message)) = next {
                let sent = host.as_ref().is_some_and(|host| host.send_dev_tools_message(Some(message.as_bytes())) != 0);
                next = if sent { None } else { self.storage.borrow_mut().offer(id, None) };
            }
        }
    }
}

/// Sends the passkey blocker's calls (`BLOCKER`) through `host`'s DevTools, with the ids `BLOCK_IDS`: they go first, so
/// every pull id is above them. Their replies reach the observer, which moves the shared `Blocker` to `Ready`. `false`
/// when CEF refuses a send.
pub fn block(host: &BrowserHost) -> bool {
    BLOCKER.iter().zip(BLOCK_IDS).all(|((method, params), id)| {
        let message = format!(r#"{{"id":{id},"method":"{method}","params":{params}}}"#);
        host.send_dev_tools_message(Some(message.as_bytes())) != 0
    })
}

/// Sends the first call of pull `seq`'s storage read through `host`'s DevTools (D10) and readies `slot` for its
/// replies, the observer sending the rest. Whether the first call went out; the page decides from its own `location`
/// whether it has storage to carry. A `deep` read also reads IndexedDB.
pub fn send_storage_read(host: &BrowserHost, seq: u32, deep: bool, slot: &SharedStorage) -> bool {
    let (read, call) = StorageRead::start(deep);
    slot.borrow_mut().expect(seq, read);
    let (_, message) = call_message(seq, &call);
    host.send_dev_tools_message(Some(message.as_bytes())) != 0
}

/// A running `Pull`, filled by the visitor and, joined with it, by the storage read.
pub struct JarPull {
    started: Instant,
    /// How long past `started` the answer waits for the storage read (`read_wait`).
    wait: Duration,
    seen: Rc<RefCell<Vec<Value>>>,
    /// The visitor reported the last cookie.
    done: Rc<Cell<bool>>,
    /// `visit_all_cookies` could not be started.
    failed: bool,
    /// The storage half: the browser's slot and the pull number it waits on. `None`: no read was asked for (no
    /// browser or host, or its first call was refused), so the answer waits for nothing.
    storage: Option<(SharedStorage, u32)>,
}

impl JarPull {
    /// The pull's state. `may_hold_cookies`: this host was seeded with cookies or has reported some, so a store that
    /// stays silent past `EMPTY_PULL_TIMEOUT` (or a read that never started) may be slow rather than empty. A pull
    /// still incomplete at `PULL_DEADLINE` is given up even while cookies were arriving, and answers silence. A
    /// complete cookie read waits for the storage read until its `wait` from the pull, then answers without
    /// it (D6); a cookie-less answer takes whatever storage has arrived by then.
    pub fn poll(&self, may_hold_cookies: bool, now: Instant) -> PullState {
        let elapsed = now.saturating_duration_since(self.started);
        if self.done.get() {
            if self.storage_pending(elapsed) {
                return PullState::Pending;
            }
            return PullState::Answer(answered(self.seen.borrow().clone(), self.storage_arrived()));
        }
        let seen_any = !self.seen.borrow().is_empty();
        if !given_up(self.failed, seen_any, elapsed) {
            return PullState::Pending;
        }
        // Some cookies seen means this host holds cookies: a stalled pull is silence, never `[]`.
        no_callback_answer(true, may_hold_cookies || seen_any, self.storage_arrived())
    }

    /// The storage read's result, if its reply for this pull has come (`None` too for a failed or opaque read).
    fn storage_arrived(&self) -> Option<StorageBody> {
        let (slot, seq) = self.storage.as_ref()?;
        slot.borrow().body_for(*seq)
    }

    /// Why this pull's answer has no storage, for its log line (`pull_log_line`).
    pub fn why_no_storage(&self) -> String {
        match &self.storage {
            Some((slot, seq)) => slot.borrow().why_empty_for(*seq),
            None => NO_READ.to_owned(),
        }
    }

    /// Whether a storage read was asked for and its reply for this pull is not in.
    fn storage_outstanding(&self) -> bool {
        self.storage.as_ref().is_some_and(|(slot, seq)| !slot.borrow().finished_for(*seq))
    }

    /// Whether the answer still waits for the storage read: outstanding, and its deadline not passed.
    fn storage_pending(&self, elapsed: Duration) -> bool {
        self.storage_outstanding() && elapsed < self.wait
    }

    /// How long the pull has run at `now`.
    pub fn took(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.started)
    }

    /// The next instant after `now` at which this pull's state changes by time alone (the storage deadline, the empty
    /// store's give-up, the hard deadline), so the host's loop wakes for it.
    pub fn wake(&self, now: Instant) -> Option<Instant> {
        let mut at = Vec::new();
        if self.storage_outstanding() {
            at.push(self.started + self.wait);
        }
        if !self.done.get() {
            if self.seen.borrow().is_empty() {
                at.push(self.started + EMPTY_PULL_TIMEOUT);
            }
            at.push(self.started + PULL_DEADLINE);
        }
        at.into_iter().filter(|t| *t > now).min()
    }
}

/// The most a pull may stay unanswered, even while cookies are arriving: a visitor released part way never completes.
/// Under the app's `JAR_PULL_TIMEOUT`, so the engine resolves first.
const PULL_DEADLINE: Duration = Duration::from_secs(8);
const _: () = assert!(PULL_DEADLINE.as_millis() < manifold_view_protocol::host_env::JAR_PULL_TIMEOUT.as_millis());

/// Whether a pull with no complete answer is given up: the read never
/// started, nothing came within `EMPTY_PULL_TIMEOUT`, or `PULL_DEADLINE` passed.
fn given_up(failed: bool, seen_any: bool, elapsed: Duration) -> bool {
    failed || (!seen_any && elapsed >= EMPTY_PULL_TIMEOUT) || elapsed >= PULL_DEADLINE
}

/// What a pull whose visitor has not completed answers: nothing yet unless `given_up` (the read never started, no
/// callback came in time, or `PULL_DEADLINE` passed); then an empty body (with the `storage` that arrived, if any)
/// only for a host that never had a cookie (a genuinely empty store), else silence.
fn no_callback_answer(given_up: bool, may_hold_cookies: bool, storage: Option<StorageBody>) -> PullState {
    match (given_up, may_hold_cookies) {
        (false, _) => PullState::Pending,
        (true, false) => PullState::Answer(Answered { gave_up: true, ..answered(Vec::new(), storage) }),
        (true, true) => PullState::Silent,
    }
}

wrap_cookie_visitor! {
    struct JarVisitor {
        seen: Rc<RefCell<Vec<Value>>>,
        done: Rc<Cell<bool>>,
    }

    impl CookieVisitor {
        fn visit(
            &self,
            cookie: Option<&Cookie>,
            count: ::std::os::raw::c_int,
            total: ::std::os::raw::c_int,
            _delete_cookie: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            if let Some(cookie) = cookie {
                self.seen.borrow_mut().push(cookie_to_json(cookie));
            }
            if count + 1 >= total {
                self.done.set(true);
            }
            1
        }
    }
}

/// Starts reading every cookie from the global manager. `storage`: the slot and the pull number whose DevTools storage
/// read went out with this pull (the browser's `StorageSlot::expect` has been called for it); `wait`: how long the
/// answer waits for it (`read_wait`).
pub fn start_pull(storage: Option<(SharedStorage, u32)>, wait: Duration) -> JarPull {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let done = Rc::new(Cell::new(false));
    let mut visitor = JarVisitor::new(seen.clone(), done.clone());
    let started = cookie_manager_get_global_manager(None).map(|m| m.visit_all_cookies(Some(&mut visitor)));
    if started != Some(1) {
        eprintln!("jar: could not start the cookie read");
    }
    JarPull { started: Instant::now(), wait, seen, done, failed: started != Some(1), storage }
}

#[cfg(test)]
mod tests;
