use super::*;
use crate::messages::{PulledBody, SeedBody};

#[test]
fn seed_body_storage_is_optional() {
    let old: SeedBody<String> = serde_json::from_str(r#"{"replace":false,"cookies":[]}"#).unwrap();
    assert!(old.storage.is_none(), "a body without storage parses");
    let body = SeedBody::<String> { replace: false, cookies: vec![], storage: None };
    assert!(!serde_json::to_string(&body).unwrap().contains("storage"), "absent storage is not written");
    let storage = StorageBody { origin: "https://a.test".into(), local: None, session: StorageArea::of(&[["k", "v"]]) };
    let body = SeedBody::<String> { replace: true, cookies: vec![], storage: Some(storage.clone()) };
    let back: SeedBody<String> = serde_json::from_str(&serde_json::to_string(&body).unwrap()).unwrap();
    assert!(back.storage == Some(storage));
}

#[test]
fn pulled_body_round_trips_storage_and_omits_it_when_absent() {
    let storage = StorageBody { origin: "https://a.test".into(), local: None, session: StorageArea::of(&[["k", "v"]]) };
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
    let (mut read, call) = StorageRead::start();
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
    for replies in cases {
        let (mut read, _) = StorageRead::start();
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
}

#[test]
fn apply_script_embeds_values_as_json_literals() {
    let nasty = "a\"b</script>
c";
    let body =
        |local| StorageBody { origin: "https://a.test".into(), local, session: StorageArea::of(&[["k", nasty]]) };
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
    };
    let line = pull_log_line(3, Some(storage.sized()), std::time::Duration::from_millis(42));
    assert_eq!(line, "jar: reported 3 cookies, storage 32 bytes from https://a.test, pull took 42ms");
    assert!(!line.contains("secret"));
    assert_eq!(
        pull_log_line(0, None, std::time::Duration::from_millis(5)),
        "jar: reported 0 cookies, no storage, pull took 5ms"
    );
}
