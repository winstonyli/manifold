---
status: active
---

# Panes: a working split view (v0.16)

## Intent

Use several tabs side by side: read in one, type in another, scroll a third, in any tiled arrangement. Today's split shows one fixed right half, always the same address on another engine, and nothing in it can be clicked.

**Goals.** The ROADMAP line for v0.16 and its "Done when". **Non-goals.** Dragging panes to rearrange them, named layouts, "tile this group", keys for moving between panes, images or notes as panes, and pinwheel layouts (which the split tree cannot hold). **Anti-goals.** Opening a card breaking a layout; a click, key or wheel step reaching the wrong page; a separate code path for one pane.

**Constraints.** Work on `main`; no migration (an old saved split is dropped); no file past `limits.rs`; `App` gains no field (`split_tab` is replaced).

## Decided (2026-12-26)

- **One toolbar, following focus (k1).** Rejected: a toolbar per pane (k2), cramped in small panes.
- **Nested panes in v0.16 (l1).** Rejected: two panes only (l2), a limit the model does not need.
- **A many-way split tree (m1).** Rejected: a two-way tree (m2: dragging one divider can resize a far pane); free rectangles (m3: every edit must be checked for gaps); columns of rows (m4: cannot nest); a graph group as the layout (m5: the graph holds no sizes or order). The live canvas (m6) is parked as the long-term direction (`PARKED.md`).
- **Layouts stay with their tabs (n1).** Opening a tab that is in no layout shows it alone; opening any tab of a layout shows the whole layout. Rejected: one layout for the window (n2), where a stray click changes it.

## What you see

```
┌ toolbar: acts on the focused pane ───── [split] [close pane] ┐
│┏━━━━━━━━━━━━━━┓┌──────────────┐│
│┃ docs         ┃│ mail         ││
│┃ (focused)    ┃├──────────────┤│
│┃              ┃│ chat         ││
│┗━━━━━━━━━━━━━━┛└──────────────┘│
```

- **Split.** The toolbar's split button opens a small menu: Split right, Split down (greyed out where a half would be under the minimum below). Either opens the Ctrl+K box to choose what goes in the new pane: an open tab, an address or a search, or one of its first rows, "This page in WebView2 / CEF / ...", which keeps today's engine comparison. The new pane takes half of the focused one and becomes the focused pane. Escape in the empty box leaves everything as it was.
- **A tab has one place.** Choosing a tab that is already in a pane, here or in another layout, moves it.
- **Focus.** A press in a pane focuses it, and that same press reaches the page. The wheel and hover go to the pane under the pointer and do not move focus. The focused pane has an outline; with one pane there is none.
- **Resize.** Drag the gap between two panes. Only the two sides of that gap change (a side that is itself split scales inside), and the drag stops when a pane would go below 160 by 100 points. A small window may shrink panes below that.
- **Close.** "Close pane" (shown when there are two or more) takes the focused tab out of the layout; the tab stays a card. Closing the tab does the same and removes the card. Focus goes to the next pane, else the previous one. A layout left with one pane is no longer a layout.
- **Back later.** Leaving to the graph, opening another tab, or restarting loses nothing: opening any of the layout's tabs brings it back. Layouts are personal to this device and travel with a saved session.

## Design

### 1. The model: `panes.rs`

```rust
pub enum Axis { Row, Column }
pub struct Layout<K = NodeId> { axis: Axis, root: Vec<Share<K>> }   // a direction only here: it alternates by level
struct Share<K> { size: f32, pane: Pane<K> }                         // size is relative to its siblings
enum Pane<K> { Tab(K), Split(Vec<Share<K>>) }
pub struct Layouts<K = NodeId>(Vec<Layout<K>>);                      // only layouts of two or more tabs
```

`App::layouts` replaces `App::split_tab`. There is no pane id, no stored active pane and no stored "current layout": a tab id names its pane, `App::focused` names the active one, and the layout on screen is the one holding `focused`. So Graph view's arrow keys, which move `focused`, cannot disturb a layout.

Operations, all pure:

- `shown(focused) -> Vec<K>`: the layout's tabs, or just `focused`.
- `arrange(focused, body, scale) -> Arranged { panes: Vec<(K, RectPx)>, dividers: Vec<Divider> }`: the one source of geometry, in whole pixels. A lone tab gets all of `body`.
- `place(beside, axis, new)`: cuts `new` out of wherever it is without folding, inserts it after `beside`, then tidies. Along the parent's direction the two share `beside`'s size equally; across it, `beside`'s place becomes an even split of the two. A `beside` in no layout starts one, in direction `axis` (right is `Row`, down is `Column`). `new == beside` does nothing.
- `resize(divider, delta, scale)`: moves size between the divider's two neighbours only.
- `tidy(keep)`: drops tabs that `keep` refuses and repeated tabs, gives an unusable size its siblings' average, and folds. Restore ends in it, keeping any tab that is a card or still starting.
- `remove(id) -> Option<K>`: `tidy` refusing `id`. Returns the tab to focus, chosen before folding: the first tab of the next sibling, else the last of the previous one; `None` if `id` was in no layout.

Folding: a split left with one tab becomes that tab; one left with a single split is replaced, in its parent, by that inner split's children (they run in the parent's direction), with sizes scaled to add up to what the replaced split had; at the root, the direction flips. A layout with fewer than two tabs is dropped. (`K` stays generic because `LocalState` is: an imported file's ids are text.)

### 2. Geometry

`body` is the window below the toolbar. With two or more panes it is inset by 2 points, and panes are 6 points apart, so the outline and the dividers never lie over a page. Everything that needs a pane's place asks `arrange`: the drawn quads (`content_panes_points`), engine sizes, the pointer, page dialogs, spinners, and the native window. The graph transition animates only the focused tab, between its card and its pane; the others start waking when an opening transition starts, are drawn when it ends, and go when a leaving one starts.

Engine sizes get one rule, as visibility has: `sync_pane_sizes`, once a frame, sends `Resize` to each shown tab whose size or scale differs from the last one sent (kept in `ViewTab`, so a restarted host is sent its size). A pane with no area is drawn and sent nothing. A divider drag resizes live, as a window resize does.

### 3. Focus

One function, `set_focused(id)`, replaces the direct writes of `App::focused`. When the tab changes it first closes the old one's find bar and releases the keys its page holds. `focus_tab` is `set_focused` plus switching to Tab view, and closes no pane. Opening an image, or a card in the graph, leaves `focused` alone and so closes the find bar itself. A tab's full-size texture is freed by one rule beside `sync_tab_visibility`: when the tab is neither visible nor in `shown(focused)`, so returning from the graph still has a picture at once.

Ctrl+Tab still walks every tab in card order, so it may move inside the layout or out of it, and Graph view's arrow keys choose which pane, or which layout, opens next.

### 4. Input

`pane_at(point)` replaces `pointer_in_content`, and `point_owner` returns that pane's tab. A press in an unfocused pane calls `set_focused`, then goes to the page through the normal path. A gesture belongs to the pane it began in until the last button is up: moves and releases go there wherever the pointer is, a second button or the wheel over another pane meanwhile reaches no page, and only that pane no longer being shown (or a dialog on it) cancels it. Points sent to a page, and the last hover point kept for it, are relative to its pane, so a pane that moves under a still pointer gets a fresh move. When the pointer goes to another pane, the page it left gets one move to just outside its edge, so its hover styles and tooltips clear. Keys, chords and the toolbar go to `focused`, as now.

**The native window.** `lift` drops its "no split" refusal and uses the focused pane's rectangle; other WebView2 panes are drawn from captured frames. Clicks already land on the app and are forwarded, because the lifted window lets them through, so the first click should not be lost when the window moves (read from the native-hosting spec, not tested). The first task is a spike of that: two WebView2 panes, a press in the unfocused one, then a key typed at once. It also checks, on both engines, that the move outside the edge clears hover.

### 5. Which tabs are live

"Shown" means: in `shown(focused)`, in Tab view with no leaving transition running, with no image covering it. Shown tabs draw, are not put to sleep and may raise dialogs; this replaces the `split_tab` terms in `tab_visible`, `sleep.rs`, `page_asks.rs` and `spawn_result.rs`, and leaves their other terms (the leaving transition, a background tab's first frame) alone. So in Graph view no pane is held awake; today the split's tab always is. Showing a layout wakes its sleeping tabs, never a failed one.

**Dialogs.** Only the focused pane's dialog takes the keyboard or blocks the app's own shortcuts. Another pane's holds only its own page, and a click on it focuses its pane.

**A pane without a live page** (starting, asleep, failed, or its engine missing) draws that state in its own rectangle, with a retry, and the rest of the layout keeps working. The toolbar is always drawn: for such a tab it shows the saved address with the page's own buttons disabled, while back to graph, split and close pane work. This holds for a tab on its own too, so a single tab that fails stays in Tab view with its retry instead of dropping to the graph.

### 6. New tabs and the Ctrl+K box

The box gains one field: what a choice does, open it (as now) or place it beside a tab. When placing it lists only open tabs, addresses, searches, history and "This page in ...", and choosing never changes the graph level. An address or search gets the group and jar the box gives a new tab today; "This page in ..." keeps the page's own.

A new tab's id exists before its engine starts, so it is placed at once as an ordinary `SpawnPurpose::New`. If the engine fails, the pane keeps the failed tab. The clean-ups that delete a failed card as a duplicate of another (`failed_twin`, `clear_failed_cards`) skip tabs in a layout, whether the tab is the duplicate or the one that just failed.

### 7. Saving

`LocalState::layouts` replaces `split_tab`. Ids are remapped on import like the others, and `finite()` covers the sizes. An unreadable tab costs only itself.

A tab deleted, closed or hidden, here or by another device, leaves its layout in `forget_id`, which every permanent removal calls; `teardown_running_session` clears all layouts. When it was the focused tab, `unshow` first takes `remove`'s answer, focuses it and stays in Tab view, and drops to the graph only on `None`. Reopening a closed tab brings back the card, not its place. An engine swap or crash restart calls neither, so the tab keeps its pane.

## Testing

- **Unit.** The model by property test: after any run of operations, every tab appears once, no split has fewer than two children, panes and gaps cover the inset `body` exactly, and `resize` changes only the two neighbours' sizes. Plus folding at the root and in the middle, `tidy` on damaged files, and save and load.
- **App.** A press in an unfocused pane focuses it and reaches it once; a drag across a gap stays with its page, and a second button there reaches none; Enter in one pane does not answer another's dialog; a focus change releases held keys to the old page and closes its find; arrow keys in Graph view leave layouts alone; closing the focused pane focuses the next; a layout with a sleeping, crashed or deleted tab.
- **Gate.** A `panes` stage doing the ROADMAP "Done when" on WebView2 and CEF. Screenshots of a nested layout replace the split ones. `SPLIT kind` becomes `SPLIT right|down kind`, `CLOSESPLIT` becomes `CLOSEPANE`, and the exported state lists each pane's tab and rectangle.
- **Native window.** The spike's case joins the visible checks that need the screen, run only when asked.
- **Cost.** Frame time and memory with one, two and four panes are recorded, with no pass mark.

## What goes

`split_tab` (app and saved), `SpawnPurpose::Split`, `start_split`, `close_split`, `hide_focused_tab`, `split_divider_x_px`, `pane_px`'s split flag, `content_size_px`, every scattered `send_resize_to`, `pointer_in_content`, the primary-only spinner and split label, the split's engine picker (`AnchoredPopup::SplitView`), the full-window respawn placeholder, `pending_respawn_focus`, and the parked entry "Split view's secondary pane is view-only".

Follow-on edits: `WAITIDLE`, `scripts/keylat.ps1`, the `tabview-*` gate stages, the tests naming the old verbs, `send_resize_to` and `split_tab` (`EXCUSED`), the split tip in `welcome.html`, and "no split is open" in the native-hosting spec.

## Other engines

Servo and WebKitGTK panes use the same input path as those engines do today; the gate covers only WebView2 and CEF.

## My calls, open to correction

The sizes (160 by 100 minimum, 2-point outline, 6-point gap); focus going to the next pane on close; the wheel not moving focus; the Ctrl+K box as the chooser; Ctrl+Tab unchanged; a lone failed tab staying in Tab view; no new keyboard shortcuts yet.
