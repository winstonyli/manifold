use super::*;
use crate::channel::MessageChannel;
use crate::passkey::{PasskeyOp, Uv};
use std::io::Cursor;

/// Sends `msg` through the real postcard framing and reads it back.
fn round_trip<T: Serialize + serde::de::DeserializeOwned>(msg: &T) -> T {
    let mut out = MessageChannel::new(Cursor::new(Vec::new()));
    out.send(msg).unwrap();
    MessageChannel::new(Cursor::new(out.into_inner().into_inner())).recv().unwrap()
}

#[cfg(test)]
mod mouse_button_tests {
    use super::*;

    #[test]
    fn each_button_has_its_dom_buttons_bit() {
        assert_eq!(MouseButton::Left.bit(), buttons::LEFT);
        assert_eq!(MouseButton::Right.bit(), buttons::RIGHT);
        assert_eq!(MouseButton::Middle.bit(), buttons::MIDDLE);
        assert_eq!((buttons::LEFT, buttons::RIGHT, buttons::MIDDLE), (1, 2, 4), "MouseEvent.buttons order");
    }
}

#[cfg(test)]
mod key_code_tests {
    use super::*;

    #[test]
    fn text_keys_type_one_character() {
        let text: Vec<KeyCode> = KeyCode::ALL.iter().copied().filter(|k| k.produces_text()).collect();
        assert_eq!(text.len(), 26 + 10 + 1 + 5, "{text:?}");
        assert!(KeyCode::KeyQ.produces_text() && KeyCode::Digit7.produces_text() && KeyCode::Space.produces_text());
        assert!([KeyCode::Equal, KeyCode::Minus, KeyCode::NumpadAdd, KeyCode::NumpadSubtract, KeyCode::Numpad0]
            .iter()
            .all(|k| k.produces_text()));
        assert!(!KeyCode::F1.produces_text() && !KeyCode::F12.produces_text());
        assert!(
            !KeyCode::Enter.produces_text() && !KeyCode::ShiftLeft.produces_text() && !KeyCode::Tab.produces_text()
        );
    }

    #[test]
    fn dom_code_is_the_variant_name_and_vk_codes_are_distinct_per_key() {
        for &key in KeyCode::ALL {
            assert_eq!(key.dom_code(), format!("{key:?}"));
        }
        let mut vks: Vec<u32> = KeyCode::ALL.iter().map(|k| k.windows_vk()).collect();
        vks.sort();
        vks.dedup();
        assert_eq!(vks.len(), KeyCode::ALL.len());
    }

    #[test]
    fn spot_checks_against_the_old_per_view_tables() {
        assert_eq!(KeyCode::KeyA.windows_vk(), 0x41);
        assert_eq!(KeyCode::Digit9.windows_vk(), 0x39);
        assert_eq!(KeyCode::PageUp.windows_vk(), 0x21);
        assert_eq!(KeyCode::AltRight.windows_vk(), 0xA5);
        assert_eq!(KeyCode::AltRight.windows_vk_generic(), 0x12);
        assert_eq!(KeyCode::ShiftLeft.dom_key(), "Shift");
        assert_eq!(KeyCode::Space.dom_key(), " ");
        assert_eq!(KeyCode::KeyQ.dom_key(), "q");
    }

    #[allow(
        dead_code,
        reason = "the macro also emits `ALL`, `dom_code` and `windows_vk`, which this one-key table never calls"
    )]
    mod attrs_pass_through {
        // A doc comment on a variant must compile: `key_codes!` forwards attributes.
        use serde::{Deserialize, Serialize};
        key_codes! {
            /// A documented key.
            KeyA 0x41 "a";
        }

        #[test]
        fn a_documented_variant_compiles() {
            assert_eq!(KeyCode::KeyA.dom_key(), "a");
        }
    }
}

#[cfg(test)]
mod cookie_message_tests {
    use super::*;

    #[test]
    fn the_cookie_messages_round_trip() {
        assert!(matches!(round_trip(&HostToView::Pull { last: true }), HostToView::Pull { last: true }));
        assert!(matches!(round_trip(&HostToView::Seed("{}".into())), HostToView::Seed(s) if s == "{}"));
        assert!(matches!(
            round_trip(&ViewToHost::Pulled { last: false, json: "[]".into() }),
            ViewToHost::Pulled { last: false, json } if json == "[]"
        ));
    }

    #[test]
    fn seed_body_round_trips_and_ignores_unknown_fields() {
        let body = SeedBody { replace: true, cookies: vec!["c".to_owned()], storage: None };
        let back: SeedBody<String> = serde_json::from_str(&serde_json::to_string(&body).unwrap()).unwrap();
        assert!(back.replace && back.cookies == ["c"]);
        let later: SeedBody<String> = serde_json::from_str(r#"{"replace":false,"cookies":[],"future":{}}"#).unwrap();
        assert!(!later.replace && later.cookies.is_empty());
    }

    #[test]
    fn seed_body_storage_is_optional() {
        let old: SeedBody<String> = serde_json::from_str(r#"{"replace":false,"cookies":[]}"#).unwrap();
        assert!(old.storage.is_none(), "a body without storage parses");
        let body = SeedBody::<String> { replace: false, cookies: vec![], storage: None };
        assert!(!serde_json::to_string(&body).unwrap().contains("storage"), "absent storage is not written");
        let storage =
            StorageBody { origin: "https://a.test".into(), local: None, session: StorageArea::of(&[["k", "v"]]) };
        let body = SeedBody::<String> { replace: true, cookies: vec![], storage: Some(storage.clone()) };
        let back: SeedBody<String> = serde_json::from_str(&serde_json::to_string(&body).unwrap()).unwrap();
        assert!(back.storage == Some(storage));
    }

    #[test]
    fn pulled_body_round_trips_storage_and_omits_it_when_absent() {
        let storage =
            StorageBody { origin: "https://a.test".into(), local: None, session: StorageArea::of(&[["k", "v"]]) };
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
        let json = serde_json::to_string(&PulledBody::<String> { cookies: vec![], storage: Some(with_local.clone()) })
            .unwrap();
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
        for url in
            ["about:blank", "data:text/html,x", "file:///C:/x", "blob:https://a.example/1", "manifold://start", ""]
        {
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
        for failed in [None, Some(""), Some(r#"{"code":-32000,"message":"Frame not found for the given storage id"}"#)]
        {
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
    fn open_browser_round_trips() {
        assert!(matches!(
            round_trip(&HostToView::OpenBrowser { socket_id: "s1".into(), initial_url: "https://a.test".into() }),
            HostToView::OpenBrowser { socket_id, initial_url } if socket_id == "s1" && initial_url == "https://a.test"
        ));
    }

    #[test]
    fn seeded_round_trips() {
        assert!(matches!(round_trip(&ViewToHost::Seeded), ViewToHost::Seeded));
    }

    #[test]
    fn every_cursor_round_trips() {
        for cursor in PageCursor::ALL {
            assert!(
                matches!(round_trip(&ViewToHost::Cursor { cursor }), ViewToHost::Cursor { cursor: c } if c == cursor)
            );
        }
    }
}

#[cfg(test)]
mod page_kind_tests {
    use super::*;

    #[test]
    fn page_kind_reply_splits_on_the_scripts_prefixes() {
        assert_eq!(PageKindReply::parse("json\n{\"a\":1}"), Some(PageKindReply::Json("{\"a\":1}".into())));
        assert_eq!(PageKindReply::parse("type\nimage/png"), Some(PageKindReply::Other("image/png".into())));
        assert_eq!(PageKindReply::parse("text/html"), None);
        assert_eq!(PageKindReply::parse(""), None);
    }
}

#[cfg(test)]
mod page_state_tests {
    use super::*;

    #[test]
    fn page_state_parses_the_scripts_three_numbers() {
        assert_eq!(
            PageState::parse("12.5 340 1"),
            Some(PageState { scroll_x: 12.5, scroll_y: 340.0, dirty_form: true, leave_guard: None })
        );
        assert_eq!(
            PageState::parse("0 0 0"),
            Some(PageState { scroll_x: 0.0, scroll_y: 0.0, dirty_form: false, leave_guard: None })
        );
    }

    #[test]
    fn a_fourth_token_reports_the_guard() {
        let guard = |text| PageState::parse(text).map(|s| s.leave_guard);
        assert_eq!(guard("1 2 0 1"), Some(Some(true)));
        assert_eq!(guard("1 2 0 0"), Some(Some(false)));
        assert_eq!(guard("1 2 0 -"), Some(None));
    }

    #[test]
    fn the_guard_script_dispatches_only_when_asked() {
        let off = page_state_script(false);
        assert!(!off.contains("beforeunload"), "{off}");
        assert!(off.contains("' -'"), "{off}");
        let on = page_state_script(true);
        for part in [
            "userActivation.hasBeenActive",
            "createEvent('BeforeUnloadEvent')",
            "initEvent('beforeunload', false, true)",
            "defaultPrevented",
            "returnValue",
            "try",
        ] {
            assert!(on.contains(part), "{part}: {on}");
        }
    }

    #[test]
    fn page_state_rejects_anything_else() {
        for bad in ["", "1 2", "a b c", "1 2 3 4", "1 2 2", "NaN 0 0", "inf 0 0", "1 2 0 2", "1 2 0 1 1"] {
            assert_eq!(PageState::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn restore_scroll_script_embeds_only_finite_numbers() {
        let s = restore_scroll_script(1.5, 2400.0);
        assert!(s.contains("1.5") && s.contains("2400"), "{s}");
        // A non-finite value must not reach the page as JS source.
        assert_eq!(restore_scroll_script(f64::NAN, 5.0), restore_scroll_script(0.0, 5.0));
        assert_eq!(restore_scroll_script(1.0, f64::INFINITY), restore_scroll_script(1.0, 0.0));
    }
}

#[cfg(test)]
mod ask_tests {
    use super::*;

    fn select() -> Ask {
        Ask::Select {
            rect: Rect { x: 1.0, y: 2.0, w: 30.0, h: 4.5 },
            items: vec![
                SelectItem { label: "Group".into(), group: true, enabled: true },
                SelectItem { label: "a".into(), group: false, enabled: true },
                SelectItem { label: "b".into(), group: false, enabled: false },
                SelectItem { label: "c".into(), group: false, enabled: true },
            ],
            selected: Some(2),
        }
    }

    fn dialog(kind: DialogKind) -> Ask {
        Ask::Dialog { message: "hi".into(), kind, origin: Some("https://a.test:8080".into()) }
    }

    fn all_dialogs() -> Vec<Ask> {
        vec![
            dialog(DialogKind::Alert),
            dialog(DialogKind::Confirm),
            dialog(DialogKind::Prompt { default: "d".into() }),
            dialog(DialogKind::Leave),
            Ask::Dialog { message: "hi".into(), kind: DialogKind::Alert, origin: None },
        ]
    }

    #[test]
    fn every_ask_and_answer_round_trips() {
        for ask in all_dialogs().into_iter().chain([select()]) {
            match round_trip(&ViewToHost::Ask { id: 7, ask: ask.clone() }) {
                ViewToHost::Ask { id: 7, ask: back } => assert_eq!(back, ask),
                other => panic!("{other:?}"),
            }
        }
        assert!(matches!(round_trip(&ViewToHost::AskWithdrawn { id: 9 }), ViewToHost::AskWithdrawn { id: 9 }));
        for answer in [Answer::Ok, Answer::Cancel, Answer::Text("t".into()), Answer::Pick(3)] {
            match round_trip(&HostToView::Answer { id: 5, answer: answer.clone() }) {
                HostToView::Answer { id: 5, answer: back } => assert_eq!(back, answer),
                other => panic!("{other:?}"),
            }
        }
    }

    fn passkey(op: PasskeyOp) -> Ask {
        Ask::Passkey(PasskeyAsk {
            origin: "https://a.test".into(),
            rp: "a.test".into(),
            challenge: "AQID".into(),
            uv: Uv::Preferred,
            op,
        })
    }

    #[test]
    fn passkey_asks_admit_their_answers() {
        let create = PasskeyOp::Create { user_id: "AQ".into(), name: "n".into(), exclude: vec![], cred_props: false };
        for ask in [passkey(create), passkey(PasskeyOp::Get { allow: vec!["Ag".into()] })] {
            assert!(ask.admits(&Answer::Passkey("{}".into())));
            assert!(ask.admits(&Answer::Cancel));
            for other in [Answer::Ok, Answer::Text("t".into()), Answer::Pick(0)] {
                assert!(!ask.admits(&other), "{other:?}");
            }
            assert_eq!(ask.default_answer(), Answer::Cancel);
            match round_trip(&ViewToHost::Ask { id: 2, ask: ask.clone() }) {
                ViewToHost::Ask { id: 2, ask: back } => assert_eq!(back, ask),
                other => panic!("{other:?}"),
            }
        }
        // No other ask takes a passkey reply.
        assert!(!dialog(DialogKind::Prompt { default: String::new() }).admits(&Answer::Passkey("{}".into())));
        assert!(!select().admits(&Answer::Passkey("{}".into())));
        match round_trip(&HostToView::Answer { id: 5, answer: Answer::Passkey("{\"credential\":{}}".into()) }) {
            HostToView::Answer { id: 5, answer: Answer::Passkey(json) } => assert_eq!(json, "{\"credential\":{}}"),
            other => panic!("{other:?}"),
        }
        let signal = PasskeySignal::Accepted { rp: "a.test".into(), user_id: "AQ".into(), ids: vec!["Ag".into()] };
        match round_trip(&ViewToHost::PasskeySignal(signal.clone())) {
            ViewToHost::PasskeySignal(back) => assert_eq!(back, signal),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_ask_admits_only_its_own_answers() {
        let text = || Answer::Text("t".into());
        let admitted = |ask: &Ask| -> Vec<bool> {
            [Answer::Ok, Answer::Cancel, text(), Answer::Pick(1)].iter().map(|a| ask.admits(a)).collect()
        };
        assert_eq!(admitted(&dialog(DialogKind::Alert)), [true, false, false, false]);
        assert_eq!(admitted(&dialog(DialogKind::Confirm)), [true, true, false, false]);
        assert_eq!(admitted(&dialog(DialogKind::Prompt { default: String::new() })), [false, true, true, false]);
        assert_eq!(admitted(&dialog(DialogKind::Leave)), [true, true, false, false]);
        // Select: Pick of an enabled non-group item in range, and Cancel.
        let list = select();
        assert!(list.admits(&Answer::Cancel));
        assert!(!list.admits(&Answer::Ok) && !list.admits(&text()));
        assert!(!list.admits(&Answer::Pick(0)), "a group header");
        assert!(list.admits(&Answer::Pick(1)));
        assert!(!list.admits(&Answer::Pick(2)), "a disabled item");
        assert!(list.admits(&Answer::Pick(3)));
        assert!(!list.admits(&Answer::Pick(4)), "out of range");

        assert_eq!(dialog(DialogKind::Alert).default_answer(), Answer::Ok);
        for ask in [
            dialog(DialogKind::Confirm),
            dialog(DialogKind::Prompt { default: String::new() }),
            dialog(DialogKind::Leave),
            select(),
        ] {
            assert_eq!(ask.default_answer(), Answer::Cancel);
        }
    }
}

/// Fails when the wire shape of `HostToView` or `ViewToHost` changes without `PROTOCOL_VERSION` changing.
/// The fingerprint is FNV-1a over the frames `MessageChannel::send` writes for one representative value per variant,
/// including every `InputEvent`, `MouseButton`, `KeyCode` and `FailureKind`.
#[cfg(test)]
mod wire_shape_tests {
    use super::*;
    use crate::PROTOCOL_VERSION;

    /// The `PROTOCOL_VERSION` that `RECORDED_FINGERPRINT` was recorded for.
    const RECORDED_FOR_VERSION: u32 = 19;
    /// The fingerprint of the wire shape at `RECORDED_FOR_VERSION`.
    const RECORDED_FINGERPRINT: u64 = 0x20cb_438f_818c_b1cb;
    const HOST_TO_VIEW_VARIANTS: usize = 25;
    const VIEW_TO_HOST_VARIANTS: usize = 24;
    const INPUT_EVENT_VARIANTS: usize = 9;
    const MOUSE_BUTTON_VARIANTS: usize = 3;
    const FAILURE_KIND_VARIANTS: usize = 7;

    /// The index of each variant's representative in `host_samples`. Exhaustive on purpose: a new variant does not
    /// compile until it has an index here, and then `host_samples` needs a value at that index.
    fn host_slot(m: &HostToView) -> usize {
        match m {
            HostToView::Navigate { .. } => 0,
            HostToView::GoBack => 1,
            HostToView::GoForward => 2,
            HostToView::Reload => 3,
            HostToView::Resize { .. } => 4,
            HostToView::Input(_) => 5,
            HostToView::SetZoom { .. } => 6,
            HostToView::SetVisible(_) => 7,
            HostToView::GetState => 8,
            HostToView::QueryPageState { .. } => 9,
            HostToView::Seed(_) => 10,
            HostToView::Pull { .. } => 11,
            HostToView::RestoreScroll { .. } => 12,
            HostToView::FindStart { .. } => 13,
            HostToView::FindNext => 14,
            HostToView::FindPrevious => 15,
            HostToView::FindStop => 16,
            HostToView::OpenDevTools => 17,
            HostToView::SetMuted { .. } => 18,
            HostToView::Shutdown => 19,
            HostToView::SetSettings(_) => 20,
            HostToView::QueryPageText => 21,
            HostToView::Answer { .. } => 22,
            HostToView::ForegroundToApp => 23,
            HostToView::OpenBrowser { .. } => 24,
        }
    }

    /// As `host_slot`, for `ViewToHost`.
    fn view_slot(m: &ViewToHost) -> usize {
        match m {
            ViewToHost::FrameReady { .. } => 0,
            ViewToHost::NavigationStateChanged { .. } => 1,
            ViewToHost::StateSnapshot => 2,
            ViewToHost::PageState(_) => 3,
            ViewToHost::Pulled { .. } => 4,
            ViewToHost::Crashed { .. } => 5,
            ViewToHost::OpenTabRequested { .. } => 6,
            ViewToHost::FindResult { .. } => 7,
            ViewToHost::AudioPlayingChanged { .. } => 8,
            ViewToHost::ContextMenuLink { .. } => 9,
            ViewToHost::DownloadStarted { .. } => 10,
            ViewToHost::DownloadProgress { .. } => 11,
            ViewToHost::DownloadCompleted { .. } => 12,
            ViewToHost::DownloadFailed { .. } => 13,
            ViewToHost::JsonBody { .. } => 14,
            ViewToHost::RedirectableContent { .. } => 15,
            ViewToHost::PageText { .. } => 16,
            ViewToHost::Cursor { .. } => 17,
            ViewToHost::Ask { .. } => 18,
            ViewToHost::AskWithdrawn { .. } => 19,
            ViewToHost::Window { .. } => 20,
            ViewToHost::AppKey { .. } => 21,
            ViewToHost::Seeded => 22,
            ViewToHost::PasskeySignal(_) => 23,
        }
    }

    /// As `host_slot`, for `InputEvent`, which `HostToView::Input` carries.
    fn input_slot(e: &InputEvent) -> usize {
        match e {
            InputEvent::MouseMove { .. } => 0,
            InputEvent::MouseDown { .. } => 1,
            InputEvent::MouseUp { .. } => 2,
            InputEvent::Scroll { .. } => 3,
            InputEvent::KeyDown { .. } => 4,
            InputEvent::KeyUp { .. } => 5,
            InputEvent::Char { .. } => 6,
            InputEvent::PointerCancel { .. } => 7,
            InputEvent::ReenterMove { .. } => 8,
        }
    }

    /// As `host_slot`, for `MouseButton`.
    fn button_slot(b: &MouseButton) -> usize {
        match b {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            MouseButton::Middle => 2,
        }
    }

    /// As `host_slot`, for `FailureKind`, which `ViewToHost::DownloadFailed` carries.
    fn failure_kind_slot(k: &FailureKind) -> usize {
        match k {
            FailureKind::FolderUnreachable => 0,
            FailureKind::FolderUnusable => 1,
            FailureKind::DiskFull => 2,
            FailureKind::Blocked => 3,
            FailureKind::Network => 4,
            FailureKind::Server => 5,
            FailureKind::Other => 6,
        }
    }

    fn input_samples() -> Vec<InputEvent> {
        let key = KeyCode::KeyA;
        vec![
            InputEvent::MouseMove { x: 1.0, y: 2.0, buttons: crate::buttons::RIGHT, modifiers: modifiers::ALT },
            InputEvent::MouseDown {
                x: 1.0,
                y: 2.0,
                button: MouseButton::Left,
                modifiers: modifiers::SHIFT,
                click_count: 2,
            },
            InputEvent::MouseUp {
                x: 1.0,
                y: 2.0,
                button: MouseButton::Right,
                modifiers: modifiers::CONTROL,
                click_count: 3,
            },
            InputEvent::Scroll {
                x: 1.0,
                y: 2.0,
                delta: ScrollDelta::Lines { x: 3.0, y: 4.0 },
                modifiers: modifiers::SUPER,
            },
            InputEvent::KeyDown { key, modifiers: modifiers::SHIFT },
            InputEvent::KeyUp { key, modifiers: modifiers::CONTROL },
            InputEvent::Char { codepoint: 0x1F600 },
            InputEvent::PointerCancel { buttons: crate::buttons::LEFT },
            InputEvent::ReenterMove { x: 3.0, y: 4.0, modifiers: modifiers::SHIFT },
        ]
    }

    fn host_samples() -> Vec<HostToView> {
        vec![
            HostToView::Navigate { url: "https://example.com".into(), referrer: Some("https://a.test".into()) },
            HostToView::GoBack,
            HostToView::GoForward,
            HostToView::Reload,
            HostToView::Resize { width: 800, height: 600, dpi_scale: 1.25 },
            HostToView::Input(input_samples().remove(1)),
            HostToView::SetZoom { factor: 1.5 },
            HostToView::SetVisible(true),
            HostToView::GetState,
            HostToView::QueryPageState { leave_guard: true },
            HostToView::Seed(r#"{"replace":true,"cookies":[]}"#.into()),
            HostToView::Pull { last: true },
            HostToView::RestoreScroll { x: 3.0, y: 4.0 },
            HostToView::FindStart { text: "needle".into(), match_case: true },
            HostToView::FindNext,
            HostToView::FindPrevious,
            HostToView::FindStop,
            HostToView::OpenDevTools,
            HostToView::SetMuted { muted: true },
            HostToView::Shutdown,
            HostToView::SetSettings(HostSettings {
                dark: true,
                download_dir: Some("C:\\Users\\Zoë Q\\Downloads".into()),
            }),
            HostToView::QueryPageText,
            HostToView::Answer { id: 3, answer: Answer::Text("typed".into()) },
            HostToView::ForegroundToApp,
            HostToView::OpenBrowser { socket_id: "s1".into(), initial_url: "https://example.com".into() },
        ]
    }

    fn view_samples() -> Vec<ViewToHost> {
        vec![
            ViewToHost::FrameReady {
                generation: 7,
                width: 800,
                height: 600,
                damage: Some((0, 0, 10, 10)),
                pixels: None,
            },
            ViewToHost::NavigationStateChanged {
                url: "https://example.com".into(),
                title: "Example".into(),
                can_go_back: true,
                can_go_forward: false,
                loading: true,
                user_started: Some(true),
            },
            ViewToHost::StateSnapshot,
            ViewToHost::PageState(PageState {
                scroll_x: 1.0,
                scroll_y: 2.0,
                dirty_form: true,
                leave_guard: Some(true),
            }),
            ViewToHost::Pulled { last: true, json: "[]".into() },
            ViewToHost::Crashed { reason: "gone".into() },
            ViewToHost::OpenTabRequested { url: "https://example.com".into(), user_gesture: true },
            ViewToHost::FindResult { count: 3, active_index: 1 },
            ViewToHost::AudioPlayingChanged { playing: true },
            ViewToHost::ContextMenuLink { x: 5.0, y: 6.0, href: "https://example.com".into() },
            ViewToHost::DownloadStarted {
                path: "a.bin".into(),
                total_bytes: Some(1 << 40),
                url: Some("https://example.com/a.bin".into()),
            },
            ViewToHost::DownloadProgress { path: "a.bin".into(), bytes_received: 1 << 40 },
            ViewToHost::DownloadCompleted { path: "a.bin".into() },
            ViewToHost::DownloadFailed {
                path: "a.bin".into(),
                failure: DownloadFailure::new(FailureKind::Network, "connection reset"),
            },
            ViewToHost::JsonBody { body: "{}".into() },
            ViewToHost::RedirectableContent { content_type: "image/png".into() },
            ViewToHost::PageText { text: "hello".into() },
            ViewToHost::Cursor { cursor: PageCursor::Pointer },
            ViewToHost::Ask {
                id: 4,
                ask: Ask::Select {
                    rect: Rect { x: 1.0, y: 2.0, w: 3.0, h: 4.0 },
                    items: vec![SelectItem { label: "g".into(), group: true, enabled: false }],
                    selected: Some(2),
                },
            },
            ViewToHost::AskWithdrawn { id: 4 },
            ViewToHost::Window { hwnd: 0x1_0000_0042 },
            ViewToHost::AppKey { key: KeyCode::F12, modifiers: modifiers::CONTROL, pressed: true, repeat: false },
            ViewToHost::Seeded,
            ViewToHost::PasskeySignal(PasskeySignal::Unknown { rp: "example.com".into(), id: "AQID".into() }),
        ]
    }

    /// The frames `MessageChannel::send` writes for `samples`, one after another.
    fn frames<T: Serialize>(samples: &[T]) -> Vec<u8> {
        let mut ch = MessageChannel::new(Cursor::new(Vec::new()));
        for s in samples {
            ch.send(s).unwrap();
        }
        ch.into_inner().into_inner()
    }

    /// FNV-1a, 64-bit.
    fn fnv1a(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
    }

    #[test]
    fn wire_shape_matches_the_recorded_fingerprint() {
        let host = host_samples();
        let view_kind = view_samples();
        assert_eq!(host.len(), HOST_TO_VIEW_VARIANTS, "HostToView has a new variant: add its sample and index");
        assert_eq!(view_kind.len(), VIEW_TO_HOST_VARIANTS, "ViewToHost has a new variant: add its sample and index");
        for (i, m) in host.iter().enumerate() {
            assert_eq!(host_slot(m), i, "host_samples is out of step with host_slot");
        }
        for (i, m) in view_kind.iter().enumerate() {
            assert_eq!(view_slot(m), i, "view_samples is out of step with view_slot");
        }

        let inputs = input_samples();
        assert_eq!(inputs.len(), INPUT_EVENT_VARIANTS, "InputEvent has a new variant: add its sample and index");
        for (i, e) in inputs.iter().enumerate() {
            assert_eq!(input_slot(e), i, "input_samples is out of step with input_slot");
        }
        let buttons = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];
        assert_eq!(buttons.len(), MOUSE_BUTTON_VARIANTS, "MouseButton has a new variant: add it and its index");
        for (i, b) in buttons.iter().enumerate() {
            assert_eq!(button_slot(b), i, "buttons is out of step with button_slot");
        }
        assert_eq!(
            FailureKind::ALL.len(),
            FAILURE_KIND_VARIANTS,
            "FailureKind has a new variant: add it to ALL and its index"
        );
        for (i, k) in FailureKind::ALL.iter().enumerate() {
            assert_eq!(failure_kind_slot(k), i, "FailureKind::ALL is out of step with failure_kind_slot");
        }
        // Every `MouseButton`, and every `KeyCode` (its wire form is its position in the table).
        let press = |button| InputEvent::MouseDown { x: 0.0, y: 0.0, button, modifiers: 0, click_count: 1 };
        let mut bytes = frames(&inputs);
        bytes.extend(frames(&buttons.map(press)));
        // The `ScrollDelta` variant `input_samples` doesn't carry (exhaustive: a new one doesn't compile until listed).
        let pixels = ScrollDelta::Pixels { x: 5.0, y: 6.0 };
        match pixels {
            ScrollDelta::Lines { .. } | ScrollDelta::Pixels { .. } => {}
        }
        bytes.extend(frames(&[InputEvent::Scroll { x: 0.0, y: 0.0, delta: pixels, modifiers: 0 }]));
        bytes.extend(frames(
            &KeyCode::ALL.iter().map(|&key| InputEvent::KeyDown { key, modifiers: 0 }).collect::<Vec<_>>(),
        ));
        // Every `FailureKind`, as `DownloadFailed` carries it.
        let failed = |kind| ViewToHost::DownloadFailed { path: String::new(), failure: DownloadFailure::new(kind, "") };
        bytes.extend(frames(&FailureKind::ALL.map(failed)));
        // Every `PageCursor`, as `Cursor` carries it.
        bytes.extend(frames(&PageCursor::ALL.map(|cursor| ViewToHost::Cursor { cursor })));
        // Every `DialogKind`, as `Ask::Dialog` carries it, and every `Answer`, as `Answer` carries it.
        let dialogs =
            [DialogKind::Alert, DialogKind::Confirm, DialogKind::Prompt { default: "d".into() }, DialogKind::Leave];
        bytes.extend(frames(&dialogs.map(|kind| ViewToHost::Ask {
            id: 1,
            ask: Ask::Dialog { message: "m".into(), kind, origin: Some("https://a.test".into()) },
        })));
        let answers =
            [Answer::Ok, Answer::Cancel, Answer::Text("t".into()), Answer::Pick(2), Answer::Passkey("{}".into())];
        bytes.extend(frames(&answers.map(|answer| HostToView::Answer { id: 1, answer })));
        // Every `PasskeyOp` and `Uv`, as `Ask::Passkey` carries them, and the other `PasskeySignal`s.
        let passkey = |uv, op| ViewToHost::Ask {
            id: 1,
            ask: Ask::Passkey(PasskeyAsk {
                origin: "https://a.test".into(),
                rp: "a.test".into(),
                challenge: "AQID".into(),
                uv,
                op,
            }),
        };
        let create = || PasskeyOp::Create {
            user_id: "AQ".into(),
            name: "n".into(),
            exclude: vec!["Ag".into()],
            cred_props: true,
        };
        bytes.extend(frames(&[
            passkey(Uv::Required, create()),
            passkey(Uv::Preferred, PasskeyOp::Get { allow: vec!["Aw".into()] }),
            passkey(Uv::Discouraged, create()),
        ]));
        bytes.extend(frames(&[
            ViewToHost::PasskeySignal(PasskeySignal::Accepted {
                rp: "a.test".into(),
                user_id: "AQ".into(),
                ids: vec!["Ag".into()],
            }),
            ViewToHost::PasskeySignal(PasskeySignal::Details {
                rp: "a.test".into(),
                user_id: "AQ".into(),
                name: "n".into(),
            }),
        ]));
        // `QueryPageState`'s other flag value (`host_samples` carries `true`).
        bytes.extend(frames(&[HostToView::QueryPageState { leave_guard: false }]));
        // `Pull`'s and `Pulled`'s other flag values.
        bytes.extend(frames(&[HostToView::Pull { last: false }]));
        bytes.extend(frames(&[ViewToHost::Pulled { last: false, json: "[]".into() }]));
        bytes.extend(frames(&host));
        bytes.extend(frames(&view_kind));
        let actual = fnv1a(&bytes);
        assert!(
            actual == RECORDED_FINGERPRINT,
            "the HostToView/ViewToHost wire shape changed (fingerprint {actual:#018x}, recorded \
             {RECORDED_FINGERPRINT:#018x}). Bump PROTOCOL_VERSION in manifold-view-protocol/src/lib.rs, then in this test set \
             RECORDED_FOR_VERSION to the new PROTOCOL_VERSION and RECORDED_FINGERPRINT to {actual:#018x}."
        );
        assert_eq!(
            PROTOCOL_VERSION, RECORDED_FOR_VERSION,
            "PROTOCOL_VERSION is {PROTOCOL_VERSION} but this test records version {RECORDED_FOR_VERSION}. If the bump \
             was deliberate and the wire shape is unchanged, set RECORDED_FOR_VERSION to {PROTOCOL_VERSION}."
        );
    }
}

#[cfg(test)]
mod page_text_tests {
    use super::*;

    #[test]
    fn page_text_script_is_one_expression_returning_a_string_or_null() {
        assert!(PAGE_TEXT_SCRIPT.starts_with("(function(){"));
        assert!(PAGE_TEXT_SCRIPT.contains("text/html") && PAGE_TEXT_SCRIPT.contains("text/plain"));
        assert!(PAGE_TEXT_SCRIPT.contains(&TEXT_CAP_UNITS.to_string()));
        // The cut must not leave half a surrogate pair: serde_json rejects the reply and the page's text is lost.
        assert!(PAGE_TEXT_SCRIPT.contains("[\\uD800-\\uDBFF]$"));
    }

    #[test]
    fn clean_page_text_collapses_whitespace_and_caps() {
        assert_eq!(clean_page_text("a \n\t b  c"), "a b c");
        let long = "x".repeat(TEXT_CAP_UNITS * 2);
        assert_eq!(clean_page_text(&long).chars().count(), TEXT_CAP_UNITS);
        assert_eq!(
            clean_page_text("\u{FFFD}ok"),
            "ok",
            "a replacement char from a cut surrogate is dropped at the edges"
        );
    }

    #[test]
    fn a_null_or_blank_reply_sends_nothing() {
        assert_eq!(page_text_reply(None), None);
        assert_eq!(page_text_reply(Some("  \n ")), None);
    }

    #[test]
    fn a_reply_is_cleaned() {
        assert_eq!(page_text_reply(Some(" a  b ")).as_deref(), Some("a b"));
    }
}

#[cfg(test)]
mod drag_guard_tests {
    use super::*;

    #[test]
    fn drag_guard_cancels_drags_and_swallows_button_zero_auxclick() {
        assert!(DRAG_GUARD_SCRIPT.contains("'dragstart'"));
        assert!(DRAG_GUARD_SCRIPT.contains("'auxclick'"));
        assert!(DRAG_GUARD_SCRIPT.contains("e.button === 0"));
        assert!(DRAG_GUARD_SCRIPT.contains("stopImmediatePropagation"));
    }
}

#[cfg(test)]
mod select_script_tests {
    use super::*;

    fn item(label: &str, group: bool, enabled: bool) -> SelectItem {
        SelectItem { label: label.into(), group, enabled }
    }

    #[test]
    fn a_select_message_parses_its_rect_items_and_selection() {
        let (token, ask) = select_message("open 7 10 20.5 200 30 1\ngGroup\noalpha\ndecho").unwrap();
        assert_eq!(token, 7);
        assert_eq!(
            ask,
            Some(Ask::Select {
                rect: Rect { x: 10.0, y: 20.5, w: 200.0, h: 30.0 },
                items: vec![item("Group", true, true), item("alpha", false, true), item("echo", false, false)],
                selected: Some(1),
            })
        );
        let Some((_, Some(Ask::Select { selected, items, .. }))) = select_message("open 1 0 0 1 1 -1\no\nox y") else {
            panic!("an open")
        };
        assert_eq!((selected, items.len(), items[1].label.as_str()), (None, 2, "x y"), "-1 is no selection");
        assert_eq!(select_message("close 7"), Some((7, None)));
    }

    #[test]
    fn a_select_message_is_capped_like_an_ask() {
        let many: String = (0..10_050).map(|i| format!("\no{i}")).collect();
        let Some((_, Some(Ask::Select { items, .. }))) = select_message(&format!("open 1 0 0 1 1 0{many}")) else {
            panic!("an open")
        };
        assert_eq!(items.len(), 10_000);
        let long = "x".repeat(1_500);
        let Some((_, Some(Ask::Select { items, .. }))) = select_message(&format!("open 1 0 0 1 1 0\no{long}")) else {
            panic!("an open")
        };
        assert_eq!(items[0].label.chars().count(), 1_000);
    }

    #[test]
    fn a_select_message_rect_is_clamped_and_selected_must_name_an_item() {
        let Some((_, Some(Ask::Select { rect, .. }))) = select_message(
            "open 1 -5 -1 99999 1e300 -1
o",
        ) else {
            panic!("an open")
        };
        assert_eq!(rect, Rect { x: 0.0, y: 0.0, w: RECT_MAX, h: RECT_MAX });
        let Some((_, Some(Ask::Select { selected, .. }))) = select_message(
            "open 1 0 0 1 1 2
o
o",
        ) else {
            panic!("an open")
        };
        assert_eq!(selected, None, "2 is past two items");
        let Some((_, Some(Ask::Select { selected, .. }))) = select_message(
            "open 1 0 0 1 1 1
o
o",
        ) else {
            panic!("an open")
        };
        assert_eq!(selected, Some(1));
    }

    #[test]
    fn a_malformed_select_message_is_dropped() {
        for text in [
            "",
            "open",
            "open 1 2 3 4 5",
            "open 1 2 3 4 5 6 7",
            "open x 1 2 3 4 -1",
            "open 1 a 2 3 4 -1",
            "open 1 1 2 3 4 y",
            "open 1 1 2 3 4 -2",
            "open 1 NaN 2 3 4 -1",
            "open 1 1 2 inf 4 -1",
            "open -1 1 2 3 4 -1",
            "open 1 1 2 3 4 -1\nxlabel",
            "open 1 1 2 3 4 -1\n",
            "open 1 1 2 3 4 -1\noa\n\nob",
            "close",
            "close x",
            "close 1 2",
            "shut 1",
        ] {
            assert_eq!(select_message(text), None, "{text:?}");
        }
    }

    #[test]
    fn an_answer_names_the_token_and_the_pick() {
        assert_eq!(select_answer_script(7, Some(3)), "window.__mfSelectAnswer&&window.__mfSelectAnswer(7,3);");
        assert_eq!(select_answer_script(7, None), "window.__mfSelectAnswer&&window.__mfSelectAnswer(7,-1);");
    }

    #[test]
    fn the_select_script_guards_each_opening_input() {
        let s = SELECT_SCRIPT;
        for needle in [
            "'ArrowDown'",
            "'ArrowUp'",
            "'F4'",
            "e.key === ' '",
            "'mousedown'",
            "'keydown'",
            "'keypress'",
            "getOwnPropertyDescriptor(HTMLSelectElement.prototype",
            "'input'",
            "'change'",
            "bubbles:true",
            "'pagehide'",
            "el.multiple",
            "el.size > 1",
            "MutationObserver",
            "e.isTrusted",
            "src === win.parent",
            "contentWindow",
            "'where'",
            "WHERE_MS",
            "postMessage",
        ] {
            assert!(s.contains(needle), "the select script lacks {needle}");
        }
        assert!(s.trim_start().starts_with("function(post)"), "a function expression taking `post`");
    }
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
