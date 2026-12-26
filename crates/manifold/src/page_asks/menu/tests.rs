use super::*;
use crate::page_asks::tests::{answers, draw, queued, raise, rig};
use crate::process_manager::ViewKind;
use crate::session_sync::tests::{add_jar, live_tab};
use crate::theme::testutil::key_event as key;
use manifold_view_protocol::HostToView;

fn env() -> Env {
    Env {
        program: None,
        back: false,
        forward: false,
        jars: false,
        print: false,
        devtools: false,
        search: SearchEngine::DuckDuckGo,
    }
}

fn menu(link: Option<&str>, image: Option<&str>, selection: &str, can: &[PageCommand]) -> Ask {
    Ask::Menu {
        at: (100.0, 100.0),
        link: link.map(Into::into),
        image: image.map(Into::into),
        selection: selection.into(),
        can: can.to_vec(),
    }
}

fn labels(ask: &Ask, env: &Env) -> Vec<String> {
    rows(ask, env).into_iter().map(|r| r.label).collect()
}

/// The rows a user could pick.
fn pickable(ask: &Ask, env: &Env) -> Vec<String> {
    rows(ask, env).into_iter().filter(|r| r.act.is_some()).map(|r| r.label).collect()
}

#[test]
fn a_link_alone_has_only_the_link_section() {
    let ask = menu(Some("https://l.test/"), None, "", &[]);
    assert_eq!(labels(&ask, &env()), ["Link", "Open in New Tab", "Copy Link Address"]);
    let env = Env { jars: true, ..env() };
    let ask = menu(Some("https://l.test/"), None, "", &[PageCommand::SaveLink, PageCommand::Copy]);
    assert_eq!(
        labels(&ask, &env),
        ["Link", "Open in New Tab", "Open in Another Jar...", "Copy Link Address", "Save Link"]
    );
}

#[test]
fn an_image_link_shows_link_then_image() {
    let all = [PageCommand::CopyImage, PageCommand::SaveImage, PageCommand::SaveLink];
    let both = menu(Some("https://l.test/"), Some("https://i.test/a.png"), "", &all);
    assert_eq!(
        labels(&both, &env()),
        [
            "Link",
            "Open in New Tab",
            "Copy Link Address",
            "Save Link",
            "Image",
            "Open Image in New Tab",
            "Copy Image",
            "Copy Image Address",
            "Save Image"
        ]
    );
    // What the engine cannot do is left out; the app's own rows stay.
    let bare = menu(None, Some("https://i.test/a.png"), "", &[]);
    assert_eq!(labels(&bare, &env()), ["Image", "Open Image in New Tab", "Copy Image Address"]);
}

#[test]
fn an_outside_link_offers_its_program_and_its_address() {
    let ask = menu(Some("zoommtg://x"), None, "", &[PageCommand::SaveLink]);
    let zoom = Env { program: Some("Zoom".into()), jars: true, ..env() };
    assert_eq!(pickable(&ask, &zoom), ["Open in Zoom", "Copy Link Address"]);
    assert_eq!(pickable(&ask, &env()), ["Copy Link Address"], "no program is set up");
    let refused = menu(Some("ms-msdt:x"), None, "", &[]);
    assert_eq!(pickable(&refused, &zoom), ["Copy Link Address"], "a refused scheme has no program row");
    let mail = menu(Some("mailto:a@b.c"), None, "", &[]);
    assert_eq!(pickable(&mail, &zoom), ["Open in Zoom", "Copy Link Address"], "a program name is the env's");
}

#[test]
fn a_text_box_shows_what_the_engine_can_do() {
    let can = [PageCommand::SelectAll, PageCommand::Paste, PageCommand::Undo];
    assert_eq!(labels(&menu(None, None, "", &can), &env()), ["Text", "Undo", "Paste", "Select All"]);
    let can = [PageCommand::Copy, PageCommand::Cut];
    let selected = menu(None, None, "hi", &can);
    assert_eq!(labels(&selected, &env()), ["Text", "Cut", "Copy", "Search for \"hi\""]);
    // A link in the selection is both.
    let both = menu(Some("https://l.test/"), None, "hi", &can);
    assert_eq!(labels(&both, &env())[0], "Link");
    assert!(labels(&both, &env()).contains(&"Text".to_owned()));
    assert!(!labels(&both, &env()).contains(&"Page".to_owned()));
}

#[test]
fn a_plain_page_shows_the_page_section() {
    let bare = menu(None, None, "", &[PageCommand::Copy]);
    assert_eq!(labels(&bare, &env()), ["Page", "Reload"]);
    let all = Env { back: true, forward: true, print: true, devtools: true, ..env() };
    assert_eq!(labels(&bare, &all), ["Page", "Back", "Forward", "Reload", "Print", "Inspect"]);
    let back = Env { back: true, ..env() };
    assert_eq!(labels(&bare, &back), ["Page", "Back", "Reload"]);
}

#[test]
fn print_and_inspect_need_their_tags() {
    let bare = menu(None, None, "", &[]);
    for (env, wanted) in [(Env { print: true, ..env() }, ["Print"]), (Env { devtools: true, ..env() }, ["Inspect"])] {
        let shown = labels(&bare, &env);
        assert!(shown.contains(&wanted[0].to_owned()), "{shown:?}");
        assert_eq!(shown.len(), 3);
    }
    assert!(!labels(&bare, &env()).iter().any(|l| l == "Print" || l == "Inspect"));
}

#[test]
fn no_jars_no_jar_row() {
    let ask = menu(Some("https://l.test/"), None, "", &[]);
    assert!(!labels(&ask, &env()).iter().any(|l| l.contains("Jar")));
    assert!(labels(&ask, &Env { jars: true, ..env() }).iter().any(|l| l == "Open in Another Jar..."));
}

#[test]
fn a_long_selection_is_cut_in_the_search_row() {
    let long = menu(None, None, &"a".repeat(100), &[]);
    let shown = labels(&long, &env());
    assert_eq!(shown, ["Text", &format!("Search for \"{}\"", "a".repeat(30))]);
    // Page text stays on one line, and a long run of blanks is one space.
    let lines = menu(None, None, "one\ntwo\r\n\t\u{0}  three", &[]);
    assert_eq!(labels(&lines, &env())[1], "Search for \"one two three\"");
    let search = rows(&lines, &env()).pop().unwrap();
    assert_eq!(search.act, Some(Act::OpenTab(SearchEngine::DuckDuckGo.search_url("one two three"))));
    // A huge selection is a bounded query.
    let Some(Act::OpenTab(url)) = rows(&menu(None, None, &"b".repeat(10_000), &[]), &env()).pop().unwrap().act else {
        panic!()
    };
    assert!(url.len() < SEARCH_CHARS + 100, "{}", url.len());
    // A name from the system or the user is bounded and on one line too.
    let ask = menu(Some("zoommtg://x"), None, "", &[]);
    let env = Env { program: Some(format!("Zo\nom{}", "o".repeat(200))), ..env() };
    let open = labels(&ask, &env)[1].clone();
    assert!(!open.contains('\n') && open.chars().count() <= "Open in ".len() + LABEL_CHARS, "{open}");
}

#[test]
fn every_menu_has_a_row_to_pick() {
    let every = [
        PageCommand::Undo,
        PageCommand::Redo,
        PageCommand::Cut,
        PageCommand::Copy,
        PageCommand::Paste,
        PageCommand::SelectAll,
        PageCommand::CopyImage,
        PageCommand::SaveImage,
        PageCommand::SaveLink,
    ];
    let envs = [env(), Env { program: Some("P".into()), back: true, jars: true, print: true, ..env() }];
    for link in [None, Some("https://l/"), Some("mailto:a@b.c"), Some("ms-msdt:x")] {
        for image in [None, Some("https://i/")] {
            for selection in ["", "   ", "x"] {
                for can in [&every[..], &[], &[PageCommand::Paste], &[PageCommand::Copy]] {
                    for env in &envs {
                        let ask = menu(link, image, selection, can);
                        let all = rows(&ask, env);
                        assert!(all.iter().any(|r| r.act.is_some()), "{ask:?}");
                        assert!(all.iter().all(|r| !r.label.contains('\n') && !r.label.is_empty()), "{ask:?}");
                        // A header never ends the menu.
                        assert!(all.last().is_some_and(|r| r.act.is_some()), "{ask:?}");
                    }
                }
            }
        }
    }
}

/// One live tab on `kind`, focused.
fn one_tab(kind: ViewKind) -> (App, NodeId, crate::process_manager::FakePeer) {
    let mut app = App::default();
    let (a, peer) = live_tab(&mut app, kind, "https://a/");
    app.focused = Some(a);
    (app, a, peer)
}

fn pane(app: &App) -> egui::Rect {
    app.content_panes_points(app.ppp() as f32)[0].0
}

fn items_now(app: &App, id: NodeId) -> Vec<String> {
    let front = app.nodes.get(&id).and_then(|n| n.as_tab()).unwrap().tab.asks.front().unwrap();
    let AskUi::Menu(ui) = &front.ui else { panic!("{:?}", front.ui) };
    app.menu_labels(id, &front.ask, ui)
}

#[test]
fn picking_a_command_answers_it() {
    let (mut app, a, mut pa, _b, _pb) = rig();
    raise(&mut app, a, 1, menu(None, None, "x", &[PageCommand::Copy, PageCommand::Paste]));
    draw(&mut app, 0, 4, vec![]);
    assert!(answers(&mut pa).is_empty(), "it waits");
    assert_eq!(items_now(&app, a), ["Text", "Copy", "Paste", "Search for \"x\""]);
    draw(&mut app, 4, 1, vec![key(egui::Key::ArrowDown)]);
    draw(&mut app, 5, 1, vec![key(egui::Key::ArrowDown)]);
    draw(&mut app, 6, 1, vec![key(egui::Key::Enter)]);
    assert_eq!(answers(&mut pa), [(1, Answer::Do(PageCommand::Paste))]);
    assert_eq!(queued(&app, a), 0);
    assert!(app.debug.opened.is_empty());
}

#[test]
fn picking_an_app_row_cancels_then_acts() {
    let (mut app, a, mut pa) = one_tab(ViewKind::Cef);
    raise(&mut app, a, 1, menu(Some("https://l.test/x"), None, "", &[]));
    draw(&mut app, 0, 4, vec![]);
    draw(&mut app, 4, 1, vec![key(egui::Key::ArrowDown)]);
    draw(&mut app, 5, 1, vec![key(egui::Key::Enter)]);
    assert_eq!(answers(&mut pa), [(1, Answer::Cancel)]);
    let (spawn, _) = app.test_spawns.last().expect("a tab opened");
    assert_eq!((spawn.url.as_str(), spawn.kind, spawn.parent), ("https://l.test/x", ViewKind::Cef, Some(a)));
    assert_eq!(spawn.jar, app.doc.mirror.jar(a), "on the opener's jar");
}

#[test]
fn a_page_url_that_may_not_be_a_tab_is_toasted_and_not_opened() {
    let (mut app, a, mut pa) = one_tab(ViewKind::Cef);
    raise(&mut app, a, 1, menu(Some("file:///c:/x"), None, "", &[]));
    draw(&mut app, 0, 4, vec![]);
    draw(&mut app, 4, 1, vec![key(egui::Key::ArrowDown)]);
    draw(&mut app, 5, 1, vec![key(egui::Key::Enter)]);
    assert_eq!(answers(&mut pa), [(1, Answer::Cancel)]);
    assert!(app.test_spawns.is_empty());
    assert_eq!(
        app.toasts.save_toast_queue.iter().cloned().collect::<Vec<_>>(),
        ["Can't open a file: link in a new tab"]
    );
}

#[test]
fn another_jar_swaps_the_rows_and_opens_there() {
    let (mut app, a, mut pa) = one_tab(ViewKind::Cef);
    let work = add_jar(&mut app, "Work");
    raise(&mut app, a, 1, menu(Some("https://l.test/x"), None, "", &[]));
    draw(&mut app, 0, 4, vec![]);
    assert_eq!(items_now(&app, a)[..3], ["Link", "Open in New Tab", "Open in Another Jar..."]);
    for (t, k) in [(4, egui::Key::ArrowDown), (5, egui::Key::ArrowDown), (6, egui::Key::Enter)] {
        draw(&mut app, t, 1, vec![key(k)]);
    }
    assert!(answers(&mut pa).is_empty(), "the menu stays open on the jars");
    let jars = items_now(&app, a);
    assert_eq!(jars.first().map(String::as_str), Some("Inherit"), "{jars:?}");
    let at = jars.iter().position(|j| j.starts_with("Work")).expect("the jar is listed") as u32;
    for t in 0..=at {
        draw(&mut app, 7 + t as usize, 1, vec![key(egui::Key::ArrowDown)]);
    }
    draw(&mut app, 20, 1, vec![key(egui::Key::Enter)]);
    assert_eq!(answers(&mut pa), [(1, Answer::Cancel)]);
    let (spawn, _) = app.test_spawns.last().expect("a tab opened");
    assert_eq!((spawn.url.as_str(), spawn.jar), ("https://l.test/x", Some(work)), "created there, not moved");
}

/// What the app sent tab `a`'s page after the first `n` messages: the answers and the input.
fn sent(peer: &mut crate::process_manager::FakePeer) -> Vec<HostToView> {
    peer.sent().into_iter().filter(|m| matches!(m, HostToView::Answer { .. } | HostToView::Input(_))).collect()
}

fn secondary(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// The corner of the pane farthest from a menu opened near its top left.
fn far_corner(app: &App) -> egui::Pos2 {
    pane(app).max - egui::vec2(20.0, 20.0)
}

#[test]
fn a_right_click_outside_cancels_then_clicks_the_page() {
    use manifold_view_protocol::{InputEvent, MouseButton};
    let (mut app, a, mut pa, _b, _pb) = rig();
    raise(&mut app, a, 1, menu(None, None, "x", &[PageCommand::Copy]));
    draw(&mut app, 0, 4, vec![]);
    let pos = far_corner(&app);
    draw(&mut app, 4, 1, vec![egui::Event::PointerMoved(pos)]);
    draw(&mut app, 5, 1, vec![secondary(pos, true), secondary(pos, false)]);
    let ppp = app.ppp();
    let at = ((pos.x - pane(&app).min.x) as f64 * ppp, (pos.y - pane(&app).min.y) as f64 * ppp);
    let sent = sent(&mut pa);
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert!(matches!(&sent[0], HostToView::Answer { id: 1, answer: Answer::Cancel }), "{sent:?}");
    for (message, down) in [(&sent[1], true), (&sent[2], false)] {
        let HostToView::Input(event) = message else { panic!("{message:?}") };
        let (x, y, button) = match event {
            InputEvent::MouseDown { x, y, button, .. } if down => (x, y, button),
            InputEvent::MouseUp { x, y, button, .. } if !down => (x, y, button),
            other => panic!("{other:?}"),
        };
        assert_eq!(*button, MouseButton::Right);
        assert!((x - at.0).abs() < 1.0 && (y - at.1).abs() < 1.0, "{x},{y} vs {at:?}");
    }
    assert_eq!(queued(&app, a), 0);
}

#[test]
fn a_left_click_outside_or_escape_only_cancels() {
    let (mut app, a, mut pa, _b, _pb) = rig();
    raise(&mut app, a, 1, menu(None, None, "x", &[PageCommand::Copy]));
    draw(&mut app, 0, 4, vec![]);
    let pos = far_corner(&app);
    let left = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    draw(&mut app, 4, 1, vec![egui::Event::PointerMoved(pos)]);
    draw(&mut app, 5, 1, vec![left(true), left(false)]);
    assert!(matches!(sent(&mut pa).as_slice(), [HostToView::Answer { id: 1, answer: Answer::Cancel }]));
    raise(&mut app, a, 2, menu(None, None, "x", &[PageCommand::Copy]));
    draw(&mut app, 6, 4, vec![]);
    draw(&mut app, 10, 1, vec![key(egui::Key::Escape)]);
    assert!(matches!(sent(&mut pa).as_slice(), [HostToView::Answer { id: 2, answer: Answer::Cancel }]));
}

#[test]
fn a_menu_at_the_panes_edge_still_opens() {
    let (mut app, a, mut pa, _b, _pb) = rig();
    let area = |n: u32| egui::Id::new(format!("page_ask_{a}_Host({n})"));
    for (n, at) in [(1, (1.0e9, 1.0e9)), (2, (-50.0, -50.0)), (3, (f64::NAN, f64::INFINITY))] {
        let ask = Ask::Menu { at, link: None, image: None, selection: "x".into(), can: vec![] };
        raise(&mut app, a, n, ask);
        draw(&mut app, 10 * n as usize, 4, vec![]);
        assert!(answers(&mut pa).is_empty(), "{at:?} was cancelled");
        let rect = app.egui_ctx.memory(|m| m.area_rect(area(n))).expect("drawn");
        assert!(pane(&app).contains_rect(rect), "{rect:?} not in {:?}", pane(&app));
        app.answer_page_ask(a, Answer::Cancel);
        answers(&mut pa);
    }
}

#[test]
fn a_refused_link_is_not_opened() {
    let (mut app, a, _pa) = one_tab(ViewKind::Cef);
    let toasts = |app: &App| app.toasts.save_toast_queue.iter().cloned().collect::<Vec<_>>();
    // The menu does not even offer it.
    raise(&mut app, a, 1, menu(Some("ms-msdt:x"), None, "", &[]));
    draw(&mut app, 0, 4, vec![]);
    assert_eq!(items_now(&app, a), ["Link", "Copy Link Address"]);
    // And a pick that gets here by another way stops at the same rule.
    app.launch_link("ms-msdt:x");
    app.launch_link("javascript:alert(1)");
    app.launch_link("c:\\windows\\system32\\calc.exe");
    assert!(app.debug.opened.is_empty());
    // `javascript:` is no outside link at all; a drive path is the scheme `c`.
    assert_eq!(
        toasts(&app),
        ["Links that start with ms-msdt: can't be opened", "Links that start with c: can't be opened"]
    );
    app.launch_link("nothing-handles-this:x");
    assert_eq!(toasts(&app)[2], "No program is set up for nothing-handles-this: links");
    app.launch_link("mailto:a@b.c");
    assert_eq!(app.debug.opened, ["link:mailto:a@b.c"]);
}

/// A menu's copy rows copy through egui's output; nothing here touches the system clipboard.
#[test]
fn copy_address_asks_egui_to_copy() {
    let (mut app, a, mut pa) = one_tab(ViewKind::Cef);
    raise(&mut app, a, 1, menu(Some("https://l.test/x?q=1"), None, "", &[]));
    draw(&mut app, 0, 4, vec![]);
    for (t, k) in [(4, egui::Key::ArrowDown), (5, egui::Key::ArrowDown), (6, egui::Key::ArrowDown)] {
        draw(&mut app, t, 1, vec![key(k)]);
    }
    let ctx = app.egui_ctx.clone();
    let raw = egui::RawInput {
        time: Some(7.0),
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 768.0))),
        events: vec![key(egui::Key::Enter)],
        ..Default::default()
    };
    let out = ctx.run_ui(raw, |ui| app.build_page_dialogs(ui));
    let copied: Vec<_> = out
        .platform_output
        .commands
        .iter()
        .filter_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.as_str()) } else { None })
        .collect();
    assert_eq!(copied, ["https://l.test/x?q=1"]);
    assert_eq!(answers(&mut pa), [(1, Answer::Cancel)]);
}

#[test]
fn the_menu_is_in_the_exported_state() {
    let (mut app, a, _pa) = one_tab(ViewKind::Cef);
    raise(&mut app, a, 1, menu(Some("https://l.test/"), None, "", &[]));
    draw(&mut app, 0, 4, vec![]);
    let state = app.export_state();
    let ask = &state["page_ask"];
    assert_eq!((ask["kind"].as_str(), &ask["tab"]), (Some("menu"), &serde_json::json!(a)));
    assert_eq!(ask["items"][1], "Open in New Tab");
    assert!(ask["row"].is_null());
    assert_eq!(ask["at"], serde_json::json!([100.0, 100.0]), "the point the engine reported");
}

/// The seam is the stored value: a lookup in a test has no counter, so the test overwrites what the menu stored and
/// shows that every later frame, and the export, read it rather than look again.
#[test]
fn the_program_is_looked_up_once_per_menu() {
    let (mut app, a, _pa) = one_tab(ViewKind::Cef);
    raise(&mut app, a, 1, menu(Some("zoommtg://x"), None, "", &[]));
    // Known before the first draw, so the export and the drawing agree.
    assert_eq!(items_now(&app, a), ["Link", "Open in Test Program", "Copy Link Address"]);
    let front = app.nodes.get_mut(&a).and_then(|n| n.as_tab_mut()).unwrap().tab.asks.front_mut().unwrap();
    let AskUi::Menu(ui) = &mut front.ui else { panic!() };
    ui.program = Some("Sentinel".into());
    draw(&mut app, 0, 5, vec![]);
    assert_eq!(items_now(&app, a), ["Link", "Open in Sentinel", "Copy Link Address"], "frames do not look again");
    app.answer_page_ask(a, Answer::Cancel);
    raise(&mut app, a, 2, menu(Some("nothing-handles-this:x"), None, "", &[]));
    assert_eq!(items_now(&app, a), ["Link", "Copy Link Address"], "a new menu looks up its own");
    app.answer_page_ask(a, Answer::Cancel);
    raise(&mut app, a, 3, menu(Some("zoommtg://y"), None, "", &[]));
    assert_eq!(items_now(&app, a)[1], "Open in Test Program");
}

#[test]
fn invisible_and_direction_marks_do_not_reach_a_label() {
    // Zero-width marks, direction marks and overrides, the word joiner and the isolates are dropped; blanks still
    // make one space.
    let text = "ab\u{200B}c\u{200F}d\u{202E}e\u{2060}f\u{2066}g\u{2069}h\u{202A}i \u{200D}j";
    assert_eq!(one_line(text, 50), "abcdefghi j");
    assert_eq!(one_line("\u{200E}\u{200B}", 50), "");
}

#[test]
fn an_image_that_may_not_be_a_tab_has_no_open_row() {
    for image in ["data:image/png;base64,AAAA", "file:///c:/x.png", "javascript:1", "blob:https://a.test/1"] {
        let ask = menu(None, Some(image), "", &[]);
        assert_eq!(labels(&ask, &env()), ["Image", "Copy Image Address"], "{image}");
    }
    let ask = menu(None, Some("https://i.test/a.png"), "", &[]);
    assert_eq!(labels(&ask, &env()), ["Image", "Open Image in New Tab", "Copy Image Address"]);
}
