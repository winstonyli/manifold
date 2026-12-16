use super::*;
use crate::theme::testutil::key_event as key;

const SCREEN: egui::Vec2 = egui::vec2(800.0, 600.0);

fn screen() -> egui::Rect {
    egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)
}

fn item(label: &str, group: bool, enabled: bool) -> SelectItem {
    SelectItem { label: label.into(), group, enabled }
}

fn plain(n: usize) -> Vec<SelectItem> {
    (0..n).map(|i| item(&format!("item {i}"), false, true)).collect()
}

/// One list on its own context: `frame` draws it once and returns what it answered.
struct Rig {
    ctx: egui::Context,
    anchor: egui::Rect,
    items: Vec<SelectItem>,
    row: Option<u32>,
}

impl Rig {
    fn new(anchor: egui::Rect, items: Vec<SelectItem>, row: Option<u32>) -> Rig {
        Rig { ctx: crate::theme::testutil::ctx(true), anchor, items, row }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> Option<Option<u32>> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            events,
            ..Default::default()
        };
        let mut answer = None;
        let (anchor, items, row) = (self.anchor, &self.items, &mut self.row);
        let mut output =
            self.ctx.run_ui(input, |ui| answer = page_list(ui, "list", anchor, screen(), items, row, true));
        output.textures_delta.clear();
        answer
    }

    /// Opens it: a few frames with nothing happening, so its size is known.
    fn open(&mut self) {
        for _ in 0..3 {
            assert_eq!(self.frame(vec![]), None);
        }
    }

    fn area(&self) -> egui::Rect {
        self.ctx.memory(|m| m.area_rect(egui::Id::new("list"))).expect("the list is drawn")
    }

    /// The centre of item `i`'s row (the frame's margin, then `ROW_HEIGHT` each; no scrolling).
    fn row_centre(&self, i: usize) -> egui::Pos2 {
        let top = self.area().top() + 5.0;
        egui::pos2(self.area().center().x, top + (i as f32 + 0.5) * ROW_HEIGHT)
    }

    fn click(&mut self, at: egui::Pos2) -> Option<Option<u32>> {
        self.frame(vec![egui::Event::PointerMoved(at)]);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![button(true), button(false)])
    }

    fn press(&mut self, k: egui::Key) -> Option<Option<u32>> {
        self.frame(vec![key(k)])
    }
}

fn anchor_at(y: f32) -> egui::Rect {
    egui::Rect::from_min_size(egui::pos2(100.0, y), egui::vec2(120.0, 24.0))
}

#[test]
fn the_list_opens_under_the_element_and_flips_above_when_it_does_not_fit() {
    let mut below = Rig::new(anchor_at(100.0), plain(5), None);
    below.open();
    assert!(below.area().top() >= below.anchor.bottom() - 1.0, "under: {:?}", below.area());

    let mut above = Rig::new(anchor_at(520.0), plain(10), None);
    above.open();
    assert!(above.area().bottom() <= above.anchor.top() + 1.0, "above: {:?}", above.area());

    let mut fits = Rig::new(anchor_at(500.0), plain(2), None);
    fits.open();
    assert!(fits.area().top() >= fits.anchor.bottom() - 1.0, "two rows fit below: {:?}", fits.area());
}

#[test]
fn it_is_at_least_as_wide_as_the_element() {
    let anchor = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(300.0, 24.0));
    let mut rig = Rig::new(anchor, vec![item("a", false, true)], None);
    rig.open();
    assert!(rig.area().width() >= 300.0, "{:?}", rig.area());
}

#[test]
fn twenty_rows_show_and_the_rest_scroll() {
    let mut rig = Rig::new(anchor_at(10.0), plain(60), None);
    rig.open();
    let height = rig.area().height();
    assert!((20.0 * ROW_HEIGHT..21.0 * ROW_HEIGHT + 20.0).contains(&height), "{height} {:?}", rig.area());
    let mut few = Rig::new(anchor_at(10.0), plain(3), None);
    few.open();
    assert!(few.area().height() < 4.0 * ROW_HEIGHT + 20.0, "{:?}", few.area());
}

#[test]
fn keys_move_the_highlight_past_headers_and_disabled_items() {
    use egui::Key::*;
    let mut items = vec![item("G", true, true), item("a", false, true), item("b", false, false)];
    items.extend([item("c", false, true), item("H", true, true), item("d", false, true)]);
    let mut rig = Rig::new(anchor_at(10.0), items, None);
    rig.open();
    for (k, row) in [
        (ArrowDown, 1),
        (ArrowDown, 3),
        (ArrowDown, 5),
        (ArrowDown, 5),
        (ArrowUp, 3),
        (ArrowUp, 1),
        (ArrowUp, 1),
        (End, 5),
        (Home, 1),
        (PageDown, 5),
        (PageUp, 1),
    ] {
        assert_eq!(rig.press(k), None);
        assert_eq!(rig.row, Some(row), "after {k:?}");
    }
    rig.press(ArrowDown);
    assert_eq!(rig.press(Enter), Some(Some(3)), "Enter picks the highlight");
    assert_eq!(rig.press(Escape), Some(None), "Escape cancels");

    let mut none = Rig::new(anchor_at(10.0), plain(3), None);
    none.open();
    assert_eq!(none.press(Enter), None, "no highlight, nothing to pick");
}

#[test]
fn page_keys_step_twenty_rows() {
    let mut rig = Rig::new(anchor_at(10.0), plain(60), Some(0));
    rig.open();
    rig.press(egui::Key::PageDown);
    assert_eq!(rig.row, Some(20));
    rig.press(egui::Key::PageDown);
    rig.press(egui::Key::PageDown);
    assert_eq!(rig.row, Some(59), "stops at the end");
    rig.press(egui::Key::PageUp);
    assert_eq!(rig.row, Some(39));
}

#[test]
fn a_click_picks_and_a_click_outside_cancels() {
    let mut rig = Rig::new(anchor_at(10.0), plain(5), None);
    rig.open();
    let at = rig.row_centre(2);
    assert_eq!(rig.click(at), Some(Some(2)));

    let mut rig = Rig::new(anchor_at(10.0), plain(5), None);
    rig.open();
    assert_eq!(rig.click(egui::pos2(700.0, 500.0)), Some(None));
}

#[test]
fn a_header_or_disabled_row_cannot_be_picked() {
    let items = vec![item("G", true, true), item("off", false, false), item("ok", false, true)];
    let mut rig = Rig::new(anchor_at(10.0), items, None);
    rig.open();
    let (header, disabled) = (rig.row_centre(0), rig.row_centre(1));
    assert_eq!(rig.click(header), None, "a header");
    assert_eq!(rig.click(disabled), None, "a disabled item");
    assert_eq!(rig.row, None, "and neither takes the highlight");
}

#[test]
fn the_selected_item_is_highlighted_on_open() {
    let mut rig = Rig::new(anchor_at(10.0), plain(60), Some(45));
    rig.open();
    assert_eq!(rig.row, Some(45));
    assert_eq!(rig.press(egui::Key::Enter), Some(Some(45)));
}

#[test]
fn rows_are_labelled_buttons() {
    let mut rig = Rig::new(anchor_at(10.0), plain(3), None);
    rig.ctx.enable_accesskit();
    let input =
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)), ..Default::default() };
    let (anchor, items, row) = (rig.anchor, &rig.items, &mut rig.row);
    let mut output = rig.ctx.run_ui(input, |ui| {
        page_list(ui, "list", anchor, screen(), items, row, true);
    });
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.expect("accesskit is on");
    let names: Vec<String> = update.nodes.iter().filter_map(|(_, n)| n.label().map(str::to_owned)).collect();
    assert!(names.iter().any(|n| n == "item 1"), "{names:?}");
}

#[test]
fn a_release_on_the_element_keeps_the_list_open() {
    let mut rig = Rig::new(anchor_at(100.0), plain(5), None);
    let on_element = rig.anchor.center();
    let button = |pressed| egui::Event::PointerButton {
        pos: on_element,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    // The list's first frame carries the opening press at the latest (it opens on the page's answer to that press).
    assert_eq!(rig.frame(vec![egui::Event::PointerMoved(on_element), button(true)]), None, "the opening press");
    rig.open();
    assert_eq!(rig.frame(vec![button(false)]), None, "the release that follows the opening press");
    assert_eq!(rig.click(egui::pos2(700.0, 500.0)), Some(None), "a click elsewhere still cancels");
}

/// A new press on the element closes its open list, as a browser's own does; the page doesn't get it (an ask holds
/// the page's pointer), so nothing reopens it.
#[test]
fn a_second_press_on_the_element_closes_the_list() {
    let mut rig = Rig::new(anchor_at(100.0), plain(5), None);
    rig.open();
    assert_eq!(rig.click(rig.anchor.center()), Some(None));
}
