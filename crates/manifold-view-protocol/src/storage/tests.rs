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
fn storage_read_origin_matches_location_origin() {
    let origin = |url: &str| StorageRead::for_url(url).map(|r| r.origin().to_owned());
    assert_eq!(origin("https://discord.com/login?x").as_deref(), Some("https://discord.com"));
    assert_eq!(origin("http://jar.localhost:8123/ss").as_deref(), Some("http://jar.localhost:8123"));
    assert_eq!(origin("https://Example.com:443/").as_deref(), Some("https://example.com"), "default port dropped");
    assert_eq!(origin("HTTP://a.example:80").as_deref(), Some("http://a.example"));
    assert_eq!(origin("http://[::1]:8123/").as_deref(), Some("http://[::1]:8123"));
    assert_eq!(origin("https://u:p@a.example/?q=@x://y").as_deref(), Some("https://a.example"));
    for url in ["about:blank", "data:text/html,x", "file:///C:/x", "blob:https://a.example/1", "manifold://start", ""] {
        assert!(origin(url).is_none(), "{url} has no storage origin");
    }
}

/// A value holding a lone UTF-16 surrogate (lz-string's `compress` output can) arrives as a `\ud800` escape, which
/// no Rust `String` holds: the read keeps it, and the apply script writes it back as the same escape.
#[test]
fn storage_read_carries_a_lone_surrogate_unchanged() {
    let mut read = StorageRead::for_url("https://a.test/").unwrap();
    read.offer(true, Some(r#"{"entries":[["k","v"],["z","\ud800x"]]}"#));
    read.offer(false, Some(r#"{"entries":[]}"#));
    let body = read.done().flatten().expect("the read is not lost");
    let back: PulledBody<String> = serde_json::from_str(
        &serde_json::to_string(&PulledBody::<String> { cookies: vec![], storage: Some(body) }).unwrap(),
    )
    .unwrap();
    let script = storage_apply_script(&back.storage.unwrap());
    assert!(script.contains(r#"[["k","v"],["z","\ud800x"]]"#), "the entries ride the wire and the script as read");
}

#[test]
fn storage_read_refuses_entries_that_are_no_list() {
    let mut read = StorageRead::for_url("https://a.test/").unwrap();
    read.offer(true, Some(r#"{"entries":{"k":"v"}}"#));
    read.offer(false, Some(r#"{"entries":[]}"#));
    assert!(read.done() == Some(None));
}

#[test]
fn storage_read_joins_two_halves() {
    let local = r#"{"entries":[["k","v"],["a","b"]]}"#;
    let session = r#"{"entries":[["s","1"]]}"#;
    let want = StorageBody {
        origin: "https://a.test".into(),
        local: Some(StorageArea::of(&[["k", "v"], ["a", "b"]])),
        session: StorageArea::of(&[["s", "1"]]),
    };
    let mut read = StorageRead::for_url("https://a.test/x").unwrap();
    assert!(read.done().is_none(), "nothing in yet");
    read.offer(true, Some(local));
    assert!(read.done().is_none(), "one half alone");
    read.offer(false, Some(session));
    assert!(read.done() == Some(Some(want.clone())), "both halves in");
    let mut back = StorageRead::for_url("https://a.test/x").unwrap();
    back.offer(false, Some(session));
    back.offer(true, Some(local));
    assert!(back.done() == Some(Some(want)), "order does not matter");
    for failed in [None, Some(""), Some(r#"{"code":-32000,"message":"Frame not found for the given storage id"}"#)] {
        let mut one = StorageRead::for_url("https://a.test/").unwrap();
        one.offer(true, failed);
        assert!(one.done() == Some(None), "a failed half fails the read at once: {failed:?}");
        one.offer(false, Some(session));
        assert!(one.done() == Some(None), "whatever the other half did");
    }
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
fn storage_read_params_name_origin_and_area() {
    let read = StorageRead::for_url("https://a.test/x").unwrap();
    let v: serde_json::Value = serde_json::from_str(&read.params(true)).unwrap();
    assert_eq!(v, serde_json::json!({"storageId": {"securityOrigin": "https://a.test", "isLocalStorage": true}}));
    let v: serde_json::Value = serde_json::from_str(&read.params(false)).unwrap();
    assert_eq!(v["storageId"]["isLocalStorage"], false);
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
