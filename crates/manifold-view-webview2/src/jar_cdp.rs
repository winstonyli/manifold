//! Conversions between manifold's jar file and the DevTools `Network` cookie shapes.

use manifold_view_protocol::host_env::{read_wait, JAR_PULL_TIMEOUT};
use manifold_view_protocol::{
    pull_log_line, PulledBody, ReadCall, SeedBody, StorageBody, StorageRead, ViewToHost, BLOCKER,
};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use webview2_com::{AddScriptToExecuteOnDocumentCreatedCompletedHandler, CallDevToolsProtocolMethodCompletedHandler};
use windows::core::HSTRING;

/// The `Network.setCookies` cookie list from neutral cookies. A cookie without a name or domain is left out: one
/// cookie CDP cannot build may fail the whole `setCookies` call.
pub fn cdp_cookies_from_jar(list: &[Value]) -> Vec<Value> {
    let usable = |c: &Value| {
        c["name"].as_str().is_some_and(|s| !s.is_empty())
            && c["domain"].as_str().is_some_and(|s| !s.trim_start_matches('.').is_empty())
    };
    list.iter()
        .filter(|c| usable(c))
        .map(|c| {
            let mut o = json!({
                "name": c["name"], "value": c["value"], "domain": c["domain"], "path": c["path"],
                "secure": c["secure"], "httpOnly": c["http_only"],
            });
            if let Some(s @ ("Strict" | "Lax" | "None")) = c["same_site"].as_str() {
                o["sameSite"] = s.into();
            }
            if !c["expires"].is_null() {
                o["expires"] = c["expires"].clone();
            }
            o
        })
        .collect()
}

/// `Network.setCookies` params for `cookies`.
pub fn set_cookies_params(cookies: &[Value]) -> String {
    json!({ "cookies": cookies }).to_string()
}

/// The neutral cookies (the `PulledBody`'s `jar::Cookie` shape) of a `Network.getAllCookies` result. `None` when the
/// result has no `cookies` array (an error object, say): that is no read at all, and must not be reported as an empty
/// jar.
pub fn jar_from_cdp(result: &Value) -> Option<Vec<Value>> {
    let neutral = result["cookies"]
        .as_array()?
        .iter()
        .map(|c| {
            json!({
                "name": c["name"], "value": c["value"], "domain": c["domain"], "path": c["path"],
                "expires": if c["session"].as_bool() == Some(true) { Value::Null } else { c["expires"].clone() },
                "secure": c["secure"], "http_only": c["httpOnly"],
                "same_site": c["sameSite"].as_str().unwrap_or("Unspecified"),
            })
        })
        .collect();
    Some(neutral)
}

/// The DevTools calls a seed makes, in order. `replace` clears the profile's cookies first, even with nothing to set
/// (a cleared generation must not keep stale cookies); without it the profile's cookies are read first so that only
/// the ones it lacks are set (`missing_from`).
pub fn seed_plan<C>(body: &SeedBody<C>) -> Vec<&'static str> {
    let first = if body.replace { "Network.clearBrowserCookies" } else { "Network.getAllCookies" };
    match (body.replace, body.cookies.is_empty()) {
        (true, true) => vec![first],
        (false, true) => vec![],
        (_, false) => vec![first, "Network.setCookies"],
    }
}

/// The cookies of `jar` whose `(name, domain, path)` the profile's `Network.getAllCookies` result `live` lacks.
pub fn missing_from(jar: &[Value], live: &Value) -> Vec<Value> {
    let key = |c: &Value| (c["name"].clone(), c["domain"].clone(), c["path"].clone());
    let have: Vec<_> = live["cookies"].as_array().map(|l| l.iter().map(key).collect()).unwrap_or_default();
    jar.iter().filter(|c| !have.contains(&key(c))).cloned().collect()
}

/// How a host's wait for the seed ended.
#[derive(Debug, Clone, Copy)]
pub enum SeedOutcome {
    Applied,
    TimedOut,
    Failed,
}

/// Ends a seed wait, however it ended: sends `Seeded`, so a tab waiting for this profile never waits on a silent host.
pub fn seed_done(outcome: SeedOutcome, mut send: impl FnMut(ViewToHost)) {
    if !matches!(outcome, SeedOutcome::Applied) {
        eprintln!("jar: seed wait ended: {outcome:?}");
    }
    send(ViewToHost::Seeded);
}

/// Seeds the profile from a `SeedBody` of neutral cookies, following `seed_plan`; every call is awaited.
/// Either mode's profile is the jar's own (`Mode`). Never logs cookie values.
pub fn seed_cookies(webview: &ICoreWebView2, seed_json: &str) -> (SeedOutcome, Option<StorageBody>) {
    use SeedOutcome::{Applied, Failed};
    let Ok(raw) = serde_json::from_str::<SeedBody<serde_json::Value>>(seed_json) else {
        eprintln!("jar: unreadable seed");
        return (Failed, None);
    };
    let mut body = SeedBody { replace: raw.replace, cookies: cdp_cookies_from_jar(&raw.cookies), storage: None };
    for step in seed_plan(&body) {
        match step {
            "Network.clearBrowserCookies" if cdp_call(webview, step, "{}").is_none() => {
                eprintln!("jar: clearing cookies failed; not seeding");
                return (Failed, raw.storage);
            }
            "Network.getAllCookies" => {
                let live = cdp_call(webview, step, "{}").and_then(|r| serde_json::from_str(&r).ok());
                let Some(live) = live else {
                    eprintln!("jar: Network.getAllCookies failed; not seeding");
                    return (Failed, raw.storage);
                };
                body.cookies = missing_from(&body.cookies, &live);
            }
            "Network.setCookies" => set_all(webview, &body.cookies),
            _ => {}
        }
    }
    eprintln!("jar: seeded {} cookies (replace {})", body.cookies.len(), body.replace);
    (Applied, raw.storage)
}

/// A seeded tab's storage carry (plan D5): the seed's `storage_apply_script`, added to run at document creation before
/// the first navigation, and removed at the first of the tab's first commit (`nav_state`) and the failed-navigate
/// fallback, so only the first real document writes it.
#[derive(Clone, Default)]
pub struct Carry(Rc<RefCell<Option<(ICoreWebView2, String)>>>);

impl Carry {
    /// Adds `storage`'s apply script to `webview`, waiting for its id. A failed add carries nothing (logged).
    pub fn arm(&self, webview: &ICoreWebView2, storage: &StorageBody) {
        let (wv, script) = (webview.clone(), HSTRING::from(manifold_view_protocol::storage_apply_script(storage)));
        let id = Rc::new(RefCell::new(None));
        let out = id.clone();
        let _ = AddScriptToExecuteOnDocumentCreatedCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                wv.AddScriptToExecuteOnDocumentCreated(&script, &handler).map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |error, added| {
                if error.is_ok() {
                    *out.borrow_mut() = Some(added);
                }
                Ok(())
            }),
        );
        match id.take() {
            Some(id) => *self.0.borrow_mut() = Some((webview.clone(), id)),
            None => eprintln!("jar: could not add the storage carry; the tab opens without it"),
        }
    }

    /// Removes the script, if still armed: the first call wins.
    pub fn disarm(&self) {
        if let Some((webview, id)) = self.0.borrow_mut().take() {
            let _ = unsafe { webview.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(id)) };
        }
    }
}

/// Sets `cookies`. One cookie CDP rejects may fail the whole batch, so a failed batch is set one at a time and the
/// rest still go in.
fn set_all(webview: &ICoreWebView2, cookies: &[serde_json::Value]) {
    if cookies.is_empty() || set_cookies(webview, cookies) {
        return;
    }
    let ok = cookies.iter().filter(|c| set_cookies(webview, std::slice::from_ref(c))).count();
    eprintln!("jar: batch seed failed; seeded {ok} of {} one at a time", cookies.len());
}

/// `Network.setCookies` with `cookies`, awaited. Whether it succeeded. Logs nothing (the params hold cookie values;
/// the caller logs counts).
fn set_cookies(webview: &ICoreWebView2, cookies: &[serde_json::Value]) -> bool {
    cdp_call(webview, "Network.setCookies", &set_cookies_params(cookies)).is_some()
}

/// Calls DevTools `method` with `params` and waits for it: its result JSON, or `None` when it failed.
fn cdp_call(webview: &ICoreWebView2, method: &str, params: &str) -> Option<String> {
    let (webview, method, params) = (webview.clone(), HSTRING::from(method), HSTRING::from(params));
    let out = Rc::new(RefCell::new(None));
    let done = out.clone();
    let res = CallDevToolsProtocolMethodCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            webview.CallDevToolsProtocolMethod(&method, &params, &handler).map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |error_code, result| {
            if error_code.is_ok() {
                *done.borrow_mut() = Some(result.to_string());
            }
            Ok(())
        }),
    );
    res.ok().and_then(|_| out.take())
}

/// Runs the passkey blocker (`BLOCKER`) through DevTools, in order, each awaited: no Windows Security dialog can open
/// for a native WebAuthn call that skipped the wrapper. Whether every call succeeded.
pub fn block(webview: &ICoreWebView2) -> bool {
    BLOCKER.iter().all(|(method, params)| cdp_call(webview, method, params).is_some())
}

/// Starts a `Pull`'s entry in `replies` and its storage read: the top frame's web storage through an isolated world
/// (`StorageRead`, D10), which a page cannot hide from as it can its `localStorage` global. A page with no storage
/// origin answers `null` from the page-side read. A `deep` pull also reads IndexedDB and waits longer for it. Returns
/// the entry's id, for the cookie read.
pub fn start_pull(webview: &ICoreWebView2, replies: &Rc<RefCell<PullReplies>>, last: bool, deep: bool) -> u64 {
    let (read, first) = StorageRead::start(deep);
    let id = replies.borrow_mut().start(last, Instant::now(), read, read_wait(deep));
    send_step(webview, replies, id, first);
    id
}

/// Sends one call of pull `id`'s storage read; its answer is offered back, and the next call (if any) goes out from
/// the completion.
fn send_step(webview: &ICoreWebView2, replies: &Rc<RefCell<PullReplies>>, id: u64, call: ReadCall) {
    let (slot, wv) = (replies.clone(), webview.clone());
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |error, result| {
        // A DevTools error (no frame, say) arrives as a failed HRESULT. The borrow ends before the next send.
        let next = slot.borrow_mut().step(id, error.is_ok().then_some(result.as_str()));
        if let Some(next) = next {
            send_step(&wv, &slot, id, next);
        }
        Ok(())
    }));
    let (method, params) = (HSTRING::from(call.method), HSTRING::from(call.params));
    if unsafe { webview.CallDevToolsProtocolMethod(&method, &params, &handler) }.is_err() {
        replies.borrow_mut().step(id, None);
    }
}

/// One `Pull` in flight: its two reads, joined (D6).
struct PullEntry {
    id: u64,
    last: bool,
    started: Instant,
    /// How long past `started` the answer waits for the storage read (`read_wait`).
    wait: Duration,
    /// The cookie read, once it succeeded. A failed one removes the entry (`cookies_done`).
    cookies: Option<Vec<Value>>,
    /// The pull's DevTools storage read (D10).
    read: StorageRead,
}

impl PullEntry {
    /// The instant the answer goes without storage, if it is waiting for nothing but storage.
    fn storage_deadline(&self) -> Option<Instant> {
        (self.cookies.is_some() && !self.storage_in()).then(|| self.started + self.wait)
    }

    /// Whether the answer may go: the cookies are in, and the storage is in or its deadline has passed.
    fn ready(&self, now: Instant) -> bool {
        self.cookies.is_some() && (self.storage_in() || now >= self.started + self.wait)
    }

    /// The storage half is done: every step answered, or one failed.
    fn storage_in(&self) -> bool {
        self.read.finished()
    }
}

/// The `Pull`s in flight. Each joins a cookie read and a storage read: the answer goes once both are in, or once
/// the pull's `wait` has passed since the `Pull` with the cookies alone. A failed cookie read answers nothing,
/// whatever the storage read did (the app's own hold falls back to the jar's older cookies).
#[derive(Default)]
pub struct PullReplies {
    entries: VecDeque<PullEntry>,
    next_id: u64,
}

impl PullReplies {
    /// A `Pull` arrived at `now`, with its storage read and how long to wait for it: its id, which its reads complete
    /// with.
    pub fn start(&mut self, last: bool, now: Instant, read: StorageRead, wait: Duration) -> u64 {
        self.next_id += 1;
        self.entries.push_back(PullEntry { id: self.next_id, last, started: now, wait, cookies: None, read });
        self.next_id
    }

    /// The cookie read of pull `id` is done: `None` when it failed, which answers nothing.
    pub fn cookies_done(&mut self, id: u64, cookies: Option<Vec<Value>>) {
        match cookies {
            Some(cookies) => {
                if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
                    entry.cookies = Some(cookies);
                }
            }
            None => self.entries.retain(|e| e.id != id),
        }
    }

    /// A step of pull `id`'s storage read answered: the DevTools call's result text, `None` for a failed call. The
    /// next call to send, if any; a reply for an entry that already answered is dropped.
    pub fn step(&mut self, id: u64, reply: Option<&str>) -> Option<ReadCall> {
        self.entries.iter_mut().find(|e| e.id == id).and_then(|e| e.read.offer(reply))
    }

    /// The replies to send at `now`, oldest first, each with the `last` its own `Pull` carried. Logs counts, byte sizes
    /// and the pull's duration, never values.
    pub fn drain(&mut self, now: Instant) -> Vec<ViewToHost> {
        let mut sent = Vec::new();
        let mut waiting = VecDeque::new();
        for entry in std::mem::take(&mut self.entries) {
            if !entry.ready(now) {
                // A cookie read that never returned: the app gave up on this pull at the same timeout.
                if entry.cookies.is_some() || now.saturating_duration_since(entry.started) < JAR_PULL_TIMEOUT {
                    waiting.push_back(entry);
                }
                continue;
            }
            let PullEntry { last, started, cookies, read, .. } = entry;
            let (cookies, storage) = (cookies.unwrap_or_default(), read.body());
            let took = now.saturating_duration_since(started);
            eprintln!("{}", pull_log_line(cookies.len(), storage.as_ref().map(StorageBody::sized), took));
            if let Ok(json) = serde_json::to_string(&PulledBody { cookies, storage }) {
                sent.push(ViewToHost::Pulled { last, json });
            }
        }
        self.entries = waiting;
        sent
    }

    /// The next instant at which an entry becomes ready by time alone, so the loop wakes for it. One already passed
    /// (it passed after the loop's last `drain`) wakes the loop at once.
    pub fn wake(&self) -> Option<Instant> {
        self.entries.iter().filter_map(PullEntry::storage_deadline).min()
    }
}

#[cfg(test)]
mod tests;
