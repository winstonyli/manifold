//! Global keyboard shortcuts (and their headless equivalents) as App methods.

use super::*;
use crate::store::model::{Anchor, NodeId};
use manifold_view_protocol::{AppChord, KeyCode, APP_CHORDS};

/// What a global shortcut does (`App::handle_global_shortcuts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shortcut {
    ReopenTab,
    NewTab,
    CloseAllLevel,
    CloseTab,
    FocusAddress,
    OpenFind,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    OpenDevtools,
    PrevTab,
    NextTab,
    QuickSwitch,
    NewGroup,
    ViewToggle,
    Print,
    Reload,
    RenameGroup,
    DuplicateTab,
    ShortcutsHelp,
    Back,
    Forward,
}

impl Shortcut {
    /// Its row in the shortcut reference: the keys and what they do. `None` for an action shown with its pair
    /// (`PrevTab` beside `NextTab`, `ZoomOut` beside `ZoomIn`, `Forward` beside `Back`).
    fn help(self) -> Option<(&'static str, &'static str)> {
        Some(match self {
            Shortcut::ReopenTab => ("Ctrl+Shift+T", "Reopen last closed tab"),
            Shortcut::NewTab => ("Ctrl+T", "New tab"),
            Shortcut::CloseAllLevel => ("Ctrl+Shift+W", "Close all tabs at the current level"),
            Shortcut::CloseTab => ("Ctrl+W", "Close focused tab"),
            Shortcut::FocusAddress => ("Ctrl+L", "Focus the address bar"),
            Shortcut::OpenFind => ("Ctrl+F", "Find in page"),
            Shortcut::ZoomIn => ("Ctrl+= / Ctrl+-", "Zoom in / out"),
            Shortcut::ZoomOut => return None,
            Shortcut::ZoomReset => ("Ctrl+0", "Reset zoom"),
            Shortcut::OpenDevtools => ("F12", "Open devtools"),
            Shortcut::PrevTab => return None,
            Shortcut::NextTab => ("Ctrl+Tab / Ctrl+Shift+Tab", "Next / previous tab"),
            Shortcut::QuickSwitch => ("Ctrl+K", "Quick switcher (jump to any open tab)"),
            Shortcut::NewGroup => ("Ctrl+Shift+G", "New group"),
            Shortcut::ViewToggle => ("Ctrl+G", "Toggle Tab / Graph view"),
            Shortcut::Print => ("Ctrl+P", "Print the page"),
            Shortcut::Reload => ("Ctrl+R / F5", "Reload focused tab"),
            Shortcut::RenameGroup => ("F2", "Rename the group currently being viewed"),
            Shortcut::DuplicateTab => ("Ctrl+D", "Duplicate focused tab"),
            Shortcut::ShortcutsHelp => ("F1", "Toggle this shortcut reference"),
            Shortcut::Back => ("Alt+Left / Alt+Right, mouse 4 / 5", "Back / Forward along the focused tab's trail"),
            Shortcut::Forward => return None,
        })
    }
}

/// The reference's Everywhere rows, one per action in `CHORDS` order: (keys, description).
pub(crate) fn help_rows() -> Vec<(&'static str, &'static str)> {
    let mut seen = Vec::new();
    CHORDS
        .iter()
        .filter(|c| {
            let new = !seen.contains(&c.action);
            seen.push(c.action);
            new
        })
        .filter_map(|c| c.action.help())
        .collect()
}

/// One global shortcut: the keys and modifiers it is pressed with (`APP_CHORDS`, which the view hosts share so a
/// key the app owns never reaches a page) and what it does.
#[derive(Clone, Copy)]
pub(crate) struct Chord {
    pub(crate) entry: &'static AppChord,
    pub(crate) action: Shortcut,
}

/// Every global shortcut, in the order they are tried (`APP_CHORDS` order: egui's matching ignores an extra
/// Shift, so each `Ctrl+Shift+X` comes before its plain `Ctrl+X`, or the plain one would consume it). An action
/// with two chords fires on the first that matches.
pub(crate) const CHORDS: &[Chord] = {
    use manifold_view_protocol::modifiers::{ALT, CONTROL, SHIFT};
    use KeyCode as K;
    use Shortcut as S;
    // Each row restates its `APP_CHORDS` chord beside the action; the loop below fails the build on any mismatch.
    #[rustfmt::skip]
    const ROWS: [(&[KeyCode], u8, Shortcut); APP_CHORDS.len()] = [
        (&[K::KeyT], CONTROL | SHIFT, S::ReopenTab),
        (&[K::KeyT], CONTROL, S::NewTab),
        (&[K::KeyW], CONTROL | SHIFT, S::CloseAllLevel),
        (&[K::KeyW], CONTROL, S::CloseTab),
        (&[K::KeyL], CONTROL, S::FocusAddress),
        (&[K::KeyF], CONTROL, S::OpenFind),
        (&[K::Equal], CONTROL, S::ZoomIn),
        (&[K::NumpadAdd], CONTROL, S::ZoomIn),
        (&[K::Minus, K::NumpadSubtract], CONTROL, S::ZoomOut),
        (&[K::Digit0, K::Numpad0], CONTROL, S::ZoomReset),
        (&[K::F12], 0, S::OpenDevtools),
        (&[K::Tab], CONTROL | SHIFT, S::PrevTab),
        (&[K::Tab], CONTROL, S::NextTab),
        (&[K::KeyK], CONTROL, S::QuickSwitch),
        (&[K::KeyG], CONTROL | SHIFT, S::NewGroup),
        (&[K::KeyG], CONTROL, S::ViewToggle),
        (&[K::KeyP], CONTROL, S::Print),
        (&[K::KeyR], CONTROL, S::Reload),
        (&[K::F5], 0, S::Reload),
        (&[K::F2], 0, S::RenameGroup),
        (&[K::KeyD], CONTROL, S::DuplicateTab),
        (&[K::F1], 0, S::ShortcutsHelp),
        (&[K::ArrowLeft], ALT, S::Back),
        (&[K::ArrowRight], ALT, S::Forward),
    ];
    let mut out = [Chord { entry: &APP_CHORDS[0], action: ROWS[0].2 }; APP_CHORDS.len()];
    let mut i = 0;
    while i < out.len() {
        let (keys, modifiers, action) = ROWS[i];
        let entry = &APP_CHORDS[i];
        assert!(modifiers == entry.modifiers && keys.len() == entry.keys.len(), "ROWS is out of step with APP_CHORDS");
        let mut k = 0;
        while k < keys.len() {
            assert!(keys[k] as u8 == entry.keys[k] as u8, "ROWS is out of step with APP_CHORDS");
            k += 1;
        }
        out[i] = Chord { entry, action };
        i += 1;
    }
    &{ out }
};

/// The egui key a protocol key is pressed as; `None` for the six modifier keys, which are modifiers and not keys.
pub(crate) fn egui_key(key: KeyCode) -> Option<egui::Key> {
    use egui::Key as E;
    use KeyCode as K;
    Some(match key {
        K::KeyA => E::A,
        K::KeyB => E::B,
        K::KeyC => E::C,
        K::KeyD => E::D,
        K::KeyE => E::E,
        K::KeyF => E::F,
        K::KeyG => E::G,
        K::KeyH => E::H,
        K::KeyI => E::I,
        K::KeyJ => E::J,
        K::KeyK => E::K,
        K::KeyL => E::L,
        K::KeyM => E::M,
        K::KeyN => E::N,
        K::KeyO => E::O,
        K::KeyP => E::P,
        K::KeyQ => E::Q,
        K::KeyR => E::R,
        K::KeyS => E::S,
        K::KeyT => E::T,
        K::KeyU => E::U,
        K::KeyV => E::V,
        K::KeyW => E::W,
        K::KeyX => E::X,
        K::KeyY => E::Y,
        K::KeyZ => E::Z,
        K::Digit0 | K::Numpad0 => E::Num0,
        K::Digit1 => E::Num1,
        K::Digit2 => E::Num2,
        K::Digit3 => E::Num3,
        K::Digit4 => E::Num4,
        K::Digit5 => E::Num5,
        K::Digit6 => E::Num6,
        K::Digit7 => E::Num7,
        K::Digit8 => E::Num8,
        K::Digit9 => E::Num9,
        K::Enter => E::Enter,
        K::Backspace => E::Backspace,
        K::Tab => E::Tab,
        K::Space => E::Space,
        K::Escape => E::Escape,
        K::Delete => E::Delete,
        K::ArrowLeft => E::ArrowLeft,
        K::ArrowRight => E::ArrowRight,
        K::ArrowUp => E::ArrowUp,
        K::ArrowDown => E::ArrowDown,
        K::Home => E::Home,
        K::End => E::End,
        K::PageUp => E::PageUp,
        K::PageDown => E::PageDown,
        K::F1 => E::F1,
        K::F2 => E::F2,
        K::F5 => E::F5,
        K::F12 => E::F12,
        K::Equal => E::Equals,
        K::Minus | K::NumpadSubtract => E::Minus,
        K::NumpadAdd => E::Plus,
        K::ShiftLeft | K::ShiftRight | K::ControlLeft | K::ControlRight | K::AltLeft | K::AltRight => return None,
    })
}

/// egui's modifiers for the protocol's `modifiers` bits. Control sets `ctrl` and `command` together, as egui-winit
/// does off macOS. Super sets nothing: no chord uses it.
pub(crate) fn egui_modifiers(bits: u8) -> egui::Modifiers {
    use manifold_view_protocol::modifiers::{ALT, CONTROL, SHIFT};
    let ctrl = bits & CONTROL != 0;
    egui::Modifiers { alt: bits & ALT != 0, ctrl, shift: bits & SHIFT != 0, mac_cmd: false, command: ctrl }
}

/// Whether a held key's repeats fire `action` again (zoom, the tab cycle) or only its first press does (a print makes
/// a card each time).
fn repeats(action: Shortcut) -> bool {
    action != Shortcut::Print
}

/// The shortcuts this pass's key events fire, in `CHORDS` order, consuming the events that fired them. An
/// action's second chord is tried only if its first didn't fire. A repeat of a held key is consumed, so the page
/// never gets it, but fires only an action that `repeats`.
pub(crate) fn fired_shortcuts(i: &mut egui::InputState) -> Vec<Shortcut> {
    let mut fired = Vec::new();
    for c in CHORDS {
        let key = egui_key(c.entry.keys[0]).expect("a chord key is not a modifier");
        let presses = |repeat: bool| {
            i.events.iter().any(
                |e| matches!(e, egui::Event::Key { key: k, pressed: true, repeat: r, .. } if *k == key && *r == repeat),
            )
        };
        let fresh = presses(false);
        if !fired.contains(&c.action)
            && i.consume_key(egui_modifiers(c.entry.modifiers), key)
            && (fresh || repeats(c.action))
        {
            fired.push(c.action);
        }
    }
    fired
}

/// Whether a text field had keyboard focus as this pass's input arrived (`text_field_has_keys`).
#[derive(Default)]
struct TextFieldFocus {
    at_input: bool,
}

impl egui::Plugin for TextFieldFocus {
    fn debug_name(&self) -> &'static str {
        "text_field_focus"
    }

    /// Runs before `Memory::begin_pass`, which is where an Escape press drops focus.
    fn input_hook(&mut self, ctx: &egui::Context, _input: &mut egui::RawInput) {
        self.at_input = ctx.text_edit_focused();
    }
}

/// Whether this pass's keys belong to a text field, so a page-wide handler (graph navigation, Settings' Escape)
/// must leave them alone. True if a `TextEdit` had focus when the input arrived, or has it now. The first half is
/// needed for Escape: egui drops focus on Escape before any widget runs (`Memory::begin_pass`), so
/// `Context::text_edit_focused` already reads false on that frame. Reading it later in the frame doesn't work for
/// Enter either: a singleline `TextEdit` gives up focus while handling it. The first call on a context registers
/// the plugin that does the tracking, so it starts answering from the next pass.
pub(crate) fn text_field_has_keys(ctx: &egui::Context) -> bool {
    let at_input = ctx.plugin_or_default::<TextFieldFocus>().lock().at_input;
    at_input || ctx.text_edit_focused()
}

impl App {
    /// Browser-chrome keyboard shortcuts — checked via egui's own input
    /// polling (same mechanism `build_tab_view_ui`'s own `Escape` check uses),
    /// so they fire regardless of which widget has focus and in either
    /// view. `consume_key` removes the matching key event from this
    /// frame's input first, so a page never sees e.g. `Ctrl+T` leak
    /// through as a plain `T` keypress the way an unhandled key would
    /// (see `window_event`'s `KeyboardInput` arm). Order and chords: `CHORDS`.
    pub(crate) fn handle_global_shortcuts(&mut self, ui: &mut egui::Ui) {
        let fired = ui.input_mut(fired_shortcuts);
        for shortcut in fired {
            self.run_shortcut(shortcut);
        }
    }

    /// What `shortcut` does (`handle_global_shortcuts`).
    fn run_shortcut(&mut self, shortcut: Shortcut) {
        match shortcut {
            Shortcut::ReopenTab => self.reopen_closed_shortcut(),
            Shortcut::NewTab => self.new_tab_shortcut(),
            Shortcut::CloseAllLevel => self.close_all_at_current_level(),
            Shortcut::CloseTab => self.close_focused_tab_shortcut(),
            Shortcut::FocusAddress => self.focus_address_bar_shortcut(),
            Shortcut::OpenFind => self.open_find_bar_shortcut(),
            Shortcut::ZoomIn => self.zoom_in_shortcut(),
            Shortcut::ZoomOut => self.zoom_out_shortcut(),
            Shortcut::ZoomReset => self.zoom_reset_shortcut(),
            Shortcut::OpenDevtools => self.open_devtools_shortcut(),
            Shortcut::NextTab => self.cycle_focused_tab(true),
            Shortcut::PrevTab => self.cycle_focused_tab(false),
            Shortcut::QuickSwitch => self.open_omni_popup(),
            Shortcut::NewGroup => self.new_group_shortcut(),
            // Neutralized while the Ctrl+K popup is open, same reasoning as its own Escape/arrow handling in
            // `build_omni_popup` -- a `Ctrl+G` typed while it's open shouldn't also flip the view underneath it.
            Shortcut::ViewToggle => {
                if self.menus.omni_popup.open.is_none() {
                    self.toggle_view_mode_shortcut();
                }
            }
            Shortcut::Print => self.print_focused(),
            Shortcut::Reload => self.reload_focused_tab_shortcut(),
            Shortcut::RenameGroup => self.rename_current_group_shortcut(),
            Shortcut::DuplicateTab => self.duplicate_focused_tab_shortcut(),
            Shortcut::ShortcutsHelp => self.menus.shortcuts_help_open = !self.menus.shortcuts_help_open,
            Shortcut::Back | Shortcut::Forward => {
                let dir = if shortcut == Shortcut::Back {
                    crate::trail::history::Dir::Back
                } else {
                    crate::trail::history::Dir::Forward
                };
                if let Some(id) = self.focused {
                    self.navigate_history(id, dir);
                }
            }
        }
    }

    /// The selection bar's pin and headless `TOGGLEPIN`: pins the selected cards, or unpins them all when every one is
    /// pinned; with nothing selected it toggles the focused card (the same effect as its pin dot or the menu's
    /// Pin/Unpin row).
    pub(crate) fn pin_shortcut(&mut self) {
        let ids: Vec<NodeId> = if self.interaction.selected.is_empty() {
            self.focused.into_iter().collect()
        } else {
            self.interaction.selected.iter().filter_map(|c| c.node()).collect()
        };
        let ids: Vec<NodeId> = ids.into_iter().filter(|id| self.nodes.contains_key(id)).collect();
        let pin = ids.iter().any(|&id| !self.doc.mirror.pinned(id));
        for id in ids {
            self.set_pinned(id, pin);
        }
    }

    /// The tab menu's Pin/Unpin row: toggles the focused tab alone, whatever is selected.
    pub(crate) fn pin_focused_tab_shortcut(&mut self) {
        let Some(id) = self.focused else { return };
        self.toggle_pin(id);
    }

    /// Pins or unpins node `id` of any kind: a pinned card is held where it is drawn (`set_pinned`).
    pub(crate) fn toggle_pin(&mut self, id: NodeId) {
        if self.nodes.contains_key(&id) {
            let on = !self.doc.mirror.pinned(id);
            self.set_pinned(id, on);
        }
    }

    /// Every pin and unpin goes through here. Pin holds the card where it is drawn: `POS` and an explicit anchor at
    /// the drawn point in its current group, except that a card already held there (a drop) only gains the bit. An
    /// inert anchor (written in another group) is replaced, never promoted. Unpin releases a pin only, so a drop's
    /// anchor stays (Unpin All), and leaves `POS`: the card stays until the next settle seeds from it.
    pub(crate) fn set_pinned(&mut self, id: NodeId, on: bool) {
        if !on {
            self.clear_anchors(&[id], true);
            return;
        }
        let shown = self.layout_pos(id);
        let anchor = match self.doc.mirror.anchor(id) {
            Some(a) if self.doc.mirror.held(id) == Some(shown) => Anchor { explicit: true, ..a },
            _ => {
                self.edit_pos(id, Some(shown));
                Anchor { pos: [shown.x, shown.y], group: self.doc.mirror.group(id), explicit: true }
            }
        };
        self.edit_anchor(id, Some(anchor));
    }

    /// `Ctrl+R`/`F5` / headless `RELOAD` — reloads the focused tab. Every
    /// engine exposes a plain no-argument reload (see `HostToView::
    /// Reload`'s own doc comment), so there's no can-reload guard the way
    /// `GoBack`/`GoForward` need one.
    pub(crate) fn reload_focused_tab_shortcut(&mut self) {
        if let Some(id) = self.focused {
            self.reload_tab(id);
        }
    }

    /// Reloads tab `id`, which the user asked for (it renews the page's turn).
    pub(crate) fn reload_tab(&mut self, id: NodeId) {
        if let Some(node) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) {
            node.turn.renew_by_load();
            node.tab.send(&HostToView::Reload);
        }
    }

    /// `F2` / headless `RENAMEGROUP` — starts renaming whichever group's
    /// own subgraph is currently being viewed, same effect as clicking its
    /// name button in the Graph toolbar (see that button's own click
    /// handler, which this mirrors exactly). A no-op at the top level
    /// (`current_group` is `None` there, nothing to rename) or while
    /// already renaming.
    pub(crate) fn rename_current_group_shortcut(&mut self) {
        let Some(group_id) = self.current_group else { return };
        if self.scoped.renaming_group.is_some() || self.current_json_node().is_some() {
            return;
        }
        if !self.is_container(group_id) {
            return;
        }
        // name rule: the field edits the stored name
        let name = self.doc.mirror.name(group_id).to_owned();
        self.scoped.renaming_group = Some((group_id, name));
        self.pending_focus = Some(FocusTarget::GroupRename);
    }

    /// `Ctrl+Shift+G` / headless `NEWGROUP` —
    /// creates an empty group at whichever level is currently being
    /// viewed, nested under `current_group` if that's not the top level
    /// (see `App::current_group`'s own doc comment on nesting). From a JSON
    /// level, leaves it first (`placement`).
    pub(crate) fn new_group_shortcut(&mut self) {
        let id = self.alloc_node_id();
        self.insert_group_at(id, None);
        self.save_session();
    }

    /// Headless `NEWNOTE` -- a note spawns at whichever level is currently
    /// being viewed, since a note is a plain member of a level's subgraph
    /// like a tab or download is.
    /// Leaves a JSON level first, like `new_group_shortcut`.
    pub(crate) fn new_note_shortcut(&mut self) {
        let id = self.alloc_node_id();
        self.insert_note_at(id, None);
        self.save_session();
    }

    /// Headless `NEWJSON [x y]`: a new inline Json card, at a window point when given.
    pub(crate) fn new_json_shortcut(&mut self, at: Option<egui::Pos2>) {
        let id = self.alloc_node_id();
        let pos = at.map(|p| {
            self.leave_json_level();
            self.graph_screen_point_to_world(p)
        });
        self.insert_inline_json_at(id, pos);
        self.save_session();
    }

    /// `Ctrl+G` / headless `TOGGLEVIEW` — switches to whichever of Tab/Graph
    /// view isn't currently showing. Tab -> Graph reuses `leave_to_graph`'s
    /// own shrink animation. Graph -> Tab jumps to `self.focused` directly
    /// (`focus_tab`, not the graph node's expand animation) and updates
    /// `current_group` to match it first -- same reasoning the quick-
    /// switcher's own jump has: `self.focused` isn't guaranteed to be a tab
    /// at the level currently being viewed (e.g. after `Ctrl+Tab` cycling
    /// or a quick-switcher jump into a different group), so there's no
    /// reliable on-screen node to animate from.
    pub(crate) fn toggle_view_mode_shortcut(&mut self) {
        match self.view_mode {
            ViewMode::Item => self.leave_to_graph(),
            ViewMode::Settings => self.close_settings_page(),
            ViewMode::Graph => {
                let Some(id) = self.focused else { return };
                if self.nodes.contains_key(&id) {
                    self.show_level_of(id);
                    self.focus_tab(id);
                }
            }
        }
    }

    /// `Ctrl+=`/`Ctrl++` / headless `ZOOMIN` — zooms the maximized Image
    /// while one is showing (see the Image item view spec's "2. Image
    /// view" section); otherwise the same step/cap the settings popup's
    /// own "+" button uses for the focused Tab's page zoom.
    pub(crate) fn zoom_in_shortcut(&mut self) {
        if self.showing_image_view() {
            self.apply_image_zoom_action(ZoomChipAction::In);
        } else {
            self.set_focused_zoom((self.focused_zoom_factor() + 0.1).min(*crate::settings::ZOOM_RANGE.end()));
        }
    }

    /// `Ctrl+-` / headless `ZOOMOUT` — same Image-view/Tab-view split as
    /// `zoom_in_shortcut`; the Tab branch matches the settings popup's own
    /// "−" button.
    pub(crate) fn zoom_out_shortcut(&mut self) {
        if self.showing_image_view() {
            self.apply_image_zoom_action(ZoomChipAction::Out);
        } else {
            self.set_focused_zoom((self.focused_zoom_factor() - 0.1).max(*crate::settings::ZOOM_RANGE.start()));
        }
    }

    /// `Ctrl+0` / headless `ZOOMRESET` — same Image-view/Tab-view split as
    /// `zoom_in_shortcut`; the Tab branch matches the settings popup's own
    /// "Reset" button.
    pub(crate) fn zoom_reset_shortcut(&mut self) {
        if self.showing_image_view() {
            self.apply_image_zoom_action(ZoomChipAction::Reset100);
        } else {
            self.set_focused_zoom(1.0);
        }
    }

    /// `F12` / headless `OPENDEVTOOLS` — opens the focused tab's engine's
    /// own native DevTools UI (a separate real window the engine manages
    /// itself; nothing comes back to `manifold` for this, so there's no
    /// state to track here beyond sending the message). See
    /// `HostToView::OpenDevTools`'s doc comment for per-engine support. An
    /// engine without DevTools (`Tag::DevTools`) gets a toast instead.
    pub(crate) fn open_devtools_shortcut(&mut self) {
        if let Some(id) = self.focused {
            self.open_devtools(id);
        }
    }

    /// Opens tab `id`'s engine's DevTools, or toasts that it has none.
    pub(crate) fn open_devtools(&mut self, id: NodeId) {
        let Some(node) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { return };
        let kind = node.tab.kind;
        if kind.has(crate::caps::Tag::DevTools) {
            node.tab.send(&HostToView::OpenDevTools);
        } else {
            self.queue_toast(format!("{} has no DevTools", kind.desc().label));
        }
    }

    /// `Ctrl+T` / headless `NEWTAB` — same call the "+ New Tab" button
    /// makes — a child of whichever tab is currently focused, staying put
    /// rather than auto-focusing (see `spawn_new_tab`'s own doc comment).
    pub(crate) fn new_tab_shortcut(&mut self) {
        let home_page = self.settings.value.home_page.clone();
        let parent = self.focused;
        // From a JSON level: leave it, and land in the level then shown (the
        // focused id may be a level card, not a stored node). With nothing
        // focused, the level being viewed too.
        let group = if self.current_json_node().is_some() {
            self.leave_json_level();
            self.current_group
        } else if parent.is_some_and(|p| self.nodes.contains_key(&p)) {
            self.group_of(parent)
        } else {
            self.current_group
        };
        self.spawn_new_tab(parent, group, &home_page);
    }

    /// `Ctrl+Shift+T` / headless `REOPENTAB` — reopens the newest node this replica closed (spec decision 7: the
    /// replica id `closed` holds, which a restart keeps), where it was. Another replica's closes are left to the
    /// popup. A no-op with none.
    pub(crate) fn reopen_closed_shortcut(&mut self) {
        let Some(journal) = &self.doc.journal else { return };
        let doc = journal.doc();
        let newest = doc.closed_roots().into_iter().find(|(id, _)| doc.nodes[id].closer() == self.doc.replica);
        if let Some((id, _)) = newest {
            self.reopen_node(id);
        }
    }

    /// `Ctrl+W` / headless `CLOSETAB` — closes the focused tab, a no-op if
    /// none is focused (Graph view with nothing selected).
    pub(crate) fn close_focused_tab_shortcut(&mut self) {
        if let Some(id) = self.focused {
            self.close_node(id);
        }
    }

    /// `Ctrl+D` / headless `DUPLICATETAB` — keyboard parity for the node
    /// context menu's own "Duplicate" entry: the selection when one is
    /// made, else the focused card. A no-op if neither exists.
    pub(crate) fn duplicate_focused_tab_shortcut(&mut self) {
        let selected = self.interaction.selected.iter().find_map(|c| c.node());
        if let Some(id) = selected.or(self.focused) {
            self.duplicate_selection(id);
        }
    }

    /// `Ctrl+L` / headless `FOCUSADDRESS` — only meaningful in Tab view,
    /// since Graph view has no address bar to focus. Queues a focus request
    /// rather than setting `omni.focused` directly: real egui focus
    /// can only be requested on the widget, when `build_tab_view_ui` builds
    /// it (see `FocusTarget`).
    pub(crate) fn focus_address_bar_shortcut(&mut self) {
        if self.showing_tab_view() {
            self.pending_focus = Some(FocusTarget::Omni(Host::Item));
            // `request_focus()` only takes hold starting the *next* frame
            // after it's called (immediate-mode: the widget this frame
            // already painted before `build_tab_view_ui` gets to call it) — a
            // real keypress always gets a following frame for free, but
            // this command can otherwise land with nothing further
            // scheduled to redraw (Tab view, unlike Graph view's physics,
            // has no continuous redraw loop of its own), leaving the
            // pending flag applied-but-invisible until some unrelated
            // event happens to trigger another frame.
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }

    /// `Ctrl+F` / headless `OPENFINDBAR` — the find bar in Tab view, the
    /// outline's search box on a JSON level (`focus_json_search`), nothing
    /// elsewhere in Graph view. Opening the find bar with existing text
    /// re-searches for it (matches a real browser's find bar remembering
    /// the last term). An engine without find (`Tag::Find`) gets a toast
    /// instead.
    pub(crate) fn open_find_bar_shortcut(&mut self) {
        // On a JSON level, Ctrl+F searches the value instead.
        if self.view_mode == ViewMode::Graph && self.json_level.is_some() {
            self.focus_json_search();
            return;
        }
        if !self.showing_tab_view() {
            return;
        }
        // A sleeping or starting tab opens the bar as before; its engine is checked when it is live.
        let live = self.focused.and_then(|id| self.nodes.get(&id)).and_then(|n| n.as_tab());
        if let Some(kind) = live.map(|t| t.tab.kind).filter(|k| !k.has(crate::caps::Tag::Find)) {
            self.queue_toast(format!("{} has no find in page", kind.desc().label));
            return;
        }
        self.find.open = true;
        self.pending_focus = Some(FocusTarget::FindBar);
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        if !self.find.text.is_empty() {
            self.send_find_start();
        }
    }
}

#[cfg(test)]
mod chord_tests {
    use manifold_view_protocol::app_claims_chord;
    use manifold_view_protocol::modifiers::{ALT, CONTROL, SHIFT};

    use super::*;

    #[test]
    fn shortcut_chords_are_claimed_and_page_chords_are_not() {
        assert!(app_claims_chord(KeyCode::KeyW, CONTROL));
        assert!(app_claims_chord(KeyCode::KeyT, CONTROL | SHIFT));
        assert!(app_claims_chord(KeyCode::F5, 0));
        assert!(!app_claims_chord(KeyCode::KeyC, CONTROL), "copy is the page's");
        assert!(!app_claims_chord(KeyCode::KeyW, 0), "a plain W is typing");
        assert!(!app_claims_chord(KeyCode::F5, SHIFT));
    }

    /// `chord_key` must read a key as egui-winit does (`logical.or(physical)`, `egui::Key::from_name` for text), or
    /// a host would claim a chord the app's egui never fires, or let the page have one it does. Every one-character
    /// text egui names, and some it does not, against every physical key. Character keys only: a named logical key
    /// (an arrow, NumLock-off numpad keys) is read by its physical key, see PARKED "NumLock-off numpad chords".
    #[test]
    fn chord_key_reads_a_key_as_egui_does() {
        let ours_range: Vec<egui::Key> = KeyCode::ALL.iter().filter_map(|&k| egui_key(k)).collect();
        let texts = (0x20u8..0x7F)
            .map(|b| (b as char).to_string())
            .chain(["−", "é", "я", "ß", "€", "⏴", "⏵", "⏶", "⏷"].map(String::from));
        for text in texts {
            for physical in KeyCode::ALL.iter().copied().map(Some).chain([None]) {
                let egui = egui::Key::from_name(&text).or(physical.and_then(egui_key));
                let ours = manifold_view_protocol::chord_key(Some(&text), physical);
                match ours {
                    Some(k) => assert_eq!(egui_key(k), egui, "{text:?} on {physical:?}"),
                    None => {
                        assert!(egui.is_none_or(|e| !ours_range.contains(&e)), "{text:?} on {physical:?}: {egui:?}")
                    }
                }
            }
        }
    }

    #[test]
    fn alt_left_and_right_are_back_and_forward_and_claimed_only_with_alt() {
        let action = |key| CHORDS.iter().find(|c| c.entry.keys == [key] && c.entry.modifiers == ALT).map(|c| c.action);
        assert_eq!(action(KeyCode::ArrowLeft), Some(Shortcut::Back));
        assert_eq!(action(KeyCode::ArrowRight), Some(Shortcut::Forward));
        for code in [KeyCode::ArrowLeft, KeyCode::ArrowRight] {
            assert!(app_claims_chord(code, ALT));
            assert!(app_claims_chord(code, ALT | SHIFT), "an extra Shift is ignored, as egui's matching ignores it");
            assert!(!app_claims_chord(code, 0), "a plain arrow is the page's (and the graph's)");
            assert!(!app_claims_chord(code, CONTROL), "Ctrl+arrow is a word jump");
            assert!(!app_claims_chord(code, CONTROL | ALT));
        }
    }

    #[test]
    fn every_ctrl_shift_chord_is_tried_before_its_plain_ctrl_twin() {
        for (i, c) in CHORDS.iter().enumerate() {
            if c.entry.modifiers & SHIFT != 0 {
                assert!(
                    !CHORDS[..i].iter().any(|p| p.entry.keys == c.entry.keys && p.entry.modifiers == CONTROL),
                    "{:?}: plain Ctrl would consume Ctrl+Shift first",
                    c.action
                );
            }
        }
    }

    /// The shortcuts `fired_shortcuts` returns in a real egui pass fed `events`.
    fn fired_in_pass(events: Vec<egui::Event>) -> Vec<Shortcut> {
        let ctx = egui::Context::default();
        let mut fired = Vec::new();
        let raw = egui::RawInput { events, ..Default::default() };
        // egui panics if a pass drops unapplied texture uploads, so clear them.
        ctx.run_ui(raw, |ui| fired = ui.input_mut(fired_shortcuts)).textures_delta.clear();
        fired
    }

    #[test]
    fn replaying_each_app_chord_fires_its_action() {
        assert!(egui_modifiers(CONTROL).command, "Control sets `command` too, as egui-winit does off macOS");
        assert_eq!(CHORDS.len(), APP_CHORDS.len());
        for entry in APP_CHORDS {
            let mut matching = CHORDS.iter().filter(|c| c.entry == entry);
            let chord = matching.next().expect("every APP_CHORDS entry has a Chord");
            assert!(matching.next().is_none(), "{entry:?} has two Chords");
            for &k in entry.keys {
                let event = egui::Event::Key {
                    key: egui_key(k).unwrap(),
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui_modifiers(entry.modifiers),
                };
                assert_eq!(fired_in_pass(vec![event]), [chord.action], "{entry:?} {k:?}");
            }
        }
        assert_eq!(egui_key(KeyCode::ShiftLeft), None);
    }

    /// A held key: egui marks a press it already holds as a repeat, so the passes share one context.
    #[test]
    fn a_held_print_chord_prints_once_and_other_chords_repeat() {
        let ctx = egui::Context::default();
        let pass = |k: KeyCode| {
            let event = egui::Event::Key {
                key: egui_key(k).unwrap(),
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui_modifiers(CONTROL),
            };
            let mut fired = Vec::new();
            let raw = egui::RawInput { events: vec![event], ..Default::default() };
            ctx.run_ui(raw, |ui| fired = ui.input_mut(fired_shortcuts)).textures_delta.clear();
            fired
        };
        assert_eq!(pass(KeyCode::KeyP), [Shortcut::Print]);
        assert_eq!(pass(KeyCode::KeyP), [], "the repeat of a held Ctrl+P");
        assert_eq!(pass(KeyCode::Equal), [Shortcut::ZoomIn]);
        assert_eq!(pass(KeyCode::Equal), [Shortcut::ZoomIn], "zoom keeps repeating");
    }

    /// Each action has one reference row, and an action shown with its pair has none of its own.
    #[test]
    fn the_reference_lists_every_action_once_with_its_pair() {
        let rows = help_rows();
        let mut actions: Vec<Shortcut> = Vec::new();
        for c in CHORDS {
            if !actions.contains(&c.action) {
                actions.push(c.action);
            }
        }
        let paired = [Shortcut::PrevTab, Shortcut::ZoomOut, Shortcut::Forward];
        assert!(paired.iter().all(|a| actions.contains(a) && a.help().is_none()));
        assert_eq!(rows.len(), actions.len() - paired.len());
        assert!(rows.contains(&("Ctrl+P", "Print the page")), "{rows:?}");
        for (keys, desc) in &rows {
            assert_eq!(rows.iter().filter(|r| r.0 == *keys).count(), 1, "{keys}: {desc}");
        }
    }
}
