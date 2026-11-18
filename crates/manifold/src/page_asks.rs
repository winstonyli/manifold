//! The engine's open asks (`ViewToHost::Ask`) on the `App` side: which tab shows its front ask, and the per-frame
//! sweep that ends the `Select`s that cannot be shown. The queue itself is `ViewTab::asks` (`process_manager::asks`).

use super::*;
use crate::store::model::NodeId;
use manifold_view_protocol::{Answer, Ask};

impl App {
    /// Whether `id`'s front ask is shown: the tab has one and is the focused view tab, or the split pane's tab in Tab
    /// view with no transition running (either one also needs its view shown: a minimized window hides every tab). Elsewhere (graph view, a hidden tab, mid-transition) a dialog waits and the
    /// page stays blocked.
    pub(crate) fn tab_shows_ask(&self, id: NodeId) -> bool {
        let Some(tab) = self.nodes.get(&id).and_then(|n| n.as_tab()) else { return false };
        let in_tab_view = self.showing_tab_view() && self.transition.is_none();
        let split = self.split_tab == Some(id) && in_tab_view && tab.tab.shown();
        !tab.tab.asks.is_empty() && (self.focused_view_tab() == Some(id) || split)
    }

    /// Ends every `Select` that cannot be shown, with `Answer::Cancel`: one anywhere but the front of a shown tab
    /// (it never waits: its rect would be stale), one with another ask queued behind it (the page has moved on), and
    /// one whose tab stopped being shown. Runs each frame after the engines' messages are applied.
    pub(crate) fn sweep_page_asks(&mut self) {
        let asking: Vec<NodeId> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.as_tab().is_some_and(|t| !t.tab.asks.is_empty()))
            .map(|(id, _)| *id)
            .collect();
        for id in asking {
            let shown = self.tab_shows_ask(id);
            let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { continue };
            let mut i = 0;
            while i < tab.tab.asks.len() {
                let is_select = matches!(tab.tab.asks[i].ask, Ask::Select { .. });
                let alone_in_front = i == 0 && tab.tab.asks.len() == 1 && shown;
                if is_select && !alone_in_front {
                    tab.tab.answer_at(i, Answer::Cancel);
                } else {
                    i += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
