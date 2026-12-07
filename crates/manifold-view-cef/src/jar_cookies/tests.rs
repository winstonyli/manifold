use super::*;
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
    assert_eq!(no_callback_answer(false, false), PullState::Pending);
    assert_eq!(no_callback_answer(false, true), PullState::Pending);
    assert_eq!(
        no_callback_answer(true, false),
        PullState::Answer(r#"{"cookies":[]}"#.into()),
        "a genuinely empty store"
    );
    assert_eq!(no_callback_answer(true, true), PullState::Silent, "seeded: slow or failed, never empty");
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
fn a_late_seed_never_clears() {
    assert!(clears(false));
    assert!(!clears(true));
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
