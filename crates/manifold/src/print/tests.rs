use super::*;
use crate::node::Runtime;
use crate::session_sync::tests::{add, add_note, app_on, live_tab, sleeping_tab, Peer};
use crate::store::model::Kind;
use crate::store::testutil::temp_dir;
use crate::ViewKind;
use manifold_view_protocol::HostToView;
use std::time::Duration;

const TITLE: &str = "A page";

/// An app on a temp folder, its content folder, and a focused live tab of `kind` titled `TITLE`.
fn setup(name: &str, kind: ViewKind) -> (App, PathBuf, NodeId, Peer) {
    let root = temp_dir(name);
    let mut app = app_on(&root.join("session.mnf"), 1);
    let dir = root.join("content");
    let (tab, peer) = live_tab(&mut app, kind, "https://a.test/");
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().title = TITLE.into();
    app.focused = Some(tab);
    (app, dir, tab, peer)
}

/// The `Print` requests the host got, as (path, paper).
fn requests(peer: &mut Peer) -> Vec<(String, Paper)> {
    peer.sent()
        .into_iter()
        .filter_map(|m| if let HostToView::Print { path, paper } = m { Some((path, paper)) } else { None })
        .collect()
}

fn pending(app: &App, tab: NodeId) -> bool {
    app.nodes.get(&tab).and_then(|n| n.as_tab()).unwrap().tab.printing.is_some()
}

fn toasts(app: &App) -> Vec<String> {
    app.toasts.save_toast_queue.iter().cloned().collect()
}

/// The id a print's path names.
fn id_of(path: &str) -> NodeId {
    Path::new(path).file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse().ok()).expect("<id>.pdf")
}

fn write_pdf(path: &str) {
    std::fs::create_dir_all(Path::new(path).parent().unwrap()).unwrap();
    std::fs::write(path, b"%PDF-1.7\n%test\n").unwrap();
}

#[test]
fn ctrl_p_asks_the_host_for_a_pdf_named_by_the_cards_id() {
    let (mut app, dir, tab, mut peer) = setup("print-ask", ViewKind::Webview2);
    app.print_into(tab, Some(&dir), Instant::now());
    let asked = requests(&mut peer);
    assert_eq!(asked.len(), 1, "{asked:?}");
    let path = Path::new(&asked[0].0);
    assert_eq!(path.parent(), Some(dir.as_path()));
    assert_eq!(path.extension().and_then(|e| e.to_str()), Some("pdf"));
    assert!(!app.nodes.contains_key(&id_of(&asked[0].0)), "the id is allotted, not yet a card");
    assert!(pending(&app, tab));
    app.print_into(tab, Some(&dir), Instant::now());
    assert!(requests(&mut peer).is_empty(), "a tab already printing ignores a second ask");
}

#[test]
fn an_engine_without_print_toasts() {
    for kind in [ViewKind::Servo, ViewKind::Webkit] {
        let (mut app, dir, tab, mut peer) = setup("print-no-engine", kind);
        app.print_into(tab, Some(&dir), Instant::now());
        assert!(requests(&mut peer).is_empty(), "{kind:?}");
        assert_eq!(toasts(&app), [format!("{} can't print", kind.desc().label)], "{kind:?}");
        assert!(!pending(&app, tab), "{kind:?}");
    }
}

#[test]
fn nothing_to_print_toasts() {
    let (mut app, dir, tab, mut peer) = setup("print-nothing", ViewKind::Webview2);
    let note = add_note(&mut app, "text");
    app.print_into(note, Some(&dir), Instant::now());
    let asleep = add(&mut app, Kind::Tab, sleeping_tab("https://b.test/", "B"));
    app.print_into(asleep, Some(&dir), Instant::now());
    app.print_into(tab, None, Instant::now());
    assert_eq!(toasts(&app), ["Nothing to print here"; 3]);
    assert!(requests(&mut peer).is_empty());
    assert!(!pending(&app, tab));
    // Under test there is no content folder, so Ctrl+P itself finds none.
    app.toasts.save_toast_queue.clear();
    app.print_focused();
    assert_eq!(toasts(&app), ["Nothing to print here"]);
}

#[test]
fn a_printed_page_becomes_a_child_pdf_card() {
    let (mut app, dir, tab, mut peer) = setup("print-card", ViewKind::Cef);
    app.print_into(tab, Some(&dir), Instant::now());
    let path = requests(&mut peer).remove(0).0;
    write_pdf(&path);
    app.printed(tab, &path, None, Some(&dir));
    let id = id_of(&path);
    let Some(Runtime::Pdf(pdf)) = app.nodes.get(&id).map(|n| &n.runtime) else { panic!("no PDF card") };
    assert_eq!(Path::new(&pdf.path), Path::new(&path));
    assert_eq!(app.doc.mirror.parent(id), Some(tab));
    assert_eq!(app.doc.mirror.name(id), TITLE);
    assert_eq!(app.source_url(id), None, "Refresh would fetch the HTML page");
    assert!(toasts(&app).contains(&"Saved as a PDF card".to_string()), "{:?}", toasts(&app));
    assert!(!pending(&app, tab));
    assert!(Path::new(&path).is_file());
}

#[test]
fn a_page_with_no_title_names_its_card_after_its_host() {
    let (mut app, dir, tab, mut peer) = setup("print-untitled", ViewKind::Cef);
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().title = String::new();
    app.print_into(tab, Some(&dir), Instant::now());
    let path = requests(&mut peer).remove(0).0;
    write_pdf(&path);
    app.printed(tab, &path, None, Some(&dir));
    assert_eq!(app.doc.mirror.name(id_of(&path)), "a.test");
}

#[test]
fn a_bad_file_or_an_error_makes_no_card() {
    // The file is gone, the engine said why not, and a file that is no PDF.
    for (what, file, error) in
        [("gone", None, None), ("error", Some(&b"%PDF-1.7"[..]), Some("e")), ("text", Some(&b"hello"[..]), None)]
    {
        let (mut app, dir, tab, mut peer) = setup(&format!("print-bad-{what}"), ViewKind::Webview2);
        app.print_into(tab, Some(&dir), Instant::now());
        let path = requests(&mut peer).remove(0).0;
        if let Some(bytes) = file {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, bytes).unwrap();
        }
        app.printed(tab, &path, error.map(str::to_owned), Some(&dir));
        assert!(!app.nodes.contains_key(&id_of(&path)), "{what}");
        assert!(!Path::new(&path).exists(), "{what}: its file goes");
        assert!(toasts(&app).contains(&"Couldn't print this page".to_string()), "{what}: {:?}", toasts(&app));
        assert!(!pending(&app, tab), "{what}");
    }
}

#[test]
fn a_reply_for_another_path_is_dropped() {
    let (mut app, dir, tab, mut peer) = setup("print-other", ViewKind::Webview2);
    app.print_into(tab, Some(&dir), Instant::now());
    let mine = requests(&mut peer).remove(0).0;
    let other = dir.join(format!("{}.pdf", app.alloc_node_id())).to_string_lossy().into_owned();
    write_pdf(&other);
    app.toasts.save_toast_queue.clear();
    app.printed(tab, &other, None, Some(&dir));
    assert!(pending(&app, tab), "the pending print stays");
    assert!(!Path::new(&other).exists(), "an orphan file goes");
    assert!(!app.nodes.contains_key(&id_of(&other)));
    assert!(toasts(&app).is_empty());
    write_pdf(&mine);
    app.printed(tab, &mine, None, Some(&dir));
    assert!(app.nodes.contains_key(&id_of(&mine)), "the right reply still lands");
}

#[test]
fn a_stray_reply_never_deletes_outside_the_folder() {
    let (mut app, dir, tab, _peer) = setup("print-stray", ViewKind::Webview2);
    let root = dir.parent().unwrap().to_path_buf();
    let elsewhere = root.join("elsewhere");
    let mut keep: Vec<(PathBuf, String)> = Vec::new();
    let mut put = |path: PathBuf, reply: PathBuf| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"%PDF-1.7").unwrap();
        keep.push((path, reply.to_string_lossy().into_owned()));
    };
    // Another folder, a `..` that resolves to a real file one level up, and a name that is no PDF.
    let a = app.alloc_node_id();
    put(elsewhere.join(format!("{a}.pdf")), elsewhere.join(format!("{a}.pdf")));
    let b = app.alloc_node_id();
    put(root.join(format!("{b}.pdf")), dir.join("..").join(format!("{b}.pdf")));
    let c = app.alloc_node_id();
    put(dir.join(format!("{c}.txt")), dir.join(format!("{c}.txt")));
    // A name that is not an id, and a file in a subfolder.
    put(dir.join("notes.pdf"), dir.join("notes.pdf"));
    let d = app.alloc_node_id();
    put(dir.join("sub").join(format!("{d}.pdf")), dir.join("sub").join(format!("{d}.pdf")));
    // The file of a card that exists.
    let e = app.alloc_node_id();
    let card = dir.join(format!("{e}.pdf"));
    app.insert_pdf_node_with_id(e, card.to_string_lossy().into_owned(), egui::Vec2::ZERO, None);
    put(card.clone(), card);
    for (path, reply) in &keep {
        app.printed(tab, reply, None, Some(&dir));
        assert!(path.exists(), "{reply} took {}", path.display());
    }
    // With no folder to check against nothing is removed either.
    app.printed(tab, &keep[0].1, None, None);
    assert!(keep[0].0.exists());
    assert!(app.nodes.contains_key(&e));
}

#[test]
fn a_print_lapses_after_a_minute() {
    let (mut app, dir, tab, mut peer) = setup("print-lapse", ViewKind::Webview2);
    let t0 = Instant::now();
    app.print_into(tab, Some(&dir), t0);
    let first = requests(&mut peer).remove(0).0;
    app.lapse_prints(t0 + Duration::from_secs(60));
    assert!(pending(&app, tab), "not yet");
    app.lapse_prints(t0 + Duration::from_secs(61));
    assert!(!pending(&app, tab));
    assert_eq!(toasts(&app), ["Printing took too long"]);
    app.print_into(tab, Some(&dir), t0 + Duration::from_secs(62));
    let second = requests(&mut peer);
    assert_eq!(second.len(), 1, "Ctrl+P works again");
    assert_ne!(second[0].0, first);
    // The late reply to the first is dropped and its file removed; the second print is untouched.
    write_pdf(&first);
    app.printed(tab, &first, None, Some(&dir));
    assert!(!Path::new(&first).exists());
    assert!(pending(&app, tab));
}

#[test]
fn paper_follows_the_region() {
    for region in ["US", "CA", "MX"] {
        assert_eq!(paper_for_region(region), Paper::Letter, "{region}");
    }
    for region in ["GB", "JP", ""] {
        assert_eq!(paper_for_region(region), Paper::A4, "{region}");
    }
}

use crate::turn::NO_TURN;

/// Gives tab `tab` its turn, as a tab opened here has.
fn give_turn(app: &mut App, tab: NodeId) {
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().turn = crate::turn::Turn::new(true);
}

/// Whether tab `tab` still has its turn (spending it).
fn had_turn(app: &mut App, tab: NodeId) -> bool {
    let page = app.committed_url(tab);
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().turn.spend(&page, Instant::now()).is_some()
}

#[test]
fn a_page_prints_once_per_turn() {
    let (mut app, dir, tab, mut peer) = setup("print-turn", ViewKind::Cef);
    give_turn(&mut app, tab);
    app.print_requested_into(tab, false, Some(&dir), Instant::now());
    let path = requests(&mut peer).remove(0).0;
    write_pdf(&path);
    app.printed(tab, &path, None, Some(&dir));
    app.toasts.save_toast_queue.clear();
    // A page that prints in a loop: the turn is spent, nothing is asked, and the toast shows once.
    for _ in 0..3 {
        app.print_requested_into(tab, false, Some(&dir), Instant::now());
    }
    assert!(requests(&mut peer).is_empty(), "no second print without the user");
    assert_eq!(toasts(&app), [NO_TURN]);
    // The user's next press gives it another.
    app.nodes
        .get_mut(&tab)
        .and_then(|n| n.as_tab_mut())
        .unwrap()
        .turn
        .renew_by_input("https://a.test/", Instant::now());
    app.print_requested_into(tab, false, Some(&dir), Instant::now());
    assert_eq!(requests(&mut peer).len(), 1);
}

#[test]
fn a_page_in_the_background_does_not_print() {
    let (mut app, dir, tab, mut peer) = setup("print-background", ViewKind::Cef);
    give_turn(&mut app, tab);
    let (front, _front_peer) = live_tab(&mut app, ViewKind::Cef, "https://b.test/");
    app.focused = Some(front);
    app.print_requested_into(tab, false, Some(&dir), Instant::now());
    app.print_requested_into(tab, true, Some(&dir), Instant::now());
    assert!(requests(&mut peer).is_empty());
    assert!(toasts(&app).is_empty(), "{:?}", toasts(&app));
    assert!(!pending(&app, tab));
    assert!(had_turn(&mut app, tab), "its turn is kept");
}

#[test]
fn a_frames_print_only_toasts() {
    let (mut app, dir, tab, mut peer) = setup("print-frame", ViewKind::Cef);
    give_turn(&mut app, tab);
    app.print_requested_into(tab, true, Some(&dir), Instant::now());
    // The same arriving from the host, which needs no folder to say it.
    app.handle_view_message(tab, manifold_view_protocol::ViewToHost::PrintRequested { frame: true });
    assert_eq!(toasts(&app), ["Press Ctrl+P to print the whole page"], "once");
    assert!(requests(&mut peer).is_empty());
    assert!(had_turn(&mut app, tab), "a frame does not use the turn");
}

#[test]
fn the_users_print_leaves_the_turn() {
    let (mut app, dir, tab, mut peer) = setup("print-users", ViewKind::Cef);
    give_turn(&mut app, tab);
    app.print_into(tab, Some(&dir), Instant::now());
    assert_eq!(requests(&mut peer).len(), 1);
    assert!(had_turn(&mut app, tab));
}

#[test]
fn a_pages_own_print_from_the_host_reaches_the_print() {
    // The host's message is the funnel's input: with no content folder under test it ends at "Nothing to print".
    let (mut app, _dir, tab, mut peer) = setup("print-host", ViewKind::Cef);
    give_turn(&mut app, tab);
    app.handle_view_message(tab, manifold_view_protocol::ViewToHost::PrintRequested { frame: false });
    assert_eq!(toasts(&app), ["Nothing to print here"]);
    assert!(requests(&mut peer).is_empty());
    assert!(!had_turn(&mut app, tab), "the request used the turn");
}
