use super::*;
use crate::ask_table::LABEL_CAP;
use crate::messages::Answer;
use std::time::Duration;

const ORIGIN: &str = "https://login.example.com";
const TOKEN: &str = "0123456789abcdef";

fn ids(n: usize, len: usize) -> Vec<String> {
    (0..n).map(|i| b64u(&vec![i as u8; len])).collect()
}

/// A user handle, which differs from every `bytes` value so a test can swap one without touching the other.
fn uid(n: usize) -> String {
    b64u(&vec![9u8; n])
}

fn bytes(n: usize) -> String {
    b64u(&vec![7u8; n])
}

fn create_json(rp: &str, name: &str) -> String {
    format!(
        r#"{{"rp":"{rp}","challenge":"{}","uv":"preferred","op":{{"create":{{"user_id":"{}","name":{},"exclude":[],"cred_props":true}}}}}}"#,
        bytes(32),
        uid(16),
        serde_json::to_string(name).unwrap()
    )
}

fn get_json(rp: &str) -> String {
    format!(
        r#"{{"rp":"{rp}","challenge":"{}","uv":"required","op":{{"get":{{"allow":["{}"]}}}}}}"#,
        bytes(32),
        bytes(16)
    )
}

fn ask_line(token: &str, origin: &str, json: &str) -> String {
    format!("passkey {token} {origin} {json}")
}

fn refused(text: &str, origin: Option<&str>) -> Option<&'static str> {
    match passkey_post(text, origin) {
        Some(PasskeyPost::Refuse { error, .. }) => Some(error),
        _ => None,
    }
}

#[test]
fn posting_origin_reads_secure_origins() {
    let same = |url: &str| posting_origin(url, url);
    for (url, want) in [
        ("https://user:pw@Example.COM/a?b#c", "https://example.com"),
        ("https://example.com:443/", "https://example.com"),
        ("https://example.com:8443/x", "https://example.com:8443"),
        ("http://localhost:5/", "http://localhost:5"),
        ("http://a.localhost/", "http://a.localhost"),
        // The host is the URL's own, not what a lax reader would take it for.
        ("https://evil.com\\@good.com/", "https://evil.com"),
        ("https://good.com:443@evil.com/", "https://evil.com"),
    ] {
        assert_eq!(same(url).as_deref(), Some(want), "{url}");
    }
    for url in [
        "http://example.com",
        "https://127.0.0.1",
        "https://[::1]",
        "https://0x7f.1/",
        "https://a.com./",
        "file:///c:/x",
        "file:",
        "",
        " ",
    ] {
        assert_eq!(same(url), None, "{url:?}");
    }
    assert_eq!(top_origin("https://a.test/x").as_deref(), Some("https://a.test"));
}

#[test]
fn posting_origin_needs_the_same_origin() {
    assert_eq!(posting_origin("https://a.test/x#f", "https://a.test/y?q").as_deref(), Some("https://a.test"));
    assert_eq!(posting_origin("https://a.test/", "https://b.test/"), None);
    assert_eq!(posting_origin("https://a.test/", "https://a.test:8443/"), None);
    assert_eq!(posting_origin("https://a.test/", "http://a.test/"), None);
    assert_eq!(posting_origin("https://a.test/", "file:"), None);
}

#[test]
fn rp_must_be_the_host_or_a_registrable_parent() {
    for (host, rp) in [
        ("login.a.example.com", "a.example.com"),
        ("a.example.com", "example.com"),
        ("x.a.localhost", "a.localhost"),
        ("localhost", "localhost"),
        ("login.example.com", "login.example.com"),
    ] {
        assert!(rp_allowed(host, rp), "{rp} from {host}");
    }
    for (host, rp) in [
        ("my_app.example.com", "my_app.example.com"),
        ("evil.example", "bank.example"),
        ("a.co.uk", "co.uk"),
        ("x.github.io", "github.io"),
        ("a.corp", "corp"),
        ("a.localhost", "localhost"),
        ("x.com.", "com."),
        ("a.example.com", "Example.com"),
        ("a.example.com", "com"),
        ("a.example.com", ""),
        ("a.example.com", "ple.com"),
        ("a..example.com", "example.com"),
    ] {
        assert!(!rp_allowed(host, rp), "{rp} from {host}");
    }
}

#[test]
fn the_codec_is_strict() {
    assert_eq!(b64u(&[0xfb, 0xff]), "-_8");
    assert_eq!(unb64u("-_8"), Some(vec![0xfb, 0xff]));
    assert_eq!(unb64u(""), Some(vec![]));
    for bad in ["AAAAA", "-_8=", "+/8", "AB", "a b", "AAAB=", "é"] {
        assert_eq!(unb64u(bad), None, "{bad:?}");
    }
}

#[test]
fn posts_read_ask_end_and_signal() {
    let line = ask_line(TOKEN, ORIGIN, &create_json("example.com", "alice"));
    let Some(PasskeyPost::Ask { token, ask }) = passkey_post(&line, Some(ORIGIN)) else { panic!("{line}") };
    assert_eq!(token, 0x0123_4567_89ab_cdef);
    assert_eq!((ask.origin.as_str(), ask.rp.as_str(), ask.uv), (ORIGIN, "example.com", Uv::Preferred));
    let PasskeyOp::Create { name, cred_props, exclude, .. } = &ask.op else { panic!() };
    assert_eq!((name.as_str(), *cred_props, exclude.len()), ("alice", true, 0));
    // A challenge of no bytes is allowed.
    let json = create_json("example.com", "a").replace(&bytes(32), "");
    assert!(matches!(passkey_post(&ask_line(TOKEN, ORIGIN, &json), Some(ORIGIN)), Some(PasskeyPost::Ask { .. })));

    let get = ask_line(TOKEN, ORIGIN, &get_json("login.example.com"));
    let Some(PasskeyPost::Ask { ask, .. }) = passkey_post(&get, Some(ORIGIN)) else { panic!() };
    assert_eq!((ask.uv, matches!(ask.op, PasskeyOp::Get { ref allow } if allow.len() == 1)), (Uv::Required, true));

    assert_eq!(
        passkey_post(&format!("passkey-end {TOKEN}"), Some(ORIGIN)),
        Some(PasskeyPost::End(0x0123_4567_89ab_cdef))
    );
    assert_eq!(passkey_post(&format!("passkey-end {TOKEN}"), None), Some(PasskeyPost::End(0x0123_4567_89ab_cdef)));

    let signals = [
        (format!(r#"{{"unknown":{{"rp":"example.com","id":"{}"}}}}"#, bytes(16)), "unknown"),
        (
            format!(r#"{{"accepted":{{"rp":"example.com","user_id":"{}","ids":["{}"]}}}}"#, uid(16), bytes(16)),
            "accepted",
        ),
        (format!(r#"{{"details":{{"rp":"example.com","user_id":"{}","name":"n"}}}}"#, uid(16)), "details"),
    ];
    for (json, kind) in signals {
        let Some(PasskeyPost::Signal(s)) = passkey_post(&format!("passkey-signal {ORIGIN} {json}"), Some(ORIGIN))
        else {
            panic!("{kind}")
        };
        let ok = matches!(
            (&s, kind),
            (PasskeySignal::Unknown { .. }, "unknown")
                | (PasskeySignal::Accepted { .. }, "accepted")
                | (PasskeySignal::Details { .. }, "details")
        );
        assert!(ok, "{kind}: {s:?}");
    }
}

#[test]
fn posts_refuse_bad_fields() {
    let good = create_json("example.com", "alice");
    let with = |json: &str| ask_line(TOKEN, ORIGIN, json);
    let na = |json: &str| refused(&with(json), Some(ORIGIN));
    assert_eq!(refused(&with(&good), None), Some("NotAllowedError"), "no engine origin");
    assert_eq!(refused(&ask_line(TOKEN, "https://other.com", &good), Some(ORIGIN)), Some("NotAllowedError"));
    assert_eq!(na("not json"), Some("NotAllowedError"));
    // `origin` is the engine's, never the line's.
    assert_eq!(na(&good.replacen('{', r#"{"origin":"https://a.test","#, 1)), Some("NotAllowedError"));
    assert_eq!(na(&good.replace(&bytes(32), "a+b/")), Some("NotAllowedError"));
    assert_eq!(na(&good.replace(&bytes(32), "AAAAA")), Some("NotAllowedError"));
    assert_eq!(na(&good.replace(&bytes(32), &bytes(3073))), Some("NotAllowedError"));
    assert_eq!(na(&good.replace(&uid(16), &uid(65))), Some("NotAllowedError"));
    assert_eq!(na(&good.replace(&uid(16), "")), Some("NotAllowedError"), "an empty user id");
    assert_eq!(
        na(&good.replace(r#""exclude":[]"#, &format!(r#""exclude":{}"#, serde_json::to_string(&ids(65, 4)).unwrap()))),
        Some("NotAllowedError")
    );
    assert_eq!(
        na(&good.replace(r#""exclude":[]"#, &format!(r#""exclude":["{}"]"#, bytes(1024)))),
        Some("NotAllowedError")
    );
    assert_eq!(na(&good.replace(r#""exclude":[]"#, r#""exclude":[""]"#)), Some("NotAllowedError"));
    assert_eq!(na(&create_json("example.com", &"x".repeat(LABEL_CAP + 25))), Some("NotAllowedError"));
    assert_eq!(na(&good.replace(r#""cred_props":true"#, r#""cred_props":true,"x":1"#)), Some("NotAllowedError"));
    assert_eq!(na(&good.replace(r#""uv":"preferred""#, r#""uv":"always""#)), Some("NotAllowedError"));
    // The name's own cap is in characters.
    assert!(matches!(
        passkey_post(&with(&create_json("example.com", &"é".repeat(LABEL_CAP))), Some(ORIGIN)),
        Some(PasskeyPost::Ask { .. })
    ));
    // A foreign or public-suffix rp is a security error.
    for rp in ["com", "evil.com", "co.uk", "Example.com", "my_app.example.com"] {
        assert_eq!(na(&create_json(rp, "a")), Some("SecurityError"), "{rp}");
    }
    // A signal that breaks a rule, or comes from another document, is dropped.
    let sig = |origin: &str, rp: &str| {
        let json = format!(r#"{{"unknown":{{"rp":"{rp}","id":"{}"}}}}"#, bytes(16));
        passkey_post(&format!("passkey-signal {origin} {json}"), Some(ORIGIN))
    };
    assert!(sig(ORIGIN, "example.com").is_some());
    assert_eq!(sig("https://other.com", "example.com"), None);
    assert_eq!(sig(ORIGIN, "com"), None);
    assert_eq!(passkey_post(&format!("passkey-signal {ORIGIN} {{}}"), Some(ORIGIN)), None);
    assert_eq!(passkey_post(&format!("passkey-signal {ORIGIN} x"), None), None);
    // No valid token: nothing to refuse.
    for token in ["abc", "0123456789ABCDEF", "0123456789abcdef0", "0123456789abcdeg", ""] {
        assert_eq!(passkey_post(&ask_line(token, ORIGIN, &good), Some(ORIGIN)), None, "{token:?}");
    }
    assert_eq!(passkey_post("passkey-end abc", Some(ORIGIN)), None);
    assert_eq!(passkey_post("other 1 2", Some(ORIGIN)), None);
}

#[test]
fn a_line_with_every_field_at_its_maximum_fits_the_cap() {
    let name = "\u{1}".repeat(LABEL_CAP);
    let create = format!(
        r#"{{"rp":"example.com","challenge":"{}","uv":"required","op":{{"create":{{"user_id":"{}","name":{},"exclude":{},"cred_props":true}}}}}}"#,
        bytes(CHALLENGE_MAX),
        bytes(USER_ID_MAX),
        serde_json::to_string(&name).unwrap(),
        serde_json::to_string(&ids(LIST_MAX, ID_MAX)).unwrap()
    );
    let get = format!(
        r#"{{"rp":"example.com","challenge":"{}","uv":"required","op":{{"get":{{"allow":{}}}}}}}"#,
        bytes(CHALLENGE_MAX),
        serde_json::to_string(&ids(LIST_MAX, ID_MAX)).unwrap()
    );
    for json in [create, get] {
        let line = ask_line(TOKEN, ORIGIN, &json);
        assert!(line.len() <= POST_CAP, "{} bytes", line.len());
        assert!(matches!(passkey_post(&line, Some(ORIGIN)), Some(PasskeyPost::Ask { .. })));
    }
    let accepted = format!(
        r#"{{"accepted":{{"rp":"example.com","user_id":"{}","ids":{}}}}}"#,
        bytes(USER_ID_MAX),
        serde_json::to_string(&ids(LIST_MAX, ID_MAX)).unwrap()
    );
    let line = format!("passkey-signal {ORIGIN} {accepted}");
    assert!(line.len() <= POST_CAP);
    assert!(matches!(passkey_post(&line, Some(ORIGIN)), Some(PasskeyPost::Signal(_))));
}

#[derive(Debug, PartialEq)]
enum Handle {
    Passkey(u64, String),
    Dialog,
}

impl PasskeyHandle for Handle {
    fn passkey_token(&self) -> Option<u64> {
        match self {
            Handle::Passkey(token, _) => Some(*token),
            Handle::Dialog => None,
        }
    }
}

fn make(token: u64, origin: &str) -> Handle {
    Handle::Passkey(token, origin.to_string())
}

fn asks(table: &mut AskTable<Handle>) -> usize {
    table.outbox().iter().filter(|m| matches!(m, ViewToHost::Ask { .. })).count()
}

#[test]
fn routing_raises_asks_with_the_engine_origin() {
    let mut table = AskTable::default();
    let now = Instant::now();
    let line = ask_line(TOKEN, ORIGIN, &create_json("example.com", "alice"));
    assert_eq!(route_passkey(&mut table, now, Some(ORIGIN), &line, make), None);
    let out = table.outbox();
    let [ViewToHost::Ask { id: 1, ask: Ask::Passkey(ask) }] = &out[..] else { panic!("{out:?}") };
    assert_eq!(ask.origin, ORIGIN);
    let (handle, answer) = table.answer(1, Answer::Cancel).unwrap();
    assert_eq!(handle, Handle::Passkey(0x0123_4567_89ab_cdef, ORIGIN.to_string()));
    assert_eq!(answer, Answer::Cancel);
    // A second ask queues like any other.
    route_passkey(&mut table, now, Some(ORIGIN), &line, make);
    route_passkey(&mut table, now, Some(ORIGIN), &line, make);
    assert_eq!(asks(&mut table), 2);
}

#[test]
fn routing_answers_refusals_with_their_error() {
    let mut table = AskTable::<Handle>::default();
    let now = Instant::now();
    let bad_rp = ask_line(TOKEN, ORIGIN, &create_json("evil.com", "a"));
    let script = route_passkey(&mut table, now, Some(ORIGIN), &bad_rp, make).unwrap();
    assert_eq!(script, passkey_answer_script(0x0123_4567_89ab_cdef, Some(r#"{"error":"SecurityError"}"#), ORIGIN));
    let bad_field = ask_line(TOKEN, ORIGIN, "{}");
    let script = route_passkey(&mut table, now, Some(ORIGIN), &bad_field, make).unwrap();
    assert!(script.ends_with(r#"("0123456789abcdef",{"error":"NotAllowedError"});"#), "{script}");
    // With no engine origin the script is bound to the line's own, which no other document matches.
    let script = route_passkey(&mut table, now, None, &bad_field, make).unwrap();
    assert_eq!(script, passkey_answer_script(0x0123_4567_89ab_cdef, Some(r#"{"error":"NotAllowedError"}"#), ORIGIN));
    assert!(table.outbox().is_empty());
}

#[test]
fn routing_queues_signals_and_withdraws_on_end() {
    let mut table = AskTable::default();
    let now = Instant::now();
    let signal = format!(r#"{{"unknown":{{"rp":"example.com","id":"{}"}}}}"#, bytes(16));
    assert_eq!(route_passkey(&mut table, now, Some(ORIGIN), &format!("passkey-signal {ORIGIN} {signal}"), make), None);
    let out = table.outbox();
    assert!(matches!(&out[..], [ViewToHost::PasskeySignal(PasskeySignal::Unknown { rp, .. })] if rp == "example.com"));

    let line = ask_line(TOKEN, ORIGIN, &get_json("example.com"));
    route_passkey(&mut table, now, Some(ORIGIN), &line, make);
    table.ask(Handle::Dialog, Ask::Dialog { message: "m".into(), kind: crate::DialogKind::Alert, origin: None });
    table.outbox();
    assert_eq!(route_passkey(&mut table, now, Some(ORIGIN), &format!("passkey-end {TOKEN}"), make), None);
    let out = table.outbox();
    assert!(matches!(&out[..], [ViewToHost::AskWithdrawn { id: 1 }]), "{out:?}");
    // The dialog (id 2) stays, and a second end finds nothing.
    route_passkey(&mut table, now, Some(ORIGIN), &format!("passkey-end {TOKEN}"), make);
    assert!(table.outbox().is_empty());
    assert!(table.answer(2, Answer::Ok).is_some());
}

#[test]
fn floods_are_dropped_past_each_bucket_but_ends_still_withdraw() {
    let mut table = AskTable::default();
    let t0 = Instant::now();
    let good = ask_line(TOKEN, ORIGIN, &get_json("example.com"));
    let bad = ask_line(TOKEN, ORIGIN, "{}");
    // 16 lines pass, refusals included; past that a good line is only answered NotAllowedError (the reply bucket) and
    // a bad one is dropped.
    let mut answered = 0;
    for i in 0..40 {
        let line = if i % 2 == 0 { &good } else { &bad };
        answered += usize::from(route_passkey(&mut table, t0, Some(ORIGIN), line, make).is_some());
    }
    assert_eq!((asks(&mut table), answered), (8, 8 + 12));
    // 8 a second come back.
    for _ in 0..20 {
        route_passkey(&mut table, t0 + Duration::from_secs(1), Some(ORIGIN), &good, make);
    }
    assert_eq!(asks(&mut table), 8);
    // An oversized ask line is dropped unparsed.
    let big = ask_line(TOKEN, ORIGIN, &format!("{{\"pad\":\"{}\"}}", "x".repeat(POST_CAP)));
    assert_eq!(route_passkey(&mut table, t0 + Duration::from_secs(60), Some(ORIGIN), &big, make), None);
    // Ends are never limited.
    for _ in 0..100 {
        route_passkey(&mut table, t0, Some(ORIGIN), &format!("passkey-end {TOKEN}"), make);
    }
    let out = table.outbox();
    assert!(out.len() == 16 && out.iter().all(|m| matches!(m, ViewToHost::AskWithdrawn { .. })), "{out:?}");
    route_passkey(&mut table, t0 + Duration::from_secs(120), Some(ORIGIN), &good, make);
    assert_eq!(asks(&mut table), 1);

    // Signals: a burst of 4, then one per 10 s.
    let mut table = AskTable::<Handle>::default();
    let signal = format!(r#"passkey-signal {ORIGIN} {{"unknown":{{"rp":"example.com","id":"{}"}}}}"#, bytes(16));
    let count = |table: &mut AskTable<Handle>| {
        table.outbox().iter().filter(|m| matches!(m, ViewToHost::PasskeySignal(_))).count()
    };
    for _ in 0..10 {
        route_passkey(&mut table, t0, Some(ORIGIN), &signal, make);
    }
    assert_eq!(count(&mut table), 4);
    route_passkey(&mut table, t0 + Duration::from_secs(5), Some(ORIGIN), &signal, make);
    assert_eq!(count(&mut table), 0);
    route_passkey(&mut table, t0 + Duration::from_secs(10), Some(ORIGIN), &signal, make);
    assert_eq!(count(&mut table), 1);
}

#[test]
fn an_ask_line_the_ask_bucket_drops_is_answered_within_the_reply_bucket() {
    let mut table = AskTable::default();
    let t0 = Instant::now();
    let good = ask_line(TOKEN, ORIGIN, &get_json("example.com"));
    for _ in 0..16 {
        assert_eq!(route_passkey(&mut table, t0, Some(ORIGIN), &good, make), None);
    }
    assert_eq!(asks(&mut table), 16);
    // The 17th gets NotAllowedError, bound to the origin, and raises no ask.
    let script = route_passkey(&mut table, t0, Some(ORIGIN), &good, make);
    assert_eq!(
        script,
        Some(passkey_answer_script(0x0123_4567_89ab_cdef, Some(r#"{"error":"NotAllowedError"}"#), ORIGIN))
    );
    assert_eq!(asks(&mut table), 0);
    // A line that does not parse to an ask, or is oversized, is dropped as before.
    assert_eq!(route_passkey(&mut table, t0, Some(ORIGIN), &ask_line(TOKEN, ORIGIN, "{}"), make), None);
    assert_eq!(route_passkey(&mut table, t0, Some(ORIGIN), &ask_line(TOKEN, "https://other.test", "{}"), make), None);
    let big = ask_line(TOKEN, ORIGIN, &format!("{{\"pad\":\"{}\"}}", "x".repeat(POST_CAP)));
    assert_eq!(route_passkey(&mut table, t0, Some(ORIGIN), &big, make), None);
    // The reply bucket holds a burst of 64 (the two parse-failing lines above took one each), then lines drop.
    let answered = (0..80).filter(|_| route_passkey(&mut table, t0, Some(ORIGIN), &good, make).is_some()).count();
    assert_eq!(answered, 64 - 1 - 2);
    assert_eq!(route_passkey(&mut table, t0, Some(ORIGIN), &good, make), None);
    // 32 a second come back.
    let answered = (0..80)
        .filter(|_| route_passkey(&mut table, t0 + Duration::from_secs(1), Some(ORIGIN), &good, make).is_some())
        .count();
    assert_eq!(answered, 32);
}

#[test]
fn answer_scripts_are_bound_and_take_no_page_text() {
    assert_eq!(
        passkey_answer_script(0xab, Some("{}"), "https://a.test"),
        r#"location.origin==="https://a.test"&&window.__mfPasskeyAnswer&&window.__mfPasskeyAnswer("00000000000000ab",{});"#
    );
    assert!(passkey_answer_script(1, None, "https://a.test").ends_with(r#"("0000000000000001",null);"#));
    let mut table = AskTable::<Handle>::default();
    let now = Instant::now();
    let hostile = [
        "\"};alert(1);//".to_string(),
        "https://a b".to_string(),
        "'\"\\\n".to_string(),
        "\u{2028}".to_string(),
        "x".repeat(131 * 1024),
    ];
    let mut produced = 0;
    for origin in &hostile {
        for engine in [None, Some(ORIGIN)] {
            let line = ask_line(TOKEN, origin, &get_json("example.com"));
            let Some(script) = route_passkey(&mut table, now + Duration::from_secs(1000), engine, &line, make) else {
                continue;
            };
            produced += 1;
            let bound = engine.unwrap_or_else(|| line.split(' ').nth(2).unwrap());
            assert_eq!(
                script,
                passkey_answer_script(0x0123_4567_89ab_cdef, Some(r#"{"error":"NotAllowedError"}"#), bound)
            );
            assert!(script.starts_with("location.origin==="));
        }
    }
    // Every line but the oversized one (dropped unparsed) was refused with a script.
    assert_eq!(produced, 2 * (hostile.len() - 1));
    // A token that is not 16 lower-case hex digits names nothing.
    for token in ["\"};x", "0123456789ABCDEF", "1", "0123456789abcdef0"] {
        let line = ask_line(token, ORIGIN, "{}");
        assert_eq!(route_passkey(&mut table, now + Duration::from_secs(2000), Some(ORIGIN), &line, make), None);
    }
}

#[test]
fn the_gate_can_turn_the_wrapper_off_only_in_a_debug_build() {
    // The one test that touches this variable, so the process-wide write races nothing.
    std::env::remove_var(NO_PASSKEY_SCRIPT_ENV);
    assert!(!no_passkey_script());
    std::env::set_var(NO_PASSKEY_SCRIPT_ENV, "0");
    assert!(!no_passkey_script(), "only 1 turns it off");
    std::env::set_var(NO_PASSKEY_SCRIPT_ENV, "1");
    assert_eq!(no_passkey_script(), cfg!(debug_assertions));
    std::env::remove_var(NO_PASSKEY_SCRIPT_ENV);
    assert!(!no_passkey_script());
}

#[test]
fn the_blocker_is_ready_only_after_the_last_reply() {
    assert_eq!(BLOCKER[0].0, "WebAuthn.enable");
    assert_eq!(BLOCKER[1].0, "WebAuthn.addVirtualAuthenticator");
    assert_eq!(BLOCK_IDS, 1..3);
    assert_eq!(PULL_ID_BASE, 3);
    for (_, params) in BLOCKER {
        assert!(serde_json::from_str::<serde_json::Value>(params).is_ok());
    }
    let t = Instant::now();
    let pending = Blocker::Pending(t);
    assert_eq!(block_reply(pending, 1, true), pending);
    assert_eq!(block_reply(pending, 2, false), pending);
    assert_eq!(block_reply(pending, 1, false), pending);
    assert_eq!(block_reply(pending, 2, true), Blocker::Ready);
    assert_eq!(block_reply(Blocker::Ready, 2, false), Blocker::Ready);
    // A pull's reply is not the blocker's.
    assert_eq!(block_reply(pending, PULL_ID_BASE, true), pending);
}

#[test]
fn a_failed_or_late_blocker_is_fatal_after_five_seconds() {
    let t = Instant::now();
    let pending = Blocker::Pending(t);
    assert!(!block_fatal(pending, t));
    assert!(!block_fatal(pending, t + Duration::from_secs(5)));
    assert!(block_fatal(pending, t + Duration::from_millis(5001)));
    assert!(!block_fatal(Blocker::Ready, t + Duration::from_secs(3600)));
    assert!(!block_fatal(Blocker::Pending(t + Duration::from_secs(9)), t), "a clock that stepped back");
    // A reply that failed leaves it pending, so it turns fatal.
    assert!(block_fatal(block_reply(pending, 2, false), t + Duration::from_secs(6)));
}

/// How many times `word` appears in `s` as a whole identifier.
fn words(s: &str, word: &str) -> usize {
    let is_id = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    s.match_indices(word)
        .filter(|(i, _)| {
            !s[..*i].chars().next_back().is_some_and(is_id) && !s[i + word.len()..].chars().next().is_some_and(is_id)
        })
        .count()
}

/// The number after `NAME = ` in the script.
fn limit(name: &str) -> usize {
    let at = PASSKEY_SCRIPT.find(&format!(" {name} = ")).unwrap_or_else(|| panic!("no {name}")) + name.len() + 4;
    let digits: String = PASSKEY_SCRIPT[at..].chars().take_while(char::is_ascii_digit).collect();
    digits.parse().unwrap()
}

#[test]
fn the_script_keeps_its_invariants() {
    let s = PASSKEY_SCRIPT;
    assert!(s.starts_with("function(post, secret) {\n  'use strict';"), "a function expression, strict first");
    assert!(
        s.contains(
            "define(win, '__mfPasskeyAnswer', {value: answer, writable: false, enumerable: false, configurable: false})"
        ),
        "the answer function is non-writable and non-configurable"
    );
    // The token is used once, as the left operand of `+` with a primitive string, and only by `send`.
    let rest = s.replacen("function(post, secret) {", "", 1).replacen("var lead = secret ? secret + ' ' : '';", "", 1);
    assert_eq!(words(&rest, "secret"), 0, "secret appears outside `lead`");
    assert_eq!(words(s, "lead"), 2);
    assert!(s.contains("var wire = lead + body;"));
    // The built line is only ever the sole argument of `post`.
    assert_eq!(words(s, "wire"), 2);
    assert_eq!(s.matches("post(").count(), 1);
    assert!(s.contains("try { post(wire); return true; }"));
    for method in [".join(", ".concat(", ".replace(", ".padStart("] {
        assert!(!s.contains(method), "{method}");
    }
    // Each member of the options is read once.
    for read in ["options.publicKey", "options.mediation", "options.signal"] {
        assert_eq!(s.matches(read).count(), 1, "{read}");
    }
    // The built-ins it calls are read once, at install, into a variable; later code uses the variable.
    for native in [
        "Reflect.apply",
        "JSON.stringify",
        "JSON.parse",
        "atob",
        "btoa",
        "crypto.getRandomValues",
        "setTimeout",
        "clearTimeout",
        "Promise",
        "Number",
        "AbortSignal.abort",
    ] {
        assert_eq!(words(s, native), 1, "{native}");
    }
    // `alg` converts as a WebIDL long, and a `signal` that is no AbortSignal is a TypeError.
    assert!(s.contains("alg: toLong(e.alg)") && s.contains("throw new Err(SIGNAL_MESSAGE)"));
    assert_eq!(s.matches("loc = location;").count(), 1);
    assert_eq!(s.matches("typeof PublicKeyCredential === 'undefined'").count(), 1);
    // The limits are the routing's.
    for (name, rust) in [
        ("LABEL_MAX", LABEL_CAP),
        ("POST_MAX", POST_CAP),
        ("USER_ID_MAX", USER_ID_MAX),
        ("ID_MAX", ID_MAX),
        ("LIST_MAX", LIST_MAX),
    ] {
        assert_eq!(limit(name), rust, "{name}");
    }
}
