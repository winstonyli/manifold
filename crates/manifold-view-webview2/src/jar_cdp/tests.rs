use super::*;
use manifold_view_protocol::host_env::{DEEP_READ_WAIT, STORAGE_READ_WAIT};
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

fn read() -> StorageRead {
    StorageRead::start(false).0
}

const FRAME: &str = r#"{"frameTree":{"frame":{"id":"F1"}}}"#;
const WORLD: &str = r#"{"executionContextId":7}"#;
const PAGE: &str = r#"{"result":{"type":"string","value":"{\"origin\":\"https://a.test\",\"local\":[],\"session\":[[\"k\",\"v\"]]}"}}"#;
const NO_PAGE: &str = r#"{"result":{"type":"object","subtype":"null","value":null}}"#;

/// Pull `id`'s three step replies, the last being `last`.
fn finish_with(replies: &mut PullReplies, id: u64, last: &str) {
    replies.step(id, Some(FRAME));
    replies.step(id, Some(WORLD));
    replies.step(id, Some(last));
}

/// The storage read of pull `id` answers in full.
fn finish(replies: &mut PullReplies, id: u64) {
    finish_with(replies, id, PAGE);
}

#[test]
fn pull_reply_echoes_last() {
    let t0 = Instant::now();
    let mut replies = PullReplies::default();
    // `Pull { last: false }` then `Pull { last: true }`, both in flight; their reads complete in order.
    let (stale, fresh, failed) = (
        replies.start(false, t0, read(), STORAGE_READ_WAIT),
        replies.start(true, t0, read(), STORAGE_READ_WAIT),
        replies.start(true, t0, read(), STORAGE_READ_WAIT),
    );
    replies.cookies_done(stale, Some(vec![json!({})]));
    replies.step(stale, None);
    replies.cookies_done(fresh, Some(vec![]));
    replies.step(fresh, None);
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
    let id = replies.start(true, t0, read(), STORAGE_READ_WAIT);
    replies.cookies_done(id, Some(vec![json!({})]));
    assert!(replies.drain(t0).is_empty(), "the storage half is still out");
    let before = t0 + STORAGE_READ_WAIT - Duration::from_millis(1);
    assert!(replies.drain(before).is_empty());
    assert_eq!(replies.wake(), Some(t0 + STORAGE_READ_WAIT), "the loop wakes for the deadline");
    let sent = pulled(replies.drain(t0 + STORAGE_READ_WAIT));
    assert_eq!(sent, [(true, 1, None)], "the cookies go without storage");
    assert_eq!(replies.wake(), None);
    // A storage result that comes after its answer went is dropped.
    finish(&mut replies, id);
    assert!(replies.drain(t0 + STORAGE_READ_WAIT * 4).is_empty());
}

#[test]
fn a_deep_read_waits_two_seconds_then_answers_with_what_arrived() {
    let t0 = Instant::now();
    let mut replies = PullReplies::default();
    let id = replies.start(true, t0, StorageRead::start(true).0, DEEP_READ_WAIT);
    replies.cookies_done(id, Some(vec![json!({})]));
    replies.step(id, Some(FRAME));
    replies.step(id, Some(WORLD));
    assert!(replies.step(id, Some(PAGE)).is_some_and(|call| call.step == 3), "the IndexedDB call goes out");
    assert!(replies.drain(t0 + Duration::from_secs(1)).is_empty(), "the shallow wait does not apply");
    assert_eq!(replies.wake(), Some(t0 + DEEP_READ_WAIT));
    let sent = replies.drain(t0 + DEEP_READ_WAIT);
    let [ViewToHost::Pulled { json, .. }] = sent.as_slice() else { panic!("one Pulled") };
    let body: PulledBody<Value> = serde_json::from_str(json).unwrap();
    let storage = body.storage.expect("the web storage that arrived");
    assert!(storage.indexed.is_some_and(|i| i.unread), "and an unread dump");
}

#[test]
fn a_deadline_that_passed_before_the_wake_is_asked_still_wakes_the_loop() {
    let t0 = Instant::now();
    let mut replies = PullReplies::default();
    let id = replies.start(true, t0, read(), STORAGE_READ_WAIT);
    replies.cookies_done(id, Some(vec![]));
    assert!(replies.drain(t0).is_empty());
    // The loop drains, then asks for its wake a little later: the deadline may have passed in between.
    assert_eq!(replies.wake(), Some(t0 + STORAGE_READ_WAIT));
}

#[test]
fn a_cookie_read_that_never_returns_is_dropped_at_the_pull_timeout() {
    let t0 = Instant::now();
    let mut replies = PullReplies::default();
    let id = replies.start(true, t0, read(), STORAGE_READ_WAIT);
    assert!(replies.drain(t0 + JAR_PULL_TIMEOUT).is_empty());
    assert!(replies.entries.is_empty(), "the app has given up on it, so the host does too");
    replies.cookies_done(id, Some(vec![]));
    assert!(replies.drain(t0 + JAR_PULL_TIMEOUT).is_empty(), "a late cookie read answers nothing");
}

#[test]
fn pull_answers_at_once_when_both_halves_are_in() {
    let t0 = Instant::now();
    let mut replies = PullReplies::default();
    let id = replies.start(true, t0, read(), STORAGE_READ_WAIT);
    finish(&mut replies, id);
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
        let id = replies.start(true, t0, read(), STORAGE_READ_WAIT);
        if storage_first {
            finish(&mut replies, id);
        }
        replies.cookies_done(id, None);
        if !storage_first {
            finish(&mut replies, id);
        }
    }
    assert!(replies.drain(t0 + STORAGE_READ_WAIT * 4).is_empty());
    assert_eq!(replies.wake(), None);
}

#[test]
fn a_pull_with_no_read_answers_at_once() {
    let t0 = Instant::now();
    let mut replies = PullReplies::default();
    let id = replies.start(true, t0, read(), STORAGE_READ_WAIT);
    replies.cookies_done(id, Some(vec![json!({})]));
    finish_with(&mut replies, id, NO_PAGE);
    assert_eq!(pulled(replies.drain(t0)), [(true, 1, None)], "a page with no storage origin waits for nothing");
    assert_eq!(replies.wake(), None);
}

#[test]
fn a_failed_storage_step_answers_at_once() {
    let t0 = Instant::now();
    let mut replies = PullReplies::default();
    let id = replies.start(true, t0, read(), STORAGE_READ_WAIT);
    replies.cookies_done(id, Some(vec![]));
    assert!(replies.step(id, Some(FRAME)).is_some());
    assert!(replies.step(id, None).is_none(), "a failed step asks for nothing next");
    assert_eq!(pulled(replies.drain(t0)), [(true, 0, None)], "no wait for the rest");
    assert!(replies.step(id, Some(WORLD)).is_none());
    assert!(replies.drain(t0).is_empty(), "the late step is dropped");
}

#[test]
fn a_missing_storage_step_waits_for_the_deadline() {
    let t0 = Instant::now();
    let mut replies = PullReplies::default();
    let id = replies.start(true, t0, read(), STORAGE_READ_WAIT);
    replies.cookies_done(id, Some(vec![]));
    assert!(replies.step(id, Some(FRAME)).is_some());
    assert!(replies.step(id, Some(WORLD)).is_some());
    assert!(replies.drain(t0 + STORAGE_READ_WAIT - Duration::from_millis(1)).is_empty());
    assert_eq!(replies.wake(), Some(t0 + STORAGE_READ_WAIT));
    assert_eq!(
        pulled(replies.drain(t0 + STORAGE_READ_WAIT)),
        [(true, 0, None)],
        "an unanswered evaluate is no storage"
    );
}

#[test]
fn a_reply_after_the_entry_answered_sends_no_next_call() {
    let t0 = Instant::now();
    let mut replies = PullReplies::default();
    let id = replies.start(true, t0, read(), STORAGE_READ_WAIT);
    replies.cookies_done(id, Some(vec![]));
    finish(&mut replies, id);
    assert_eq!(pulled(replies.drain(t0)).len(), 1);
    assert!(replies.step(id, Some(FRAME)).is_none(), "a drained id has no entry");
}
