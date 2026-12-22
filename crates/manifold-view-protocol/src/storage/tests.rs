use super::*;
use crate::messages::{PulledBody, SeedBody};

#[test]
fn seed_body_storage_is_optional() {
    let old: SeedBody<String> = serde_json::from_str(r#"{"replace":false,"cookies":[]}"#).unwrap();
    assert!(old.storage.is_none(), "a body without storage parses");
    let body = SeedBody::<String> { replace: false, cookies: vec![], storage: None };
    assert!(!serde_json::to_string(&body).unwrap().contains("storage"), "absent storage is not written");
    let storage = StorageBody {
        origin: "https://a.test".into(),
        local: None,
        session: StorageArea::of(&[["k", "v"]]),
        indexed: None,
    };
    let body = SeedBody::<String> { replace: true, cookies: vec![], storage: Some(storage.clone()) };
    let back: SeedBody<String> = serde_json::from_str(&serde_json::to_string(&body).unwrap()).unwrap();
    assert!(back.storage == Some(storage));
}

#[test]
fn pulled_body_round_trips_storage_and_omits_it_when_absent() {
    let storage = StorageBody {
        origin: "https://a.test".into(),
        local: None,
        session: StorageArea::of(&[["k", "v"]]),
        indexed: None,
    };
    let json =
        serde_json::to_string(&PulledBody::<String> { cookies: vec!["c".into()], storage: Some(storage.clone()) })
            .unwrap();
    assert!(!json.contains("local"), "local: None is left out: {}", json.len());
    let back: PulledBody<String> = serde_json::from_str(&json).unwrap();
    assert!(back.cookies == ["c"] && back.storage == Some(storage));
    let with_local = StorageBody {
        origin: "https://a.test".into(),
        local: Some(StorageArea::of(&[])),
        session: StorageArea::of(&[]),
        indexed: None,
    };
    let json =
        serde_json::to_string(&PulledBody::<String> { cookies: vec![], storage: Some(with_local.clone()) }).unwrap();
    let back: PulledBody<String> = serde_json::from_str(&json).unwrap();
    assert!(
        back.storage.is_some_and(|s| s.local == Some(StorageArea::of(&[]))),
        "an empty local list is kept, not None"
    );
    let bare: PulledBody<String> = serde_json::from_str(r#"{"cookies":[]}"#).unwrap();
    assert!(bare.cookies.is_empty() && bare.storage.is_none());
    assert!(!serde_json::to_string(&bare).unwrap().contains("storage"));
}

#[test]
fn the_read_runs_three_steps_and_keeps_a_lone_surrogate_escaped() {
    let (mut read, call) = StorageRead::start(false);
    assert_eq!(call.step, 0);
    assert_eq!(call.method, "Page.getFrameTree");
    let call = read.offer(Some(r#"{"frameTree":{"frame":{"id":"F1"}}}"#)).unwrap();
    assert_eq!((call.step, call.method), (1, "Page.createIsolatedWorld"));
    assert!(call.params.contains(r#""frameId":"F1""#) && call.params.contains("manifold-storage"));
    let call = read.offer(Some(r#"{"executionContextId":7}"#)).unwrap();
    assert_eq!((call.step, call.method), (2, "Runtime.evaluate"));
    assert!(call.params.contains(r#""contextId":7"#) && call.params.contains(r#""returnByValue":true"#));
    let value = r#"{\"origin\":\"https://a.test\",\"local\":[[\"k\",\"\\ud800x\"]],\"session\":[]}"#;
    assert!(!read.finished() && read.body().is_none());
    assert!(read.offer(Some(&format!(r#"{{"result":{{"type":"string","value":"{value}"}}}}"#))).is_none());
    assert!(read.finished());
    let body = read.body().unwrap();
    assert_eq!(body.origin, "https://a.test");
    assert!(storage_apply_script(&body).contains(r#"[["k","\ud800x"]]"#));
}

#[test]
fn a_failed_step_null_page_or_exception_reads_nothing() {
    let frame = r#"{"frameTree":{"frame":{"id":"F1"}}}"#;
    let world = r#"{"executionContextId":7}"#;
    let cases: [&[Option<&str>]; 6] = [
        &[None],
        &[Some(frame), None],
        &[Some(frame), Some(r#"{"nope":1}"#)],
        &[Some(frame), Some(world), Some(r#"{"result":{"type":"object","subtype":"null","value":null}}"#)],
        &[Some(frame), Some(world), Some(r#"{"result":{"type":"object"},"exceptionDetails":{"text":"x"}}"#)],
        &[Some(frame), Some(world), Some(r#"{"result":{"type":"string","value":"not json"}}"#)],
    ];
    for (replies, deep) in cases.iter().flat_map(|c| [(*c, false), (*c, true)]) {
        let (mut read, _) = StorageRead::start(deep);
        for reply in replies {
            read.offer(*reply);
        }
        assert!(read.finished() && read.body().is_none(), "{replies:?}");
        let ok =
            r#"{"result":{"type":"string","value":"{\"origin\":\"https://a.test\",\"local\":[],\"session\":[]}"}}"#;
        assert!(read.offer(Some(ok)).is_none() && read.body().is_none(), "a late reply changes nothing");
    }
}

#[test]
fn every_script_is_one_function_expression() {
    let js = STORAGE_READ_JS.trim();
    assert!(js.starts_with('(') || js.starts_with("function") || js.starts_with("async"), "{js}");
    assert!(js.ends_with('}'), "no trailing ; or comment");
    for js in [IDB_READ_JS.trim(), IDB_WRITE_JS.trim()] {
        assert!(js.starts_with('(') || js.starts_with("function") || js.starts_with("async"), "{js}");
        assert!(js.ends_with('}'), "no trailing ; or comment");
    }
}

#[test]
fn the_read_and_write_scripts_name_the_same_view_constructors() {
    let names = |js: &str, from: &str, to: &str| -> Vec<String> {
        let part = &js[js.find(from).unwrap()..];
        let part = &part[..part.find(to).unwrap()];
        let mut found: Vec<String> = part
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| w.ends_with("Array") || *w == "DataView")
            .map(str::to_owned)
            .collect();
        found.sort();
        found.dedup();
        found
    };
    let read = names(IDB_READ_JS, "const views", "];");
    let write = names(IDB_WRITE_JS, "const ctors", "};");
    assert!(read.contains(&"Float16Array".to_owned()) && read.contains(&"DataView".to_owned()));
    assert_eq!(read, write);
    assert!(IDB_WRITE_JS.contains("__proto__: null"), "only the allowlisted names resolve");
}

#[test]
fn apply_script_embeds_values_as_json_literals() {
    let nasty = "a\"b</script>
c";
    let body = |local| StorageBody {
        origin: "https://a.test".into(),
        local,
        session: StorageArea::of(&[["k", nasty]]),
        indexed: None,
    };
    let script = storage_apply_script(&body(None));
    assert!(script.contains(&serde_json::to_string(nasty).unwrap()), "the value enters as a JSON string literal");
    assert!(!script.contains(nasty), "never raw");
    assert!(script.contains(r#"location.origin !== "https://a.test""#) && script.contains("window !== window.top"));
    assert!(script.contains("sessionStorage.setItem"));
    assert!(
        !script.contains("localStorage.setItem") && !script.contains("localStorage.clear"),
        "local: None writes none"
    );
    let with_local = storage_apply_script(&body(Some(StorageArea::of(&[["l", "w"]]))));
    assert!(with_local.contains("localStorage.clear()") && with_local.contains(r#"for (const e of [["l","w"]])"#));
    assert_eq!(
        with_local.matches("try {").count(),
        3,
        "each write in its own try: the clear, and one per area's entry"
    );
}

#[test]
fn a_pull_log_line_names_the_storage_origin_and_size_but_no_value() {
    let storage = StorageBody {
        origin: "https://a.test".into(),
        local: Some(StorageArea::of(&[["k", "secret"]])),
        session: StorageArea::of(&[]),
        indexed: None,
    };
    let line = pull_log_line(3, false, Ok(storage.sized()), std::time::Duration::from_millis(42));
    assert_eq!(line, "jar: reported 3 cookies, storage 32 bytes from https://a.test, pull took 42ms");
    assert!(!line.contains("secret"));
    assert_eq!(
        pull_log_line(0, true, Err(NO_READ), std::time::Duration::from_secs(2)),
        "jar: reported 0 cookies (no cookie callback came; an empty store), no storage (no read was asked), pull took 2s"
    );
}

/// x1: a pull without storage says why, so a read that ran out of time reads apart from one that found nothing.
#[test]
fn a_read_without_a_body_says_where_it_stopped() {
    let (mut read, _) = StorageRead::start(false);
    assert_eq!(read.why_empty(), "no reply to its frame tree call in time");
    read.offer(Some(FRAME));
    read.offer(Some(WORLD));
    assert_eq!(read.why_empty(), "no reply to its storage evaluate call in time");
    read.offer(Some(r#"{"result":{"type":"object","value":null}}"#));
    assert!(read.finished());
    assert_eq!(read.why_empty(), "it ended without a body: a failed call, or a page with no storage origin");
    let (mut failed, _) = StorageRead::start(true);
    failed.offer(None);
    assert_eq!(failed.why_empty(), "it ended without a body: a failed call, or a page with no storage origin");
}

const FRAME: &str = r#"{"frameTree":{"frame":{"id":"F1"}}}"#;
const WORLD: &str = r#"{"executionContextId":7}"#;
const PAGE: &str =
    r#"{"result":{"type":"string","value":"{\"origin\":\"https://a.test\",\"local\":[],\"session\":[]}"}}"#;

/// A deep read after its web storage answered, and the call it sent next.
fn deep_at_step_three() -> (StorageRead, ReadCall) {
    let (mut read, _) = StorageRead::start(true);
    read.offer(Some(FRAME));
    read.offer(Some(WORLD));
    let call = read.offer(Some(PAGE)).expect("a deep read sends its IndexedDB call");
    (read, call)
}

fn idb_reply(value: &str) -> String {
    serde_json::json!({"result": {"type": "string", "value": value}}).to_string()
}

#[test]
fn a_deep_read_carries_indexed_and_its_left_list() {
    let (mut read, call) = deep_at_step_three();
    assert_eq!((call.step, call.method), (3, "Runtime.evaluate"));
    assert!(call.params.contains(r#""contextId":7"#) && call.params.contains(r#""awaitPromise":true"#));
    assert!(call.params.contains(r#""returnByValue":true"#) && call.params.contains("(1048576, 1200, 300)"));
    assert!(!read.finished());
    let dump = r#"{"dbs":[{"name":"\ud800d","version":3,"stores":[]}],"left":["cache","keys"]}"#;
    assert!(read.offer(Some(&idb_reply(dump))).is_none() && read.finished());
    let body = read.body().unwrap();
    let indexed = body.indexed.as_ref().unwrap();
    assert!(indexed.left == ["cache", "keys"] && !indexed.unread);
    assert!(body.payload_bytes() > body.origin.len() + dump.len() / 2, "the dbs text is counted");
    assert!(storage_apply_script(&body).contains(r#"\\ud800d"#), "a lone surrogate in a name stays escaped");
    assert_eq!(
        body.left_toast("WebView2", true).as_deref(),
        Some("Offline data for a.test stayed on WebView2: cache, keys")
    );
    for unread in [r#"{"dbs":[],"left":[],"unread":true}"#, "null"] {
        let (mut read, _) = deep_at_step_three();
        read.offer(Some(&idb_reply(unread)));
        let text = read.body().unwrap().left_toast("CEF", true);
        assert_eq!(
            text.as_deref(),
            Some("Offline data for a.test could not be read before the switch and stayed on CEF"),
            "{unread}"
        );
    }
    let shallow = StorageBody { indexed: None, ..body };
    assert!(shallow.left_toast("CEF", true).is_none() && shallow.left_toast("CEF", false).is_none());
    let nothing = r#"{"dbs":[],"left":[]}"#;
    let (mut read, _) = deep_at_step_three();
    read.offer(Some(&idb_reply(nothing)));
    assert!(read.body().unwrap().left_toast("CEF", true).is_none(), "everything carried: no toast");
    assert!(read.body().unwrap().left_toast("CEF", false).is_none(), "nothing to leave: no toast");
}

/// A landing that does not write the carried databases (a shared folder, an engine without jars) leaves them on the
/// old engine too: the toast names them before the ones the read left. A name no Rust string holds shows as escaped.
#[test]
fn an_unwritten_landing_names_the_carried_databases_too() {
    let (mut read, _) = deep_at_step_three();
    let dump = r#"{"dbs":[{"name":"\ud800d","version":3,"stores":[]},{"name":"auth","version":1,"stores":[]}],
        "left":["cache"]}"#;
    read.offer(Some(&idb_reply(dump)));
    let body = read.body().unwrap();
    assert_eq!(body.left_toast("WebView2", true).as_deref(), Some("Offline data for a.test stayed on WebView2: cache"));
    assert_eq!(
        body.left_toast("WebView2", false).as_deref(),
        Some(r"Offline data for a.test stayed on WebView2: \ud800d, auth, cache")
    );
}

/// The names in a left-behind toast are page data shown in the app's chrome: each is cut to 40 characters and at most
/// three are named, so a page cannot fill the toast with text of its choosing.
#[test]
fn a_left_toast_cuts_long_names_and_counts_the_rest() {
    let (mut read, _) = deep_at_step_three();
    let long = "x".repeat(100);
    let dump = serde_json::json!({"dbs": [], "left": [long, "b", "c", "d", "e"]}).to_string();
    read.offer(Some(&idb_reply(&dump)));
    let cut = format!("{}…", "x".repeat(40));
    assert_eq!(
        read.body().unwrap().left_toast("CEF", true),
        Some(format!("Offline data for a.test stayed on CEF: {cut}, b, c and 2 more"))
    );
}

/// A name's control characters show as spaces, so a page cannot break the toast's line or hide text after a carriage
/// return.
#[test]
fn a_left_toast_shows_control_characters_as_spaces() {
    let (mut read, _) = deep_at_step_three();
    let dump = serde_json::json!({"dbs": [], "left": ["a\nb\r\tc\u{7}"]}).to_string();
    read.offer(Some(&idb_reply(&dump)));
    assert_eq!(
        read.body().unwrap().left_toast("CEF", true).as_deref(),
        Some("Offline data for a.test stayed on CEF: a b  c ")
    );
}

#[test]
fn a_deep_read_past_its_deadline_still_gives_web_storage() {
    let (read, _) = deep_at_step_three();
    assert!(!read.finished(), "step 3 is outstanding");
    let body = read.body().unwrap();
    assert!(body.local.is_some() && body.indexed.as_ref().is_some_and(|i| i.unread && i.left.is_empty()));
    let null = r#"{"result":{"type":"object","subtype":"null","value":null}}"#;
    for reply in
        [None, Some(null), Some(r#"{"result":{"type":"object"},"exceptionDetails":{"text":"x"}}"#), Some("not json")]
    {
        let (mut read, _) = deep_at_step_three();
        assert!(read.offer(reply).is_none() && read.finished());
        assert!(read.body().unwrap().indexed.is_some_and(|i| i.unread), "{reply:?}");
    }
    let (mut shallow, _) = StorageRead::start(false);
    shallow.offer(Some(FRAME));
    shallow.offer(Some(WORLD));
    assert!(shallow.offer(Some(PAGE)).is_none() && shallow.finished());
    assert!(shallow.body().unwrap().indexed.is_none(), "None means only not asked");
}

#[test]
fn indexed_is_absent_when_none_and_counted_when_some() {
    let body = |indexed| StorageBody {
        origin: "https://a.test".into(),
        local: Some(StorageArea::of(&[])),
        session: StorageArea::of(&[]),
        indexed,
    };
    let bare = body(None);
    assert!(!serde_json::to_string(&bare).unwrap().contains("indexed"));
    let dbs: StorageArea = serde_json::from_str(r#"[{"name":"d","version":1,"stores":[]}]"#).unwrap();
    let dump = IdbDump { dbs, left: vec!["x".into()], unread: false };
    let some = body(Some(dump));
    let json = serde_json::to_string(&some).unwrap();
    assert!(json.contains("indexed") && !json.contains("unread"), "{json}");
    assert!(serde_json::from_str::<StorageBody>(&json).unwrap() == some);
    assert_eq!(some.payload_bytes(), bare.payload_bytes() + r#"[{"name":"d","version":1,"stores":[]}]"#.len());
    let mut kept = some;
    kept.drop_kept();
    assert!(kept.local.is_none() && kept.indexed.is_none());
}

#[test]
fn the_apply_script_writes_each_carried_database_after_the_web_storage() {
    let dbs: StorageArea = serde_json::from_str(r#"[{"name":"__proto__","version":2,"stores":[]}]"#).unwrap();
    let body = StorageBody {
        origin: "https://a.test".into(),
        local: None,
        session: StorageArea::of(&[["k", "v"]]),
        indexed: Some(IdbDump { dbs, left: vec![], unread: false }),
    };
    let script = storage_apply_script(&body);
    let (session, idb) = (script.find("sessionStorage.setItem").unwrap(), script.find("indexedDB").unwrap());
    assert!(session < idb, "after the sessionStorage writes");
    assert!(script.contains(r#"JSON.parse("[{\"name\":\"__proto__\",\"version\":2,\"stores\":[]}]")"#), "{script}");
    assert_eq!(script.matches("JSON.parse(").count(), 1);
    assert!(!storage_apply_script(&StorageBody { indexed: None, ..body }).contains("indexedDB"));
}

/// Names decode their JSON escapes (the decoded newline then shows as a space); an entry without a name is skipped, not
/// taken as a sign the dump is unreadable.
#[test]
fn carried_names_decode_escapes_and_skip_an_unnamed_entry() {
    let dbs: StorageArea =
        serde_json::from_str(r#"[{"name":"a\"b"},{"version":1},{"name":"c\nd"},{"name":"\ud800\""}]"#).unwrap();
    let body = StorageBody {
        origin: "https://a.test".into(),
        local: None,
        session: StorageArea::of(&[]),
        indexed: Some(IdbDump { dbs, left: vec![], unread: false }),
    };
    assert_eq!(
        body.left_toast("CEF", false).as_deref(),
        Some(concat!("Offline data for a.test stayed on CEF: a\"b, c d, ", r#"\ud800\""#))
    );
}
