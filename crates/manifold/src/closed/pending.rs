//! A close in two steps (spec `2026-11-15-page-asks-design.md`, "Closing a tab"): `close_nodes` first probes each live
//! tab's page for a `beforeunload` guard, asks Leave/Stay of the guarded ones one at a time, and only when every tab
//! is ready does `finish_close` run today's close (`close_node_now`). Stay on any question drops the whole close.
//!
//! Readiness is read from the tabs' own state each frame (`advance_pending_closes`), so nothing else (node removal,
//! respawn, sweeps) has to tell a close.

use super::*;
use crate::tabs::sleep::state::PENDING_TIMEOUT;
use manifold_view_protocol::HostToView;
use std::collections::BTreeSet;
use std::time::Instant;

/// A close waiting on its pages.
#[derive(Debug, Default)]
pub(crate) struct PendingClose {
    /// The nodes the action closes, outermost first (stable by `group_depth`).
    roots: Vec<NodeId>,
    /// Tabs sent `QueryPageState { leave_guard: true }` and not yet answered, with when it was sent.
    waiting: HashMap<NodeId, Instant>,
    /// Tabs whose page has a guard and that are still to be asked, in id order. The head is the one asked: a
    /// `Close` `Leave` sits in its queue.
    guarded: Vec<NodeId>,
}

impl PendingClose {
    /// Whether a probe is still out (`debug_idle_blockers`).
    pub(crate) fn is_probing(&self) -> bool {
        !self.waiting.is_empty()
    }
}

impl App {
    /// Closes `roots` as one action: nodes with no live tab under them close at once; otherwise each live tab is probed
    /// for a `beforeunload` guard first (see the module). A root that overlaps a pending close joins it. Outermost
    /// roots go first, so a member selected beside its group is skipped (already hidden with it).
    pub(crate) fn close_nodes(&mut self, roots: impl IntoIterator<Item = NodeId>) {
        let mut seen = HashSet::new();
        let mut roots: Vec<NodeId> = roots.into_iter().filter(|id| seen.insert(*id)).collect();
        roots.sort_by_cached_key(|id| self.group_depth(*id));
        let mut fresh = Vec::new();
        for root in roots {
            let overlapping: Vec<usize> = (0..self.scoped.pending_closes.len())
                .filter(|&i| self.close_overlaps(&self.scoped.pending_closes[i], root))
                .collect();
            if overlapping.is_empty() {
                fresh.push(root);
            } else {
                self.join_pending_close(&overlapping, root);
            }
        }
        if fresh.is_empty() {
            return;
        }
        let probed: Vec<NodeId> =
            self.live_tabs_under(&fresh).into_iter().filter(|&t| !self.tab_has_engine_dialog(t)).collect();
        if probed.is_empty() {
            self.finish_close(&fresh);
            return;
        }
        let now = Instant::now();
        let mut close = PendingClose { roots: fresh, ..PendingClose::default() };
        for tab in probed {
            self.probe_for_close(&mut close, tab, now);
        }
        self.scoped.pending_closes.push(close);
    }

    /// A tab's reply to a close's probe (`PageState.leave_guard` was `Some`). A reply from a tab no close waits on is
    /// ignored. With a guard the tab moves to `guarded`, in id order.
    pub(crate) fn page_state_for_close(&mut self, tab: NodeId, guard: bool) {
        for close in &mut self.scoped.pending_closes {
            if close.waiting.remove(&tab).is_some() && guard && !close.guarded.contains(&tab) {
                close.guarded.push(tab);
                close.guarded.sort();
            }
        }
    }

    /// Runs once a frame: drops from each close the tabs that no longer need waiting for, asks the next question,
    /// finishes the closes that are ready, and pops the questions of closes that are gone.
    pub(crate) fn advance_pending_closes(&mut self, now: Instant) {
        if self.scoped.pending_closes.is_empty() && !self.any_close_question() {
            return;
        }
        let mut closes = std::mem::take(&mut self.scoped.pending_closes);
        closes.retain_mut(|close| !self.advance_close(close, now));
        self.scoped.pending_closes = closes;
        let asked: HashSet<NodeId> = self.scoped.pending_closes.iter().flat_map(|c| c.guarded.clone()).collect();
        for (id, node) in &mut self.nodes {
            if let Some(tab) = node.as_tab_mut().filter(|t| !asked.contains(id) && t.tab.has_close_question()) {
                tab.tab.drop_close_questions();
            }
        }
    }

    /// The user's answer to tab `tab`'s close question: Leave makes it ready, Stay drops the whole close, so nothing
    /// is closed and the tabs already answered stay open too.
    pub(crate) fn close_answered(&mut self, tab: NodeId, leave: bool) {
        let Some(at) = self.scoped.pending_closes.iter().position(|c| c.guarded.contains(&tab)) else { return };
        if leave {
            self.scoped.pending_closes[at].guarded.retain(|t| *t != tab);
        } else {
            self.scoped.pending_closes.remove(at);
        }
        self.advance_pending_closes(Instant::now());
    }

    /// Whether any tab has a close question queued.
    fn any_close_question(&self) -> bool {
        self.nodes.values().any(|n| n.as_tab().is_some_and(|t| t.tab.has_close_question()))
    }

    /// One close's frame; true when it finished.
    fn advance_close(&mut self, close: &mut PendingClose, now: Instant) -> bool {
        close
            .waiting
            .retain(|id, sent| now.saturating_duration_since(*sent) < PENDING_TIMEOUT && self.tab_blocks_close(*id));
        close.guarded.retain(|id| self.tab_blocks_close(*id));
        if let Some(&head) = close.guarded.first() {
            if !close.guarded.iter().any(|t| self.tab_has_close_question(*t)) {
                self.ask_close_question(head);
            }
        }
        if close.waiting.is_empty() && close.guarded.is_empty() {
            self.finish_close(&close.roots);
            return true;
        }
        false
    }

    /// Whether the close still has to wait for or ask tab `id`: it has a running engine and no dialog of its own.
    fn tab_blocks_close(&self, id: NodeId) -> bool {
        self.nodes.get(&id).and_then(|n| n.as_tab()).is_some_and(|t| !t.tab.has_engine_dialog())
    }

    fn tab_has_engine_dialog(&self, id: NodeId) -> bool {
        self.nodes.get(&id).and_then(|n| n.as_tab()).is_some_and(|t| t.tab.has_engine_dialog())
    }

    fn tab_has_close_question(&self, id: NodeId) -> bool {
        self.nodes.get(&id).and_then(|n| n.as_tab()).is_some_and(|t| t.tab.has_close_question())
    }

    /// Queues the `Leave` question on tab `id` and shows it: the tab opens in Tab view when it is not shown.
    fn ask_close_question(&mut self, id: NodeId) {
        let Some(tab) = self.nodes.get_mut(&id).and_then(|n| n.as_tab_mut()) else { return };
        tab.tab.ask_close_question();
        self.show_close_question(id);
    }

    /// Opens tab `id` in Tab view unless its question already shows.
    fn show_close_question(&mut self, id: NodeId) {
        if !self.tab_shows_ask(id) && !(self.showing_tab_view() && self.focused == Some(id)) {
            self.focus_tab(id);
        }
    }

    /// Sends tab `tab` the probe and records it in `close`.
    fn probe_for_close(&self, close: &mut PendingClose, tab: NodeId, now: Instant) {
        if let Some(node) = self.nodes.get(&tab).and_then(|n| n.as_tab()) {
            node.tab.send(&HostToView::QueryPageState { leave_guard: true });
            close.waiting.insert(tab, now);
        }
    }

    /// The tabs with a running engine at or under `roots` (membership as `close_node_now` reads it), once each.
    fn live_tabs_under(&self, roots: &[NodeId]) -> Vec<NodeId> {
        let mut tabs = BTreeSet::new();
        for &root in roots {
            let members =
                members_under(root, &self.node_order, |m| self.doc.mirror.group(*m), |m| self.is_container(*m));
            tabs.extend(
                std::iter::once(root)
                    .chain(members)
                    .filter(|id| self.nodes.get(id).is_some_and(|n| n.as_tab().is_some())),
            );
        }
        tabs.into_iter().collect()
    }

    /// Whether `root` is, contains or sits inside one of `close`'s roots.
    fn close_overlaps(&self, close: &PendingClose, root: NodeId) -> bool {
        let group = |k: &NodeId| self.doc.mirror.group(*k);
        let inside = |node: NodeId, outer: NodeId| crate::store::walk::ancestors(node, group).any(|a| a == outer);
        close.roots.iter().any(|&q| q == root || inside(root, q) || inside(q, root))
    }

    /// Merges the pending closes at `indices` into one that also holds `root`: its tabs not already in the close are
    /// probed, and the close's question, if one is up, shows again.
    fn join_pending_close(&mut self, indices: &[usize], root: NodeId) {
        let mut merged = PendingClose::default();
        for &i in indices.iter().rev() {
            let close = self.scoped.pending_closes.remove(i);
            merged.roots.extend(close.roots);
            merged.waiting.extend(close.waiting);
            merged.guarded.extend(close.guarded);
        }
        let known: BTreeSet<NodeId> = self.live_tabs_under(&merged.roots).into_iter().collect();
        merged.roots.push(root);
        merged.roots.sort_by_cached_key(|id| self.group_depth(*id));
        merged.roots.dedup();
        merged.guarded.sort();
        merged.guarded.dedup();
        let now = Instant::now();
        for tab in self.live_tabs_under(&[root]) {
            if !known.contains(&tab) && !self.tab_has_engine_dialog(tab) {
                self.probe_for_close(&mut merged, tab, now);
            }
        }
        let head = merged.guarded.iter().copied().find(|t| self.tab_has_close_question(*t));
        self.scoped.pending_closes.push(merged);
        if let Some(head) = head {
            self.show_close_question(head);
        }
    }

    /// The second step: starts the shutdown of the live tabs under the roots still linked together (their
    /// `SHUTDOWN_FLUSH` waits share one deadline), then closes each root as `close_node_now` does.
    fn finish_close(&mut self, roots: &[NodeId]) {
        let linked: Vec<NodeId> = roots.iter().copied().filter(|r| self.is_linked(*r)).collect();
        let tabs = self.live_tabs_under(&linked);
        self.begin_tabs_shutdown(&tabs);
        for &root in roots {
            if self.is_linked(root) {
                self.close_node_now(root);
            }
        }
    }
}

#[cfg(test)]
mod tests;
