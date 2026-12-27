//! Which tab is focused (`App::focused`, written only here), and what opening a card does to it.

use super::*;

impl App {
    /// Focuses `id`. A change first closes the old tab's find bar and releases the keys its page holds, while
    /// `focused` still names that page.
    pub(crate) fn set_focused(&mut self, id: Option<NodeId>) {
        if self.focused == id {
            return;
        }
        self.close_find_bar();
        self.release_page_keys();
        self.focused = id;
    }

    /// Peek-click commits focus and switches the view to Tab; `sync_tab_visibility` then moves rendering from the
    /// old tab to this one. A split's secondary pane (`split_tab`) is never focused; switching primary focus to a
    /// different tab closes whatever split was open, since a split is only meaningful paired with the tab it was
    /// opened against. An unloaded tab (`UnloadedTabPayload`) is woken.
    pub(crate) fn focus_tab(&mut self, id: NodeId) {
        self.spawns.pending_trail_focus = None;
        self.end_note_edits();
        if self.focused != Some(id) {
            self.close_split();
        }
        self.set_focused(Some(id));
        self.viewed_image = None;
        self.view_mode = ViewMode::Item;
        // An unloaded tab opens by starting its engine; Tab view shows the
        // respawning placeholder until it lands (`pending_respawn_focus`).
        if self.nodes.get(&id).and_then(|n| n.as_unloaded()).is_some() {
            self.spawns.pending_respawn_focus = Some(id);
            self.wake_tab(id, self.doc.mirror.view_kind(id));
        }
        self.send_resize_to(id);
        self.save_session();
    }

    /// Maximizes `id` into Item view, whatever its kind -- a Tab goes
    /// through `focus_tab`; an Image becomes `viewed_image` (the last tab
    /// stays `focused`, hidden, exactly as in Graph view). Kinds with no
    /// Item view are a no-op (and a debug-build assertion).
    pub(crate) fn focus_item(&mut self, id: NodeId) {
        let Some(kind) = self.card_kind(id) else { return };
        match kind.ty {
            crate::store::model::TYPE_TAB => self.focus_tab(id),
            // Nothing to view until the decode lands (`ImagePayload::decoding`).
            crate::store::model::TYPE_IMAGE
                if self.nodes.get(&id).and_then(|n| n.as_image()).is_some_and(|i| i.decoding()) => {}
            crate::store::model::TYPE_IMAGE => {
                self.end_note_edits();
                self.close_find_bar();
                self.close_split();
                self.viewed_image = Some(id);
                self.image_view = ImageViewState::default();
                self.view_mode = ViewMode::Item;
                self.save_session();
            }
            ty => debug_assert!(false, "focus_item: {ty} nodes have no Item view"),
        }
    }
}

#[cfg(test)]
mod tests {
    /// Every other way to change focus would skip what a change must do to the page it leaves.
    #[test]
    fn focus_is_written_in_one_place() {
        let found = crate::src_scan::offenders(&["self.focused = "], "tabs/focus.rs");
        // `OmniBar` has a field of that name.
        assert!(matches!(found.as_slice(), [one] if one.ends_with("omnibar.rs")), "{found:?}");
    }
}
