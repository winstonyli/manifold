//! What a pane shows besides its page: a tab that is starting, or one whose engine failed, in the pane's own rectangle.

use super::*;

/// A tab Tab view can hold, whether or not its engine runs.
#[derive(Debug, PartialEq)]
pub(crate) struct PaneTab {
    pub(crate) url: String,
    pub(crate) kind: ViewKind,
    pub(crate) state: PaneState,
}

#[derive(Debug, PartialEq)]
pub(crate) enum PaneState {
    Live,
    /// Its engine is on its way: what the pane says meanwhile.
    Starting(&'static str),
    /// `button` names what trying again does (`App::retry_missing_file`), `None` when nothing would help.
    Failed {
        text: String,
        button: Option<&'static str>,
    },
}

impl App {
    /// Tab `id` as a pane shows it; `None` when there is no such tab.
    pub(crate) fn pane_tab(&self, id: NodeId) -> Option<PaneTab> {
        let Some(node) = self.nodes.get(&id) else {
            // No card while its engine starts, for the first time or again (then the mirror still has it).
            let spawn = self.spawns.spawning.get(&id)?;
            let state = PaneState::Starting(if self.doc.mirror.has(id) { "Reconnecting…" } else { "Loading…" });
            return Some(PaneTab { url: spawn.url(), kind: spawn.view_kind(), state });
        };
        if let Some(tab) = node.as_tab() {
            return Some(PaneTab { url: tab.url.clone(), kind: tab.tab.kind, state: PaneState::Live });
        }
        let tab = node.as_unloaded()?;
        let kind = self.doc.mirror.view_kind(id);
        let state = match &tab.state {
            UnloadedState::Sleeping | UnloadedState::Waking => PaneState::Starting("Loading…"),
            UnloadedState::Failed(error) => {
                let failure = self.tab_failure(kind, error);
                PaneState::Failed { text: failure.text, button: failure.click.map(|(button, _)| button) }
            }
        };
        Some(PaneTab { url: tab.url.clone(), kind, state })
    }

    /// Draws each pane that has no page to show: a spinner until its first frame, or why its engine failed and the
    /// button that tries again.
    pub(crate) fn build_pane_states(&mut self, ui: &mut egui::Ui) {
        for id in self.shown_panes() {
            let (Some(rect), Some(tab)) = (self.pane_points(id), self.pane_tab(id)) else { continue };
            if tab.state == PaneState::Live && !self.pane_waits_for_frame(id) {
                continue;
            }
            let mut retry = false;
            let at = egui::UiBuilder::new().id_salt(("pane_state", id)).max_rect(rect);
            ui.scope_builder(at.layout(egui::Layout::top_down(egui::Align::Center)), |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(rect));
                if tab.state != PaneState::Live {
                    // Over what the tab's last page left in the pane.
                    ui.painter().rect_filled(rect, 0.0, ui.visuals().panel_fill);
                }
                ui.add_space((rect.height() / 2.0 - 32.0).max(0.0));
                match &tab.state {
                    PaneState::Live => {
                        ui.add(egui::Spinner::new().size(32.0));
                    }
                    PaneState::Starting(label) => {
                        ui.add(egui::Spinner::new().size(32.0));
                        ui.label(*label);
                    }
                    PaneState::Failed { text, button } => {
                        ui.label(text);
                        retry = button.is_some_and(|label| ui.button(label).clicked());
                    }
                }
            });
            if retry {
                self.retry_missing_file(id);
            }
        }
    }
}

#[cfg(test)]
mod tests;
