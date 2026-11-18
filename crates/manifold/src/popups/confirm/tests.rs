use super::*;

#[test]
fn the_download_confirm_names_the_view_and_its_size() {
    use crate::process_manager::ViewKind;
    let size = crate::view_info::megabytes(93_000_000);
    assert_eq!(super::download_confirm_title("Download", ViewKind::Servo, &size), "Download Servo, 93 MB?");
}

/// The confirm's main button is filled rust when it destroys something and gold when it doesn't, and only the
/// gold one opens focused (so Enter confirms it).
#[test]
fn a_confirm_fills_its_main_button_by_what_it_does() {
    let fills = |destructive: bool| {
        let ctx = crate::theme::testutil::ctx(true);
        let input = |frame: usize| egui::RawInput {
            time: Some(frame as f64),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))),
            ..Default::default()
        };
        let mut shapes = Vec::new();
        for frame in 0..4 {
            let mut out = ctx.run_ui(input(frame), |ui| {
                super::confirm_dialog(ui, opts("t", "Go", destructive));
            });
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        let mut colors = Vec::new();
        for clipped in &shapes {
            if let egui::Shape::Rect(rect) = &clipped.shape {
                colors.push(rect.fill);
            }
        }
        (colors, ctx.memory(|m| m.focused().is_some()))
    };
    let ((rust, rust_focused), (gold, gold_focused)) = (fills(true), fills(false));
    assert!(gold_focused && !rust_focused, "focus: gold {gold_focused}, rust {rust_focused}");
    let v = crate::theme::testutil::ctx(true).global_style().visuals.clone();
    let (danger, accent) = (crate::theme::danger(&v), crate::theme::accent(&v));
    assert!(rust.contains(&danger) && !rust.contains(&accent), "{rust:?}");
    assert!(gold.contains(&accent) && !gold.contains(&danger), "{gold:?}");
}

#[test]
fn download_detail_warns_only_when_libraries_are_missing() {
    assert!(!super::download_detail(ViewKind::Cef, &[]).contains("Missing"));
    let d = super::download_detail(ViewKind::Cef, &["libnss3.so", "libnspr4.so"]);
    assert!(d.contains("Missing system libraries: libnss3.so, libnspr4.so."), "{d}");
    assert!(d.ends_with("Blink (CEF) will not start."), "{d}");
}

#[test]
fn the_webkit_download_says_what_wsl_needs_and_the_others_do_not() {
    let d = super::download_detail(ViewKind::Webkit, &[]);
    assert!(d.contains("Ubuntu") && d.contains("xvfb-run") && d.contains("WebKitGTK") && d.contains("Not included"));
    assert!(!super::download_detail(ViewKind::Servo, &[]).contains("WSL"));
}

/// A confirm opens only while none is up; it never replaces one.
#[test]
fn a_confirm_opens_only_while_none_is_up() {
    let mut app = App::default();
    let jar = crate::jar::defs::JarConfirm::Clear(crate::store::model::NodeId {
        actor: crate::store::model::ActorId(1),
        counter: 1,
    });
    assert!(app.offer_confirm(Confirm::Jar(jar)));
    assert!(!app.offer_confirm(Confirm::SessionDelete("work".into())), "another kind is up");
    assert!(!app.offer_confirm(Confirm::Jar(jar)), "its own kind is up");
    assert_eq!(app.confirm, Some(Confirm::Jar(jar)));
    app.confirm = None;
    assert!(app.offer_confirm(Confirm::SessionDelete("work".into())));
}

/// A staged session import is a confirm like the rest: it owns the keyboard and a second one is refused.
#[test]
fn a_staged_import_is_a_confirm() {
    let mut app = App::default();
    assert!(!app.modal_open());
    assert!(app.offer_confirm(Confirm::Import(Box::default())));
    assert!(app.modal_open() && app.confirm_open());
    assert!(!app.offer_confirm(Confirm::SessionDelete("work".into())));
    let (title, detail, button, destructive) = app.confirm_text(&Confirm::Import(Box::default())).unwrap();
    assert_eq!((title.as_str(), button, destructive), ("Import Session?", "Import", true));
    assert!(detail.contains("Importing: 0 tabs"), "{detail}");
}

/// Escape on any confirm answers the confirm only: Settings stays open behind it.
#[test]
fn escape_on_a_confirm_keeps_settings_open() {
    let ctx = crate::theme::testutil::ctx(true);
    for confirm in [Confirm::SessionDelete("work".into()), Confirm::View(ViewConfirm::Remove(ViewKind::Servo))] {
        let mut app = App { view_mode: ViewMode::Settings, confirm: Some(confirm), ..App::default() };
        let key = egui::Key::Escape;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 1000.0))),
            events: vec![egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut full = ctx.run_ui(raw, |ui| app.build_settings_page(ui));
        full.textures_delta.clear();
        assert_eq!(app.view_mode, ViewMode::Settings, "{:?}", app.confirm);
    }
}

fn opts<'a>(area_id: &'a str, ok: &'a str, destructive: bool) -> DialogOptions<'a> {
    DialogOptions {
        area_id,
        title: "Title".into(),
        detail: "Detail",
        ok,
        cancel: Some("Cancel"),
        destructive,
        text: None,
        centre: None,
        keys: true,
    }
}

fn frame(ctx: &egui::Context, n: usize, events: Vec<egui::Event>, ui: impl FnMut(&mut egui::Ui)) {
    let raw = egui::RawInput {
        time: Some(n as f64),
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, ui);
    out.textures_delta.clear();
}

/// Runs frames 0..4 with no input, then one with `events`, returning what the dialog answered on the last.
fn answer_after(mut make: impl FnMut() -> DialogOptions<'static>, events: Vec<egui::Event>) -> Option<bool> {
    let ctx = crate::theme::testutil::ctx(true);
    for n in 0..4 {
        frame(&ctx, n, vec![], |ui| {
            confirm_dialog(ui, make());
        });
    }
    let mut got = None;
    frame(&ctx, 4, events, |ui| got = confirm_dialog(ui, make()));
    got
}

#[test]
fn a_page_dialog_centres_in_its_pane() {
    let ctx = crate::theme::testutil::ctx(true);
    let pane = egui::Rect::from_min_size(egui::pos2(300.0, 40.0), egui::vec2(260.0, 300.0));
    for n in 0..4 {
        frame(&ctx, n, vec![], |ui| {
            let mut o = opts("page", "OK", false);
            o.centre = Some(pane);
            confirm_dialog(ui, o);
        });
    }
    let rect = ctx.memory(|m| m.area_rect(egui::Id::new("page"))).expect("the area was shown");
    assert!((rect.center() - pane.center()).length() < 1.0, "{rect:?} in {pane:?}");
}

#[test]
fn escape_cancels_and_enter_confirms() {
    use crate::theme::testutil::key_event;
    assert_eq!(answer_after(|| opts("e", "Go", false), vec![key_event(egui::Key::Escape)]), Some(false));
    assert_eq!(answer_after(|| opts("e", "Go", false), vec![key_event(egui::Key::Enter)]), Some(true));
    assert_eq!(answer_after(|| opts("e", "Go", false), vec![]), None);
    // A destructive confirm is never confirmed by a stray Enter.
    assert_eq!(answer_after(|| opts("e", "Go", true), vec![key_event(egui::Key::Enter)]), None);
    // Without `keys` the dialog leaves both keys alone.
    let quiet = || DialogOptions { keys: false, ..opts("e", "Go", false) };
    assert_eq!(answer_after(quiet, vec![crate::theme::testutil::key_event(egui::Key::Escape)]), None);
    assert_eq!(answer_after(quiet, vec![crate::theme::testutil::key_event(egui::Key::Enter)]), None);
}

#[test]
fn escape_confirms_an_alert() {
    use crate::theme::testutil::key_event;
    let alert = || DialogOptions { cancel: None, ..opts("a", "OK", false) };
    assert_eq!(answer_after(alert, vec![key_event(egui::Key::Escape)]), Some(true));
}

#[test]
fn a_prompt_returns_its_field() {
    use crate::theme::testutil::key_event;
    let ctx = crate::theme::testutil::ctx(true);
    let mut text = String::from("start");
    let id = egui::Id::new(("p", "field"));
    for n in 0..4 {
        frame(&ctx, n, vec![], |ui| {
            confirm_dialog(ui, DialogOptions { text: Some(&mut text), ..opts("p", "OK", false) });
        });
    }
    assert!(ctx.memory(|m| m.has_focus(id)), "the field opens focused");
    let range = egui::TextEdit::load_state(&ctx, id).and_then(|s| s.cursor.char_range()).expect("a cursor");
    let (p, s) = (range.primary.index, range.secondary.index);
    assert_eq!((usize::from(p), usize::from(s)), (5, 0), "its text is selected");
    let mut got = None;
    frame(&ctx, 4, vec![egui::Event::Text("x".into()), key_event(egui::Key::Enter)], |ui| {
        got = confirm_dialog(ui, DialogOptions { text: Some(&mut text), ..opts("p", "OK", false) });
    });
    assert_eq!(got, Some(true));
    assert_eq!(text, "x", "typing replaced the selection");
}

/// Enter means the focused button: Tab from the main button to Cancel (or Stay), and Enter cancels.
#[test]
fn enter_on_a_focused_cancel_cancels() {
    use crate::theme::testutil::key_event;
    for (ok, cancel) in [("Go", "Cancel"), ("Leave", "Stay")] {
        let ctx = crate::theme::testutil::ctx(true);
        let make = || DialogOptions { cancel: Some(cancel), ..opts("c", ok, false) };
        for n in 0..4 {
            frame(&ctx, n, vec![], |ui| {
                confirm_dialog(ui, make());
            });
        }
        let mut got = None;
        frame(&ctx, 4, vec![key_event(egui::Key::Tab)], |ui| got = confirm_dialog(ui, make()));
        assert_eq!(got, None, "Tab only moves focus");
        frame(&ctx, 5, vec![], |ui| got = confirm_dialog(ui, make()));
        frame(&ctx, 6, vec![key_event(egui::Key::Enter)], |ui| got = confirm_dialog(ui, make()));
        assert_eq!(got, Some(false), "Enter on {cancel}");
    }
}

/// A prompt that waited without the keyboard focuses and selects its field on the first frame it has it.
#[test]
fn a_waiting_prompt_focuses_when_it_gets_keys() {
    use crate::theme::testutil::key_event;
    let ctx = crate::theme::testutil::ctx(true);
    let mut text = String::from("start");
    let id = egui::Id::new(("w", "field"));
    for n in 0..4 {
        frame(&ctx, n, vec![], |ui| {
            confirm_dialog(ui, DialogOptions { text: Some(&mut text), keys: false, ..opts("w", "OK", false) });
        });
    }
    assert!(!ctx.memory(|m| m.has_focus(id)), "no focus while waiting");
    for n in 4..7 {
        frame(&ctx, n, vec![], |ui| {
            confirm_dialog(ui, DialogOptions { text: Some(&mut text), ..opts("w", "OK", false) });
        });
    }
    assert!(ctx.memory(|m| m.has_focus(id)), "focused once it has keys");
    let mut got = None;
    frame(&ctx, 7, vec![egui::Event::Text("x".into()), key_event(egui::Key::Enter)], |ui| {
        got = confirm_dialog(ui, DialogOptions { text: Some(&mut text), ..opts("w", "OK", false) });
    });
    assert_eq!((got, text.as_str()), (Some(true), "x"), "typing replaced the selection");
}
