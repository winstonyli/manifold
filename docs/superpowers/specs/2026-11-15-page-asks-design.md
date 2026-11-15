---
status: draft
---

# Page asks: dialogs and `<select>` lists the app draws

## Intent

v0.12 "Web tabs feel native" is done when, among other things, `alert`, `confirm`, `prompt` and `<select>` work on
WebView2 and CEF (`ROADMAP.md`). Today none of them works on any engine (`PARKED.md` "UI the engine owns has no path
into the app"). Every engine renders off-screen and the app shows a captured frame, so UI an engine draws in its own
window is never seen, and an unanswered dialog can freeze the page.

This spec adds one mechanism: an engine's request for an answer from the user (a **page ask**) travels from the host
to the app, the app draws it, and the user's answer travels back. Dialogs and `<select>` lists are its first kinds.
File, colour, permission and sign-in requests have the same shape and can join later as new kinds (Non-goals).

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
- Clicking a `<select>` (or opening it with the keyboard) on all four engines shows an app-drawn list under it; a pick
  sets the value and the page gets `input` and `change`.
- Every ask ends: the user answers it, the engine withdraws it, or it ends with the engine's default when the tab is
  navigated, closed, manually slept, swapped or its host goes. A dialog on a tab that is not shown waits (Showing).
- The gate checks each kind on each engine (Gate).

## Non-goals

- File chooser, colour picker, permission prompts, HTTP sign-in, client certificates, datalist and autofill lists.
  They are new `Ask` kinds on the same family when picked up; `PARKED.md` keeps them, with this spec's family as the
  route.
- `beforeunload` when the user closes a tab: closing stays immediate (Decide d).
- `<select multiple>` and `size > 1` lists: engines draw them inline in the page, with no popup.
- A "stop this page from showing dialogs" option, and a badge on a card whose hidden tab is waiting on a dialog.
- Naming the frame that asked: a dialog names the tab's host, so one from a cross-origin iframe names the top page
  (my call; WebView2, CEF and WebKitGTK know the frame's origin, Servo does not).
- A `<select>` inside a cross-origin iframe on WebView2 and CEF: covered only if the script reaches that frame (Risks).

## Anti-goals

- A dialog that can be mistaken for app UI or another site's: it is drawn over the tab's area, names the tab's host,
  and shows page text as plain text.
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

pub enum Ask {
    Dialog { message: String, kind: DialogKind },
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
- `Rect` is `{x, y, w, h}` in the surface pixels `InputEvent` uses, so the app maps it to points as it maps
  `ContextMenuLink` (`event_loop/view_message.rs:216-232`). Each host converts its engine's space: the script's CSS
  pixels times `devicePixelRatio` (Chromium folds page zoom into it; CEF's device scale is fixed at 1.0,
  `render_handler.rs:66`), Servo's device pixels, WebKitGTK's widget pixels (whether zoom is already in them is
  unverified: Risks P5).
- The host cuts a message to 10,000 characters and a list to 10,000 items (my call).
- `HostToView::Answer` joins the messages `SendQueue::push` never refuses (`process_manager/view_io.rs`, beside
  `MouseDown`, `MouseUp` and `PointerCancel`) and is never coalesced, with a test.
- Version 14's history line: "14: page asks (`Ask`, `AskWithdrawn`, `Answer`)".

### Hosts

The table every host keeps is one shared type, `AskTable<H>` in `manifold-view-protocol` (beside the messages it
serves; the host crates depend on it, not on `manifold-hosts`): the id counter, `id -> handle`, the caps, `take(id)`
for an answer, `drain()` for navigation. A late `Answer` for an id it no longer holds is ignored. The host is the one
side that ends asks while it lives: whenever it ends one without an answer (the engine took it back, or a navigation)
it sends `AskWithdrawn`, only when `take(id)` removed something, so an ask is answered or withdrawn once. The app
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
  `set_current_value`, or `select` + `submit` with the picked option (index or id: Risks P4).
- **WebKitGTK**: `script-dialog` and `show-option-menu` keep a ref and return true; the option menu's `close` signal
  withdraws; the answer calls `confirm_set_confirmed`/`prompt_set_text` + `close`, or `activate_item`.
- **`<select>` on WebView2 and CEF: a page script.** One script, `SELECT_SCRIPT` in `manifold-view-protocol` (the
  constant lives beside `DRAG_GUARD_SCRIPT`). It stops the opening of a single-choice `<select>` (a primary
  `mousedown`, and the opening keys Alt+Down, Alt+Up, F4 and Space on every event phase that opens it, which the first
  task lists), reads its options, selection and rect, and posts them to the host. The host answers through the same
  script: a pick sets the value through the element prototype's setter (so framework value trackers see a change) and
  fires bubbling `input` and `change`; `Cancel` leaves it. The script withdraws when the element leaves the document or
  the page hides.
  - WebView2: `AddScriptToExecuteOnDocumentCreated` installs it (as `DRAG_GUARD_SCRIPT` is, `main.rs:226-232`), and
    `chrome.webview.postMessage` + `WebMessageReceived` carry it back.
  - CEF has no document-start install today. As each frame's context is created (`on_context_created`, method name
    unverified) the render process binds a native function and evaluates the script; the script calls the function,
    which sends a process message to the browser process, and answers come back as a process message the render
    process evaluates. The existing render-process replies come from the render process's own `eval_string`
    (`render_process_handler.rs:212`), and `Client`'s message slots (`client.rs:84-114`) hold one value each, so asks
    get a queue there. The first task proves this or names the fallback (`Page.addScriptToEvaluateOnNewDocument`
    through `execute_dev_tools_method`).
- On a top-level navigation, whoever starts it (an app command: url, Back, Forward, Reload; or the page itself, as
  the engine reports it: WebView2 `NavigationStarting`, which the host already handles; CEF `on_load_start`, a new
  method on `ViewLoadHandler` filtered to the main frame), the host ends every open ask with the
  engine's default and withdraws it (the engines withdraw their own dialogs anyway; this also covers the script's
  lists). A same-document change (a hash, `pushState`) leaves a list open where the engine does not report it as a
  navigation, and withdraws it where it does; either is fine. A `beforeunload` the navigation raises is a new ask. A
  `Leave` open when the app sends another navigation ends as its default, stay, and that navigation's own
  `beforeunload` asks again. On shutdown a host drops its table; the engine's drop
  default ends each ask.

### App

- **State**: each `ViewTab` keeps its asks in arrival order (`asks: VecDeque<PendingAsk>`, beside `cursor`, `hover`
  and `reenter`, `process_manager.rs`, which has 48 lines to its limit). The front one is shown. `PendingAsk` holds the
  presenter's state (the prompt's text, the list's highlighted row), so `App` gains no field; page asks never use
  the app's own confirm slot (`App::confirm`, `offer_confirm`). A new ask cancels any
  `Select` queued before it (the list is the user's, and the page has moved on). More than 16 waiting asks: the newest
  is answered with the engine's default at once (my call). A queue rather than one slot: whether Servo and WebKitGTK
  can raise a second dialog while one is open (a `beforeunload` behind an alert) is unchecked, and the queue needs no
  rule for it.
- **Showing**: the front ask shows while its tab is the focused tab in Tab view, or the split pane's tab (Decide f).
  Elsewhere (graph view, a hidden tab, mid-transition, minimized) a dialog waits and the page stays blocked. A
  `Select` never waits: it is answered `Cancel` when it arrives anywhere but the front of a shown tab, and the
  moment it stops being shown (the user moved away, and its rect would be stale).
- **Dialog**: the existing `confirm_dialog` (`popups/confirm.rs:8`, one caller and one test) takes an options struct
  instead of growing positional parameters: both button labels, whether Cancel shows, what Escape means, an optional
  text field (pre-filled, selected, focused), and the rect to centre in (a page dialog centres in its tab's pane, by
  `fixed_pos` and a pivot, rather than the window); it returns OK, Cancel or the field's text. Title "<host> says"
  (the tab's url host; "This page says" when it has none), the message as detail; `Leave` titles "Leave site?" with
  "Changes you made may not be saved." and the buttons Leave/Stay. Enter is the primary button, Escape is Cancel (OK
  for an alert). A shown ask counts in `modal_open` (`popups/menus.rs:183`), so Escape answers it and does not also
  leave Tab view (`tab_view.rs:391-393`).
- **List**: a new `popups/page_ask.rs` on `popup_frame.rs`: under the element's rect, flipped above when it does not
  fit, at least as wide as the element, at most 20 rows tall with a scrollbar. The selected item is highlighted on
  open. Up/Down/Home/End/PageUp/PageDown move, Enter picks, Escape cancels; a click picks; a click outside cancels and
  does not reach the page. Group headers and disabled items are drawn but cannot be picked. Whether an existing list
  helper in `popups/dropdowns.rs` or `menus.rs` can carry the scrolling and keys is the builder's to check.
- **Input**: one predicate, `tab_shows_ask(id)`, holds the page's input. While it is true for the focused tab,
  `point_owner` stops returning that tab (no pointer or wheel) and `on_key` sends it no presses and no `Char`. When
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

### Lifecycle

| Event | Who ends the ask | How |
|---|---|---|
| The user answers | app | `Answer`, pop |
| The engine takes it back (element removed, CEF reset, Servo hide, WebKit close) | host | `AskWithdrawn` |
| A top-level navigation, from the app or the page | host | ends each with the default, `AskWithdrawn` |
| A `Select` not shown (arriving anywhere but the front of a shown tab, or its tab stops being shown) | app | `Answer::Cancel`, pop |
| Tab close, crash, respawn, engine swap, manual sleep | app drops, host's end answers | the app drops its copies; the host or the engine's drop default answers the engine |
| Idle or jar-switch sleep | - | skipped while the tab has asks |
| A late `Answer` for an id the host no longer has | host | ignored |

## Gate

A stage `asks`, one row per engine like `cursor` (`crates/gate/src/cursor.rs`, with its per-engine expectation
table), on a test page in `probes.rs` whose buttons call each dialog and log the result to `/m`, and which has a
`<select>` that logs `change`:

- alert then `ENTER`; confirm then `ESCAPE` (logs false); prompt, `EGUITEXT` text, `ENTER` (logs the text); a click
  on a dialog button at the rect `EXPORTSTATE` reports. (`TYPE` and `KEYPAGE` send to the page directly, past
  `on_key`, so the key hold is a unit test of `on_key` and `PageInput`, not a gate row.)
- `<select>`: a click opens the list (`EXPORTSTATE` shows its items), `ARROWDOWN` and `ENTER` pick (logs `change`
  and the value); a click outside leaves it unchanged; one row at a page zoom other than 1 checks the list's place.
- `beforeunload` after a click in the page: the app navigates, `ESCAPE` stays (url unchanged), the next navigation
  and `ENTER` leave (Servo's row may differ: Risks P6).
- An alert from a hidden tab shows when the tab is shown; idle sleep leaves that tab awake. A list open when the
  user switches tab is cancelled (value unchanged, no list on return).
- An app navigation, and the page navigating itself, while a list is open each withdraw it.

`EXPORTSTATE` gains `page_ask` for the shown ask (kind, message, item labels, highlighted row, and the rects of its
buttons or rows in the window points `CLICK` takes), beside `page_cursor`; the gate reads it through `State::page_ask` beside `State::page_cursor`
(`crates/gate/src/state.rs`). The stage registers as a `Step` row in `all.rs` (and its ordered-list test) and as a
`mod` and `Stage::work` entry in `main.rs`.

## Decide

- **c (`<select>` on WebView2 and CEF)**: c1 the shared page script on the two Chromium hosts, native hooks on Servo
  and WebKitGTK (recommended, the design above); c4 the page script on all four (one select path and one rect space;
  drops the Servo and WebKitGTK hooks and P4, but rests on P1 holding on engines where native hooks already work,
  and loses Servo's trusted events); c2 CEF composites `PET_POPUP` into its frame (WebView2 gets nothing, two list
  mechanisms); c3 native hosting of the focused tab (`PARKED.md`, breaks overlays and swaps).
- **d (`beforeunload` on tab close)**: d1 only engine-raised (navigation) now, tab close stays immediate, parked with
  a trigger (recommended); d2 tab close asks the host first and waits for the answer (needs an asynchronous close and
  a "try close" on each engine; WebView2 has none, so it would navigate to `about:blank` to run the handler).
- **e (modality)**: e1 tab-modal as above (recommended); e2 app-modal, the way Edge's dialogs block the whole window.
- **f (split pane)**: the split pane shows a live page that never gets input, so only its dialogs matter (a `<select>`
  there cannot be opened). f1 its dialog shows over the split pane and is answered by click, or by keys when the
  focused tab shows none (recommended: the page is visible and blocked, so its question should be too); f2 only the
  focused tab shows asks, and the split pane's page stays blocked until it is focused or the split closes.

## Risks and what the first task settles

- P1: preventing the opening events keeps Chromium's popup closed on WebView2 and CEF, and a script-set value with
  bubbling `input`/`change` behaves for real pages (the events are untrusted: `isTrusted` is false). Expected from web
  practice; checked on both hosts before the presenter is built. If it fails, c2 is the fallback for CEF and WebView2
  stays open.
- P2: whether the script reaches iframes on each Chromium host, and a rect inside an iframe maps to the top page.
- P3: what CEF and WebView2 do today on `alert` (the baseline, so the gate's rows have a before).
- P4: Servo's `select()` takes an index into `options()` or an option id (`webview_delegate.rs:443-513` documents
  both); settled before the Servo task.
- P5: whether WebKitGTK's `show-option-menu` rect already includes zoom.
- P6: a navigation-raised `Leave` must not be withdrawn by the navigation that raised it: CEF's `on_load_start` and
  WebView2's `NavigationStarting` must not fire while it is open (expected: `beforeunload` runs before the
  navigation starts on Chromium; checked on both). Servo's `request_unload` fires only for a default-prevented
  `beforeunload`, and whether `Views::load` swaps in a new view while the old one's unload is pending is unchecked
  (`views.rs`).
- Checked, no risk: Servo writes "ALERT: <message>" to stdout for every alert, and a host's stdout goes to its log
  file (`process_manager.rs:1023`), not the protocol pipe.

## End-state fit

| Change | Where | Replaces | Deletes |
|---|---|---|---|
| `Ask`, `DialogKind`, `SelectItem`, `Answer`, three messages, version 14 | `manifold-view-protocol/src/messages.rs`, `lib.rs` | - | - |
| `AskTable<H>`, `SELECT_SCRIPT` | `manifold-view-protocol` | - | - |
| A host's engine glue | `ask.rs` in each host crate; CEF's script path in `render_process_handler.rs` | WebView2's default dialogs, Servo's drop of `SimpleDialog`/`SelectElement` | the Servo doc comment saying they are dropped (`views.rs:284-293`) |
| `Answer` never refused | `process_manager/view_io.rs` | - | - |
| Per-tab queue, `tab_shows_ask`, keys-down set | the `asks` field in `ViewTab` (`process_manager.rs`, 48 lines to its limit), `PendingAsk` and its helpers in `process_manager/asks.rs`; `event_loop/pointer.rs`, `event_loop.rs` (`PageInput`), `modal_open` | - | - |
| Sleep skips a tab with asks | `tabs/sleep/idle.rs` (`busy`), `tabs/sleep.rs` (`finish_sleep`) | - | - |
| Dialog | `popups/confirm.rs` (`confirm_dialog` takes an options struct) | its positional parameters; a second dialog widget is never written | - |
| List | `popups/page_ask.rs` | - | - |
| Gate stage `asks`, `page_ask` export | `crates/gate/src/asks.rs`, `all.rs`, `main.rs`, `state.rs`; `crates/manifold/src/debug/export.rs` | - | - |
| Docs | `PARKED.md` "UI the engine owns" narrowed to the kinds still open, its Evidence line re-cited (`on_paint` at `render_handler.rs:72`, the scale at `:66`); d1's tab-close entry; the frame-origin non-goal; ROADMAP unchanged until done | - | - |

## Left to the builder

The list's look within `popup_frame.rs`; type-to-find in the list; how `Rect` is spelled in the protocol.
