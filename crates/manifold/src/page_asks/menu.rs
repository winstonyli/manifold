//! The page menu (`Ask::Menu`): a right-click the engine holds until the app answers. `rows` turns the ask into rows,
//! each a label and what picking it does; they are drawn with the select list's `page_list`, anchored at the click.
//! A `PageCommand` is answered to the engine; everything else is the app's own, done after answering `Cancel`.

use super::*;
use crate::node_menu::JarRow;
use crate::page_tab_gate::page_tab_url_allowed;
use crate::settings::SearchEngine;
use crate::trail::history::Dir;
use manifold_view_protocol::{outside_scheme, scheme_for_log, MouseButton, PageCommand, SelectItem};

/// The longest label made from page text, program name or jar name, in characters.
pub(super) const LABEL_CHARS: usize = 60;
/// How much of the selection the "Search for" row shows.
const SEARCH_LABEL_CHARS: usize = 30;
/// How much of the selection a search takes: a longer one is no query.
const SEARCH_CHARS: usize = 2_000;

/// What picking a row does.
#[derive(Clone, Debug, PartialEq)]
enum Act {
    /// The engine runs it.
    Do(PageCommand),
    OpenTab(String),
    /// Swaps the rows for the list of jars.
    PickJar,
    /// Opens the ask's link on a jar (`None`: inheriting).
    OpenInJar(Option<NodeId>),
    Copy(String),
    Launch(String),
    Back,
    Forward,
    Reload,
    Print,
    Inspect,
}

/// One row: `act` is `None` for a section header.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    label: String,
    act: Option<Act>,
}

/// What the app knows that decides which rows exist.
struct Env {
    /// The program that opens the link's scheme, `None` for no link, a scheme nothing opens, or a link a page keeps.
    program: Option<String>,
    back: bool,
    forward: bool,
    /// The engine takes part in jars (`Tag::Jars`).
    jars: bool,
    /// `Tag::Print`.
    print: bool,
    /// `Tag::DevTools`.
    devtools: bool,
    /// Where "Search for" goes.
    search: SearchEngine,
}

/// An open menu's state between frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MenuUi {
    /// The highlighted row.
    row: Option<u32>,
    /// The rows are the list of jars, not the menu.
    jars: bool,
    /// The program that opens the link's scheme, looked up once when the menu arrives (`AskUi::keep_program`).
    pub(crate) program: Option<String>,
}

impl MenuUi {
    /// The highlighted row.
    pub(crate) fn row(&self) -> Option<u32> {
        self.row
    }
}

/// Zero-width and direction marks (U+200B-200F, U+202A-202E, U+2060, U+2066-2069): they draw nothing, and could make a
/// label read otherwise than its characters.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}' | '\u{2066}'..='\u{2069}')
}

/// `text` on one line: the invisible marks dropped, every run of blanks and control characters one space, trimmed, at
/// most `max` characters. Page text, a program's name and a jar's name all pass here before they are a label.
pub(super) fn one_line(text: &str, max: usize) -> String {
    let text: String = text.chars().filter(|&c| !is_invisible(c)).collect();
    let words = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty());
    words.collect::<Vec<_>>().join(" ").chars().take(max).collect::<String>().trim_end().to_owned()
}

fn header(label: &str) -> Row {
    Row { label: label.to_owned(), act: None }
}

fn row(label: impl Into<String>, act: Act) -> Row {
    Row { label: label.into(), act: Some(act) }
}

/// The menu for `ask`, in the order of the spec's table: Link, Image, Text, else Page. A row for a `PageCommand` shows
/// only if the engine can run it. Every menu has a row to pick: the link and image sections have an address to copy.
fn rows(ask: &Ask, env: &Env) -> Vec<Row> {
    let Ask::Menu { link, image, selection, can, .. } = ask else { return Vec::new() };
    let can = |c: PageCommand| can.contains(&c);
    let mut out = Vec::new();
    if let Some(link) = link {
        out.push(header("Link"));
        match outside_scheme(link) {
            Some(scheme) => {
                let program = env.program.as_deref().filter(|_| !crate::page_asks::launch::refused_scheme(&scheme));
                if let Some(program) = program {
                    out.push(row(format!("Open in {}", one_line(program, LABEL_CHARS)), Act::Launch(link.clone())));
                }
                out.push(row("Copy Link Address", Act::Copy(link.clone())));
            }
            None => {
                out.push(row("Open in New Tab", Act::OpenTab(link.clone())));
                if env.jars {
                    out.push(row("Open in Another Jar...", Act::PickJar));
                }
                out.push(row("Copy Link Address", Act::Copy(link.clone())));
                if can(PageCommand::SaveLink) {
                    out.push(row("Save Link", Act::Do(PageCommand::SaveLink)));
                }
            }
        }
    }
    if let Some(image) = image {
        out.push(header("Image"));
        // A page's address, like a link's (`open_from_menu`), but a row that could only toast is left out.
        if page_tab_url_allowed(image) {
            out.push(row("Open Image in New Tab", Act::OpenTab(image.clone())));
        }
        if can(PageCommand::CopyImage) {
            out.push(row("Copy Image", Act::Do(PageCommand::CopyImage)));
        }
        out.push(row("Copy Image Address", Act::Copy(image.clone())));
        if can(PageCommand::SaveImage) {
            out.push(row("Save Image", Act::Do(PageCommand::SaveImage)));
        }
    }
    let query = one_line(selection, SEARCH_CHARS);
    if !query.is_empty() || can(PageCommand::Paste) {
        out.push(header("Text"));
        let commands = [
            ("Undo", PageCommand::Undo),
            ("Redo", PageCommand::Redo),
            ("Cut", PageCommand::Cut),
            ("Copy", PageCommand::Copy),
            ("Paste", PageCommand::Paste),
            ("Select All", PageCommand::SelectAll),
        ];
        out.extend(commands.into_iter().filter(|&(_, c)| can(c)).map(|(label, c)| row(label, Act::Do(c))));
        if !query.is_empty() {
            let label = format!("Search for \"{}\"", one_line(&query, SEARCH_LABEL_CHARS));
            out.push(row(label, Act::OpenTab(env.search.search_url(&query))));
        }
    }
    if out.is_empty() {
        out.push(header("Page"));
        for (on, label, act) in [(env.back, "Back", Act::Back), (env.forward, "Forward", Act::Forward)] {
            if on {
                out.push(row(label, act));
            }
        }
        out.push(row("Reload", Act::Reload));
        if env.print {
            out.push(row("Print", Act::Print));
        }
        if env.devtools {
            out.push(row("Inspect", Act::Inspect));
        }
    }
    out
}

fn items(rows: &[Row]) -> Vec<SelectItem> {
    rows.iter().map(|r| SelectItem { label: r.label.clone(), group: r.act.is_none(), enabled: true }).collect()
}

impl App {
    fn menu_env(&self, id: NodeId, program: Option<String>) -> Env {
        let kind = self.nodes.get(&id).and_then(|n| n.as_tab()).map(|t| t.tab.kind);
        let has = |tag| kind.is_some_and(|k| k.has(tag));
        let (back, forward) = self.trail_enabled(id);
        Env {
            program,
            back,
            forward,
            jars: has(crate::caps::Tag::Jars),
            print: has(crate::caps::Tag::Print),
            devtools: has(crate::caps::Tag::DevTools),
            search: self.settings.value.default_search_engine,
        }
    }

    /// The rows tab `id`'s menu shows now: its menu, or the jars it can open the link on, `Inherit` first.
    fn menu_rows(&self, id: NodeId, ask: &Ask, ui: &MenuUi) -> Vec<Row> {
        if ui.jars {
            let jars = self.jar_menu(id).map(|m| m.rows).unwrap_or_default();
            return jars
                .into_iter()
                // A jar's label already draws its stored name through `names::display_name`.
                .map(|JarRow { id, name: label, .. }| {
                    row(one_line(&label.to_string(), LABEL_CHARS), Act::OpenInJar(id))
                })
                .collect();
        }
        rows(ask, &self.menu_env(id, ui.program.clone()))
    }

    /// The labels of tab `id`'s menu (`EXPORTSTATE`).
    pub(crate) fn menu_labels(&self, id: NodeId, ask: &Ask, ui: &MenuUi) -> Vec<String> {
        self.menu_rows(id, ask, ui).into_iter().map(|r| r.label).collect()
    }

    /// Draws tab `id`'s front menu at the click (`pane` is where the page is drawn) and carries out the row picked.
    /// Does nothing when the front ask is not a menu. `keys` is whether it owns the keyboard.
    pub(crate) fn build_page_menu(&mut self, ui: &mut egui::Ui, id: NodeId, pane: egui::Rect, keys: bool) {
        let ppp = self.ppp() as f32;
        let Some(front) = self.nodes.get(&id).and_then(|n| n.as_tab()).and_then(|t| t.tab.asks.front()) else { return };
        let (Ask::Menu { at, link, .. }, AskUi::Menu(state)) = (&front.ask, &front.ui) else { return };
        let (at, link, mut state) = (*at, link.clone(), state.clone());
        let rows = self.menu_rows(id, &front.ask, &state);
        let area_id = format!("page_ask_{id}_{:?}", front.origin);
        // A point from the engine, drawn in the pane whatever it says. The anchor is one point square: the list's own
        // check cancels an empty one.
        let finite = |v: f64| if v.is_finite() { v as f32 } else { 0.0 };
        let click = pane.min + egui::vec2(finite(at.0), finite(at.1)) / ppp;
        let x = click.x.clamp(pane.left(), (pane.right() - 1.0).max(pane.left()));
        let y = click.y.clamp(pane.top(), (pane.bottom() - 1.0).max(pane.top()));
        let anchor = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(1.0, 1.0));
        let result = page_list(ui, &area_id, anchor, pane, &items(&rows), &mut state.row, keys);
        let act = match result {
            Some(Some(i)) => rows.get(i as usize).and_then(|r| r.act.clone()),
            _ => None,
        };
        if act == Some(Act::PickJar) {
            state = MenuUi { row: None, jars: true, ..state };
        }
        if let Some(AskUi::Menu(held)) =
            self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()).and_then(|t| t.tab.asks.front_mut()).map(|a| &mut a.ui)
        {
            *held = state;
        }
        match (result, act) {
            (None, _) | (_, Some(Act::PickJar)) => {}
            (_, Some(Act::Do(command))) => self.answer_page_ask(id, Answer::Do(command)),
            (Some(Some(_)), Some(act)) => {
                self.answer_page_ask(id, Answer::Cancel);
                self.run_menu_act(ui.ctx(), id, act, link.as_deref());
            }
            _ => {
                self.answer_page_ask(id, Answer::Cancel);
                // A right-click on the page outside the list: the page never saw it, so it gets it now and opens its
                // own menu. A left click or Escape only closes this one.
                let list = ui.ctx().memory(|m| m.area_rect(egui::Id::new(&area_id)));
                let secondary = ui.input(|i| {
                    let p = &i.pointer;
                    (p.button_clicked(egui::PointerButton::Secondary)
                        || p.button_pressed(egui::PointerButton::Secondary))
                    .then(|| p.interact_pos())
                    .flatten()
                });
                if let Some(pos) = secondary.filter(|p| pane.contains(*p) && !list.is_some_and(|l| l.contains(*p))) {
                    self.click_page(id, (pos - pane.min).to_pos2(), MouseButton::Right);
                }
            }
        }
    }

    /// Carries out an app row after the engine's ask was answered `Cancel`. The user's own pick: it neither needs a
    /// turn nor spends one.
    fn run_menu_act(&mut self, ctx: &egui::Context, id: NodeId, act: Act, link: Option<&str>) {
        match act {
            Act::OpenTab(url) => self.open_from_menu(id, &url, None),
            Act::OpenInJar(jar) => {
                if let Some(link) = link {
                    self.open_from_menu(id, link, Some(jar));
                }
            }
            Act::Copy(text) => ctx.copy_text(text),
            Act::Launch(url) => self.launch_link(&url),
            Act::Back => self.navigate_history(id, Dir::Back),
            Act::Forward => self.navigate_history(id, Dir::Forward),
            Act::Reload => self.reload_tab(id),
            Act::Print => self.print_tab(id),
            Act::Inspect => self.open_devtools(id),
            Act::Do(_) | Act::PickJar => {}
        }
    }

    /// A page's address as a new tab of `id`, on `jar` when one was picked. It came from the page: no `file:` or
    /// `javascript:` tab (`page_tab_url_allowed`).
    fn open_from_menu(&mut self, id: NodeId, url: &str, jar: Option<Option<NodeId>>) {
        if !page_tab_url_allowed(url) {
            // The scheme only: the rest is page content (a `data:` or `javascript:` body).
            self.queue_toast(match scheme_for_log(url) {
                Some(scheme) => format!("Can't open a {scheme}: link in a new tab"),
                None => "Can't open this link in a new tab".to_string(),
            });
        } else if let Some(jar) = jar {
            self.spawn_tab_in_jar(id, url, jar);
        } else {
            self.spawn_tab_from(id, url, None);
        }
    }

    /// Hands `url` to the program that owns its scheme, or says why not.
    fn launch_link(&mut self, url: &str) {
        let Some(scheme) = outside_scheme(url) else { return };
        let program = !crate::page_asks::launch::refused_scheme(&scheme) && self.outside_program(&scheme).is_some();
        match crate::page_asks::launch::unopenable_toast(&scheme, program) {
            Some(toast) => self.queue_toast_once(toast),
            None => self.open_outside(crate::outside::Target::Link(url.to_owned())),
        }
    }
}

#[cfg(test)]
mod tests;
