//! Personal state (spec "Personal state"): what this profile shows and
//! how, never merged. JSON inside `session.mnf.local`'s state bytes
//! (never merged, never in the shared document).

use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::node::Runtime;
use crate::panes::Layouts;
use crate::session_sync::SAVE_RETRY;
use crate::store::journal::JournalError;
use crate::store::model::{Node, NodeId};
use crate::{App, ViewMode};

/// Personal state keyed by node id `K`: `NodeId` for the live profile, the file's own id text (`String`) for an
/// imported session file until `remap` gives its nodes fresh ids. An id that does not read as a `K` is dropped on
/// its own, never failing the file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(bound(serialize = "K: Serialize + Ord", deserialize = "K: FromStr + Ord"))]
pub(crate) struct LocalState<K = NodeId> {
    #[serde(default, deserialize_with = "lenient_id")]
    pub focused: Option<K>,
    /// Item view (a tab or image full-size) rather than Graph view.
    #[serde(default)]
    pub view_item: bool,
    #[serde(default, deserialize_with = "lenient_id")]
    pub current_group: Option<K>,
    #[serde(default, deserialize_with = "lenient_id")]
    pub viewed_image: Option<K>,
    /// The tabs that share Tab view (`App::layouts`).
    #[serde(default, skip_serializing_if = "Layouts::is_empty")]
    pub layouts: Layouts<K>,
    /// Each level's view (`None` the top level; a JSON level under its Json node's id), written as an object keyed by
    /// the level's id text, the top level under `TOP_LEVEL`. An entry whose key or value does not read costs only
    /// itself (`lenient_levels`).
    #[serde(default, serialize_with = "levels_by_key", deserialize_with = "lenient_levels")]
    pub levels: BTreeMap<Option<K>, LevelView>,
    /// Per node, by live id.
    #[serde(default, deserialize_with = "crate::profile::file::lenient_map")]
    pub nodes: BTreeMap<K, LocalNode>,
    /// Copy path on a JSON level gives the accessor form
    /// (`users[0].name`) rather than a JSON Pointer.
    #[serde(default)]
    pub json_accessor_paths: bool,
    /// The JSON outline panel is hidden.
    #[serde(default)]
    pub json_outline_hidden: bool,
    /// The right panel's width (the JSON outline and the card pane), once resized.
    #[serde(default)]
    pub right_panel_width: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct LocalNode {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub muted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub editing: bool,
    /// A tab's current url, when its page moved on from the shared `url`
    /// without sharing (a redirect, a script's navigation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_url: Option<LiveUrl>,
}

/// See `LocalNode::live_url`. A restart reopens `url` while the shared
/// `url` is still `from`; once another replica has shared a new one, that
/// wins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LiveUrl {
    pub url: String,
    pub from: String,
}

fn is_false(b: &bool) -> bool {
    !b
}

/// A level's view as it was left (`LocalState::levels`, `App::level_views`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct LevelView {
    /// The camera rect `[min x, min y, max x, max y]`; `None` once a non-finite one was dropped
    /// (`LocalState::finite`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<[f32; 4]>,
    /// Collapse Groups: this level's group cards hide their member-thumbnail grid (`card/group_body.rs`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub collapsed: bool,
}

impl LevelView {
    pub(crate) fn new(camera: egui::Rect, collapsed: bool) -> Self {
        LevelView { camera: Some([camera.min.x, camera.min.y, camera.max.x, camera.max.y]), collapsed }
    }

    pub(crate) fn camera_rect(&self) -> Option<egui::Rect> {
        self.camera.map(|[x0, y0, x1, y1]| egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1)))
    }

    /// Where the camera goes on entering this level: the saved rect while it is a usable rect that still meets `fit`
    /// (the level's fit-all rect, `App::fit_all_nodes_scene_rect`), else `fit`.
    pub(crate) fn camera_or(&self, fit: egui::Rect) -> egui::Rect {
        self.camera_rect().filter(|r| r.is_finite() && r.is_positive() && r.intersects(fit)).unwrap_or(fit)
    }
}

/// The key the top level's view is written under in `LocalState::levels`; a group's is its id text.
const TOP_LEVEL: &str = "top";

/// A `LocalState::levels` key as written: `TOP_LEVEL` for the top level, else the id's own text.
struct LevelKey<'a, K>(Option<&'a K>);

impl<K: Serialize> Serialize for LevelKey<'_, K> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            None => s.serialize_str(TOP_LEVEL),
            Some(id) => id.serialize(s),
        }
    }
}

fn levels_by_key<S: serde::Serializer, K: Serialize>(
    levels: &BTreeMap<Option<K>, LevelView>,
    s: S,
) -> Result<S::Ok, S::Error> {
    s.collect_map(levels.iter().map(|(level, view)| (LevelKey(level.as_ref()), view)))
}

/// `LocalState::levels` as read: an entry whose key is neither `TOP_LEVEL` nor a `K`, or whose value is not a
/// `LevelView`, is dropped on its own.
fn lenient_levels<'de, D: serde::Deserializer<'de>, K: FromStr + Ord>(
    d: D,
) -> Result<BTreeMap<Option<K>, LevelView>, D::Error> {
    let raw = HashMap::<String, serde_json::Value>::deserialize(d)?;
    Ok(raw
        .into_iter()
        .filter_map(|(key, value)| {
            let level = if key == TOP_LEVEL { None } else { Some(key.parse().ok()?) };
            Some((level, serde_json::from_value(value).ok()?))
        })
        .collect())
}

/// An id that does not read as a `K` is none.
fn lenient_id<'de, D: serde::Deserializer<'de>, K: FromStr>(d: D) -> Result<Option<K>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.and_then(|text| text.parse().ok()))
}

/// Whether `a` and `b` differ enough to write. Compared as written (`LocalState::finite`): a non-finite value is never
/// written, so it must not read as a change either.
pub(crate) fn differs(a: &LocalState, b: &LocalState) -> bool {
    a.finite() != b.finite()
}

/// The personal-state file's write bookkeeping (`App::local_persist`).
pub(crate) struct LocalPersist {
    /// Personal state (spec "Personal state") last written to
    /// `session.mnf.local`, or read at startup: `maybe_write_local` skips
    /// writing when the current state compares equal, so an idle session
    /// never rewrites the file.
    pub(crate) local_written: Option<LocalState>,
    /// Set while startup couldn't read `session.mnf.local` (another
    /// window held the lock, or the read failed): nothing writes it, so
    /// this profile's saved state isn't replaced by defaults, and
    /// `poll_store` retries the read.
    pub(crate) local_unread: Option<crate::session_sync::LocalUnread>,
    /// When `local_written` was last written (or, at startup, `Instant::now`
    /// so the first `EVERY` window starts from launch, not from `UNIX_EPOCH`).
    pub(crate) local_written_at: std::time::Instant,
    /// Personal-state entries for nodes `apply_local` found still spawning
    /// (no live node yet): applied once each one's node is inserted
    /// (`handle_tab_spawn_result`), then removed. The view fields are resolved once, in `apply_local`
    /// itself, since spawning is enough for those to take effect.
    pub(crate) pending_local: Option<HashMap<NodeId, LocalNode>>,
}

impl Default for LocalPersist {
    fn default() -> Self {
        Self {
            local_written: None,
            local_unread: None,
            local_written_at: std::time::Instant::now(),
            pending_local: None,
        }
    }
}

impl<K> Default for LocalState<K> {
    fn default() -> Self {
        Self {
            focused: None,
            view_item: false,
            current_group: None,
            viewed_image: None,
            layouts: Layouts::default(),
            levels: BTreeMap::new(),
            nodes: BTreeMap::new(),
            json_accessor_paths: false,
            json_outline_hidden: false,
            right_panel_width: None,
        }
    }
}

impl LocalState<String> {
    /// This file-keyed state with ids renamed by `map` (an import gave nodes fresh ids); ids `map` lacks are dropped.
    pub(crate) fn remap(self, map: &HashMap<String, NodeId>) -> LocalState {
        let id = |old: &Option<String>| old.as_ref().and_then(|o| map.get(o)).copied();
        LocalState {
            focused: id(&self.focused),
            current_group: id(&self.current_group),
            viewed_image: id(&self.viewed_image),
            layouts: self.layouts.map(&|old| map.get(old).copied()),
            levels: self
                .levels
                .into_iter()
                .filter_map(|(level, view)| {
                    let level = match level {
                        None => None,
                        Some(old) => Some(*map.get(&old)?),
                    };
                    Some((level, view))
                })
                .collect(),
            nodes: self.nodes.into_iter().filter_map(|(k, v)| Some((*map.get(&k)?, v))).collect(),
            view_item: self.view_item,
            json_accessor_paths: self.json_accessor_paths,
            json_outline_hidden: self.json_outline_hidden,
            right_panel_width: self.right_panel_width,
        }
    }
}

impl LocalState {
    /// This state as written: serde_json writes NaN and infinity as `null`, which a plain `f32` can't read back, so one
    /// bad value would make the whole file unreadable. A non-finite camera or panel width is dropped (a level keeps its
    /// toggle), and a pane size gets its siblings' average.
    fn finite(&self) -> LocalState {
        let mut clean = self.clone();
        for view in clean.levels.values_mut() {
            view.camera = view.camera.filter(|r| r.iter().all(|v| v.is_finite()));
        }
        clean.layouts.tidy(|_| true);
        clean.right_panel_width = clean.right_panel_width.filter(|w| w.is_finite());
        clean
    }

    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&self.finite()).expect("personal state serializes")
    }

    /// `None` for bytes that aren't this shape: treated as a fresh start.
    pub(crate) fn from_bytes(bytes: &[u8]) -> Option<LocalState> {
        serde_json::from_slice(bytes).ok()
    }
}

/// Personal state startup couldn't read (`App::local_persist`.`local_unread`): when
/// `poll_store` next tries, and whether startup was a fresh start (no
/// graph node), when nothing is applied from what it reads.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LocalUnread {
    pub(crate) retry_at: std::time::Instant,
    pub(crate) fresh: bool,
}

/// Personal state from a `read_local`: the defaults for no store, no
/// state, one that doesn't decode, or a read that failed (which the caller
/// checks for itself first).
pub(crate) fn local_from(read: Option<Result<Option<Vec<u8>>, JournalError>>) -> LocalState {
    match read {
        Some(Ok(Some(bytes))) => LocalState::from_bytes(&bytes).unwrap_or_default(),
        _ => LocalState::default(),
    }
}

/// The fields a live tab and an unloaded one share, read alike for personal
/// state (`local_state`).
struct TabCommon<'a> {
    title: &'a str,
    muted: bool,
    zoom_factor: f64,
    url: &'a str,
}

fn tab_common(payload: &Runtime) -> Option<TabCommon<'_>> {
    match payload {
        Runtime::Tab(t) => Some(TabCommon { title: &t.title, muted: t.muted, zoom_factor: t.zoom_factor, url: &t.url }),
        Runtime::Unloaded(u) => {
            Some(TabCommon { title: &u.title, muted: u.muted, zoom_factor: u.zoom_factor, url: &u.url })
        }
        _ => None,
    }
}

impl App {
    /// The end of `restore_session`: personal state as read is what the
    /// file holds, so `maybe_write_local` skips an unchanged write; one
    /// that couldn't be read is retried instead, and never written over.
    pub(crate) fn arm_local(&mut self, unread: bool, fresh: bool) {
        if unread {
            self.doc.local_persist.local_written = None;
            self.doc.local_persist.local_unread =
                Some(LocalUnread { retry_at: std::time::Instant::now() + SAVE_RETRY, fresh });
        } else {
            self.doc.local_persist.local_written = Some(self.local_state());
            self.doc.local_persist.local_unread = None;
        }
    }

    /// Logs why startup couldn't read personal state, once (it's marked
    /// unread only there), unless another instance just held the lock:
    /// that is routine and the retry sees to it. Anything else (permission
    /// denied, say) may never clear, and personal state is then never
    /// written for this session. Names only the file, not its folder.
    pub(crate) fn log_local_unread(&self, err: &JournalError) {
        if matches!(err, JournalError::Io(io) if io.kind() == std::io::ErrorKind::WouldBlock) {
            return;
        }
        let file = self
            .doc
            .journal
            .as_ref()
            .map(|j| crate::store::local::path_for(j.path()))
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        eprintln!(
            "session: couldn't read personal state ({}): {err}; it stays unwritten until a retry reads it",
            file.as_deref().unwrap_or("?")
        );
    }

    /// Retries reading the personal state startup couldn't
    /// (`App::local_persist`.`local_unread`), at most every `SAVE_RETRY` and without
    /// waiting on the lock, so a busy peer never stalls a frame; `force`
    /// (at exit) tries now and waits as a save does. Once read, it's
    /// applied as startup would have, and the next due write saves the result. Only a
    /// state that decodes is applied: none, or a damaged one, leaves the
    /// live view as the user has had it since startup. At exit nothing is
    /// woken (the read only feeds the write that follows).
    pub(crate) fn retry_read_local(&mut self, force: bool) {
        let Some(unread) = self.doc.local_persist.local_unread else { return };
        let Some(journal) = self.doc.journal.as_ref() else { return };
        let read = if force {
            journal.read_local()
        } else if std::time::Instant::now() >= unread.retry_at {
            journal.read_local_within(std::time::Duration::ZERO)
        } else {
            return;
        };
        if matches!(read, Err(ref err) if !matches!(err, JournalError::Corrupt(_))) {
            self.doc.local_persist.local_unread =
                Some(LocalUnread { retry_at: std::time::Instant::now() + SAVE_RETRY, ..unread });
            return;
        }
        self.doc.local_persist.local_unread = None;
        // Unknown: the file holds what was read, not this merge (or nothing).
        self.doc.local_persist.local_written = None;
        let Some(local) = read.ok().flatten().and_then(|bytes| LocalState::from_bytes(&bytes)) else { return };
        if unread.fresh {
            self.keep_hidden(local.nodes);
        } else {
            self.apply_local(local);
            if !force {
                self.wake_focused();
            }
        }
    }

    /// `id`'s personal state as the live graph shows it: a tab's title, muted, zoom and unshared live url, a note's
    /// `editing`. Not its position: a settle derives that from the document (`settle_current_level`).
    pub(crate) fn local_node(&self, id: NodeId, node: &crate::GraphNode) -> LocalNode {
        let mut local = LocalNode::default();
        if let Some(tab) = tab_common(&node.runtime) {
            local.title = tab.title.to_string();
            local.muted = tab.muted;
            local.zoom = (tab.zoom_factor != self.settings.value.zoom_factor).then_some(tab.zoom_factor);
            // Against the shared url the mirror holds: a url this replica shares is edited (`edit_url`)
            // into it, so only an unshared move (a redirect, a script) is recorded.
            let from = self.doc.mirror.url(id);
            local.live_url = (from != tab.url).then(|| LiveUrl { url: tab.url.to_string(), from: from.to_owned() });
        } else if let Runtime::Note(n) = &node.runtime {
            local.editing = n.editing;
        }
        local
    }

    /// The level in view's live view: the camera (or, while an ease runs, where it is going: the level change or fit
    /// the user asked for, not a frame of the animation) and its Collapse Groups toggle. `switch_group_level` saves it
    /// for the level it leaves; personal state writes it for the level in view.
    pub(crate) fn live_level_view(&self) -> LevelView {
        // A camera still waiting for its session's framing is a placeholder, not a place the user chose.
        if self.camera.frame_restored {
            return LevelView { camera: None, collapsed: self.groups_collapsed };
        }
        LevelView::new(self.camera.target(), self.groups_collapsed)
    }

    /// This profile's personal state as the live graph currently shows it
    /// (spec "Personal state"): what to write to `session.mnf.local`. A
    /// node still spawning keeps its `pending_local` entry, so a quit
    /// before restored tabs land doesn't lose their placement and zoom.
    pub(crate) fn local_state(&self) -> LocalState {
        let item = self.view_mode == ViewMode::Item;
        let mut nodes: BTreeMap<NodeId, LocalNode> = self
            .nodes
            .iter()
            .map(|(&id, node)| (id, self.local_node(id, node)))
            .filter(|(_, n)| *n != LocalNode::default())
            .collect();
        if let Some(pending) = &self.doc.local_persist.pending_local {
            for (&id, node) in pending {
                if self.spawns.spawning.contains_key(&id) {
                    nodes.entry(id).or_insert_with(|| node.clone());
                }
            }
        }
        let doc = self.doc.journal.as_ref().map(|j| j.doc());
        // Hidden nodes keep theirs while the document still holds them (a Delete not yet seen is dropped).
        if let Some(doc) = doc {
            for (id, node) in &self.doc.hidden_local {
                if doc.nodes.get(id).is_some_and(Node::is_live) {
                    nodes.entry(*id).or_insert_with(|| node.clone());
                }
            }
        }
        // A level's view is kept while its group is shown or the document still holds it; the level in view's is live.
        let mut levels: BTreeMap<Option<NodeId>, LevelView> = self
            .scoped
            .level_views
            .iter()
            .filter(|(level, _)| {
                level.is_none_or(|g| {
                    self.nodes.contains_key(&g) || doc.is_some_and(|d| d.nodes.get(&g).is_some_and(Node::is_live))
                })
            })
            .map(|(&level, &view)| (level, view))
            .collect();
        levels.insert(self.current_group, self.live_level_view());
        LocalState {
            focused: self.focused,
            view_item: item,
            current_group: self.current_group,
            viewed_image: self.viewed_image.filter(|_| item),
            layouts: self.layouts.clone(),
            levels,
            nodes,
            json_accessor_paths: self.json_ui.json_accessor_paths,
            json_outline_hidden: !self.json_ui.json_outline_visible,
            right_panel_width: Some(self.right_panel_width),
        }
    }

    /// Applies `state` (personal state, from `session.mnf.local` or an
    /// imported/opened file) on top of the just-restored/imported live
    /// graph. A view field naming a node takes hold only when that node
    /// exists, live or still spawning; otherwise the caller's own default
    /// stands. A node still spawning keeps its entry in `self.doc.local_persist.pending_local`
    /// for `handle_tab_spawn_result` to apply once it lands.
    pub(crate) fn apply_local(&mut self, state: LocalState) {
        let here = |app: &App, id: &NodeId| app.nodes.contains_key(id) || app.spawns.spawning.contains_key(id);
        if let Some(id) = state.focused.filter(|id| here(self, id)) {
            self.set_focused(Some(id));
        }
        // A level that is hidden now falls back to its nearest shown ancestor (spec decision 3).
        let level = match (self.doc.journal.as_ref(), state.current_group) {
            (Some(j), Some(g)) => j.doc().shown_level(g),
            (_, group) => group,
        };
        if let Some(level) = level.filter(|id| here(self, id)) {
            self.current_group = Some(level);
        }
        if let Some(id) = state.viewed_image.filter(|id| here(self, id)) {
            self.viewed_image = Some(id);
        }
        let mut layouts = state.layouts;
        layouts.tidy(|id| here(self, &id));
        self.layouts = layouts;
        self.view_mode = if state.view_item { ViewMode::Item } else { ViewMode::Graph };
        self.json_ui.json_accessor_paths = state.json_accessor_paths;
        self.json_ui.json_outline_visible = !state.json_outline_hidden;
        if let Some(width) = state.right_panel_width {
            self.right_panel_width = width;
        }
        // Item view showing a tab still spawning (`focused` names it, but
        // it's not in `self.nodes` yet -- a tab's restore is always async):
        // `build_tab_view_ui` bounces an unknown-tab Item view back to
        // Graph every frame *unless* `pending_respawn_focus` names it, the
        // same guard a crash respawn or engine swap relies on to stay put
        // while its own tab is missing mid-respawn. Without this, Item view
        // never actually survives a restore -- it bounces to Graph the very
        // first frame after `apply_local`, before the spawn can land.
        if self.view_mode == ViewMode::Item && self.viewed_image.is_none() {
            if let Some(id) = self.focused {
                if !self.nodes.get(&id).is_some_and(|n| n.as_tab().is_some()) {
                    self.spawns.pending_respawn_focus = Some(id);
                }
            }
        }

        let mut pending = HashMap::new();
        let mut leftover = Vec::new();
        for (id, node) in state.nodes {
            if let Some(live) = self.nodes.get_mut(&id) {
                Self::apply_local_node(live, &node);
            } else if self.spawns.spawning.contains_key(&id) {
                pending.insert(id, node);
            } else {
                leftover.push((id, node));
            }
        }
        self.keep_hidden(leftover);
        if !pending.is_empty() {
            self.doc.local_persist.pending_local = Some(pending);
        }

        // The level in view takes its view now; the others wait in `level_views` for a switch (`enter_level`).
        self.scoped.level_views = state.levels;
        let view = self.scoped.level_views.get(&self.current_group).copied().unwrap_or_default();
        self.groups_collapsed = view.collapsed;
        if let Some(rect) = view.camera_rect() {
            self.camera.jump_to(rect);
            self.camera.frame_restored = false;
        }
    }

    /// Personal-state entries for nodes the document holds but the graph doesn't show (closed, or under a closed
    /// node): kept in `hidden_local` for a reopen, not dropped as stale.
    pub(crate) fn keep_hidden(&mut self, entries: impl IntoIterator<Item = (NodeId, LocalNode)>) {
        let Some(doc) = self.doc.journal.as_ref().map(|j| j.doc()) else { return };
        let held = |id: &NodeId| doc.nodes.get(id).is_some_and(Node::is_live);
        let here = |id: &NodeId| self.nodes.contains_key(id) || self.spawns.spawning.contains_key(id);
        let keep: Vec<(NodeId, LocalNode)> = entries.into_iter().filter(|(id, _)| held(id) && !here(id)).collect();
        self.doc.hidden_local.extend(keep);
    }

    /// One node's share of `apply_local`: whatever its payload kind keeps (a tab's title/muted/zoom, a note's editing).
    pub(crate) fn apply_local_node(live: &mut crate::GraphNode, node: &LocalNode) {
        match &mut live.runtime {
            Runtime::Tab(tab) => {
                tab.title = node.title.clone();
                tab.muted = node.muted;
                if let Some(zoom) = node.zoom {
                    tab.zoom_factor = zoom;
                }
            }
            Runtime::Unloaded(tab) => {
                tab.title = node.title.clone();
                tab.muted = node.muted;
                if let Some(zoom) = node.zoom {
                    tab.zoom_factor = zoom;
                }
            }
            Runtime::Note(n) => n.editing = node.editing,
            _ => {}
        }
    }

    /// Applies a spawning node's personal-state entry once its node exists
    /// (`handle_tab_spawn_result`), removing it from `pending_local`. An
    /// unloaded card takes title/muted/zoom from personal state just like a
    /// live tab.
    pub(crate) fn apply_pending_local(&mut self, id: NodeId) {
        let Some(pending) = &mut self.doc.local_persist.pending_local else { return };
        let Some(node) = pending.remove(&id) else { return };
        if pending.is_empty() {
            self.doc.local_persist.pending_local = None;
        }
        if let Some(live) = self.nodes.get_mut(&id) {
            Self::apply_local_node(live, &node);
        }
    }

    /// Writes personal state when it changed (contract "Personal state"):
    /// at most every 30 s, and at exit (`force`). Never while the file is unread (`App::local_persist`.`local_unread`).
    pub(crate) fn maybe_write_local(&mut self, force: bool) {
        const EVERY: std::time::Duration = std::time::Duration::from_secs(30);
        let due = force || self.doc.local_persist.local_written_at.elapsed() >= EVERY;
        if !due || self.doc.journal.is_none() || self.doc.local_persist.local_unread.is_some() {
            return;
        }
        let state = self.local_state();
        self.doc.local_persist.local_written_at = std::time::Instant::now();
        if self.doc.local_persist.local_written.as_ref().is_some_and(|w| !crate::local_state::differs(w, &state)) {
            return;
        }
        match self.doc.journal.as_ref().unwrap().write_local(&state.to_bytes()) {
            Ok(()) => self.doc.local_persist.local_written = Some(state),
            Err(err) => self.store_error(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card_id::testutil::node;
    use crate::panes::Axis;

    fn with_title(title: &str) -> LocalState {
        let entry = LocalNode { title: title.into(), ..LocalNode::default() };
        LocalState { nodes: BTreeMap::from([(node(1), entry)]), ..LocalState::default() }
    }

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> egui::Rect {
        egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1))
    }

    #[test]
    fn a_saved_camera_is_used_only_while_it_meets_the_level() {
        let fit = rect(0.0, 0.0, 100.0, 100.0);
        let near = rect(50.0, 50.0, 150.0, 150.0);
        assert_eq!(LevelView::new(near, false).camera_or(fit), near);
        let far = rect(1.0e6, 1.0e6, 1.0e6 + 1.0, 1.0e6 + 1.0);
        assert_eq!(LevelView::new(far, false).camera_or(fit), fit, "it misses the level's cards");
        assert_eq!(LevelView::default().camera_or(fit), fit, "none saved");
        assert_eq!(LevelView::new(rect(10.0, 10.0, 10.0, 20.0), false).camera_or(fit), fit, "an empty rect");
    }

    #[test]
    fn a_changed_or_new_node_is_a_change() {
        assert!(!differs(&with_title("a"), &with_title("a")));
        assert!(differs(&with_title("a"), &with_title("b")));
        assert!(differs(&with_title("a"), &LocalState::default()), "a node appearing is a change");
    }

    #[test]
    fn remap_renames_ids_and_drops_unknown_ones() {
        let entry = LocalNode { title: "t".into(), ..LocalNode::default() };
        let state = LocalState::<String> {
            focused: Some("a".into()),
            current_group: Some("gone".into()),
            levels: BTreeMap::from([
                (None, LevelView { camera: None, collapsed: true }),
                (Some("a".to_owned()), LevelView::default()),
                (Some("gone".to_owned()), LevelView::default()),
            ]),
            nodes: BTreeMap::from([("a".to_owned(), entry), ("gone".to_owned(), LocalNode::default())]),
            ..LocalState::default()
        };
        let out = state.remap(&HashMap::from([("a".to_owned(), node(2))]));
        assert_eq!(out.focused, Some(node(2)));
        assert_eq!(out.current_group, None);
        assert_eq!(out.nodes.keys().collect::<Vec<_>>(), [&node(2)]);
        assert_eq!(out.levels.keys().copied().collect::<Vec<_>>(), [None, Some(node(2))], "the top level stays");
    }

    #[test]
    fn an_unreadable_id_costs_only_itself() {
        let text = format!(
            r#"{{"focused":"not an id","viewed_image":"{}","levels":{{"nope":{{"collapsed":true}},"{}":{{"camera":"junk"}},"top":{{"collapsed":true}}}},"nodes":{{"junk":{{"title":"j"}},"{}":{{"title":"k"}}}}}}"#,
            node(5),
            node(7),
            node(6)
        );
        let state = LocalState::from_bytes(text.as_bytes()).expect("the file still reads");
        assert_eq!((state.focused, state.viewed_image), (None, Some(node(5))));
        assert_eq!(state.levels, BTreeMap::from([(None, LevelView { camera: None, collapsed: true })]));
        assert_eq!(state.nodes.keys().collect::<Vec<_>>(), [&node(6)]);
    }

    /// `a` left of `b`, over `c`.
    fn layouts<K: Copy + Eq>(a: K, b: K, c: K) -> Layouts<K> {
        let mut layouts = Layouts::default();
        layouts.place(a, Axis::Row, b);
        layouts.place(b, Axis::Column, c);
        layouts
    }

    #[test]
    fn layouts_survive_a_save_and_load() {
        let state = LocalState { layouts: layouts(node(1), node(2), node(3)), ..LocalState::default() };
        let back = LocalState::from_bytes(&state.to_bytes()).expect("reads back");
        assert!(back.layouts.contains(node(3)));
        assert_eq!(back.layouts, state.layouts);
    }

    #[test]
    fn layouts_follow_an_imports_new_ids() {
        let text = |id: &u64| Some(node(*id).to_string());
        let state = LocalState::<String> { layouts: layouts(1, 2, 3).map(&text), ..LocalState::default() };
        let map = [(1, 11), (2, 12), (3, 13)].map(|(old, new)| (node(old).to_string(), node(new)));
        let out = state.clone().remap(&map.clone().into());
        assert_eq!(out.layouts, layouts(node(11), node(12), node(13)));
        let mut out = state.remap(&map[..2].iter().cloned().collect()).layouts;
        out.tidy(|_| true);
        assert_eq!(out.shown(node(11)), [node(11), node(12)], "a tab the import has no new id for");
    }

    /// A damaged file loses the one pane it names badly; a size that is no number gets its siblings' average.
    #[test]
    fn an_unreadable_pane_costs_only_itself() {
        let share = |id: String, size: serde_json::Value| serde_json::json!({"size": size, "pane": {"Tab": id}});
        let root = [
            share(node(1).to_string(), 1.0.into()),
            share("not an id".into(), 1.0.into()),
            share(node(2).to_string(), "wide".into()),
            serde_json::json!("not a pane"),
            share(node(3).to_string(), serde_json::Value::Null),
        ];
        let good = [share(node(4).to_string(), 1.0.into()), share(node(5).to_string(), 1.0.into())];
        let file = serde_json::json!({"layouts": [
            {"axis": "Row", "root": root},
            {"axis": "Slanted", "root": good},
            {"axis": "Column", "root": good},
        ]});
        let mut read = LocalState::from_bytes(file.to_string().as_bytes()).expect("the file still reads").layouts;
        read.tidy(|_| true);
        assert_eq!(read.shown(node(1)), [node(1), node(2), node(3)]);
        assert_eq!(read.shown(node(4)), [node(4), node(5)]);
        let body = crate::native_host::RectPx { x: 0, y: 0, w: 316, h: 100 };
        let widths: Vec<i32> = read.arrange(node(1), body, 1.0).panes.iter().map(|(_, r)| r.w).collect();
        assert_eq!(widths, [100, 100, 100]);
    }

    #[test]
    fn a_not_a_number_size_is_not_a_change() {
        let read = || {
            let file = format!(
                r#"{{"layouts":[{{"axis":"Row","root":[{{"size":null,"pane":{{"Tab":"{}"}}}},{{"size":1.0,"pane":{{"Tab":"{}"}}}}]}}]}}"#,
                node(1),
                node(2)
            );
            LocalState::from_bytes(file.as_bytes()).unwrap()
        };
        let mended = LocalState {
            layouts: {
                let mut l = Layouts::default();
                l.place(node(1), Axis::Row, node(2));
                l
            },
            ..LocalState::default()
        };
        assert!(read().layouts.contains(node(1)));
        assert!(!differs(&read(), &mended));
        assert!(differs(&read(), &LocalState::default()));
    }

    #[test]
    fn ids_are_written_as_their_text() {
        let state = with_title("t");
        let json: serde_json::Value = serde_json::from_slice(&state.to_bytes()).unwrap();
        assert_eq!(json["nodes"][node(1).to_string()]["title"], "t");
    }

    #[test]
    fn levels_round_trip_with_the_top_level_under_its_own_key() {
        let state = LocalState {
            levels: BTreeMap::from([
                (None, LevelView::new(rect(0.0, 0.0, 10.0, 10.0), true)),
                (Some(node(3)), LevelView::new(rect(-5.0, -5.0, 5.0, 5.0), false)),
            ]),
            ..LocalState::default()
        };
        let json: serde_json::Value = serde_json::from_slice(&state.to_bytes()).unwrap();
        assert_eq!(json["levels"][TOP_LEVEL]["collapsed"], true);
        assert_eq!(json["levels"][node(3).to_string()]["camera"], serde_json::json!([-5.0, -5.0, 5.0, 5.0]));
        assert!(json["levels"][node(3).to_string()].get("collapsed").is_none(), "a false toggle is left out");
        assert_eq!(LocalState::from_bytes(&state.to_bytes()), Some(state));
    }

    /// Files written before per-level views hold one `camera` (with its level) and one `groups_collapsed`: they are
    /// ignored, once, and the rest of the file reads.
    #[test]
    fn an_old_files_camera_and_collapsed_are_ignored() {
        let text = format!(r#"{{"camera":[[0,0,1,1],"{}"],"groups_collapsed":true,"focused":"{}"}}"#, node(2), node(2));
        let state = LocalState::from_bytes(text.as_bytes()).expect("still readable");
        assert_eq!(state.focused, Some(node(2)));
        assert!(state.levels.is_empty());
    }

    #[test]
    fn bytes_round_trip_and_garbage_is_a_fresh_start() {
        let state = with_title("t");
        assert_eq!(LocalState::from_bytes(&state.to_bytes()), Some(state));
        assert_eq!(LocalState::from_bytes(b"\x00not json"), None);
    }

    #[test]
    fn a_non_finite_value_costs_only_itself() {
        let mut state = with_title("kept");
        state.levels.insert(None, LevelView { camera: Some([0.0, f32::INFINITY, 1.0, 1.0]), collapsed: true });
        state.right_panel_width = Some(f32::NAN);
        let back = LocalState::from_bytes(&state.to_bytes()).expect("still readable");
        assert_eq!(back.nodes[&node(1)].title, "kept");
        assert_eq!(back.levels[&None], LevelView { camera: None, collapsed: true }, "the toggle stays");
        assert_eq!(back.right_panel_width, None);
    }

    #[test]
    fn a_non_finite_camera_is_no_change() {
        let mut state = with_title("t");
        state.levels.insert(None, LevelView { camera: Some([0.0, f32::NAN, 1.0, 1.0]), collapsed: false });
        state.right_panel_width = Some(f32::NAN);
        assert!(!differs(&state, &state.clone()), "neither is written, so neither differs");
    }

    /// Files written before the fix hold `null` where the value was NaN.
    #[test]
    fn nulls_written_by_older_builds_read_back() {
        let bytes = format!(
            r#"{{"camera":[[0.0,null,1.0,1.0],null],"nodes":{{"{}":{{"pos":[null,2.0],"title":"t"}}}},"closed":[{{"nodes":[]}}]}}"#,
            node(1)
        );
        let state = LocalState::from_bytes(bytes.as_bytes()).expect("lenient");
        assert_eq!(state.nodes[&node(1)].title, "t", "an old file's pos is ignored");
        assert!(state.levels.is_empty(), "an old file's camera is ignored");
        assert_eq!(state.nodes.len(), 1, "an old file's Recently Closed list is ignored, not an error");
    }

    #[test]
    fn json_level_preferences_round_trip_and_default_off() {
        let state = LocalState {
            json_accessor_paths: true,
            json_outline_hidden: true,
            right_panel_width: Some(310.0),
            ..LocalState::default()
        };
        let back = LocalState::from_bytes(&state.to_bytes()).unwrap();
        assert_eq!(
            (back.json_accessor_paths, back.json_outline_hidden, back.right_panel_width),
            (true, true, Some(310.0))
        );
        let old = LocalState::from_bytes(br#"{}"#).unwrap();
        assert_eq!((old.json_accessor_paths, old.json_outline_hidden, old.right_panel_width), (false, false, None));
    }
}
