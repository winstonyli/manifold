//! Conversions between manifold's jar file and the DevTools `Network` cookie shapes.

use manifold_view_protocol::host_env::{JAR_PULL_TIMEOUT, STORAGE_READ_WAIT};
use manifold_view_protocol::{pull_log_line, PulledBody, SeedBody, StorageBody, StorageRead, ViewToHost, BLOCKER};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Instant;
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

/// Starts a `Pull`'s entry in `replies` and its storage read: the top frame's two storage areas through DevTools
/// `DOMStorage.getDOMStorageItems` (D10), which a page cannot hide from as it can its `localStorage` global. A page
/// with no storage origin (`StorageRead::for_url`) reads nothing. Returns the entry's id, for the cookie read.
pub fn start_pull(webview: &ICoreWebView2, replies: &Rc<RefCell<PullReplies>>, last: bool) -> u64 {
    let mut raw = windows::core::PWSTR::null();
    let url = if unsafe { webview.Source(&mut raw) }.is_ok() { webview2_com::take_pwstr(raw) } else { String::new() };
    let read = StorageRead::for_url(&url);
    let calls = read.as_ref().map(|read| [(true, read.params(true)), (false, read.params(false))]);
    let id = replies.borrow_mut().start(last, Instant::now(), read);
    for (local, params) in calls.into_iter().flatten() {
        let slot = replies.clone();
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |error, result| {
            // A DevTools error (no frame for the origin, say) arrives as a failed HRESULT.
            slot.borrow_mut().storage_part(id, local, error.is_ok().then_some(result.as_str()));
            Ok(())
        }));
        let method = HSTRING::from("DOMStorage.getDOMStorageItems");
        if unsafe { webview.CallDevToolsProtocolMethod(&method, &HSTRING::from(params), &handler) }.is_err() {
            replies.borrow_mut().storage_part(id, local, None);
        }
    }
    id
}

/// One `Pull` in flight: its two reads, joined (D6).
struct PullEntry {
    id: u64,
    last: bool,
    started: Instant,
    /// The cookie read, once it succeeded. A failed one removes the entry (`cookies_done`).
    cookies: Option<Vec<Value>>,
    /// The pull's DevTools storage read (D10); `None` when the page has no storage origin, so there is nothing to wait
    /// for.
    read: Option<StorageRead>,
}

impl PullEntry {
    /// The instant the answer goes without storage, if it is waiting for nothing but storage.
    fn storage_deadline(&self) -> Option<Instant> {
        (self.cookies.is_some() && !self.storage_in()).then(|| self.started + STORAGE_READ_WAIT)
    }

    /// Whether the answer may go: the cookies are in, and the storage is in or its deadline has passed.
    fn ready(&self, now: Instant) -> bool {
        self.cookies.is_some() && (self.storage_in() || now >= self.started + STORAGE_READ_WAIT)
    }

    /// The storage half is done: no read was asked, or both areas answered, or one failed.
    fn storage_in(&self) -> bool {
        self.read.as_ref().is_none_or(|read| read.done().is_some())
    }
}

/// The `Pull`s in flight. Each joins a cookie read and a storage read: the answer goes once both are in, or once
/// `STORAGE_READ_WAIT` has passed since the `Pull` with the cookies alone. A failed cookie read answers nothing,
/// whatever the storage read did (the app's own hold falls back to the jar's older cookies).
#[derive(Default)]
pub struct PullReplies {
    entries: VecDeque<PullEntry>,
    next_id: u64,
}

impl PullReplies {
    /// A `Pull` arrived at `now`, with its storage read (`None` for a page with no storage origin): its id, which its
    /// reads complete with.
    pub fn start(&mut self, last: bool, now: Instant, read: Option<StorageRead>) -> u64 {
        self.next_id += 1;
        self.entries.push_back(PullEntry { id: self.next_id, last, started: now, cookies: None, read });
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

    /// One storage area of pull `id` answered: the DevTools call's result text, `None` for a failed call. A result for
    /// an entry that already answered is dropped.
    pub fn storage_part(&mut self, id: u64, local: bool, reply: Option<&str>) {
        if let Some(read) = self.entries.iter_mut().find(|e| e.id == id).and_then(|e| e.read.as_mut()) {
            read.offer(local, reply);
        }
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
            let (cookies, storage) = (cookies.unwrap_or_default(), read.and_then(|read| read.done().flatten()));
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
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn a_jar_becomes_cdp_set_cookies_params() {
        let jar = r#"[{"name":"sid","value":"1","domain":"a.com","path":"/","expires":4102444800.0,"secure":true,"http_only":true,"same_site":"Lax"},
                      {"name":"s","value":"2","domain":"a.com","path":"/","expires":null,"secure":false,"http_only":false,"same_site":"Unspecified"}]"#;
        let jar: Vec<Value> = serde_json::from_str(jar).unwrap();
        let p: Value = serde_json::from_str(&set_cookies_params(&cdp_cookies_from_jar(&jar))).unwrap();
        assert_eq!(p["cookies"][0]["httpOnly"], true);
        assert_eq!(p["cookies"][0]["sameSite"], "Lax");
        assert_eq!(p["cookies"][0]["expires"], 4102444800.0);
        assert!(p["cookies"][1].get("expires").is_none(), "a session cookie has no expiry");
        assert!(p["cookies"][1].get("sameSite").is_none(), "Unspecified is left to the engine");
    }

    #[test]
    fn cdp_cookies_become_neutral_json() {
        let r = json!({"cookies":[{"name":"sid","value":"1","domain":".a.com","path":"/","session":false,"expires":99.0,
                                   "secure":true,"httpOnly":true,"sameSite":"Strict"},
                                  {"name":"t","value":"2","domain":"b.com","path":"/","session":true,"expires":-1,"secure":false,"httpOnly":false}]});
        let out = jar_from_cdp(&r).unwrap();
        assert_eq!(out[0]["http_only"], true);
        assert_eq!(out[0]["same_site"], "Strict");
        assert_eq!(out[1]["expires"], Value::Null);
        assert_eq!(out[1]["same_site"], "Unspecified");
    }

    #[test]
    fn a_non_cookie_entry_seeds_nothing() {
        assert!(cdp_cookies_from_jar(&[json!("garbage")]).is_empty());
    }

    #[test]
    fn a_cookie_without_a_name_or_domain_is_left_out_of_the_batch() {
        let jar = r#"[{"name":"","value":"1","domain":"a.com","path":"/"},{"name":"x","value":"1","domain":".","path":"/"},
                      {"name":"y","value":"1","path":"/"},{"name":"ok","value":"1","domain":"a.com","path":"/"}]"#;
        let list = cdp_cookies_from_jar(&serde_json::from_str::<Vec<Value>>(jar).unwrap());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["name"], "ok");
    }

    #[test]
    fn an_error_or_odd_result_is_no_read_not_an_empty_jar() {
        assert_eq!(jar_from_cdp(&json!({"code": -32601, "message": "not found"})), None);
        assert_eq!(jar_from_cdp(&json!({"cookies": null})), None);
        assert_eq!(jar_from_cdp(&json!({"cookies": []})), Some(vec![]), "a real empty store");
    }

    #[test]
    fn missing_from_keeps_only_cookies_the_profile_lacks() {
        let jar = [
            json!({"name":"a","value":"1","domain":"x","path":"/"}),
            json!({"name":"b","value":"2","domain":"x","path":"/"}),
            json!({"name":"a","value":"3","domain":"x","path":"/sub"}),
        ];
        let live = json!({"cookies":[{"name":"a","domain":"x","path":"/","value":"other"}]});
        let kept = missing_from(&jar, &live);
        let names: Vec<_> = kept.iter().map(|c| (c["name"].as_str().unwrap(), c["path"].as_str().unwrap())).collect();
        assert_eq!(names, [("b", "/"), ("a", "/sub")], "same name on another path is another cookie");
    }

    #[test]
    fn seed_plan_clears_on_replace_even_when_empty() {
        let body = |replace, cookies: Vec<Value>| SeedBody { replace, cookies, storage: None };
        assert_eq!(seed_plan(&body(true, vec![])), ["Network.clearBrowserCookies"]);
        let one = vec![json!({"name":"a","domain":"x","path":"/"})];
        assert_eq!(seed_plan(&body(true, one.clone())), ["Network.clearBrowserCookies", "Network.setCookies"]);
        assert_eq!(seed_plan(&body(false, one)), ["Network.getAllCookies", "Network.setCookies"]);
        assert!(seed_plan(&body(false, vec![])).is_empty(), "nothing to add, nothing to read");
    }

    #[test]
    fn seed_done_sends_seeded_on_applied_timeout_and_failure() {
        for outcome in [SeedOutcome::Applied, SeedOutcome::TimedOut, SeedOutcome::Failed] {
            let mut sent = Vec::new();
            seed_done(outcome, |m| sent.push(m));
            assert!(matches!(sent[..], [ViewToHost::Seeded]), "{outcome:?}");
        }
    }

    /// Every `Pulled` in `sent` as `(last, cookie count, storage origin)` (storage values are never `Debug`).
    fn pulled(sent: Vec<ViewToHost>) -> Vec<(bool, usize, Option<String>)> {
        sent.into_iter()
            .map(|m| match m {
                ViewToHost::Pulled { last, json } => {
                    let body: PulledBody<Value> = serde_json::from_str(&json).unwrap();
                    (last, body.cookies.len(), body.storage.map(|s| s.origin))
                }
                _ => panic!("not Pulled"),
            })
            .collect()
    }

    fn read() -> Option<StorageRead> {
        StorageRead::for_url("https://a.test/x")
    }

    /// Both storage areas of pull `id` answer.
    fn both(replies: &mut PullReplies, id: u64) {
        replies.storage_part(id, true, Some(r#"{"entries":[]}"#));
        replies.storage_part(id, false, Some(r#"{"entries":[["k","v"]]}"#));
    }

    #[test]
    fn pull_reply_echoes_last() {
        let t0 = Instant::now();
        let mut replies = PullReplies::default();
        // `Pull { last: false }` then `Pull { last: true }`, both in flight; their reads complete in order.
        let (stale, fresh, failed) =
            (replies.start(false, t0, read()), replies.start(true, t0, read()), replies.start(true, t0, read()));
        replies.cookies_done(stale, Some(vec![json!({})]));
        replies.storage_part(stale, true, None);
        replies.cookies_done(fresh, Some(vec![]));
        replies.storage_part(fresh, false, None);
        // A failed read answers nothing.
        replies.cookies_done(failed, None);
        let sent = pulled(replies.drain(t0));
        assert_eq!(sent, [(false, 1, None), (true, 0, None)]);
        assert!(replies.drain(t0 + STORAGE_READ_WAIT * 2).is_empty());
    }

    #[test]
    fn pull_answers_without_storage_after_the_deadline() {
        let t0 = Instant::now();
        let mut replies = PullReplies::default();
        let id = replies.start(true, t0, read());
        replies.cookies_done(id, Some(vec![json!({})]));
        assert!(replies.drain(t0).is_empty(), "the storage half is still out");
        let before = t0 + STORAGE_READ_WAIT - Duration::from_millis(1);
        assert!(replies.drain(before).is_empty());
        assert_eq!(replies.wake(), Some(t0 + STORAGE_READ_WAIT), "the loop wakes for the deadline");
        let sent = pulled(replies.drain(t0 + STORAGE_READ_WAIT));
        assert_eq!(sent, [(true, 1, None)], "the cookies go without storage");
        assert_eq!(replies.wake(), None);
        // A storage result that comes after its answer went is dropped.
        both(&mut replies, id);
        assert!(replies.drain(t0 + STORAGE_READ_WAIT * 4).is_empty());
    }

    #[test]
    fn a_deadline_that_passed_before_the_wake_is_asked_still_wakes_the_loop() {
        let t0 = Instant::now();
        let mut replies = PullReplies::default();
        let id = replies.start(true, t0, read());
        replies.cookies_done(id, Some(vec![]));
        assert!(replies.drain(t0).is_empty());
        // The loop drains, then asks for its wake a little later: the deadline may have passed in between.
        assert_eq!(replies.wake(), Some(t0 + STORAGE_READ_WAIT));
    }

    #[test]
    fn a_cookie_read_that_never_returns_is_dropped_at_the_pull_timeout() {
        let t0 = Instant::now();
        let mut replies = PullReplies::default();
        let id = replies.start(true, t0, read());
        assert!(replies.drain(t0 + JAR_PULL_TIMEOUT).is_empty());
        assert!(replies.entries.is_empty(), "the app has given up on it, so the host does too");
        replies.cookies_done(id, Some(vec![]));
        assert!(replies.drain(t0 + JAR_PULL_TIMEOUT).is_empty(), "a late cookie read answers nothing");
    }

    #[test]
    fn pull_answers_at_once_when_both_halves_are_in() {
        let t0 = Instant::now();
        let mut replies = PullReplies::default();
        let id = replies.start(true, t0, read());
        both(&mut replies, id);
        assert!(replies.drain(t0).is_empty(), "the cookies are still out");
        assert_eq!(replies.wake(), None, "no deadline runs while the cookie half is out");
        replies.cookies_done(id, Some(vec![]));
        assert_eq!(pulled(replies.drain(t0)), [(true, 0, Some("https://a.test".to_owned()))]);
    }

    #[test]
    fn a_failed_cookie_half_answers_nothing_whatever_the_storage_half_did() {
        let t0 = Instant::now();
        let mut replies = PullReplies::default();
        for storage_first in [true, false] {
            let id = replies.start(true, t0, read());
            if storage_first {
                both(&mut replies, id);
            }
            replies.cookies_done(id, None);
            if !storage_first {
                both(&mut replies, id);
            }
        }
        assert!(replies.drain(t0 + STORAGE_READ_WAIT * 4).is_empty());
        assert_eq!(replies.wake(), None);
    }

    #[test]
    fn a_pull_with_no_read_answers_at_once() {
        let t0 = Instant::now();
        let mut replies = PullReplies::default();
        let id = replies.start(true, t0, None);
        replies.cookies_done(id, Some(vec![json!({})]));
        assert_eq!(pulled(replies.drain(t0)), [(true, 1, None)], "a page with no storage origin waits for nothing");
        assert_eq!(replies.wake(), None);
    }

    #[test]
    fn a_failed_storage_half_answers_at_once() {
        let t0 = Instant::now();
        let mut replies = PullReplies::default();
        for local_fails in [true, false] {
            let id = replies.start(true, t0, read());
            replies.cookies_done(id, Some(vec![]));
            replies.storage_part(id, local_fails, None);
            assert_eq!(pulled(replies.drain(t0)), [(true, 0, None)], "no wait for the other half");
            replies.storage_part(id, !local_fails, Some(r#"{"entries":[]}"#));
            assert!(replies.drain(t0).is_empty(), "the late half is dropped");
        }
    }

    #[test]
    fn a_missing_storage_half_waits_for_the_deadline() {
        let t0 = Instant::now();
        let mut replies = PullReplies::default();
        let id = replies.start(true, t0, read());
        replies.cookies_done(id, Some(vec![]));
        replies.storage_part(id, true, Some(r#"{"entries":[]}"#));
        assert!(replies.drain(t0 + STORAGE_READ_WAIT - Duration::from_millis(1)).is_empty());
        assert_eq!(replies.wake(), Some(t0 + STORAGE_READ_WAIT));
        assert_eq!(pulled(replies.drain(t0 + STORAGE_READ_WAIT)), [(true, 0, None)], "one half is no storage");
    }
}
