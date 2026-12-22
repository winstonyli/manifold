use super::*;
use manifold_view_protocol::host_env::{DEEP_READ_WAIT, STORAGE_READ_WAIT};
use serde_json::json;

#[test]
fn unix_seconds_round_trip_through_cef_basetime() {
    let t = to_basetime(1_700_000_000.0);
    assert_eq!(t.val, 1_700_000_000_000_000 + WINDOWS_TO_UNIX_MICROS);
    assert_eq!(from_basetime(&t), 1_700_000_000.0);
}

#[test]
fn fractional_max_age_expiries_round_trip_through_cef_basetime_exactly() {
    // CDP reports a `Max-Age` cookie's expiry with microseconds; the shift through f64 changed ~90% of these.
    let mut values = vec![1_790_000_000.123_456, 1_759_420_800.000_001, 1_759_420_800.999_999, 4_102_444_799.5];
    let mut x: u64 = 0x2545_f491_4f6c_dd1d;
    for _ in 0..100_000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        // A microsecond-resolution expiry between 2025 and 2100, as CDP would parse it from its decimal text.
        let micros = 1_735_689_600_000_000 + (x % 2_366_841_600_000_000) as i64;
        values.push(format!("{}.{:06}", micros / 1_000_000, micros % 1_000_000).parse().unwrap());
    }
    for v in values {
        assert_eq!(from_basetime(&to_basetime(v)), v, "{v}");
        // Stable from the CEF side too: a Basetime read back, seeded and read again is unchanged.
        let read = from_basetime(&to_basetime(v));
        assert_eq!(to_basetime(read).val, to_basetime(v).val);
    }
}

#[test]
fn a_neutral_cookie_becomes_a_cef_cookie_and_back() {
    let j = json!({"name":"sid","value":"1","domain":"a.com","path":"/","expires":4102444800.0,
                   "secure":true,"http_only":true,"same_site":"Strict"});
    let (url, cookie) = cookie_from_json(&j).unwrap();
    assert_eq!(url, "https://a.com/");
    assert_eq!(cookie.httponly, 1);
    let back = cookie_to_json(&cookie);
    assert_eq!(back["same_site"], "Strict");
    assert_eq!(back["http_only"], true);
    assert!((back["expires"].as_f64().unwrap() - 4102444800.0).abs() < 0.01);
}

fn neutral(name: &str, domain: &str, path: &str, secure: bool) -> Value {
    json!({"name":name,"value":"v","domain":domain,"path":path,"expires":null,
           "secure":secure,"http_only":false,"same_site":"Lax"})
}

#[test]
fn a_host_only_cookie_is_set_with_an_empty_domain_and_its_host_in_the_url() {
    let (url, cookie) = cookie_from_json(&neutral("sid", "github.com", "/app", false)).unwrap();
    assert_eq!(cookie.domain.to_string(), "", "a non-empty domain would make Chromium widen it to .github.com");
    assert_eq!(url, "http://github.com/app");
    assert_eq!(cookie.path.to_string(), "/app");
}

#[test]
fn a_domain_cookie_keeps_its_dot_and_its_url_drops_it() {
    let (url, cookie) = cookie_from_json(&neutral("s", ".a.com", "/", false)).unwrap();
    assert_eq!(cookie.domain.to_string(), ".a.com");
    assert_eq!(url, "http://a.com/");
}

#[test]
fn a_host_prefixed_cookie_is_host_only_secure_at_the_root() {
    let (url, cookie) = cookie_from_json(&neutral("__Host-sid", "github.com", "/", true)).unwrap();
    assert_eq!(cookie.domain.to_string(), "", "__Host- forbids a Domain attribute");
    assert_eq!(url, "https://github.com/");
    assert_eq!((cookie.secure, cookie.path.to_string()), (1, "/".to_string()));
}

#[test]
fn a_secure_prefixed_cookie_gets_an_https_url() {
    let (url, _) = cookie_from_json(&neutral("__Secure-id", ".a.com", "/x", true)).unwrap();
    assert_eq!(url, "https://a.com/x");
}

#[test]
fn a_missing_or_relative_path_seeds_at_the_root() {
    let (url, cookie) = cookie_from_json(&json!({"name":"n","domain":"a.com","path":"x"})).unwrap();
    assert_eq!((url.as_str(), cookie.path.to_string().as_str()), ("http://a.com/", "/"));
}

#[test]
fn a_read_back_domain_is_already_neutral() {
    // What CEF reports for a host-only and for a domain cookie: the bare host, and the dotted domain.
    for domain in ["github.com", ".github.com"] {
        let cookie = Cookie { name: "n".into(), domain: domain.into(), path: "/".into(), ..Default::default() };
        assert_eq!(cookie_to_json(&cookie)["domain"], domain);
    }
}

#[test]
fn a_pull_without_a_complete_read_answers_empty_only_for_a_host_that_never_had_cookies() {
    assert_eq!(no_callback_answer(false, false, None), PullState::Pending);
    assert_eq!(no_callback_answer(false, true, None), PullState::Pending);
    assert_eq!(
        no_callback_answer(true, false, None),
        PullState::Answer(Answered { gave_up: true, ..answered(Vec::new(), None) }),
        "a genuinely empty store, logged as the give-up it is"
    );
    assert_eq!(no_callback_answer(true, true, None), PullState::Silent, "seeded: slow or failed, never empty");
}

#[test]
fn a_pull_gives_up_when_nothing_comes_or_when_it_stalls_part_way() {
    let s = Duration::from_secs;
    assert!(!given_up(false, false, s(1)), "still waiting for the first cookie");
    assert!(given_up(false, false, EMPTY_PULL_TIMEOUT), "a silent store");
    assert!(!given_up(false, true, s(3)), "cookies arriving: keep waiting");
    assert!(given_up(false, true, PULL_DEADLINE), "a visitor that stopped part way");
    assert!(given_up(true, false, s(0)), "the read never started");
}

#[test]
fn a_session_cookie_has_no_expiry() {
    let j = json!({"name":"s","value":"1","domain":".a.com","path":"/","expires":null,
                   "secure":false,"http_only":false,"same_site":"Unspecified"});
    let (url, cookie) = cookie_from_json(&j).unwrap();
    assert_eq!(url, "http://a.com/");
    assert_eq!(cookie_to_json(&cookie)["expires"], serde_json::Value::Null);
}

#[test]
fn a_cookie_without_a_name_or_domain_is_skipped() {
    assert!(cookie_from_json(&json!({"name":"","domain":"a.com"})).is_none());
    assert!(cookie_from_json(&json!({"name":"x","domain":"."})).is_none());
}

#[test]
fn every_same_site_value_round_trips() {
    for s in ["Strict", "Lax", "None", "Unspecified"] {
        let (_, c) = cookie_from_json(&json!({"name":"n","domain":"a.com","same_site":s})).unwrap();
        assert_eq!(cookie_to_json(&c)["same_site"], s);
    }
}

/// What a fake store was asked, in order: `delete`, `visit`, `set <name>`.
type Log = Rc<RefCell<Vec<String>>>;
/// The inbox the fake store was handed by the run's last call, for a test to answer through.
type Handed = Rc<RefCell<Option<Rc<RefCell<Inbox>>>>>;

struct FakeStore {
    log: Log,
    inbox: Handed,
}

impl CookieStore for FakeStore {
    fn delete_all(&mut self, inbox: &Rc<RefCell<Inbox>>) -> bool {
        self.log.borrow_mut().push("delete".into());
        *self.inbox.borrow_mut() = Some(inbox.clone());
        true
    }

    fn visit_all(&mut self, inbox: &Rc<RefCell<Inbox>>) -> bool {
        self.log.borrow_mut().push("visit".into());
        *self.inbox.borrow_mut() = Some(inbox.clone());
        true
    }

    fn set(&mut self, cookie: &Value, calls: &SeedCalls) -> bool {
        self.log.borrow_mut().push(format!("set {}", cookie["name"].as_str().unwrap()));
        calls.answered();
        true
    }
}

fn run(replace: bool, names: &[&str]) -> (Run, Log, Handed, Instant) {
    let log = Log::default();
    let inbox = Rc::default();
    let store = FakeStore { log: log.clone(), inbox: Rc::clone(&inbox) };
    let t0 = Instant::now();
    let cookies = names.iter().map(|n| neutral(n, "a.com", "/", false)).collect();
    (Run::start(t0, replace, cookies, Box::new(store)), log, inbox, t0)
}

fn entries(log: &Log) -> Vec<String> {
    log.borrow().clone()
}

#[test]
fn replace_clears_before_it_sets() {
    let (mut run, log, inbox, t0) = run(true, &["a", "b"]);
    assert_eq!(entries(&log), ["delete"]);
    run.advance(t0 + Duration::from_secs(1));
    assert_eq!(entries(&log), ["delete"], "no set before the delete's callback");
    assert!(!run.calls().all_issued());
    inbox.borrow().as_ref().unwrap().borrow_mut().cleared = true;
    run.advance(t0 + Duration::from_secs(1));
    assert_eq!(entries(&log), ["delete", "set a", "set b"]);
    assert!(run.calls().complete(), "`Seeded` follows the sets");
}

#[test]
fn merge_seed_does_not_overwrite_existing_cookies() {
    let (mut run, log, inbox, t0) = run(false, &["a", "b"]);
    assert_eq!(entries(&log), ["visit"]);
    {
        let inbox = inbox.borrow();
        let mut inbox = inbox.as_ref().unwrap().borrow_mut();
        inbox.seen.push(key_of("a", "A.com", "/"));
        inbox.visited = true;
    }
    run.advance(t0);
    assert_eq!(entries(&log), ["visit", "set b"], "the store's own `a` keeps its value");
    assert!(run.calls().complete());
}

#[test]
fn an_empty_merge_seed_completes_at_once() {
    let (run, log, _, _) = run(false, &[]);
    assert!(entries(&log).is_empty(), "no visit");
    assert!(run.is_done());
    assert!(run.calls().complete());
}

#[test]
fn merge_into_an_empty_store_sets_every_cookie() {
    let (mut run, log, _, t0) = run(false, &["a", "b"]);
    run.advance(t0 + EMPTY_PULL_TIMEOUT - Duration::from_millis(1));
    assert_eq!(entries(&log), ["visit"], "still waiting for a visitor that may be slow");
    run.advance(t0 + EMPTY_PULL_TIMEOUT);
    assert_eq!(entries(&log), ["visit", "set a", "set b"], "silence reads as an empty store");
    assert!(run.calls().complete());
}

#[test]
fn a_seed_past_its_deadline_keeps_its_order() {
    let (mut run, log, inbox, t0) = run(true, &["a"]);
    let calls = run.calls();
    // The waiters' deadline passes with the delete unanswered: they stop waiting, and the run does not skip ahead.
    let late = t0 + manifold_view_protocol::host_env::COOKIE_SEED_WAIT + Duration::from_secs(1);
    run.advance(late);
    assert_eq!(entries(&log), ["delete"]);
    assert!(!calls.complete());
    inbox.borrow().as_ref().unwrap().borrow_mut().cleared = true;
    run.advance(late);
    assert_eq!(entries(&log), ["delete", "set a"], "the set still runs, after the delete");
    assert!(calls.complete());
}

#[test]
fn only_a_seed_in_time_carries_its_storage() {
    let seed = r#"{"replace":true,"cookies":[],"storage":{"origin":"https://a.test","session":[["k","v"]]}}"#;
    let script = seed_carry(seed, false).expect("a seed in time carries its storage");
    assert!(
        script.contains(r#""https://a.test""#)
            && script.contains(r#"for (const e of [["k","v"]]) { try { sessionStorage.setItem(e[0], e[1])"#)
    );
    assert_eq!(seed_carry(seed, true), None, "a late seed drops its storage (D5)");
    assert_eq!(seed_carry(r#"{"replace":true,"cookies":[]}"#, false), None, "no storage, no carry");
    assert_eq!(seed_carry("not json", false), None);
}

#[test]
fn a_late_seed_never_clears() {
    let replace = r#"{"replace":true,"cookies":[{"name":"a"}]}"#;
    assert_eq!(seed_plan(replace, false), (true, vec![json!({"name": "a"})]));
    assert_eq!(seed_plan(replace, true), (false, vec![json!({"name": "a"})]), "a late replace merges");
    assert!(!seed_plan(r#"{"replace":false,"cookies":[]}"#, false).0, "a merge never clears");
    assert_eq!(seed_plan("not json", false), (false, vec![]), "a garbled seed does nothing");
}

#[test]
fn missing_cookies_compare_by_name_domain_and_path() {
    let existing = [key_of("a", "a.com", "/"), key_of("b", ".a.com", "/x")];
    let seed = [
        neutral("a", "A.COM", "/", false),
        neutral("a", "a.com", "/other", false),
        neutral("b", ".a.com", "/x", false),
    ];
    let missing = missing_cookies(&seed, &existing);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0]["path"], "/other");
}

const FRAME: &str = r#"{"frameTree":{"frame":{"id":"F1"}}}"#;
const WORLD: &str = r#"{"executionContextId":7}"#;
const PAGE: &str = r#"{"result":{"type":"string","value":"{\"origin\":\"https://a.test\",\"local\":[[\"k\",\"v\"]],\"session\":[[\"s\",\"1\"]]}"}}"#;

/// Pull `seq`'s three steps answer through `slot`, as the DevTools observer offers them.
fn site_answers(slot: &SharedStorage, seq: u32) {
    for (step, reply) in [FRAME, WORLD, PAGE].into_iter().enumerate() {
        slot.borrow_mut().offer(pull_id(seq, step as u8), Some(reply));
    }
}

/// A pull whose cookie visitor has (`done`) or has not completed, with `n` cookies seen, and a storage half expecting
/// `seq` in `slot` (none when `seq` is `None`).
fn pull_at(started: Instant, done: bool, n: usize, slot: &SharedStorage, seq: Option<u32>) -> JarPull {
    let seen = (0..n).map(|i| neutral(&format!("c{i}"), "a.com", "/", false)).collect();
    JarPull {
        started,
        wait: STORAGE_READ_WAIT,
        seen: Rc::new(RefCell::new(seen)),
        done: Rc::new(Cell::new(done)),
        failed: false,
        storage: seq.map(|seq| {
            slot.borrow_mut().expect(seq, StorageRead::start(false).0);
            (slot.clone(), seq)
        }),
    }
}

fn answer_of(state: PullState) -> (PulledBody<Value>, Answered) {
    let PullState::Answer(a) = state else { panic!("not an answer: {state:?}") };
    (serde_json::from_str(&a.json).unwrap(), a)
}

#[test]
fn a_pull_answers_without_storage_after_the_deadline() {
    let t0 = Instant::now();
    let slot = SharedStorage::default();
    let pull = pull_at(t0, true, 2, &slot, Some(1));
    assert_eq!(pull.poll(false, t0), PullState::Pending, "the storage half is still out");
    let before = t0 + STORAGE_READ_WAIT - Duration::from_millis(1);
    assert_eq!(pull.poll(false, before), PullState::Pending);
    assert_eq!(pull.wake(before), Some(t0 + STORAGE_READ_WAIT), "the loop wakes for the deadline");
    let (body, a) = answer_of(pull.poll(false, t0 + STORAGE_READ_WAIT));
    assert_eq!((body.cookies.len(), body.storage.is_none(), a.storage), (2, true, None));
    assert_eq!(pull.why_no_storage(), "no reply to its frame tree call in time", "x1: the log says the read ran out");
    // The same pull with its storage in before the deadline answers at once, with it.
    let pull = pull_at(t0, true, 2, &slot, Some(2));
    site_answers(&slot, 2);
    let (body, a) = answer_of(pull.poll(false, t0));
    assert_eq!(body.storage.map(|s| s.origin).as_deref(), Some("https://a.test"));
    assert_eq!(a.storage, Some(("https://a.test".into(), "https://a.test".len() + 2 * r#"[["k","v"]]"#.len())));
    // A storage call that failed does not wait for the deadline either.
    let pull = pull_at(t0, true, 0, &slot, Some(3));
    slot.borrow_mut().offer(pull_id(3, 0), None);
    assert!(answer_of(pull.poll(true, t0)).0.storage.is_none());
    assert!(pull.why_no_storage().starts_with("it ended without a body"), "x1: the log says the read failed");
    // A pull that asked for no read says so, and one whose read a later pull replaced says that.
    assert_eq!(pull_at(t0, true, 0, &slot, None).why_no_storage(), NO_READ);
    let _later = pull_at(t0, true, 0, &slot, Some(4));
    assert_eq!(pull.why_no_storage(), "a later pull's read replaced it");
}

#[test]
fn a_deep_read_waits_two_seconds_then_answers_with_what_arrived() {
    let t0 = Instant::now();
    let slot = SharedStorage::default();
    let mut pull = pull_at(t0, true, 2, &slot, Some(1));
    pull.wait = DEEP_READ_WAIT;
    slot.borrow_mut().expect(1, StorageRead::start(true).0);
    for (step, reply) in [FRAME, WORLD, PAGE].into_iter().enumerate() {
        let next = slot.borrow_mut().offer(pull_id(1, step as u8), Some(reply));
        assert!(next.is_some(), "step {step}: a deep read has a call after each of the first three replies");
    }
    assert_eq!(pull.poll(false, t0), PullState::Pending);
    assert_eq!(pull.poll(false, t0 + Duration::from_secs(1)), PullState::Pending, "not ready at 1 s");
    assert_eq!(pull.wake(t0), Some(t0 + DEEP_READ_WAIT));
    let (body, _) = answer_of(pull.poll(false, t0 + DEEP_READ_WAIT));
    assert_eq!(body.cookies.len(), 2);
    let storage = body.storage.expect("the web storage that arrived");
    assert!(storage.indexed.is_some_and(|i| i.unread), "and an unread dump");
}

#[test]
fn a_late_storage_result_never_answers_a_later_pull() {
    let t0 = Instant::now();
    let slot = SharedStorage::default();
    let _first = pull_at(t0, true, 1, &slot, Some(1));
    // The first pull went without storage and a second began; the first's result arrives now.
    let second = pull_at(t0, true, 1, &slot, Some(2));
    site_answers(&slot, 1);
    assert_eq!(second.poll(false, t0), PullState::Pending, "the slot is still empty");
    assert!(answer_of(second.poll(false, t0 + STORAGE_READ_WAIT)).0.storage.is_none());
    // Its own number fills the slot, once.
    site_answers(&slot, 2);
    assert!(answer_of(second.poll(false, t0)).0.storage.is_some());
}

#[test]
fn an_empty_store_answers_with_storage_inside_the_hold() {
    let t0 = Instant::now();
    let slot = SharedStorage::default();
    // No cookie callback (CEF calls none on an empty store), storage in, a host that never held cookies.
    let pull = pull_at(t0, false, 0, &slot, Some(1));
    site_answers(&slot, 1);
    let wake = pull.wake(t0).expect("a pull waiting on a silent store has a deadline");
    assert!(wake <= t0 + EMPTY_PULL_TIMEOUT, "the loop looks again no later than the give-up");
    assert_eq!(pull.poll(false, t0 + EMPTY_PULL_TIMEOUT - Duration::from_millis(1)), PullState::Pending);
    let (body, _) = answer_of(pull.poll(false, t0 + EMPTY_PULL_TIMEOUT));
    assert!(body.cookies.is_empty());
    assert_eq!(body.storage.map(|s| s.origin).as_deref(), Some("https://a.test"));
    // A host that may hold cookies stays silent, storage or not.
    assert_eq!(pull.poll(true, t0 + EMPTY_PULL_TIMEOUT), PullState::Silent);
    // A storage half that never answers does not hold a cookie-less answer past the give-up either.
    let pull = pull_at(t0, false, 0, &slot, Some(2));
    assert_eq!(pull.wake(t0), Some(t0 + STORAGE_READ_WAIT), "the first deadline is the storage's");
    let (body, _) = answer_of(pull.poll(false, t0 + EMPTY_PULL_TIMEOUT));
    assert!(body.cookies.is_empty() && body.storage.is_none());
}

#[test]
fn a_pull_with_cookies_arriving_wakes_for_its_hard_deadline() {
    let t0 = Instant::now();
    let slot = SharedStorage::default();
    let pull = pull_at(t0, false, 1, &slot, None);
    assert_eq!(pull.wake(t0), Some(t0 + PULL_DEADLINE), "cookies seen: only the hard deadline is left");
    assert_eq!(pull.wake(t0 + PULL_DEADLINE), None);
}

#[test]
fn pull_ids_map_back_to_their_pull() {
    for seq in [0, 1, 7, 1 << 20] {
        for step in 0..4u8 {
            let id = pull_id(seq, step);
            assert!(id >= PULL_ID_BASE && !BLOCK_IDS.contains(&id), "{seq} {step}");
            assert_eq!(pull_of(id), seq);
        }
    }
    // The ids wrap, never overflow, at the far end of the sequence.
    assert_eq!(pull_of(pull_id(0x3FFF_FFFF, 3)), 0x3FFF_FFFF);
    // One step's answer alone leaves the pull waiting; the full chain completes it with both areas.
    let (t0, slot) = (Instant::now(), SharedStorage::default());
    let pull = pull_at(t0, true, 0, &slot, Some(5));
    let next = slot.borrow_mut().offer(pull_id(5, 0), Some(FRAME)).expect("the next call");
    assert_eq!(next.0, pull_id(5, 1));
    assert!(next.1.starts_with(&format!(r#"{{"id":{},"method":"Page.createIsolatedWorld","params":"#, next.0)));
    assert_eq!(pull.poll(false, t0), PullState::Pending);
    slot.borrow_mut().offer(pull_id(5, 1), Some(WORLD));
    assert_eq!(pull.poll(false, t0), PullState::Pending);
    slot.borrow_mut().offer(pull_id(5, 2), Some(PAGE));
    let (body, _) = answer_of(pull.poll(false, t0));
    let storage = body.storage.unwrap();
    assert!(
        storage.local == Some(manifold_view_protocol::StorageArea::of(&[["k", "v"]]))
            && storage.session == manifold_view_protocol::StorageArea::of(&[["s", "1"]])
    );
}

#[test]
fn a_stale_pulls_reply_is_ignored() {
    let (t0, slot) = (Instant::now(), SharedStorage::default());
    let pull = pull_at(t0, true, 0, &slot, Some(5));
    assert!(slot.borrow_mut().offer(pull_id(4, 1), Some(WORLD)).is_none());
    assert!(slot.borrow_mut().offer(pull_id(4, 0), Some(FRAME)).is_none());
    assert_eq!(pull.poll(false, t0), PullState::Pending, "the read is untouched");
    assert!(slot.borrow_mut().offer(pull_id(5, 0), Some(FRAME)).is_some(), "still on its first step");
}
