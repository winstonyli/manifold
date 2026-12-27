//! Applying a finished tab spawn (`spawn_tab_async`) to App: the new node, a failed card, or a toast, per
//! `SpawnPurpose`.

use super::*;

impl App {
    /// Applies a finished `spawn_tab_async` call — inserts the new tab node
    /// (or leaves a failed card, or toasts for a split), with per-`SpawnPurpose` follow-up.
    /// Focus/visibility for `Respawn` is decided here, at completion time.
    pub(crate) fn handle_tab_spawn_result(&mut self, outcome: TabSpawnOutcome) {
        let TabSpawnOutcome {
            spawn:
                TabSpawn { id, url, kind, parent, group, jar: spawn_jar, pos, purpose, carry, fallback_kind, storage },
            generation,
            result,
            jar,
        } = outcome;
        let TabCarry { anchor, zoom_factor, title, muted } = carry;
        // What the tab was started with, its trees included, is what it lands with (`seed_landing`).
        let trees = self.spawns.spawning.remove(&id).map(|snap| snap.trees).unwrap_or_default();
        let remote = self.spawns.remote_in_flight.remove(&id);
        self.spawns.count_down(1);
        // Spawned for a session that's since been replaced: dropping the
        // `ViewTab` shuts its view host down. See `session_generation`.
        if generation != self.spawns.session_generation {
            return;
        }
        // A tab landing on the page it showed (crash, swap, restore, wake) knows only `url`: its trail restarts there
        // (`NavHistory::view_reset`), so that page is no visit. A new tab's first report is one, even when its engine
        // was replaced before making it: a respawn of a trail still empty leaves it so.
        let trail = self.scoped.nav_history.get(&id);
        let never_reported = matches!(purpose, SpawnPurpose::Respawn) && trail.is_none_or(|h| h.cursor_url().is_none());
        if purpose.lands_existing() && !never_reported {
            self.scoped.nav_history.entry(id).or_default().view_reset(&url, std::time::Instant::now());
        }
        // A group dissolved while this spawn was still in flight (spawning
        // is async, see this fn's own doc comment) would otherwise leave
        // the new tab pointing at a group id nothing can navigate into —
        // same guard `reopen_node`'s placement applies for the same
        // reason, centralized here since every spawn path funnels through
        // this one function.
        let (parent, group, anchor, muted) = if self.spawns.wakes_in_flight.remove(&id) {
            match self.nodes.get(&id).and_then(|n| n.as_unloaded()) {
                Some(tab) => {
                    let carried = self.doc.mirror.carried(id);
                    let anchor = carried.anchor();
                    let Carried { parent, group, .. } = carried;
                    (parent, group, anchor, tab.muted)
                }
                // Closed while waking (see `wakes_in_flight`): `remove_tab`
                // queued its delete, which this save commits -- without
                // this, nothing else ever saves it again.
                None => {
                    self.save_session();
                    return;
                }
            }
        } else {
            (parent, group, anchor, muted)
        };
        if purpose.lands_existing() && self.spawns.pending_respawn_focus == Some(id) {
            self.spawns.pending_respawn_focus = None;
        }
        match result {
            Ok(mut tab) => {
                self.seed_landed_host(id, jar, (&purpose, fallback_kind), storage, &mut tab);
                let is_focused = match purpose {
                    SpawnPurpose::Root => true,
                    SpawnPurpose::New | SpawnPurpose::Split => false,
                    SpawnPurpose::Respawn | SpawnPurpose::Restore | SpawnPurpose::Wake => self.focused == Some(id),
                };
                // A split's secondary pane is always live even though it's
                // never `focused` -- true for a fresh `Split` spawn, and
                // also (the `self.split_tab` check) for a crash-respawn of
                // whatever tab currently happens to be playing that role,
                // which arrives as an ordinary `Respawn`, not `Split` --
                // see `SpawnPurpose::Split`'s own doc comment.
                let is_split = matches!(purpose, SpawnPurpose::Split) || self.split_tab == Some(id);
                // Image view covers the focused tab -- e.g. relaunching straight into Image view, or a crash respawn
                // of the tab it is covering -- so it needs no resize. Visibility is `sync_tab_visibility`'s.
                let focused_shown = is_focused && !self.showing_image_view();
                if muted {
                    tab.send(&HostToView::SetMuted { muted: true });
                }
                self.nodes.insert(
                    id,
                    GraphNode {
                        runtime: Runtime::Tab(Box::new(TabPayload {
                            tab,
                            url: url.clone(),
                            title,
                            can_go_back: false,
                            can_go_forward: false,
                            loading: false,
                            audio_playing: false,
                            capture: Default::default(),
                            muted,
                            zoom_factor,
                            swap_target: None,
                            turn: crate::turn::Turn::new(!purpose.lands_existing()),
                        })),
                    },
                );
                let view_kind = session_sync::view_code(kind);
                let carried = Carried::tab(Some(pos), anchor, (parent, group), url.clone(), view_kind, spawn_jar);
                self.seed_landing(id, carried.with_trees(trees.clone()));
                if !self.node_order.contains(&id) {
                    self.node_order.push(id);
                }
                self.apply_pending_local(id);
                // A fresh attempt at a url resolves its earlier failed attempts; landing an existing tab (respawn,
                // restore, wake) is no new intent and leaves a failed card the user placed alone.
                if matches!(purpose, SpawnPurpose::Root | SpawnPurpose::New) {
                    self.clear_failed_cards(&url, id);
                }
                match purpose {
                    SpawnPurpose::Root => {
                        self.set_focused(Some(id));
                        self.view_mode = ViewMode::Graph;
                        self.send_resize_to(id);
                        self.send_zoom_to(id);
                    }
                    SpawnPurpose::New => {
                        self.send_zoom_to(id);
                        self.camera.reveal = Some(id);
                    }
                    SpawnPurpose::Split => {
                        self.split_tab = Some(id);
                        self.send_zoom_to(id);
                        self.send_resize_to(id);
                        // The primary pane was rendering at full width until
                        // now -- it needs to shrink to half now that
                        // `content_size_px` sees `split_tab` as set.
                        if let Some(focused_id) = self.focused {
                            self.send_resize_to(focused_id);
                        }
                    }
                    SpawnPurpose::Respawn | SpawnPurpose::Wake => {
                        // A wake is a host-started load, same as a restore
                        // (`note_host_load`); a plain respawn (crash
                        // recovery, engine swap) needs no such marking --
                        // it isn't a url change at all.
                        if matches!(purpose, SpawnPurpose::Wake) {
                            self.note_host_load(id);
                        }
                        // A respawned tab is a fresh view-host process
                        // that starts at that engine's own default zoom --
                        // unlike Root/New/Split/Restore above, this arm
                        // never told it about `zoom_factor` at all, so a
                        // crash-recovery or engine-swap respawn silently
                        // reset the page's zoom while Settings kept
                        // showing the configured value.
                        self.send_zoom_to(id);
                        if focused_shown || is_split {
                            self.send_resize_to(id);
                        }
                    }
                    SpawnPurpose::Restore => {
                        self.note_host_load(id);
                        self.send_zoom_to(id);
                        if focused_shown {
                            self.send_resize_to(id);
                        }
                    }
                }
                self.land_remote_in_flight(id, remote);
                self.save_session();
            }
            Err(err) => {
                eprintln!("spawn tab failed for {id}: {err}");
                if let Some(fallback) = fallback_kind {
                    // The switch failed: the old engine is written back.
                    self.edit_view_kind(id, fallback);
                    self.queue_toast(format!(
                        "Couldn't switch to {}: {err}. Kept {}.",
                        view_label(kind),
                        view_label(fallback)
                    ));
                    let carry = TabCarry { anchor, zoom_factor, title, muted };
                    let spawn = TabSpawn {
                        id,
                        url,
                        kind: fallback,
                        parent,
                        group,
                        jar: spawn_jar,
                        pos,
                        purpose,
                        carry,
                        fallback_kind: None,
                        // The fallback respawn keeps the carry (D4).
                        storage,
                    };
                    if let Some(remote) = remote {
                        self.spawns.remote_in_flight.insert(spawn.id, remote);
                    }
                    self.respawn_tab(spawn);
                    return;
                }
                // A tab keeps its place as a failed card rather than disappearing (see `UnloadedTabPayload`):
                // one that already existed (a crash restart, a restored session or group, a retry) and one just
                // asked for (Root, New). A split's secondary pane is not a card (`App::split_tab`).
                if !matches!(purpose, SpawnPurpose::Split) {
                    // "Couldn't start Blink (CEF): Blink (CEF) is not installed" says it twice.
                    let toast = match err {
                        process_manager::SpawnError::ViewMissing(_)
                        | process_manager::SpawnError::ViewOutdated(_)
                        | process_manager::SpawnError::ViewUnavailable(..) => {
                            format!("Couldn't open {}: {err}", Self::toast_url(&url))
                        }
                        _ => format!("Couldn't start {} for {}: {err}", view_label(kind), Self::toast_url(&url)),
                    };
                    self.queue_failure_toast(kind, &url, group, &err.to_string(), toast);
                    // The same intent failing again refreshes the card already standing for it.
                    if matches!(purpose, SpawnPurpose::Root | SpawnPurpose::New) {
                        if let Some(twin) = self.failed_twin(id, &url, kind, group) {
                            if let Some(Runtime::Unloaded(tab)) =
                                self.nodes.get_mut(&twin).map(|node| &mut node.runtime)
                            {
                                tab.state = UnloadedState::Failed(err.to_string());
                            }
                            if matches!(purpose, SpawnPurpose::Root) {
                                self.view_mode = ViewMode::Graph;
                            }
                            self.camera.reveal = Some(twin);
                            self.queue_delete(id);
                            self.save_session();
                            return;
                        }
                    }
                    // A retry (or restart) that fails beside a card already failed for its intent, which a Root/New
                    // failure made while the retry was waking, keeps the retried card (its id is the one in use) and
                    // drops the other: one card per intent, with this error.
                    if matches!(purpose, SpawnPurpose::Respawn | SpawnPurpose::Wake) {
                        if let Some(twin) = self.failed_twin(id, &url, kind, group) {
                            self.remove_tab(twin);
                        }
                    }
                    let state = UnloadedState::Failed(err.to_string());
                    let failed = UnloadedTabPayload { url: url.clone(), title, muted, zoom_factor, state };
                    let runtime = Runtime::Unloaded(failed);
                    self.nodes.insert(id, GraphNode { runtime });
                    // A tab the mirror holds already shows the engine that failed: a switch's target, written when
                    // it started (`edit_view_kind`); a new one lands on it here.
                    let view_kind = session_sync::view_code(kind);
                    let carried = Carried::tab(Some(pos), anchor, (parent, group), url, view_kind, spawn_jar);
                    self.seed_landing(id, carried.with_trees(trees.clone()));
                    if !self.node_order.contains(&id) {
                        self.node_order.push(id);
                    }
                    self.apply_pending_local(id);
                    if matches!(purpose, SpawnPurpose::Root) {
                        // Success switches to Graph view; the failed card must be seen too.
                        self.view_mode = ViewMode::Graph;
                    }
                    if matches!(purpose, SpawnPurpose::Root | SpawnPurpose::New) {
                        self.camera.reveal = Some(id);
                    }
                    self.land_remote_in_flight(id, remote);
                    self.save_session();
                    return;
                }
                self.queue_toast(format!("Couldn't start split view: {err}"));
                // A save while it was in flight may have created it
                // (`spawning`); it's gone now. One never
                // created is just forgotten.
                self.queue_delete(id);
                self.save_session();
            }
        }
    }

    /// A tab for `url` landed (`landed`): failed cards for the same url in the landing tab's group (any engine),
    /// other than `landed`, are resolved. Each is deleted outright (not closed, so never in Recently Closed), and
    /// removed without a save: the landing's own save commits the delete, after the parked remote changes
    /// land. Another url's card, or the same url's card in another group, stays.
    fn clear_failed_cards(&mut self, url: &str, landed: NodeId) {
        let group = self.doc.mirror.group(landed);
        let stale: Vec<NodeId> = self
            .nodes
            .iter()
            .filter(|(id, node)| {
                **id != landed
                    && self.doc.mirror.group(**id) == group
                    && node
                        .as_unloaded()
                        .is_some_and(|tab| matches!(tab.state, UnloadedState::Failed(_)) && tab.url == url)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.remove_tab(id);
        }
    }

    /// Seeds a landing tab's mirror entry (`Mirror::seed`: only an id with none) and its layout entry, both at
    /// `carried.pos` (a new tab's spawn position). A tab mid-respawn or waking keeps both: its layout
    /// entry is keyed by id, so the respawn's remove-and-reinsert leaves it where it was drawn.
    ///
    /// A tab mid-respawn keeps its mirror entry
    /// and the link cascades reach it (`App::linked_ids`), but a new spawn has none until here: one whose group was
    /// removed while it was in flight would land in a group nothing can navigate into. It lands where the document
    /// shows it instead, in the mirror only (`follow_remote_group`): the removal was a cascade, not a move of this
    /// tab, and a queued move would override another replica's placement of it.
    ///
    /// A jar deleted while a new spawn was in flight needs no fix-up: the edge dangles and resolves to the Default.
    fn seed_landing(&mut self, id: NodeId, carried: Carried) {
        let ty = crate::store::model::Kind::Tab.type_str().unwrap_or_default().to_owned();
        let carried = carried.with_str(field::TYPE, ty);
        self.layout.entry(id).or_insert(carried.pos().unwrap_or_default());
        self.doc.mirror.seed(id, &carried);
        if self.doc.mirror.group(id).is_some_and(|g| !self.nodes.contains_key(&g)) {
            let group = self.shown_group(id);
            self.follow_remote_group(id, group);
        }
    }

    /// The nearest group above `id` in the document that is here: `Doc::effective_group`, except that a group this
    /// replica removed and hasn't saved yet is passed over too, as the save that deletes it will. `None` (the top
    /// level) for a node the document doesn't hold yet.
    fn shown_group(&self, id: NodeId) -> Option<NodeId> {
        let doc = self.doc.journal.as_ref()?.doc();
        let mut group = doc.nodes.get(&id)?.group;
        for _ in 0..=doc.nodes.len() {
            let at = group?;
            if self.nodes.contains_key(&at) {
                return Some(at);
            }
            group = doc.nodes.get(&at)?.group;
        }
        None
    }
}
