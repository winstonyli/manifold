---
status: done
---

# Page asks: dialogs and `<select>` lists the app draws

## Intent

v0.12 "Web tabs feel native" is done when, among other things, `alert`, `confirm`, `prompt` and `<select>` work on
WebView2 and CEF (`ROADMAP.md`). When this spec was written none of them worked on any engine (`PARKED.md` "UI the
engine owns has no path into the app"); they now do on all four. Every engine renders off-screen and the app shows a
captured frame, so UI an engine draws in its own window is never seen, and an unanswered dialog can freeze the page.

This spec adds one mechanism: an engine's request for an answer from the user (a **page ask**) travels from the host
to the app, the app draws it, and the user's answer travels back. Dialogs and `<select>` lists are its first kinds.
File, colour, permission and sign-in requests have the same shape and can join later as new kinds (Non-goals); passkeys
joined this way as `Ask::Passkey` (`docs/superpowers/plans/2026-12-11-jar-passkeys.md`).

## Where each engine stands (research 2026-11-15, read-only; nothing run)

| | Dialogs today | Dialog hook | `<select>` today | `<select>` hook |
|---|---|---|---|---|
| WebView2 | default dialog on, never seen (untested) | `AreDefaultScriptDialogsEnabled(false)` + `ScriptDialogOpening`, answered through a deferral | Chromium's popup is a separate window at the off-screen host's screen position (inference from the context-menu comment, `manifold-view-webview2/src/main.rs:204-210`, and WebView2Feedback #2290) | none in the SDK (webview2-com 0.39.1) |
| CEF (Alloy, windowless) | no `JsdialogHandler`; default behaviour untested | `ImplJsdialogHandler`: `on_jsdialog`, `on_before_unload_dialog`, `on_reset_dialog_state`, a callback held until answered (names checked in cef 152) | `on_paint` drops every element but the view (`manifold-view-cef/src/render_handler.rs`, `on_paint`), so `PET_POPUP` is never drawn | pixels only (`on_popup_show`/`on_popup_size`), no option data |
| Servo 0.8 | dropped `SimpleDialog`: alert OK, confirm and prompt Cancel | `show_embedder_control(SimpleDialog)`, `request_unload`, `hide_embedder_control` | dropped `SelectElement`: unchanged | `SelectElement`: options as a tree of options and groups, each option with an id, plus the element's rect |
| WebKitGTK | default GTK dialog, unseen; the page hangs (inference) | `script-dialog` (hold a ref, return true) | default `GtkMenu`, unseen | `show-option-menu` with items, flags and rect |

Every dialog hook has the same shape: the engine raises a request, the host keeps a handle, and answers it later on
its own thread. Servo and WebKitGTK also hand over a `<select>`'s items. The two Chromium hosts do not: WebView2 has no
hook and CEF gives only the popup's pixels.

## Goals

- `alert`, `confirm` and `prompt` on all four engines show an app-drawn dialog over the tab; the user's answer reaches
  the page.
- A `beforeunload` the engine raises (the page asks before it is navigated away) shows a Leave/Stay dialog.
- Closing a tab whose page has a `beforeunload` handler asks Leave/Stay first; Stay keeps the tab, and everything the
  close would have taken with it, open (Closing a tab).
- Clicking a `<select>` (or opening it with the keyboard) on all four engines shows an app-drawn list under it; a pick
  sets the value and the page gets `input` and `change`.
- Every ask ends: the user answers it, the engine withdraws it, or it ends with the engine's default when the tab is
  navigated, closed, manually slept, swapped or its host goes. A dialog on a tab that is not shown waits (Showing), except a close's own question, which opens its tab (Decide h).
- The gate checks each kind on each engine (Gate).

## Non-goals

- File chooser, colour picker, permission prompts, HTTP sign-in, client certificates, datalist and autofill lists.
  They are new `Ask` kinds on the same family when picked up; `PARKED.md` keeps them, with this spec's family as the
  route.
- `beforeunload` when a tab's engine goes for another reason than the user closing it (app quit, engine swap, a jar
  switch's respawn, sleep, a crash): the session keeps those tabs, so they do not ask (Decide i).
- `<select multiple>` and `size > 1` lists: engines draw them inline in the page, with no popup.
- A "stop this page from showing dialogs" option, and a badge on a card whose hidden tab is waiting on a dialog.
- A `<select>` inside a nested cross-origin iframe chain: P2 showed the script runs in and posts from a one-level
  cross-origin iframe on WebView2 and CEF; deeper chains were not tried by P2 (the gate's `frame-nested` row runs two levels).
- A `beforeunload` guard inside a cross-origin iframe when a tab is closed: the probe cannot reach it (Risk P7).
- A `beforeunload` handler that only sets `e.returnValue = ''`: no engine reads it back as a guard (Risk P7).

## Anti-goals

- A dialog that can be mistaken for app UI or another site's: it is drawn over the tab's area, names the tab's host
  (or says it is embedded and names the frame's, see Dialog), and shows page text as plain text.
- A per-engine presenter: the app draws one dialog and one list whatever the engine.
- App-modal dialogs: a dialog holds only its own tab; the rest of the app stays usable, so a page that loops `alert`
  can still be closed.

## Design

### The wire (protocol 13 -> 14)

Appended at the end of each enum (postcard encodes by position; `wire_shape_matches_the_recorded_fingerprint` in
`messages/tests.rs` is re-recorded). `messages.rs` is 716 lines, so they stay in it.

```rust
// ViewToHost
Ask { id: u32, ask: Ask },          // the engine wants an answer
AskWithdrawn { id: u32 },           // the engine took it back (it will not take an answer)
// HostToView
Answer { id: u32, answer: Answer },
// and QueryPageState gains `leave_guard: bool`, its reply PageState `leave_guard: Option<bool>` (Closing a tab)

pub enum Ask {
    Dialog { message: String, kind: DialogKind, origin: Option<String> }, // origin: the calling frame's, see Dialog
    Select { rect: Rect, items: Vec<SelectItem>, selected: Option<u32> }, // rect: the element, surface pixels
}
pub enum DialogKind { Alert, Confirm, Prompt { default: String }, Leave } // Leave: beforeunload, message empty
pub struct SelectItem { pub label: String, pub group: bool, pub enabled: bool }
pub enum Answer { Ok, Cancel, Text(String), Pick(u32) }
```

- `id` is the host's own counter, unique for the host's life. A tab's pipe ties a message to its tab, as for every
  message.
- `Select` items are one flat list in page order: a group label is an item with `group: true`, drawn as a header and
  never pickable (kept apart from `enabled: false` because the two look different). `Pick(i)` and `selected` index
  `items`.
- Answers: `Alert` takes `Ok`; `Confirm` `Ok`/`Cancel`; `Prompt` `Text`/`Cancel`; `Leave` `Ok` (leave) / `Cancel`
  (stay); `Select` `Pick`/`Cancel` (unchanged). A host reads any other answer as the engine's default (`Ok` for an
  alert, `Cancel` otherwise), and a `Pick` out of range or of a group header or disabled item as `Cancel`.
- `Rect` is `{x, y, w, h}` in the surface pixels `InputEvent` uses, so the app maps it to points: over `ppp`,
  plus its pane's origin (`content_panes_points`), which also places the split pane. Each host converts its engine's space: the script's CSS
  pixels times `devicePixelRatio` (Chromium folds page zoom into it, and the display's scale on
  WebView2 and, since the v0.15 work, on CEF), Servo's device pixels, WebKitGTK's widget pixels times the widget's scale factor (zoom is already in
  them: Risks P5).
- The host cuts a message to 10,000 characters, a list to 10,000 items and each label to 1,000 (my call).
- `HostToView::Answer` joins the messages `SendQueue::push` never refuses (`process_manager/view_io.rs`, beside
  `MouseDown`, `MouseUp` and `PointerCancel`) and is never coalesced, with a test.
- Version 14's history line: "14: page asks (`Ask`, `AskWithdrawn`, `Answer`); `leave_guard` on `QueryPageState` and `PageState`".
- Version 15 (user decision b1, 2026-11-18) adds `origin` to `Ask::Dialog` and is capped like a label (1,000); see Dialog.

### Hosts

The table every host keeps is one shared type, `AskTable<H>` in `manifold-view-protocol` (beside the messages it
serves; the host crates depend on it, not on `manifold-hosts`): the id counter, `id -> handle`, the caps,
`ask(handle, ask)` to add one, `answer(id, answer)` to take it for an answer, `withdraw_where(pred)` to end the matching
ones (a navigation, the engine taking one back), and `outbox()` for the messages it queued. A late `Answer` for an id it
no longer holds is ignored. The host is the one side that ends asks while it lives: whenever it ends one without an
answer (the engine took it back, or a navigation) it sends `AskWithdrawn`, only when the table held it, so an ask is
answered or withdrawn once. The app
removes an ask by id (not the front) on its own answer, a withdraw, or the host going (App, Ending), and ignores an
id it does not hold (a withdraw that crossed the user's answer), with a unit test. Messages on a pipe keep their order, so
an `Ask` always reaches the app before its `AskWithdrawn`. Each
host's `ask.rs` holds only the engine glue. Every engine callback only fills the table and a send slot; the loop sends
(as `popup.rs` does, since a callback can fire inside a nested pump and `send` blocks).

- **WebView2**: `SetAreDefaultScriptDialogsEnabled(false)` at creation beside the context-menu setting
  (`main.rs:221`), before the first `Navigate` (the setting applies from the next top-level navigation).
  `ScriptDialogOpening` takes the deferral and keeps `(args, deferral)`; the answer calls `SetResultText`/`Accept` and
  `Complete`.
- **CEF**: a `JsdialogHandler` on the client. `on_jsdialog` and `on_before_unload_dialog` return true and keep the
  callback; the answer calls it. `on_reset_dialog_state` withdraws every open dialog ask.
- **Servo**: `show_embedder_control` keeps `SimpleDialog` and `SelectElement` values instead of dropping them;
  `request_unload` keeps its `AllowOrDenyRequest`; `hide_embedder_control` withdraws. The select's tree flattens into
  `items`, and the host keeps the option ids parallel to it (groups hold none); an answer calls `confirm` / `dismiss` /
  `set_current_value`, or `select` + `submit` with the picked option (index or id: Risks P4). Servo reports a new
  page's url (`HistoryChanged`, from the constellation) and that page's dialog (from its script thread, which sends
  `ActivateDocument` before parsing) on two channels in no set order, so an inline `alert` can come first and the app
  would title it with the page left behind (gate `nav-dialog`, run `2026-11-19-j1-servo-red`). The host sends the url
  before the asks each turn, and `ask::drain` holds a dialog while a load is pending with no history change since
  (`LoadState::url_pending`), at most `URL_WAIT` (1 s, for a load that never commits) from its arrival; a dialog the
  cap lets go with the url still pending is logged on the host's stderr (`[asks]`).
- **WebKitGTK**: `script-dialog` and `show-option-menu` keep a ref and return true; the option menu's `close` signal
  withdraws; the answer calls `confirm_set_confirmed`/`prompt_set_text` + `close`, or `activate_item`. Its new page's
  url reaches the app before that page's inline `alert`, with no hold (gate `nav-dialog`, run
  `2026-11-19-l1-asks-webkit`; WebView2 and CEF likewise, run `2026-11-19-k1-nav-dialog-wv2-cef-3`).
- **`<select>` on WebView2 and CEF: a page script.** One script, `SELECT_SCRIPT` in `manifold-view-protocol` (the
  constant lives beside `DRAG_GUARD_SCRIPT`). It stops the opening of a single-choice `<select>` (a primary
  `mousedown`, and the opening keys Alt+Down, Alt+Up, F4 and Space on every event phase that opens it, which the first
  task lists), reads its options, selection and rect, and posts them to the host. The host answers through the same
  script: a pick sets the value through the element prototype's setter (so framework value trackers see a change) and
  fires bubbling `input` and `change`; `Cancel` leaves it. The script withdraws when the element leaves the document or
  the page hides.
  - WebView2: `AddScriptToExecuteOnDocumentCreated` installs it (as `DRAG_GUARD_SCRIPT` is, `main.rs:226-232`), and
    `chrome.webview.postMessage` + `WebMessageReceived` carry it back.
    Every frame posts its own select (user decision r1, superseding controller ruling R3's relay, which let the
    embedding page's `message` listener read a framed select's labels): the host registers `FrameCreated` (and each
    frame's child-frame event) and, per frame, `ICoreWebView2Frame2::WebMessageReceived`, `NavigationStarting` and
    `Destroyed`; an ask holds its frame and the answer runs `ExecuteScript` on it. Only geometry crosses frames: a child
    asks its parent `where` and gets its content box's origin and clip back (a lie only misplaces the list; no reply in
    200 ms places it by the child's own viewport). The script binds the host's post and its built-ins at install.
    The gate checks one and two cross-origin levels (`frame`, `frame-nested`) and that the embedding page's `message` listener sees no label.
    Forged opens: the `isTrusted` gate is inside the script, but `chrome.webview.postMessage` is page-callable, so on
    WebView2 the host binds the script's post with the webview's secret (the passkey wrapper's, `ask.rs` `register`)
    and drops a line, top frame or child, that does not lead with it (2026-12-16; before, a page could post its own
    open with no gesture, and the gate's `sel-forged` showed it). The app still confines every list to its tab's pane
    (an element wholly outside it is cancelled, `build_page_list`). CEF's post is not page-callable (the next
    bullet); the gate checks that the global is gone.
  - CEF: `RenderProcessHandler::on_context_created` runs for every frame's new context, before the page's script. The
    render process binds a native post function (`__manifoldPost`) and evaluates one expression that captures it in a
    closure, deletes the global, and runs the script with a `post` that calls the captured function directly (a page
    can neither call nor replace it). The function sends a `select-result` process message, which `Client` hands to
    the ask table with the sending `Frame`; the answer runs `Frame::execute_java_script` on that frame (the script's
    `__mfSelectAnswer` is non-writable). A child frame's `on_load_start` or `on_frame_detached` withdraws only its
    lists. No `Page.addScriptToEvaluateOnNewDocument` fallback was needed.
- On a top-level navigation, whoever starts it (an app command: url, Back, Forward, Reload; or the page itself, as
  the engine reports it, per host: WebView2 the top-level `NavigationStarting`; CEF the main frame's `on_load_start`;
  Servo `notify_load_status_changed(LoadStatus::Started)`, sent for a top-level document only; WebKitGTK `load-changed`
  `Started`, the web view's main frame alone), the host ends every open ask with the engine's default and withdraws it
  (the engines withdraw their own dialogs anyway; this also covers the script's lists). A child frame's own navigation
  withdraws only that frame's lists on WebView2 and CEF, and nothing on Servo and WebKitGTK (the gate's `frame-nav` and
  `frame-nested` rows). A same-document change (a hash, `pushState`) leaves a list open where the engine does not report it as a
  navigation, and withdraws it where it does; either is fine. A `beforeunload` the navigation raises is a new ask. A
  `Leave` open when the app sends another navigation ends as its default, stay, and that navigation's own
  `beforeunload` asks again. On shutdown a host completes each held ask with its default, then drops
  the table (ruling R4).

### App

- **State**: each `ViewTab` keeps its asks in arrival order (`asks: VecDeque<PendingAsk>`, beside `cursor`, `hover`
  and `reenter`, `process_manager.rs`, which has 48 lines to its limit). The front one is shown. `PendingAsk` holds the
  presenter's state (the prompt's text, the list's highlighted row), so `App` gains no field; page asks never use
  the app's own confirm slot (`App::confirm`, `offer_confirm`). A new ask cancels any
  `Select` queued before it (the list is the user's, and the page has moved on). More than 16 waiting asks: the newest
  is answered with the engine's default at once (my call), as is a `Select` with nothing to pick. A queue rather than one slot: whether Servo and WebKitGTK
  can raise a second dialog while one is open (a `beforeunload` behind an alert) is unchecked, and the queue needs no
  rule for it.
- **Showing**: the front ask shows while its tab is the focused tab in Tab view, or the split pane's tab (Decide f).
  Elsewhere (graph view, a hidden tab, mid-transition, minimized) a dialog waits and the page stays blocked; a close's
  own `Leave` opens its tab instead (Closing a tab, Decide h). A
  `Select` never waits: it is answered `Cancel` when it arrives anywhere but the front of a shown tab, and the
  moment it stops being shown (the user moved away, and its rect would be stale).
- **Dialog**: the existing `confirm_dialog` (`popups/confirm.rs:8`, one caller and one test) takes an options struct
  instead of growing positional parameters: both button labels, whether Cancel shows, what Escape means, an optional
  text field (pre-filled, selected, focused), and the rect to centre in (a page dialog centres in its tab's pane, by
  `fixed_pos` and a pivot, rather than the window); it returns OK, Cancel or the field's text. Title "<host> says"
  (the host of the tab's url when the ask arrived, `PendingAsk::page`, fixed while it shows: an address-bar load, a
  synced edit or a host reporting the commit after the new page's dialog moves the tab's url first; the gate's
  `nav-dialog` row checks a new page's inline alert names that page; "This page says" when it has none), the message as detail. A dialog from a frame of another
  origin (scheme, host or port, a default port being none; as Chrome decides) is titled "An embedded page at <the frame's host> says"
  (`page_dialog_labels` is the one home of the rule): the host fills `Ask::Dialog::origin` with the calling document's
  address (WebView2 `ScriptDialogOpeningEventArgs::Uri`, CEF `on_jsdialog`'s `origin_url`; the gate's `frame-dialog` row
  checks both), and a missing or malformed one names the tab. Servo (`SimpleDialog` has the message alone) and WebKitGTK
  (its `script-dialog` signal gives `ScriptDialog` no frame: type, message, prompt text) send none, so a frame's dialog
  there still names the tab; this corrects the earlier claim that WebKitGTK knows the frame. A `Leave` carries
  none; `Leave` titles "Leave site?" with "Changes you made may not be saved." and the buttons Leave/Stay. Enter presses the focused button, else the main
  one unless destructive (a page dialog never is; it opens with its main button focused, or with the field focused
  for a prompt), and Escape is Cancel (OK for an alert). A shown ask counts in `modal_open`
  (`popups/menus.rs:183`), so Escape answers it and does not also leave Tab view (`tab_view.rs:391-393`).
- **List**: a new `popups/page_ask.rs` on `popup_frame.rs`: under the element's rect, flipped above when it does not
  fit, at least as wide as the element, at most 20 rows tall with a scrollbar. The selected item is highlighted on
  open. Up/Down/Home/End/PageUp/PageDown move, Enter picks, Escape cancels; a click picks; a click outside cancels and
  does not reach the page. Group headers and disabled items are drawn but cannot be picked. Whether an existing list
  helper in `popups/dropdowns.rs` or `menus.rs` can carry the scrolling and keys is the builder's to check.
- **Input**: one predicate, `tab_shows_ask(id)`, holds the page's input. While it is true for the focused tab,
  `point_owner` stops returning that tab (no pointer or wheel) and `page_key` sends it no presses and no `Char`. When
  the ask becomes shown (not when it arrives: a hidden tab's ask must not touch the focused tab's press), a press in
  progress ends through `cancel_press` (which clears hover). Releases follow one rule: `PageInput` keeps the set of
  keys the page saw go down, and a release reaches the page only for a key in it, so a key held when the ask shows is
  released normally and a key pressed during the ask never sends a lone `KeyUp`. When the ask ends,
  `sync_page_pointer` sends the re-entry move. The app's chrome, tab switching and tab close work. The split pane's
  tab never receives page input today (`main.rs:266-276`), so only its dialog's own egui input matters; when both
  panes show a dialog, the focused tab's takes the keys.
- **Ending**: an answer sends `Answer` and pops the ask. `AskWithdrawn` pops it without an answer. A tab's asks are
  dropped unanswered when its host goes (close, crash, respawn, engine swap). Idle and jar-switch sleep skip a tab
  with asks: `TabIdleView` gains `asking`, folded into `busy()` (`tabs/sleep/idle.rs`), as audio and downloads are,
  so the sweep restarts its clock and a jar switch waits; `finish_sleep` (`tabs/sleep.rs`) re-checks it for those two
  reasons, since an ask can arrive after `QueryPageState` went out. A manual sleep proceeds: the blocked page cannot
  answer the query, so after the 5 s timeout it sleeps with no scroll saved, and the host's end answers the default.
- **Code**: the message arms in `event_loop/view_message.rs`; the dialog in `popups/confirm.rs`; the list in
  `popups/page_ask.rs`.

### Closing a tab (d2)

Today `close_node` (`closed.rs:53`), the single user-facing close (a card's ✕, Ctrl+W, the menus, Close Selected),
hides or destroys a subtree at once and shuts its engines down. It becomes two steps. No engine closes or navigates
before the user answers, so Stay keeps every page loaded and where it was (Decide j). The page's own handlers do run
once, as in any browser's close, so what a handler does by itself (a save, a beacon) can stay done after Stay.

- **Probe**: the question "would this page ask before it is left?" rides the existing page-state round trip, which
  all four engines answer. `QueryPageState` gains `leave_guard: bool`, and the script becomes
  `page_state_script(leave_guard)` (replacing the constant `PAGE_STATE_SCRIPT` and its `lib.rs` export). WebView2,
  Servo and WebKitGTK run it from their query arm; CEF's browser process passes the flag as a bool argument of its
  `CHECK_PAGE_STATE` process message, and the render process (`render_process_handler.rs`) runs the script with it.
  Only a close sets the flag, so sleep's queries run no page handler and sleep is unchanged. With it set, the script
  first checks `navigator.userActivation.hasBeenActive`: false reports no guard and dispatches nothing, as Chromium
  declines the dialog for a page nobody touched, so a tab never clicked (a freshly woken one too) closes without asking
  and runs no handler; where the API is missing it counts as activated (Risk P7, which records where it is true at
  load: WebView2 and WebKit, so there the filter does nothing and an unclicked guarded page asks). Otherwise it does `e = document.createEvent('BeforeUnloadEvent'); e.initEvent('beforeunload', false, true);
  window.dispatchEvent(e)` in the top frame and each same-origin child frame it can reach, and reports a guard when
  any event came back `defaultPrevented` or with a non-empty `returnValue`. The dispatch sits in a `try`, so a throw
  still returns the other fields and reports no guard.
- **Reply**: `PageState` gains `leave_guard: Option<bool>`, `None` when the query did not ask. The script's text gains
  a fourth token, `-` only when the flag was off and otherwise always `0` or `1` (a throw, an inactive page or a missing
  API give `0`), `PageState::parse` reads it, and CEF's renderer relays the text as today. Replies
  carry no id, so the option is what tells a close's answer from a sleep's already in flight. Each host keeps its
  unsent page-state replies in a queue drained in order (today one slot per host, `*pending.borrow_mut() = Some(..)`,
  and CEF's `Client` slot), so a sleep reply and a close reply in one tick both arrive. The `PageState` arm
  (`event_loop/view_message.rs`) hands a reply with `Some` to the pending close before the cookie hold and
  `finish_sleep`, and a reply with `None` goes on as today; sleep's table and rules do not change (Decide k).
- **Ask**: `close_nodes(roots)` is the set form; `close_node(id)` calls it with one root. It takes over Close
  Selected's ordering and filtering (`graph_ui.rs:293-304`: sort by group depth, skip a node no longer linked). The
  three bulk callers (`graph_ui.rs:293`, `node_ops.rs:144` and `:242`) call it once with their set and drop their
  `begin_tabs_shutdown` call, which would now run before the answer (inside the body only `closed.rs:101`, for a
  restorable subtree, and `destroy_group` shut tabs down; Finishing's one call covers every case). A root that
  overlaps a pending close is handled first (Again). The rest collect the tab nodes (`as_tab()`) under the roots with
  a running host and no dialog of their own (an `Ask::Dialog` from the engine; a `Select` or a close's `Leave` does
  not count). A tab holding an engine's dialog is blocked on the user already, and closing answers its asks with the
  default, so it is ready at once (a page looping `alert` still closes). With none left, it closes at once. Otherwise
  it sends each `QueryPageState { leave_guard: true }` and records a pending close
  `{roots, waiting: NodeId -> sent, guarded}` in a list (closes of other subtrees can be pending at once; the list
  joins an existing `App` group, as `limits.rs` requires), and returns.
  Cards and selection stay as they are.
- **Ready**: each frame (`drain_tab_events`), every pending close drops from `waiting` each tab that has answered with
  no guard, was sent its query over 5 s ago (sleep's `PENDING_TIMEOUT`; a hung page) with no answer, no longer has a
  node or a running engine, or has gained an engine's dialog; the last three drop a tab from `guarded` too. Readiness is read from that state each frame, so nothing
  else (node removal, respawn, sweeps) has to tell the close. A page that cannot run script costs the close up to
  those 5 s (accepted). A reply with a guard moves its tab from `waiting` to the close's `guarded` list, in the sorted
  order. A reply whose tab is in no pending close's `waiting` is ignored. Replies carry no id, so a late reply from an
  abandoned close can stand in for a later close's reply on the same tab; both probed the same page, so this is
  accepted. A tab that comes to live under a root while the close waits (opened, woken or moved in) is not probed and
  closes with the rest (accepted).
- **Asking**: a pending close shows one question at a time: when none of its questions is up, it pushes an app-made
  `Leave` for the first tab of `guarded` onto that tab's queue (a `PendingAsk` whose origin is `Close` rather than a
  host id, the only ask the app makes, so only the answer path looks at the origin) and opens the tab in Tab view if
  it is not shown (Decide h). Leave makes the tab ready and the next guarded tab is asked. Stay drops the whole
  pending close, as a browser window's close stops at the first Stay: tabs already answered Leave and unguarded
  roots of the same action stay open too, and so do the close's other
  waiting tabs; their late replies then find no close and are ignored, and nothing goes to any engine. A host that
  goes while its close `Leave` shows (crash, swap, manual sleep) drops the `Leave` with its other asks and the tab
  counts as ready: the page it guarded is gone. Tabs already ready are not asked again while another tab's question
  is up. Close Selected takes the selection when the action starts (`take_selected_stored`), so after Stay the cards
  stay but are no longer selected (accepted).
- **Finishing**: when a pending close has nothing waiting or guarded and no question up, `begin_tabs_shutdown` runs
  once over the live tabs under its roots still linked (so their `SHUTDOWN_FLUSH` waits share one deadline, as the bulk
  callers' call does today; `destroy_node` on a tab root has no shutdown call of its own), then `close_node_now`
  (today's `close_node` body) runs for each of those roots in the sorted order.
  `destroy_group` (`groups.rs:102`) runs inside that body, so it is already after the answer.
- **Again**: a root that overlaps pending closes (the same node, an ancestor or a descendant) merges them into one
  and joins it: the root is added, its tabs not already in the close are probed, and the close's question, if one is up, is shown again (its
  tab opened, as h1). The other roots of the same action go on as their own pending close.
- **Callers and tests**: `fold_group` (`groups.rs:61`, an emptied group) and any other close of a node with no tab
  keep `close_node`, which closes at once when no tab is live. Unit tests that assert right after a close call `close_node_now`,
  or answer the fake host's query. `CLOSETAB` and `CLOSENODE` take the two-step path (the gate's close row needs it);
  with no handler the close ends one round trip later. The gate stages that close a node holding a live tab and then
  act wait until `EXPORTSTATE` no longer lists it: `trail.rs:394` (`CLOSENODE`, then `TOGGLEVIEW` at once),
  `smoke.rs:937` and `:962` (a group holding a live tab, read straight after `settle`), and `shots/session.rs:139`
  if it closes a live tab; `jar.rs:465` and `:500` sleep 14 s and 6 s after `CLOSETAB` and are checked.

### Lifecycle

| Event | Who ends the ask | How |
|---|---|---|
| The user answers | app | `Answer`, pop |
| The engine takes it back (element removed, CEF reset, Servo hide, WebKit close) | host | `AskWithdrawn` |
| A top-level navigation, from the app or the page (the signal per host: Hosts) | host | ends each with the default, `AskWithdrawn` |
| A `Select` not shown (arriving anywhere but the front of a shown tab, an ask arriving behind it, or its tab stops being shown) | app | `Answer::Cancel`, pop |
| An app-made close `Leave`: answered, or its close abandoned | app | pop; nothing goes to the host |
| Tab close (once ready), crash, respawn, engine swap, manual sleep | app drops, host's end answers | the app drops its copies; the host or the engine's drop default answers the engine |
| Idle or jar-switch sleep | - | skipped while the tab has asks |
| A late `Answer` for an id the host no longer has | host | ignored |

## Gate

A stage `asks`, one row per engine like `cursor` (`crates/gate/src/cursor.rs`, with its per-engine expectation
table), on a test page in `probes.rs` whose buttons call each dialog and log the result to `/m`, and which has a
`<select>` that logs `change`:

- alert then `ENTER`; confirm then `ESCAPE` (logs false); prompt, `EGUITEXT` text, `ENTER` (logs the text); a click
  on a dialog button found by name in `EXPORTSTATE`'s `controls`. (`TYPE` and `KEYPAGE` send to the page directly, past
  `page_key`, so the key hold is a unit test of `page_key` and `PageInput`, not a gate row.)
- `<select>`: a click opens the list (`EXPORTSTATE` shows its items), `ARROWDOWN` and `ENTER` pick (logs `change`
  and the value); a click outside leaves it unchanged; one row at a page zoom other than 1 checks the list's place.
- `beforeunload` after a click in the page: the app navigates, `ESCAPE` stays (url unchanged), the next navigation
  and `ENTER` leave (Servo's row may differ: Risks P6).
- Close with `beforeunload` (the `CLOSETAB` verb) after a click in the page: `ESCAPE` keeps the tab (still in
  `EXPORTSTATE`, page intact), closing again and `ENTER` closes it; the same page never clicked closes at once (on
  engines with `navigator.userActivation`, per the stage's engine table); a tab with no handler closes at once; a
  hidden tab's close (`CLOSENODE <id>`) opens it to ask; a tab showing an alert closes at once.
- An alert from a hidden tab shows when the tab is shown; idle sleep leaves that tab awake. A list open when the
  user switches tab is cancelled (value unchanged, no list on return).
- An app navigation, and the page navigating itself, while a list is open each withdraw it.

`EXPORTSTATE` gains `page_ask` for the shown ask (kind, message, title and the `page` it names, or item labels, highlighted row; its buttons and rows
are in `controls` by name), beside `page_cursor`; the gate reads it through `State::page_ask` beside `State::page_cursor`
(`crates/gate/src/state.rs`). The stage registers as a `Step` row in `all.rs` (and its ordered-list test) and as a
`mod` and `Stage::work` entry in `main.rs`.

## Decide

Decided 2026-11-15:

- **c1**: `<select>` on WebView2 and CEF through the shared page script; Servo and WebKitGTK through their native
  hooks. (Weighed: the script on all four, CEF compositing its popup pixels, native hosting.)
- **d2**: closing a tab runs its `beforeunload` first (Closing a tab).
- **e1**: dialogs are tab-modal.
- **f1**: a split pane's dialog shows over the split pane.

Decided 2026-11-18 (from d2):

- **h1**: a close question on a hidden tab opens that tab in Tab view, as Chrome activates the tab. (Weighed: the
  dialog over graph view, naming the tab, which breaks "drawn over the tab's area".)
- **i1**: only the user's close asks; app quit does not, since the session restores every tab.
- **j1**: a script probe on the page-state query, and the app asks: no engine closes or navigates before the answer.
  (Weighed: each engine's own close path, CEF `try_close_browser`, WebKitGTK `try_close`, `about:blank` on WebView2
  and Servo, which had blanked or closed the pages that said yes when another said Stay.)
- **k1**: a pending close keeps its own `waiting` map, read each frame. (Weighed: one table shared with sleep, whose
  cleanup deletes entries without telling the close.)

## Risks and what the first task settles

- P1: preventing the opening events keeps Chromium's popup closed on WebView2 and CEF, and a script-set value with
  bubbling `input`/`change` behaves for real pages (the events are untrusted: `isTrusted` is false). Expected from web
  practice; checked on both hosts before the presenter is built. If it fails, c2 is the fallback for CEF and WebView2
  stays open. Settled 2026-11-18 (runs `asks-p1-webview2b`, `asks-p1-cef`): on both hosts Alt+Down, Alt+Up, F4
  (keydown phase) and a primary mousedown open the popup; the draft guard (`preventDefault` on `keydown` and
  `mousedown`, capture and bubble) keeps it closed for all four, and also suppresses `keypress`, so the wide guard adds
  nothing. Enter and plain ArrowDown open nothing. Space opens it on both (via `keypress`; WebView2's host sends a
  Char as a CDP `char` key event since 2026-12-16, before which it was `Input.insertText`, no `keypress`). The page still gets `mouseup` and `click`. A value set through
  the `HTMLSelectElement.prototype` setter with bubbling `input` and `change` is seen by a React-style value tracker
  (`isTrusted` false); an own-property setter is not. Inferred, not tested: a prevented mousedown also stops the select
  taking focus.
- P2: settled 2026-11-18 (runs `asks-p2-webview2`, `asks-p2-cef`; same result on both): the script runs in the top
  frame and in same-origin and cross-origin iframes, including their initial `about:blank`, and can post from each. On
  WebView2 a frame's post arrives only on `ICoreWebView2Frame2::WebMessageReceived` (needs `FrameCreated`); the
  top-level handler sees only the top frame. On CEF a `__mfProbePost` V8 binding sent as a process message reaches the
  browser, so no `Page.addScriptToEvaluateOnNewDocument` fallback is needed. A same-origin frame reads its own offset
  through `frameElement`; a cross-origin one cannot (`frameElement` null). A parent finds a child's
  iframe from the child's `parent.postMessage` (`e.source` is the child's `contentWindow`). Nested cross-origin chains
  were not tried. Chosen (user decision r1, 2026-11-18, superseding the relay of task 10 and ruling R3): each frame posts
  its own select and the host registers the frames (script bullet above); a relay through the parent leaked labels to
  the embedding page's own `message` listener, which no in-page hardening could stop.
- P4: settled 2026-11-18: `select()` takes the flat document-order option index, which equals
  `SelectElementOption.id` (`servo-script` 0.8.0 `htmlselectelement.rs` `show_menu` and `handle_embedder_response`);
  pass `option.id`.
- P5: settled 2026-11-18 (run `t13-asks-webkit1`, `gate asks` `select` zoom row): WebKitGTK's `show-option-menu` rect
  already includes the page zoom (the element's rect grew 1.1 times, `[10, 20, 200, 30]` to `[11, 22, 220, 33]` in the
  page, and the list still opened under it with only the widget scale factor applied), so the host does not apply
  `set_zoom_level` to it.
- P6: a navigation-raised `Leave` must not be withdrawn by the navigation that raised it: CEF's `on_load_start` and
  WebView2's `NavigationStarting` must not fire while it is open (expected: `beforeunload` runs before the
  navigation starts on Chromium; checked on both). Servo's `request_unload` fires only for a default-prevented
  `beforeunload`, and whether `Views::load` swaps in a new view while the old one's unload is pending is unchecked
  (`views.rs`); an ask from a view not yet promoted gets its default and is never shown (my call).
  Servo settled 2026-11-18 (run `t12-asks-servo1`, `gate asks`): `webview.load` on a clicked, guarded page never calls
  `request_unload`, so the app's navigation raises no `Leave` there (the gate's `nav-leave` is false for Servo) and the
  page leaves at once; `request_unload` came for a close only, and a close's `Leave` and Stay work as on the others.
  The page's own top-level navigation (`LoadStatus::Started`, sent for a top-level document only; a child frame's navigation does not end asks, pinned by the `frame-nav` rows) and a promoted view end open asks.
  CEF settled 2026-11-18 (run `t11-green2`, `gate asks`; checked for the app's navigation and close, not a page-initiated
  link navigation): `JsdialogHandler::on_before_unload_dialog` is raised for the app's
  navigation of a clicked, guarded page (the gate's `nav-leave` is true) before the main frame's `on_load_start`, so
  the `Leave` is not withdrawn by the navigation that raised it; Stay keeps the page, Leave lets it go, and a close's
  `Leave` works the same. `on_load_start` of a child frame withdraws only that frame's lists (the `frame-nav` row).
  WebKitGTK settled 2026-11-18 (run `t13-asks-webkit3`): `load-changed` `Started` is the web view's main frame alone (the
  `frame-nav` rows pass) and does not fire while the app navigation's `beforeunload` is open, so it ends asks without
  withdrawing that `Leave`. A Stay changes nothing any engine reports, so the app restores the url itself: answering a
  host's `Leave` Cancel abandons the tab's uncommitted trail move at once (`NavHistory::abandon`, from
  `answer_page_ask`, which every answer passes), as the move's deadline would, instead of each host faking a load.
  WebView2 settled 2026-11-18 (run `t9-asks-green2`, `gate asks`): the app's `Navigate` on a clicked, guarded page raises a
  `Leave` that stays open (`NavigationStarting` does not fire first); Stay never requests the new page (the probe
  server sees no request) and the app restores the tab's url at once on the Stay (`NavHistory::abandon`, above), and the next navigation asks again
  and Leave loads the new page. While the `Leave` is open the tab already shows the new url (the app sets it when it
  sends the navigation; the gate reads the url only after Stay).
- P7: the `leave_guard` probe on each engine: the initialised event dispatched on `window` reaches `onbeforeunload`,
  `<body onbeforeunload>` and listeners, and `returnValue`/`defaultPrevented` read back; Servo's support for
  `BeforeUnloadEvent` and `navigator.userActivation` (where the latter is missing, every guarded page asks, and the
  gate's per-engine table records it). Settled 2026-11-18 (runs `asks-p7-webview2`, `asks-p7-cef`, `asks-p7-servo2`,
  `asks-p7-webkit`): all four engines have `navigator.userActivation` and `createEvent('BeforeUnloadEvent')`. Per shape,
  identically on all four: `onbeforeunload` or `<body onbeforeunload>` returning a string reads as a guard
  (`returnValue` set, `defaultPrevented` true); `preventDefault()` reads as a guard; `returnValue = 'x'` reads as a
  guard (`defaultPrevented` false); `returnValue = ''` reads as no guard; no handler is no guard.
  `userActivation.hasBeenActive` / `isActive` before the first click: WebView2 true/true (inferred: the host's navigate
  counts as a gesture), CEF false/false, Servo false/false, WebKit true/false; after a click true/true everywhere, still
  so 500 ms later. So the activation filter does nothing on WebView2 and WebKit at load. The close-time `leave_guard`
  probe is evaluated from the top frame and reaches only same-origin frames, so a guard in a cross-origin frame is
  missed (Non-goals); the select script is P2. A handler that only sets `e.returnValue = ''` (an old idiom Chromium and
  WebKit still honour on a real unload) reads back as no guard on every engine, so it joins the Non-goals.
- Checked, no risk: Servo writes "ALERT: <message>" to stdout for every alert, and a host's stdout goes to its log
  file (`process_manager.rs:1023`), not the protocol pipe.

## End-state fit

| Change | Where | Replaces | Deletes |
|---|---|---|---|
| Two-step close: `close_nodes(roots)`, pending closes, finish when none waits | `closed.rs` (`close_nodes` asks, `close_node_now` is today's body) | the immediate close; Close Selected's ordering and filtering (moved in); the shutdown-first calls in `graph_ui.rs` and `node_ops.rs` | - |
| Pending closes, readiness each frame, `Some` replies routed | `closed.rs` (222 lines), `event_loop/view_message.rs` (the `PageState` arm), `event_loop/fetchers.rs` (`drain_tab_events`) | - | - |
| `leave_guard` | `page_state_script(leave_guard)`, each host's page-state reply queue (was one slot), `QueryPageState`, `PageState` and `PageState::parse` (`messages.rs`, its tests, the `PageState` literals in tests), the four hosts' query arms, CEF's `CHECK_PAGE_STATE` argument and `render_process_handler.rs`, the `lib.rs` export | the constant `PAGE_STATE_SCRIPT` | - |
| `Ask`, `DialogKind`, `SelectItem`, `Answer`, three messages, version 14 (15: `origin`) | `manifold-view-protocol/src/messages.rs`, `lib.rs` | - | - |
| `AskTable<H>`, `SELECT_SCRIPT` | `manifold-view-protocol` | - | - |
| A host's engine glue | `ask.rs` in each host crate; CEF's script path in `render_process_handler.rs` | WebView2's default dialogs, Servo's drop of `SimpleDialog`/`SelectElement` | the Servo doc comment saying they are dropped (`views.rs:284-293`) |
| `Answer` never refused | `process_manager/view_io.rs` | - | - |
| Per-tab queue, `tab_shows_ask`, keys-down set | the `asks` field in `ViewTab` (`process_manager.rs`, 48 lines to its limit), `PendingAsk` and its helpers in `process_manager/asks.rs`; `event_loop/pointer.rs`, `event_loop.rs` (`PageInput`), `modal_open` | - | - |
| Sleep skips a tab with asks | `tabs/sleep/idle.rs` (`busy`), `tabs/sleep.rs` (`finish_sleep`) | - | - |
| Dialog | `popups/confirm.rs` (`confirm_dialog` takes an options struct) | its positional parameters; a second dialog widget is never written | - |
| List | `popups/page_ask.rs` | - | - |
| Gate stage `asks`, `page_ask` export | `crates/gate/src/asks.rs`, `all.rs`, `main.rs`, `state.rs`; `crates/manifold/src/debug/export.rs`; the wait after a close in `trail.rs`, `smoke.rs` (and `shots/session.rs` if it closes a live tab) | - | - |
| Docs | `PARKED.md` "UI the engine owns" narrowed to the kinds still open, its Evidence line re-cited (done 2026-11-18: the `on_paint` cite was dropped, since CEF's `<select>` is now the page script); the frame-origin non-goal (done 2026-11-18: it is the Dialog rule above); ROADMAP unchanged until done | - | - |

## Left to the builder

The list's look within `popup_frame.rs`; type-to-find in the list; how `Rect` is spelled in the protocol.
