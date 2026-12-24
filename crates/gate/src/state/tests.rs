use super::*;

/// A virtual trail-page card can sit over a group card's center: the smoke's double-click there entered nothing
/// (SMOKE-GROUP-FLAKE), so `xy` aims at a point no other card covers.
#[test]
fn xy_avoids_a_card_drawn_over_the_center() {
    let s = State::parse(
        r#"{"cards":[
          {"id":"g","screen":[499.0,338.0],"rect":[442.0,299.0,556.0,377.0]},
          {"id":"v","virtual":true,"screen":[534.0,333.0],"rect":[477.0,318.0,591.0,349.0]}]}"#,
    )
    .unwrap();
    let at: Vec<f64> = s.xy("g").unwrap().split(' ').map(|v| v.parse().unwrap()).collect();
    let over = |c: [f64; 4]| at[0] >= c[0] && at[0] <= c[2] && at[1] >= c[1] && at[1] <= c[3];
    assert!(over([442.0, 299.0, 556.0, 377.0]), "inside the card: {at:?}");
    assert!(!over([477.0, 318.0, 591.0, 349.0]), "clear of the trail page: {at:?}");
}

/// A popup's controls are the ones inside a popup's rect, in order; one outside every popup, or inside only the
/// key hint, is not one.
#[test]
fn popup_controls_are_the_controls_inside_a_popup() {
    let s = State::parse(
        r#"{"popups":[{"id":"omni_dropdown","rect":[180.0,36.0,620.0,120.0]},
                      {"id":"card_key_hint","rect":[0.0,200.0,100.0,240.0]}],
            "controls":[{"name":"a","selected":false,"rect":[183.0,38.0,615.0,64.0]},
                        {"name":"b","selected":true,"rect":[183.0,64.0,615.0,90.0]},
                        {"name":"Back one level","rect":[10.0,5.0,34.0,29.0]},
                        {"name":"hinted","rect":[10.0,205.0,40.0,230.0]}]}"#,
    )
    .unwrap();
    let names: Vec<_> = s.popup_controls().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(State::center(s.popup_controls()[0]).as_deref(), Some("399 51"));
}

/// A control is found by its name in `controls`, at its rect's center; an unknown name is `None`.
#[test]
fn control_is_found_by_name() {
    let s = State::parse(r#"{"controls":[{"name":"Back one level","rect":[10.0,5.0,34.0,29.0]}]}"#).unwrap();
    assert_eq!(s.control("Back one level").as_deref(), Some("22 17"));
    assert_eq!(s.control("Reset View (fit all)"), None);
}

/// The selected controls are the ones marked `selected`, whatever else the entry holds; an entry with no name or
/// no rect is no control.
#[test]
fn selected_controls_are_the_marked_ones() {
    let s = State::parse(
        r#"{"controls":[{"name":"a","selected":false,"focusable":true,"rect":[0.0,0.0,1.0,1.0]},
                        {"name":"b","selected":true,"rect":[2.0,3.0,4.0,5.0]},
                        {"name":"c","rect":[0.0,0.0,1.0,1.0]},
                        {"selected":true,"rect":[0.0,0.0,1.0,1.0]},
                        {"name":"d","selected":true}]}"#,
    )
    .unwrap();
    let names: Vec<_> = s.selected_controls().into_iter().map(|c| (c.name, c.rect, c.focusable)).collect();
    assert_eq!(names, [("b".to_string(), [2.0, 3.0, 4.0, 5.0], false)]);
    assert_eq!(
        s.controls().iter().map(|c| (c.name.as_str(), c.focusable)).collect::<Vec<_>>(),
        [("a", true), ("b", false), ("c", false)]
    );
    assert!(State::parse("{}").unwrap().selected_controls().is_empty());
}

fn control(name: &str, left: f64, bottom: f64, focusable: bool) -> Control {
    Control { name: name.to_owned(), rect: [left, bottom - 24.0, left + 24.0, bottom], selected: false, focusable }
}

/// The bar's focusable controls a walk missed, by name and rect: a disabled button is no Tab stop, a control below
/// the bar is not the bar's, and two controls with one name are told apart by where they are.
#[test]
fn unvisited_bar_stops_are_the_focusable_bar_controls_no_stop_matches() {
    let rest = [
        control("New", 4.0, 30.0, true),
        control("Same glyph", 40.0, 30.0, true),
        control("Same glyph", 80.0, 30.0, true),
        control("Copy value", 120.0, 30.0, false),
        control("Card", 4.0, TOP + 30.0, true),
        control("Settings", 200.0, 30.0, true),
    ];
    assert_eq!(bar_stops(&rest).len(), 4);
    let stops = [control("New", 4.0, 30.0, true), control("Same glyph", 40.0, 30.0, true)];
    let missed: Vec<_> = unvisited_bar_stops(&rest, &stops).iter().map(|c| (c.name.as_str(), c.rect[0])).collect();
    assert_eq!(missed, [("Same glyph", 80.0), ("Settings", 200.0)]);
    // A walk that reached them all misses none, whatever else it stopped on.
    let all =
        [rest[0].clone(), rest[1].clone(), rest[2].clone(), rest[5].clone(), control("Elsewhere", 9.0, 9.0, true)];
    assert!(unvisited_bar_stops(&rest, &all).is_empty());
    // A walk that never started misses every one of them.
    assert_eq!(unvisited_bar_stops(&rest, &[]).len(), 4);
}

/// The Recently Closed button's name carries the number of closed entries.
#[test]
fn the_recently_closed_button_is_named_by_the_closed_count() {
    let s = State::parse(r#"{"closed":["a","b"]}"#).unwrap();
    assert_eq!(s.recently_closed_name(), "Recently Closed (2)");
}

/// A card can reach past the window's bottom edge with its center outside it (the smoke's empty group at
/// `reopen-nested`: center y 651 in a 639 px window): `xy` aims at the part that is on the canvas.
#[test]
fn xy_stays_on_the_canvas() {
    let s = State::parse(r#"{"cards":[{"id":"g","screen":[63.0,651.0],"rect":[-17.0,596.0,143.0,706.0]}]}"#).unwrap();
    let at: Vec<f64> = s.xy("g").unwrap().split(' ').map(|v| v.parse().unwrap()).collect();
    assert!((0.0..W).contains(&at[0]) && (TOP..H).contains(&at[1]), "on the canvas: {at:?}");
    assert!(at[1] >= 596.0 && at[0] >= -17.0 && at[0] <= 143.0, "inside the card: {at:?}");
}

/// A trimmed real shape: two tabs (one live), a group, a note and a JSON level card.
fn fixture() -> State {
    State::parse(
        r#"{
          "tab_view": false,"transition": null, "focused_url": null, "address_bar_text": "",
          "current_group": null, "toast": "Saved", "selected": [],
          "cards": [
            {"id":"t2","type":"application/vnd.manifold.tab","loaded":true,"json_card":false,"group":null,
             "screen":[407.4,332.5],"rect":[300.0,250.0,520.0,420.0]},
            {"id":"t1","type":"application/vnd.manifold.tab","loaded":false,"json_card":false,"group":"g",
             "screen":[100.5,100.0],"rect":[10.0,45.0,190.0,160.0]},
            {"id":"g","type":"application/vnd.manifold.group","loaded":false,"json_card":false,
             "screen":[600.0,500.0],"rect":[560.0,470.0,640.0,530.0]},
            {"id":"n","type":"text/markdown","loaded":false,"json_card":false,
             "screen":[700.0,100.0],"rect":[680.0,80.0,760.0,120.0]},
            {"id":"j","type":"application/json","loaded":false,"json_card":true,
             "screen":[50.0,300.0],"rect":[40.0,290.0,60.0,310.0]}
          ]
        }"#,
    )
    .unwrap()
}

#[test]
fn failed_tabs_are_the_cards_with_a_reason() {
    assert!(fixture().failed_tabs().is_empty());
    let s = State::parse(r#"{"cards":[{"id":"a","failed":null},{"id":"b","failed":"no engine"}]}"#).unwrap();
    assert_eq!(s.failed_tabs(), ["no engine"]);
}

#[test]
fn cards_tabs_groups() {
    let s = fixture();
    assert_eq!(s.cards().len(), 5);
    assert_eq!(s.tabs(), ["t1", "t2"]);
    assert_eq!(s.groups(), ["g"]);
    assert!(s.card("nope").is_none());
    let err = s.require_card("nope").unwrap_err();
    assert!(err.starts_with("no card nope; cards present: ") && err.contains('j'), "{err}");
}

#[test]
fn card_is_checks_type_loaded_and_json_cards() {
    let s = fixture();
    assert!(State::card_is(s.card("t2").unwrap(), TAB, Some(true)));
    assert!(!State::card_is(s.card("t2").unwrap(), TAB, Some(false)));
    assert!(State::card_is(s.card("t1").unwrap(), TAB, Some(false)));
    assert!(State::card_is(s.card("t1").unwrap(), TAB, None));
    assert!(State::card_is(s.card("n").unwrap(), NOTE, None));
    assert!(!State::card_is(s.card("n").unwrap(), TAB, None));
    // A JSON level's card has the JSON type but is no stored node.
    assert!(!State::card_is(s.card("j").unwrap(), JSON, None));
}

/// A virtual card is on screen (`all_cards`, so layout and hit tests see it) but is no stored card to a stage.
#[test]
fn a_virtual_card_is_in_all_cards_only() {
    let s = State::parse(
        r#"{"cards":[
          {"id":"t1","type":"application/vnd.manifold.tab","json_card":false,"loaded":false},
          {"id":"virtual:x:a","type":"application/vnd.manifold.tab","json_card":false,"loaded":false,"virtual":"x"}]}"#,
    )
    .unwrap();
    assert_eq!((s.cards().len(), s.all_cards().len()), (1, 2));
    assert_eq!(s.tabs(), ["t1"]);
    assert!(!State::card_is(s.card("virtual:x:a").unwrap(), TAB, None));
}

#[test]
fn jar_cards_and_their_edge_keys() {
    let s = State::parse(
        r#"{"cards":[
          {"id":"j1","type":"application/vnd.manifold.jar","json_card":false,"jar":null,"effective_jar":null,"is_default":true},
          {"id":"t1","type":"application/vnd.manifold.tab","json_card":false,"loaded":false,"jar":"j1","effective_jar":"j1","is_default":false}]}"#,
    )
    .unwrap();
    assert!(State::card_is(s.card("j1").unwrap(), JAR, None));
    assert!(!State::card_is(s.card("j1").unwrap(), TAB, None));
    assert_eq!(s.card("t1").unwrap()["jar"], "j1");
    assert_eq!(s.card("t1").unwrap()["effective_jar"], "j1");
    assert_eq!(s.card("j1").unwrap()["is_default"], true);
    // `cards` is what the tab stages count: no jar cards; `all_cards` keeps them.
    assert_eq!((s.cards().len(), s.all_cards().len()), (1, 2));
}

#[test]
fn points_and_bbox() {
    let s = fixture();
    assert_eq!(s.xy("t2").as_deref(), Some("407 332")); // 332.5 ties to even
    assert_eq!(s.xy("t1").as_deref(), Some("100 100")); // 100.5 ties to even
    assert_eq!(s.lt("t2").as_deref(), Some("303 253"));
    assert_eq!(s.xy("nope"), None);
    // x0: 10-20 clamps to 0; y0: 45-20=25 clamps to TOP; x1: 520+20; y1: 420+20.
    assert_eq!(s.bbox(), "0 40 540 440");
    assert_eq!(State::parse(r#"{"cards":[]}"#).unwrap().bbox(), "");
}

#[test]
fn labels_and_scalars() {
    let s = fixture();
    assert_eq!(s.label("t2"), "application/vnd.manifold.tab;loaded");
    assert_eq!(s.label("j"), "json-card");
    assert_eq!(s.focused_url(), "");
    assert_eq!(s.toast(), Some("Saved"));
    assert!(!s.tab_view());
    assert_eq!(s.current_group(), None);
}

/// `downloads` lists the download cards' objects and skips the other cards (`download` null or absent).
#[test]
fn downloads_from_skips_other_cards_and_urls() {
    let s = State(serde_json::json!({"cards": [
        {"id": "t", "download": null},
        {"id": "d0", "download": {"url": "", "path": "C:\\p\\data.json"}},
        {"id": "d1", "download": {"url": "http://h/slow", "path": "C:\\dl\\slow.zip", "failed": true}},
        {"id": "n"},
    ]}));
    let paths: Vec<_> = s.downloads_from("http://h/slow").iter().map(|d| d["path"].as_str()).collect();
    assert_eq!(paths, [Some("C:\\dl\\slow.zip")]);
}

#[test]
fn fmt0_matches_python_percent_dot0f() {
    // python "%.0f": 0.5 -> '0', 1.5 -> '2', 2.5 -> '2', -0.4 -> '-0' (here '0'), -0.5 -> '-0' (here '0'),
    // 816.0 -> '816', 12.345 -> '12'. Only the two negative cases differ, by design.
    for (x, want) in [(0.5, "0"), (1.5, "2"), (2.5, "2"), (-0.4, "0"), (-0.5, "0"), (816.0, "816"), (12.345, "12")] {
        assert_eq!(fmt0(x), want, "fmt0({x})");
    }
    assert_eq!(fmt0(-1.5), "-2");
    assert_eq!(fmt_pair(407.5, 332.4), "408 332");
}

/// The page's cursor as the app exports it: a css name while a focused tab has one, `null` (or no key) otherwise.
#[test]
fn page_cursor_reads_the_export() {
    let shown = State(serde_json::json!({"focused_url": "http://h/", "page_cursor": "pointer"}));
    assert_eq!(shown.page_cursor(), Some("pointer"));
    let none = State(serde_json::json!({"focused_url": null, "page_cursor": null}));
    assert_eq!(none.page_cursor(), None);
    assert_eq!(State(serde_json::json!({})).page_cursor(), None);
}

/// The shown page ask as the app exports it (a dialog's `kind` and `message`, a list's `items` and `row`), `null` or no
/// key when none is shown.
#[test]
fn page_ask_reads_the_export() {
    let ask = serde_json::json!({"tab": "t1", "kind": "alert", "message": "hi"});
    let shown = State(serde_json::json!({"page_ask": ask}));
    assert_eq!(shown.page_ask().map(|a| a["kind"].as_str()), Some(Some("alert")));
    assert_eq!(State(serde_json::json!({"page_ask": null})).page_ask(), None);
    assert_eq!(State(serde_json::json!({})).page_ask(), None);
}

#[test]
fn empty_point_stays_in_a_small_window_and_off_the_cards() {
    let at = |rects: serde_json::Value| {
        let cards: Vec<_> =
            rects.as_array().unwrap().iter().map(|r| serde_json::json!({"type": "note", "rect": r})).collect();
        State(serde_json::json!({ "cards": cards })).empty_point(400.0, 300.0)
    };
    assert_eq!(at(serde_json::json!([])), Some((200.0, 255.0)));
    assert_eq!(at(serde_json::json!([[150.0, 240.0, 250.0, 280.0]])), Some((120.0, 255.0)));
    assert_eq!(at(serde_json::json!([[0.0, 0.0, 400.0, 300.0]])), None);
}
