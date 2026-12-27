//! The panes of Tab view on App: which tabs are on screen, starting those that sleep, and adding and closing a pane.
//! The arrangement itself is `panes::Layouts`.

use super::*;
use crate::panes::Axis;

impl App {
    /// The tabs Tab view holds, in order, also while it leaves for the graph.
    pub(crate) fn tab_view_panes(&self) -> Vec<NodeId> {
        match self.focused.filter(|_| self.showing_tab_view()) {
            Some(focused) => self.layouts.shown(focused),
            None => Vec::new(),
        }
    }

    /// The tabs on screen as panes, in order: none once Tab view leaves for the graph, when only the focused tab's
    /// page is drawn, shrinking into its card.
    pub(crate) fn shown_panes(&self) -> Vec<NodeId> {
        let leaving = self.transition.as_ref().is_some_and(|t| matches!(t.kind, TransitionKind::ToGraph));
        if leaving {
            return Vec::new();
        }
        self.tab_view_panes()
    }

    /// Starts the engine of every tab on screen that sleeps. A failed one waits to be opened.
    pub(crate) fn wake_shown(&mut self) {
        for id in self.shown_panes() {
            let card = self.nodes.get(&id).and_then(|n| n.as_unloaded());
            if card.is_some_and(|t| t.state == UnloadedState::Sleeping) {
                self.wake_tab(id, self.doc.mirror.view_kind(id));
            }
        }
    }

    /// Puts tab `id` in a new pane after `beside` along `axis`, taking it out of where it was, and focuses it. With
    /// either gone there is no pane to make: `id` just opens.
    pub(crate) fn place_tab(&mut self, beside: NodeId, axis: Axis, id: NodeId) {
        if [beside, id].iter().all(|&tab| self.pane_tab(tab).is_some()) {
            self.layouts.place(beside, axis, id);
        }
        self.focus_tab(id);
    }

    /// Opens tab `from`'s address again on `kind`, in its group and jar, in a new pane after it along `axis`, and
    /// focuses that. The tab needs no live page.
    pub(crate) fn split_in(&mut self, from: NodeId, axis: Axis, kind: ViewKind) {
        let Some(url) = self.pane_tab(from).map(|t| t.url) else { return };
        let (group, jar) = match self.spawns.spawning.get(&from) {
            // A tab still starting for the first time is only in its spawn.
            Some(spawn) => (spawn.group, spawn.jar()),
            None => (self.group_of(Some(from)), self.doc.mirror.jar(from)),
        };
        let new = self.spawn_new_tab_with_kind(Some(from), group, &url, kind, SpawnPurpose::New, jar, None);
        self.place_tab(from, axis, new);
    }

    /// Takes the focused pane out of its layout and focuses the next; its tab stays a card. Nothing for a lone tab.
    pub(crate) fn close_pane(&mut self) {
        if let Some(next) = self.focused.and_then(|id| self.layouts.remove(id)) {
            self.set_focused(Some(next));
            self.save_session();
        }
    }
}

#[cfg(test)]
mod tests;
