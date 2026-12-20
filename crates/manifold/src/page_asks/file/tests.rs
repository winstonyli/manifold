use super::*;
use crate::node::{ImagePayload, PdfPayload, Runtime};
use crate::page_asks::passkey::tests::{centre, click, key, moved, press_after_rest, settle};
use crate::page_asks::tests::{answers, draw_at, queued, raise, steady};
use crate::process_manager::FakePeer;
use crate::session_sync::tests::{add, add_group, add_note, passkey_app};
use crate::store::model::Kind;
use crate::store::testutil::temp_dir;
use manifold_view_protocol::{Answer, Ask};

fn file_ask(accept: &[&str], multiple: bool, folder: bool) -> Ask {
    Ask::File { accept: accept.iter().map(|s| s.to_string()).collect(), multiple, folder }
}

fn strings(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A png card named by its file.
fn add_png(app: &mut App, dir: &Path, name: &str) -> (NodeId, PathBuf) {
    let path = dir.join(name);
    std::fs::write(&path, b"\x89PNG\r\n\x1a\n0000000000000000").unwrap();
    let payload = ImagePayload { path: strings(&path), width: 1, height: 1, error: None };
    (add(app, Kind::Image, Runtime::Image(payload)), path)
}

fn add_pdf(app: &mut App, dir: &Path, name: &str) -> NodeId {
    let path = dir.join(name);
    std::fs::write(&path, b"%PDF-1.4\n").unwrap();
    add(app, Kind::Pdf, Runtime::Pdf(PdfPayload { path: strings(&path), outcome: None }))
}

fn set_up(name: &str) -> (App, NodeId, FakePeer, PathBuf) {
    let dir = temp_dir(name);
    let (app, _jar, tab, peer) = passkey_app(&dir);
    (app, tab, peer, dir)
}

fn front_ui(app: &App, tab: NodeId) -> Option<FileUi> {
    match &app.nodes.get(&tab)?.as_tab()?.tab.asks.front()?.ui {
        AskUi::File(ui) => ui.clone(),
        _ => None,
    }
}

fn is_selected(app: &App, label: &str) -> bool {
    app.debug.controls.iter().find(|c| c.label == label).is_some_and(|c| c.selected)
}

fn labels(rows: &[FileRow]) -> Vec<&str> {
    rows.iter().map(|r| r.label.as_str()).collect()
}

/// Draws the ask at `t`, then clicks on the control called `label`.
fn click_row(app: &mut App, label: &str, t: f64) {
    draw_at(app, &[(t, vec![]), (t + 0.05, vec![]), (t + 0.1, vec![])]);
    let pos = centre(app, label);
    draw_at(app, &[(t + 0.15, vec![moved(pos)]), (t + 0.2, click(pos))]);
}

#[test]
fn accepts_rules() {
    assert!(accepts(&[], "a.bin", "application/octet-stream"));
    assert!(accepts(&[".png".into()], "A.PNG", "image/png"));
    assert!(accepts(&["image/*".into()], "a.webp", "image/webp"));
    assert!(!accepts(&["application/pdf".into()], "a.png", "image/png"));
    assert!(accepts(&["text/*".into()], "n.md", "text/markdown"));
}

#[test]
fn text_file_cleans_the_name() {
    let dir = temp_dir("file-text");
    let node = crate::card_id::testutil::node(7);
    let path = text_file(&dir, node, "../a:b*c d.e", "md", "hi").unwrap();
    assert_eq!(path, dir.join(node.to_string()).join("..abc d.e.md"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hi");
    let path = text_file(&dir, node, "?*", "json", "{}").unwrap();
    assert_eq!(path.file_name().unwrap(), "untitled.json");
}

#[test]
fn candidates_are_the_tabs_level_filtered() {
    let (mut app, tab, mut peer, dir) = set_up("file-candidates");
    let group = add_group(&mut app, "G");
    let other = add_group(&mut app, "H");
    app.edit_group(tab, Some(group));
    let (png, _) = add_png(&mut app, &dir, "cat.png");
    let pdf = add_pdf(&mut app, &dir, "paper.pdf");
    let note = add_note(&mut app, "hello");
    let (elsewhere, _) = add_png(&mut app, &dir, "dog.png");
    add_png(&mut app, &dir, "top.png");
    for node in [png, pdf, note] {
        app.edit_group(node, Some(group));
    }
    app.edit_group(elsewhere, Some(other));

    let all = app.file_candidates(tab, &[]);
    assert_eq!(labels(&all), ["cat.png", "paper.pdf", "hello"]);
    assert_eq!(all[2].source, FileSource::Text { node: note, name: "hello".into(), ext: "md" });
    let images = app.file_candidates(tab, &["image/*".into()]);
    assert_eq!(labels(&images), ["cat.png"]);
    let notes = app.file_candidates(tab, &["text/markdown".into()]);
    assert_eq!(notes.len(), 1);

    // A folder ask lists none.
    raise(&mut app, tab, 1, file_ask(&[], false, true));
    draw_at(&mut app, &[(0.0, vec![]), (0.1, vec![])]);
    assert!(front_ui(&app, tab).expect("drawn").rows.is_empty());
    assert!(answers(&mut peer).is_empty());
}

#[test]
fn note_answer_writes_a_temp_file() {
    let (mut app, tab, mut peer, dir) = set_up("file-note");
    let note = add_note(&mut app, "hello there");
    raise(&mut app, tab, 1, file_ask(&[], false, false));
    let rows = [FileSource::Text { node: note, name: "My note".into(), ext: "md" }];
    app.answer_file_ask(tab, &rows, &dir);
    let path = dir.join(note.to_string()).join("My note.md");
    assert_eq!(answers(&mut peer), [(1, Answer::Files(vec![strings(&path)]))]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello there");
    assert_eq!(queued(&app, tab), 0);
}

#[test]
fn a_note_answer_sweeps_day_old_temp_files() {
    let (mut app, tab, mut peer, dir) = set_up("file-note-sweep");
    let stale = dir.join("stale");
    std::fs::create_dir_all(&stale).unwrap();
    let f = std::fs::File::create(stale.join("a.md")).unwrap();
    f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 24 * 3600)).unwrap();
    let note = add_note(&mut app, "x");
    raise(&mut app, tab, 1, file_ask(&[], false, false));
    app.answer_file_ask(tab, &[FileSource::Text { node: note, name: "n".into(), ext: "md" }], &dir);
    assert_eq!(answers(&mut peer).len(), 1);
    assert!(!stale.exists(), "a day-old temp folder is swept when a note row is written");
    assert!(dir.join(note.to_string()).join("n.md").exists());
}

#[test]
fn a_failed_write_cancels() {
    let (mut app, tab, mut peer, dir) = set_up("file-write-fails");
    let note = add_note(&mut app, "x");
    // A file where the dir should be, so nothing can be created under it.
    let blocked = dir.join("blocked");
    std::fs::write(&blocked, b"").unwrap();
    raise(&mut app, tab, 1, file_ask(&[], false, false));
    app.answer_file_ask(tab, &[FileSource::Text { node: note, name: "n".into(), ext: "md" }], &blocked);
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);
}

/// The ask shown from `t`, the card `label` clicked, then Upload pressed as a user would (the pointer rests on it past
/// the guard's 500 ms). Returns the time of the press.
fn pick_and_upload(app: &mut App, label: &str, t: f64) -> f64 {
    click_row(app, label, t);
    press_after_rest(app, "Upload", t + 0.3)
}

#[test]
fn a_row_only_selects() {
    let (mut app, tab, mut peer, dir) = set_up("file-row-selects");
    add_png(&mut app, &dir, "cat.png");
    add_png(&mut app, &dir, "dog.png");
    raise(&mut app, tab, 1, file_ask(&[], false, false));
    click_row(&mut app, "cat.png", 0.0);
    assert!(answers(&mut peer).is_empty(), "a click on a row answers nothing");
    assert_eq!(front_ui(&app, tab).unwrap().picked, [true, false]);
    // A single ask is a radio: the second pick takes the first one's place, and picking it again keeps it.
    click_row(&mut app, "dog.png", 0.4);
    assert_eq!(front_ui(&app, tab).unwrap().picked, [false, true]);
    click_row(&mut app, "dog.png", 0.8);
    assert_eq!(front_ui(&app, tab).unwrap().picked, [false, true]);
    assert_eq!(queued(&app, tab), 1);
}

#[test]
fn upload_answers_the_picked_file_after_the_rest() {
    let (mut app, tab, mut peer, dir) = set_up("file-single");
    let (_, cat) = add_png(&mut app, &dir, "cat.png");
    add_pdf(&mut app, &dir, "paper.pdf");
    raise(&mut app, tab, 1, file_ask(&["image/*"], false, false));
    pick_and_upload(&mut app, "cat.png", 0.0);
    assert_eq!(answers(&mut peer), [(1, Answer::Files(vec![strings(&cat)]))]);
    assert_eq!(queued(&app, tab), 0);
}

#[test]
fn a_stray_click_on_upload_answers_nothing() {
    let (mut app, tab, mut peer, dir) = set_up("file-stray");
    add_png(&mut app, &dir, "cat.png");
    raise(&mut app, tab, 1, file_ask(&[], false, false));
    click_row(&mut app, "cat.png", 0.0);
    // The pointer arrives on Upload and clicks at once: no rest, so the guard refuses it.
    let pos = centre(&app, "Upload");
    draw_at(&mut app, &[(0.25, vec![moved(pos)]), (0.3, click(pos))]);
    assert!(answers(&mut peer).is_empty(), "Upload needs the rest");
    assert_eq!(queued(&app, tab), 1);
}

#[test]
fn upload_with_nothing_picked_answers_nothing() {
    let (mut app, tab, mut peer, dir) = set_up("file-upload-nothing");
    add_png(&mut app, &dir, "cat.png");
    raise(&mut app, tab, 1, file_ask(&[], false, false));
    press_after_rest(&mut app, "Upload", 0.0);
    assert!(answers(&mut peer).is_empty(), "no row is picked");
    assert_eq!(queued(&app, tab), 1);
}

#[test]
fn multiple_toggles_then_upload() {
    let (mut app, tab, mut peer, dir) = set_up("file-multiple");
    let (_, cat) = add_png(&mut app, &dir, "cat.png");
    add_png(&mut app, &dir, "dog.png");
    let (_, eel) = add_png(&mut app, &dir, "eel.png");
    raise(&mut app, tab, 1, file_ask(&[], true, false));
    click_row(&mut app, "eel.png", 0.0);
    click_row(&mut app, "cat.png", 0.5);
    assert!(answers(&mut peer).is_empty(), "a click only toggles");
    assert_eq!(front_ui(&app, tab).unwrap().picked, [true, false, true]);
    // Toggling again unpicks.
    click_row(&mut app, "cat.png", 1.0);
    click_row(&mut app, "cat.png", 1.5);
    assert_eq!(front_ui(&app, tab).unwrap().picked, [true, false, true]);
    press_after_rest(&mut app, "Upload", 2.0);
    assert_eq!(answers(&mut peer), [(1, Answer::Files(vec![strings(&cat), strings(&eel)]))]);
}

/// Tab lands on the first row, Space picks it, the arrows walk on to Upload, and Enter on it answers once it has held
/// the focus for the guard's rest: no pointer at all.
#[test]
fn the_keyboard_picks_a_row_and_presses_upload() {
    let (mut app, tab, mut peer, dir) = set_up("file-keyboard");
    let (_, cat) = add_png(&mut app, &dir, "cat.png");
    add_png(&mut app, &dir, "dog.png");
    raise(&mut app, tab, 1, file_ask(&[], false, false));
    let mut frames = steady(0.0, 0.5);
    frames.extend([(0.6, key(egui::Key::Tab)), (0.7, vec![]), (0.8, key(egui::Key::Space)), (0.9, vec![])]);
    draw_at(&mut app, &frames);
    assert!(is_selected(&app, "cat.png"), "the first Tab lands on the first row");
    assert_eq!(front_ui(&app, tab).unwrap().picked, [true, false], "Space picks it");
    let mut t = 0.9;
    for _ in 0..8 {
        t += 0.1;
        draw_at(&mut app, &[(t, key(egui::Key::ArrowDown)), (t + 0.05, vec![])]);
        t += 0.05;
        if is_selected(&app, "Upload") {
            break;
        }
    }
    assert!(is_selected(&app, "Upload"), "the arrows reach Upload");
    // Enter before the rest is refused; after it, it answers.
    draw_at(&mut app, &[(t + 0.1, key(egui::Key::Enter))]);
    assert!(answers(&mut peer).is_empty(), "too soon");
    let mut frames = steady(t + 0.2, t + 0.8);
    frames.push((t + 0.9, key(egui::Key::Enter)));
    draw_at(&mut app, &frames);
    assert_eq!(answers(&mut peer), [(1, Answer::Files(vec![strings(&cat)]))]);
}

#[test]
fn escape_and_cancel_cancel_the_file_ask_after_the_rest() {
    let (mut app, tab, mut peer, dir) = set_up("file-escape");
    add_png(&mut app, &dir, "cat.png");
    raise(&mut app, tab, 1, file_ask(&[], false, false));
    // Too soon: Escape in the first half second answers nothing.
    draw_at(&mut app, &[(0.0, vec![]), (0.1, vec![]), (0.2, key(egui::Key::Escape))]);
    assert!(answers(&mut peer).is_empty(), "the guard refuses an early Escape");
    let mut frames = steady(0.3, 0.9);
    frames.push((1.0, key(egui::Key::Escape)));
    draw_at(&mut app, &frames);
    assert_eq!(answers(&mut peer), [(1, Answer::Cancel)]);

    raise(&mut app, tab, 2, file_ask(&[], false, false));
    press_after_rest(&mut app, "Cancel", 2.0);
    assert_eq!(answers(&mut peer), [(2, Answer::Cancel)]);
}

#[test]
fn a_file_ask_is_cancelled_when_the_tab_leaves_its_origin() {
    for (to, stays) in [("https://b.test/", false), ("https://a.test/y", true)] {
        let (mut app, tab, mut peer, _dir) = set_up("file-bound");
        crate::page_asks::tests::set_url(&mut app, tab, "https://a.test/x");
        raise(&mut app, tab, 1, file_ask(&[], false, false));
        crate::page_asks::tests::set_url(&mut app, tab, to);
        app.sweep_page_asks();
        assert_eq!(queued(&app, tab), usize::from(stays), "moved to {to}");
        let want: Vec<(u32, Answer)> = if stays { vec![] } else { vec![(1, Answer::Cancel)] };
        assert_eq!(answers(&mut peer), want, "moved to {to}");
    }
}

#[test]
fn file_labels_by_kind() {
    let [cancel, disk, upload] = [Choice::Cancel, Choice::Disk, Choice::Upload];
    let titles = |l: &GuardLabels| l.buttons.iter().map(|(c, _)| c.clone()).collect::<Vec<_>>();
    let one = file_labels("https://a.test/", false, false, true, true);
    assert_eq!(one.title, "a.test asks for a file");
    assert_eq!(titles(&one), [cancel.clone(), disk.clone(), upload.clone()]);
    assert_eq!(file_labels("https://a.test/", true, false, true, true).title, "a.test asks for files");
    // A folder ask has no rows, so no Upload; headless there is no picker either.
    let folder = file_labels("https://a.test/", false, true, false, true);
    assert_eq!(folder.title, "a.test asks for a folder");
    assert_eq!(folder.buttons, [(cancel.clone(), "Cancel".to_owned()), (disk, FOLDER_LABEL.to_owned())]);
    assert_eq!(titles(&file_labels("https://a.test/", false, true, false, false)), std::slice::from_ref(&cancel));
    assert_eq!(titles(&file_labels("https://a.test/", false, false, true, false)), [cancel, upload]);
    assert_eq!(file_labels("", false, false, true, false).title, "This page asks for a file");
}

#[test]
fn export_file_state_has_the_guard_clocks() {
    let (mut app, tab, _peer, dir) = set_up("file-export");
    add_png(&mut app, &dir, "cat.png");
    raise(&mut app, tab, 1, file_ask(&[], false, false));
    settle(&mut app, 0.0);
    let state = app.export_state();
    let ask = &state["page_ask"];
    assert_eq!(
        (&ask["kind"], &ask["items"], &ask["armed"]),
        (&"file".into(), &serde_json::json!(["cat.png"]), &false.into())
    );
    let pos = centre(&app, "Upload");
    let mut frames = vec![(0.2, vec![moved(pos)])];
    frames.extend((3..=9).map(|k| (0.1 * f64::from(k), vec![])));
    draw_at(&mut app, &frames);
    let ask = app.export_state()["page_ask"].clone();
    assert_eq!((&ask["armed"], &ask["rested"]), (&true.into(), &"Upload".into()), "{ask}");
}

/// A png card and a tab with a front file ask, side by side at the same spot so the card is over the tab.
fn png_over_asking_tab(name: &str, ask: Ask) -> (App, NodeId, NodeId, PathBuf, FakePeer) {
    let (mut app, tab, peer, dir) = set_up(name);
    let (png, path) = add_png(&mut app, &dir, "cat.png");
    raise(&mut app, tab, 1, ask);
    let at = app.layout_pos(tab);
    app.edit_pos(png, Some(at));
    (app, tab, png, path, peer)
}

fn target_of(app: &App, card: NodeId) -> Option<(crate::card::DropEffect, Option<crate::card_id::CardId>)> {
    app.drop_target(crate::card_id::CardId::from(card), None, None)
}

#[test]
fn file_card_onto_tab_with_file_ask_is_give() {
    let (app, tab, png, _, _peer) = png_over_asking_tab("file-give", file_ask(&["image/*"], false, false));
    let give = (crate::card::DropEffect::Give, Some(crate::card_id::CardId::from(tab)));
    assert_eq!(target_of(&app, png), Some(give));
    assert_eq!(crate::card::DropEffect::Give.hint("Docs"), "Give to Docs");
}

/// The preview asks every frame; the disk is read once for a drag (the verdict outlives the file until the drag ends).
#[test]
fn a_drag_sniffs_the_disk_once() {
    let (app, _tab, png, path, _peer) = png_over_asking_tab("file-give-once", file_ask(&["image/*"], false, false));
    assert_eq!(target_of(&app, png).map(|(effect, _)| effect), Some(crate::card::DropEffect::Give));
    std::fs::remove_file(&path).unwrap();
    assert_eq!(target_of(&app, png).map(|(effect, _)| effect), Some(crate::card::DropEffect::Give), "not read again");
    app.interaction.give_verdict.set(None);
    assert_eq!(target_of(&app, png), None, "a new drag reads it again");
}

#[test]
fn a_card_the_ask_does_not_take_is_not_give() {
    let (app, _, png, _, _peer) = png_over_asking_tab("file-give-accept", file_ask(&["application/pdf"], false, false));
    assert_eq!(target_of(&app, png), None);
    let (app, _, png, _, _peer) = png_over_asking_tab("file-give-folder", file_ask(&[], false, true));
    assert_eq!(target_of(&app, png), None);
}

#[test]
fn two_cards_onto_single_file_ask_is_not_give() {
    let (mut app, tab, png, _, _peer) = png_over_asking_tab("file-give-two", file_ask(&["image/*"], false, false));
    let dir = temp_dir("file-give-two-b");
    let (second, _) = add_png(&mut app, &dir, "dog.png");
    app.interaction.selected.extend([png, second].map(crate::card_id::CardId::from));
    assert_eq!(target_of(&app, png), None, "a single ask takes one file");
    // A multiple ask takes both.
    raise(&mut app, tab, 2, file_ask(&["image/*"], true, false));
    app.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).unwrap().tab.asks.pop_front();
    let effect = target_of(&app, png).map(|(effect, _)| effect);
    assert_eq!(effect, Some(crate::card::DropEffect::Give));
}

#[test]
fn give_answers_the_ask() {
    let (mut app, tab, png, path, mut peer) = png_over_asking_tab("file-give-answer", file_ask(&[], false, false));
    let give = Some((crate::card::DropEffect::Give, Some(crate::card_id::CardId::from(tab))));
    app.apply_drop(crate::card_id::CardId::from(png), give);
    assert_eq!(answers(&mut peer), [(1, Answer::Files(vec![strings(&path)]))]);
    assert!(app.nodes.contains_key(&png), "the card stays");
    assert_eq!(app.doc.mirror.group(png), None);
}

#[test]
fn give_puts_the_dragged_card_back_where_the_drag_began() {
    let (mut app, tab, png, _, _peer) = png_over_asking_tab("file-give-back", file_ask(&[], false, false));
    let id = crate::card_id::CardId::from(png);
    // The drag began away from the tab; the release (`release_drag`) saved the card over it.
    let (start_pos, start_anchor) = (egui::vec2(-900.0, 40.0), None);
    app.edit_pos(png, Some(start_pos));
    app.edit_anchor(png, start_anchor);
    app.snap_layout(png, start_pos);
    app.interaction.drag_origin.push((id, app.doc.mirror.pos(png), app.doc.mirror.anchor(png)));
    let over = app.layout_pos(tab);
    app.edit_pos(png, Some(over));
    app.snap_layout(png, over);
    app.drop_at(png);
    assert_ne!(app.doc.mirror.pos(png), Some(start_pos));

    app.apply_drop(id, Some((crate::card::DropEffect::Give, Some(crate::card_id::CardId::from(tab)))));
    assert_eq!(app.doc.mirror.pos(png), Some(start_pos));
    assert_eq!(app.doc.mirror.anchor(png), start_anchor);
    assert_eq!(app.layout_pos(png), start_pos);
}
