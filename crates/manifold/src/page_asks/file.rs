//! A file ask on the app side: the cards of the tab's own level it may take (`App::file_candidates`), the modal that
//! lists them beside the app's own picker (`build_file_ask`) and the answer (`answer_file_ask`), which writes a note
//! or an inline Json card to a temp file first. Not guarded: the user picks what the page gets, so a stray click
//! hands it nothing it was not asked for.

use super::passkey::host_label;
use super::*;
use crate::process_manager::{AskOrigin, AskUi};
use std::path::{Path, PathBuf};

/// Whether a file called `file_name` of type `mime` fits `accept` (lower-cased tokens): an empty list takes any; a
/// ".ext" token takes that extension, ignoring case; "type/*" takes that MIME type; any other token the MIME exactly.
pub(crate) fn accepts(accept: &[String], file_name: &str, mime: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    let token_fits = |token: &String| match (token.strip_suffix("/*"), token.starts_with('.')) {
        (Some(kind), _) => mime.split_once('/').is_some_and(|(k, _)| k.eq_ignore_ascii_case(kind)),
        (None, true) => name.ends_with(&token.to_ascii_lowercase()),
        (None, false) => token.eq_ignore_ascii_case(mime),
    };
    accept.is_empty() || accept.iter().any(token_fits)
}

/// Where a row's file comes from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FileSource {
    /// A card's file, as it is.
    Path(PathBuf),
    /// A card with no file (a note, an inline Json document): written to a temp file as `<name>.<ext>` when chosen.
    Text { node: NodeId, name: String, ext: &'static str },
}

/// One card a file ask lists.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FileRow {
    pub(crate) label: String,
    pub(crate) source: FileSource,
}

/// A file ask's state between frames: its rows (frozen on the first frame), which are picked (a multiple ask) and
/// the highlighted row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FileUi {
    pub(crate) rows: Vec<FileRow>,
    pub(crate) picked: Vec<bool>,
    pub(crate) row: Option<usize>,
}

/// Where temp files for `Text` rows go: one folder per card in this one, swept at startup
/// (`process_manager::sweep_ask_files`).
pub(crate) fn ask_files_dir() -> PathBuf {
    std::env::temp_dir().join("manifold-ask-files")
}

/// Writes `text` to `<dir>/<node>/<name cleaned to [A-Za-z0-9 ._-]; "untitled" if nothing is left>.<ext>` and returns
/// its path.
pub(crate) fn text_file(dir: &Path, node: NodeId, name: &str, ext: &str, text: &str) -> std::io::Result<PathBuf> {
    let clean: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || " ._-".contains(*c)).take(80).collect();
    let stem = if clean.is_empty() { "untitled" } else { &clean };
    let folder = dir.join(node.to_string());
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(format!("{stem}.{ext}"));
    std::fs::write(&path, text)?;
    Ok(path)
}

/// What the dialog's user did in one frame.
enum Act {
    Pick(usize),
    Toggle(usize),
    Upload,
    Disk,
    Cancel,
}

const DISK_LABEL: &str = "Choose from disk…";
const FOLDER_LABEL: &str = "Choose folder…";

/// The window the picker is a child of, for rfd's `set_parent`.
#[cfg(windows)]
struct Parent(std::num::NonZeroIsize);

#[cfg(windows)]
impl raw_window_handle::HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let raw = raw_window_handle::RawWindowHandle::Win32(raw_window_handle::Win32WindowHandle::new(self.0));
        // SAFETY: the handle is the app window's, which outlives the picker call that borrows it.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) })
    }
}

#[cfg(windows)]
impl raw_window_handle::HasDisplayHandle for Parent {
    fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Ok(raw_window_handle::DisplayHandle::windows())
    }
}

/// A card's label: its name as the display rule shows it, else `fallback`.
fn card_name(app: &App, id: NodeId, fallback: &str) -> String {
    crate::names::to_plain(&crate::names::display_name(app.doc.mirror.name(id), fallback))
}

impl App {
    /// The row card `id` makes if `accept` takes it: a file card as its file (its type is what its first bytes say), a
    /// note as Markdown, an inline Json card as JSON.
    pub(crate) fn file_row(&self, id: NodeId, accept: &[String]) -> Option<FileRow> {
        let runtime = &self.nodes.get(&id)?.runtime;
        if let Some(path) = runtime.file_path() {
            let path = PathBuf::from(path);
            let file_name = path.file_name()?.to_string_lossy().into_owned();
            let mime = crate::content::sniff(&crate::content::read_head(&path).ok()?, &file_name);
            let label = card_name(self, id, &file_name);
            return accepts(accept, &file_name, mime).then_some(FileRow { label, source: FileSource::Path(path) });
        }
        let (name, ext, mime) = match runtime {
            Runtime::Note(_) => {
                let first = self.note_text(id).lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Note");
                (card_name(self, id, &first.chars().take(40).collect::<String>()), "md", "text/markdown")
            }
            _ if runtime.json_is_inline() => (card_name(self, id, "Json"), "json", "application/json"),
            _ => return None,
        };
        accepts(accept, &format!("{name}.{ext}"), mime)
            .then(|| FileRow { label: name.clone(), source: FileSource::Text { node: id, name, ext } })
    }

    /// The cards of tab `tab`'s own level (its group's members, or the top level) that `accept` takes, in level order.
    pub(crate) fn file_candidates(&self, tab: NodeId, accept: &[String]) -> Vec<FileRow> {
        let group = self.doc.mirror.group(tab);
        let level = self.node_order.iter().filter(|&&id| id != tab && self.doc.mirror.group(id) == group);
        level.filter_map(|&id| self.file_row(id, accept)).collect()
    }

    /// The files dropping `unit` on tab `tab` gives its front file ask (`DropEffect::Give`): each card must be one of
    /// `file_candidates` (same level, taken by the ask's `accept`), and the ask a file one, not a folder, taking
    /// several when the unit is more than one.
    pub(crate) fn give_sources(&self, tab: NodeId, unit: &[NodeId]) -> Option<Vec<FileSource>> {
        let front = self.nodes.get(&tab)?.as_tab()?.tab.asks.front()?;
        let (AskOrigin::Host(_), Ask::File { accept, multiple, folder: false }) = (front.origin, &front.ask) else {
            return None;
        };
        if unit.is_empty() || (unit.len() > 1 && !*multiple) {
            return None;
        }
        let group = self.doc.mirror.group(tab);
        unit.iter()
            .map(|&id| {
                let same_level = id != tab && self.doc.mirror.group(id) == group;
                same_level.then(|| self.file_row(id, accept)).flatten().map(|row| row.source)
            })
            .collect()
    }

    /// Whether dropping the drag of `dragged` on tab `tab` gives its front file ask its files: `give_sources`' check,
    /// kept for the drag (`GraphInteraction::give_verdict`) because it sniffs each file card's head from disk, and the
    /// preview asks every frame.
    pub(crate) fn drop_gives(&self, dragged: CardId, tab: NodeId) -> bool {
        let Some(AskOrigin::Host(ask)) =
            self.nodes.get(&tab).and_then(|n| n.as_tab()).and_then(|t| t.tab.asks.front()).map(|a| a.origin)
        else {
            return false;
        };
        let key = (dragged, tab, ask);
        if let Some((cached, verdict)) = self.interaction.give_verdict.get() {
            if cached == key {
                return verdict;
            }
        }
        let verdict = self.give_sources(tab, &self.drag_unit(dragged, CardId::from(tab))).is_some();
        self.interaction.give_verdict.set(Some((key, verdict)));
        verdict
    }

    /// What a `Text` row writes: a note's text, an inline Json card's document.
    fn text_of(&self, node: NodeId) -> Option<String> {
        match &self.nodes.get(&node)?.runtime {
            Runtime::Note(_) => Some(self.note_text(node).to_owned()),
            Runtime::Json(p) => serde_json::to_string_pretty(&*p.value).ok(),
            _ => None,
        }
    }

    /// Answers tab `tab`'s front file ask with `rows`, writing each `Text` row under `dir` first. A write that fails,
    /// or no rows, answers `Cancel`.
    pub(crate) fn answer_file_ask(&mut self, tab: NodeId, rows: &[FileSource], dir: &Path) {
        let path_of = |row: &FileSource| match row {
            FileSource::Path(path) => Some(path.clone()),
            FileSource::Text { node, name, ext } => {
                text_file(dir, *node, name, ext, &self.text_of(*node)?).map_err(|e| eprintln!("file ask: {e}")).ok()
            }
        };
        let paths: Option<Vec<String>> =
            rows.iter().map(|row| path_of(row).map(|p| p.to_string_lossy().into_owned())).collect();
        let answer = match paths {
            Some(paths) if !paths.is_empty() => Answer::Files(paths),
            _ => Answer::Cancel,
        };
        self.answer_page_ask(tab, answer);
    }

    /// Opens the app's own picker over the app window and returns what the user chose (nothing on a cancel).
    fn pick_from_disk(&self, multiple: bool, folder: bool) -> Vec<String> {
        let dialog = rfd::FileDialog::new();
        #[cfg(windows)]
        let dialog = match self.page_input.native.owner_hwnd(self.headless).and_then(|h| isize::try_from(h).ok()) {
            Some(hwnd) => match std::num::NonZeroIsize::new(hwnd) {
                Some(hwnd) => dialog.set_parent(&Parent(hwnd)),
                None => dialog,
            },
            None => dialog,
        };
        let paths = match (folder, multiple) {
            (true, _) => dialog.pick_folder().into_iter().collect(),
            (false, true) => dialog.pick_files().unwrap_or_default(),
            (false, false) => dialog.pick_file().into_iter().collect(),
        };
        paths.iter().map(|p: &PathBuf| p.to_string_lossy().into_owned()).collect()
    }

    /// Draws tab `tab`'s front file ask in `pane` and answers what the user chose. `keys`: whether it owns the
    /// keyboard.
    pub(crate) fn build_file_ask(&mut self, ui: &mut egui::Ui, tab: NodeId, pane: egui::Rect, keys: bool) {
        let Some(front) = self.nodes.get(&tab).and_then(|n| n.as_tab()).and_then(|t| t.tab.asks.front()) else {
            return;
        };
        let (AskOrigin::Host(id), Ask::File { accept, multiple, folder }) = (front.origin, &front.ask) else { return };
        let (multiple, folder) = (*multiple, *folder);
        let mut state = match &front.ui {
            AskUi::File(Some(state)) => state.clone(),
            _ => {
                let rows = if folder { Vec::new() } else { self.file_candidates(tab, accept) };
                let row = (!multiple && !rows.is_empty()).then_some(0);
                FileUi { picked: vec![false; rows.len()], rows, row }
            }
        };
        let (host, _) = asker_host(None, &front.page);
        let asker = if host.is_empty() { "This page".to_owned() } else { host_label(&host) };
        let what = match (folder, multiple) {
            (true, _) => "a folder",
            (false, true) => "files",
            (false, false) => "a file",
        };
        let title = format!("{asker} asks for {what}");
        let disk = (!self.headless).then_some(if folder { FOLDER_LABEL } else { DISK_LABEL });
        let area_id = format!("page_ask_{tab}_Host({id})");
        let act = draw(ui, &area_id, pane, &title, &mut state, multiple, disk, keys);
        let Some(front) = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).and_then(|t| t.tab.asks.front_mut())
        else {
            return;
        };
        if let Some(Act::Toggle(i)) = act {
            state.picked[i] = !state.picked[i];
        }
        front.ui = AskUi::File(Some(state.clone()));
        let source = |i: usize| state.rows[i].source.clone();
        let dir = ask_files_dir();
        match act {
            Some(Act::Pick(i)) => self.answer_file_ask(tab, &[source(i)], &dir),
            Some(Act::Upload) => {
                let rows: Vec<FileSource> = (0..state.rows.len()).filter(|&i| state.picked[i]).map(source).collect();
                self.answer_file_ask(tab, &rows, &dir);
            }
            Some(Act::Disk) => {
                // A cancelled picker leaves the ask up.
                let paths = self.pick_from_disk(multiple, folder);
                if !paths.is_empty() {
                    self.answer_page_ask(tab, Answer::Files(paths));
                }
            }
            Some(Act::Cancel) => self.answer_page_ask(tab, Answer::Cancel),
            Some(Act::Toggle(_)) | None => {}
        }
    }
}

/// Draws the dialog as a modal centred in `pane` and returns what the user did this frame. `disk` is the label of the
/// picker's row, `None` where there is none (headless). With `keys`: Up and Down move the highlighted row, Enter takes
/// it (picks it, or toggles it in a multiple ask) when no button has focus, and Escape cancels.
#[allow(clippy::too_many_arguments, reason = "one dialog's whole input, drawn in one place")]
fn draw(
    ui: &mut egui::Ui,
    area_id: &str,
    pane: egui::Rect,
    title: &str,
    state: &mut FileUi,
    multiple: bool,
    disk: Option<&str>,
    keys: bool,
) -> Option<Act> {
    let ctx = ui.ctx().clone();
    let area = egui::Area::new(egui::Id::new(area_id))
        .order(egui::Order::Foreground)
        .constrain_to(pane)
        .fixed_pos(pane.center())
        .pivot(egui::Align2::CENTER_CENTER);
    let width = (pane.width() - crate::popups::DIALOG_MARGIN).clamp(0.0, crate::popups::DIALOG_WIDTH);
    let rows_height = (pane.height() - 220.0).max(60.0);
    let mut act = None;
    area.show(&ctx, |ui| {
        crate::theme::dialog_frame(ui).show(ui, |ui| {
            let inner = (width - 30.0).max(40.0);
            ui.set_max_width(inner);
            ui.set_min_width(240.0_f32.min(inner));
            ui.label(crate::theme::heading_text(ui.visuals(), title.to_owned()));
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(rows_height).auto_shrink(true).show(ui, |ui| {
                for (i, row) in state.rows.iter().enumerate() {
                    let on = if multiple { state.picked[i] } else { state.row == Some(i) };
                    if ui.selectable_label(on, &row.label).clicked() {
                        act = Some(if multiple { Act::Toggle(i) } else { Act::Pick(i) });
                    }
                }
            });
            if let Some(label) = disk {
                ui.add_space(4.0);
                if ui.button(label).clicked() {
                    act = Some(Act::Disk);
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if multiple {
                    let any = state.picked.iter().any(|&p| p);
                    let upload = ui.add_enabled_ui(any, |ui| crate::theme::primary_button(ui, "Upload")).inner;
                    if upload.clicked() {
                        act = Some(Act::Upload);
                    }
                }
                if ui.button("Cancel").clicked() {
                    act = Some(Act::Cancel);
                }
            });
        });
    });
    if ctx.will_discard() {
        return None;
    }
    if act.is_none() && keys {
        let none = egui::Modifiers::NONE;
        let unfocused = ctx.memory(|m| m.focused()).is_none();
        let (down, up, enter, escape) = ctx.input_mut(|i| {
            let step = i.count_and_consume_key(none, egui::Key::ArrowDown) as isize
                - i.count_and_consume_key(none, egui::Key::ArrowUp) as isize;
            let enter = unfocused && i.consume_key(none, egui::Key::Enter);
            (step.max(0), (-step).max(0), enter, i.consume_key(none, egui::Key::Escape))
        });
        let last = state.rows.len().saturating_sub(1);
        if !state.rows.is_empty() && (down != 0 || up != 0) {
            let at = state.row.unwrap_or(0) as isize + down - up;
            state.row = Some(at.clamp(0, last as isize) as usize);
        }
        act = match (escape, enter, state.row) {
            (true, _, _) => Some(Act::Cancel),
            (_, true, Some(i)) => Some(if multiple { Act::Toggle(i) } else { Act::Pick(i) }),
            _ => None,
        };
    }
    act
}

#[cfg(test)]
pub(crate) mod tests;
