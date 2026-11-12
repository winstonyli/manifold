---
status: active
---

# Page cursor Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The OS pointer over a web tab shows the page's CSS cursor, and one point rule routes moves, presses, wheel and the cursor, with a press gesture that a new `PointerCancel` ends cleanly on all four engines.

**Architecture:** The protocol gains `PageCursor` (35 keywords), `ViewToHost::Cursor` and `InputEvent::PointerCancel`. Each host maps its engine's cursor and implements the cancel arm the spike chose; the CEF host also holds input until it has painted at the view's size. The app stores the cursor on `ViewTab`, routes pointer input through `App::point_owner` and a `Press { page: Option<NodeId>, held }` gesture, and once per frame cancels a gesture that no longer qualifies, sends a re-entry move and writes the cursor into egui's output.

**Tech Stack:** Rust workspace; egui 0.36.2 / egui-winit / winit 0.30.13; WebView2 (`webview2-com`), CEF (`cef` crate), Servo 0.8.0, WebKitGTK (`webkit2gtk` 2.0.2, built and run in WSL); the gate crate drives `manifold.exe` headless.

**Spec:** `docs/superpowers/specs/2026-11-11-page-cursor-design.md`. The spec is the authority; this plan argues from it and names the files, signatures, tests and order. Section names below ("The press gesture", "Cancel" under "Hosts", ...) are the spec's.

## Global Constraints

- `PROTOCOL_VERSION` 11 → 12, one bump for both new variants, with its log line in `lib.rs`. `RENDER_PROTOCOL_VERSION` does not change.
- New variants are appended: `ViewToHost::Cursor { cursor: PageCursor }` after `PageText`; `InputEvent::PointerCancel { buttons: u8 }` after the last `InputEvent` variant. No existing index moves.
- `PageCursor` variant order is exactly the spec's list of 35 (`None` … `ZoomOut`), `#[repr(u8)]`, `Default` is `#[default]`.
- No host keeps held buttons; `PointerCancel.buttons` is the only source of the set it ends.
- `crates/gate/src/limits.rs`: production part of a file ≤ 1,200 lines; an inline `#[cfg(test)]\nmod tests {` block < 250; files named `tests.rs` or `*_tests.rs` are not counted; `APP_FIELDS_MAX` 60, and this plan adds no `App` field (`pointer_inside` goes in `PageInput`, `hover` and `cursor` on `ViewTab`).
- No test reads or writes `%APPDATA%\manifold` (repo CLAUDE.md); app tests use `App::default()`.
- Before each commit: `cargo fmt --all`, and `cargo lint -j 8 -- -D warnings` passes (the pre-commit hook checks both; never `--no-verify`). Stage by path. Commit messages end with the attribution trailer the session's system reminder gives.
- Builds and test runs over about a minute go through `~/.claude/runs/run.ps1` (memory cap), from bash with `export MSYS_NO_PATHCONV=1`; at most `-j 8`.
- Python, if any script is needed, only as `python -P file.py < /dev/null`.
- No migration code (memory "No migration until users"); `CHANGELOG.md` is written only at a version bump, so this plan does not touch it.
- The gate's rules: no `launch_online`, no `VIEW_`-prefixed words in gate code, no new `Command::new(<app exe>)` outside `Instance`, no fixed sleeps (deadline polls only).

## Review Focus

1. **A headless or `--debug-commands` window whose inner size reads 0×0 or stale**: the new window bounds in `pointer_in_content` would then fail every point and the page would get no input in gate runs. The unit test pins bounds at the 1024×768 default; Task 11's first gate run is the end-to-end check (any `cursor` cell move that never changes `page_cursor` points here first).
2. **An egui `Area` with order above `Background` drawn over content that is not a popup** (find bar, split label, status toast, download shelf): the new rule treats the pointer over it as the app's, so the page loses hover and clicks there. Expected: that is right for interactable overlays; a purely decorative overlay should not block the page. Task 8 adds a test that a `Background` panel inside content does not count as covered, and the final review lists every `egui::Area` that can sit over content.
3. **A chord or cancel on WebKitGTK** (one button-8 release ending a two-button press is an inference): Task 6's unit test pins the single release; Task 11's `cursor-webkit` drag cell is the end-to-end check.
4. **The CEF gate on a resize storm** (live window drag sending many `Resize`s): input stays held until a paint at the latest size, then replays in order; nothing is lost and nothing is reordered. Task 4's tests cover a bounce-back resize (A → B → A before a paint: held until a paint at A recorded after the bounce) and a zero-dimension resize.
5. **A tab closed or slept mid-drag**: `settle_press` must cancel only when the old node still has a live `ViewTab`, and send nothing otherwise, with no panic on a missing node. Task 9 tests a close mid-drag.

---

## File map

| File | Change | Lines now → after (prod) |
|---|---|---|
| `crates/manifold-view-protocol/src/messages.rs` | tests move out (T1); `Cursor`, `PointerCancel`, auxclick in `DRAG_GUARD_SCRIPT` | 1153 (all counted) → ~710 |
| `crates/manifold-view-protocol/src/messages/tests.rs` | new: the seven inline `*_tests` modules, moved verbatim | — |
| `crates/manifold-view-protocol/src/page_cursor.rs` | new: `PageCursor`, `ALL`, `css_name`, its slot and order test | ~110 |
| `crates/manifold-view-protocol/src/lib.rs` | `mod page_cursor`, re-export, version 12 | +4 |
| `crates/manifold-view-webview2/src/cursor.rs` | new: `register`, `page_cursor(id, has_handle)` | ~90 |
| `crates/manifold-view-webview2/src/{main,input}.rs` | register + drain; `PointerCancel` arm | +15 |
| `crates/manifold-view-cef/src/input_gate.rs` | new: `InputGate` | ~80 |
| `crates/manifold-view-cef/src/{nav_handler,client,main,render_handler,input}.rs` | `on_cursor_change`, slot, gate wiring, cancel arm | +60 |
| `crates/manifold-view-servo/src/main.rs` | clamp, cancel arm, cursor poll; `translate_input_event` signature | +50 |
| `crates/manifold-view-webkitgtk/src/{main,input}.rs` | `mouse-target-changed` slot; cancel arm | +40 |
| `crates/manifold/src/process_manager.rs` | `ViewTab.cursor` (T2), `shown()` (T9), `hover` and its clear in `set_visible` (T10) | 1175 → ≤1192 |
| `crates/manifold/src/process_manager/webkit.rs` | `ViewTab` literal fields | +2 |
| `crates/manifold/src/process_manager/view_io.rs` | cap bypass for button events | +6 |
| `crates/manifold/src/click_count.rs` | `count_for` | +8 |
| `crates/manifold/src/event_loop.rs` | arms call `App` methods; `on_mouse_input`, `on_wheel`, `pointer_in_content` move out | 582 → ~500 |
| `crates/manifold/src/event_loop/pointer.rs` | the pointer's state and rules (all new `App` methods) | 44 prod → ~330 |
| `crates/manifold/src/event_loop/pointer/tests.rs` | new: its tests (existing 46 lines moved first) | — |
| `crates/manifold/src/event_loop/frame.rs` | `settle_press`, `sync_page_pointer` calls; focus-loss cancel | +6 |
| `crates/manifold/src/event_loop/view_message.rs` | `Cursor` arm; navigation clearer | +20 |
| `crates/manifold/src/tabs.rs` | `press` reset in `respawn_tab` | +4 |
| `crates/manifold/src/links/gestures.rs` | `covered` closure → shared helper | −1 |
| `crates/manifold/src/debug/export.rs` | `page_cursor` in `focus_state` | +3 |
| `crates/gate/src/state.rs` | `page_cursor()`; tests move to `state/tests.rs` (T11) | 623 → ~380 |
| `crates/gate/src/cursor.rs` | new, `cfg(windows)`: the stage and expectation table | ~400 |
| `crates/gate/src/{probes,main,all}.rs` | the two fixture pages and three `Site` arms (`probes.rs` is not `cfg(windows)`, and `Site` serves them), stage registration, four `STEPS` rows | +115 |
| `README.md`, `PARKED.md`, the spec | docs | — |

---

### Task 1: Move the protocol's inline tests out of `messages.rs`

Mechanical split before adding (tripwire): none of `messages.rs`'s seven test modules is named `tests`, so `limits.rs` counts all 1,153 lines as production, 47 under the ceiling, and Task 2 adds 30 to 45. Task 2 would still fit, by under 20 lines; the split is kept because it removes the drift itself (455 test lines counted as production) rather than spending the last headroom, and `limits.rs` already guards it. `page_cursor.rs` stays as the spec places it, one home for the type and its own tests.

**Files:**
- Create: `crates/manifold-view-protocol/src/messages/tests.rs`
- Modify: this plan and the spec, front matter `status: draft` → `active` (VERSIONING.md: active when work starts), in this task's commit
- Modify: `crates/manifold-view-protocol/src/messages.rs:698-1153`

**Interfaces:**
- Produces: `messages/tests.rs` holding `mouse_button_tests`, `key_code_tests`, `cookie_message_tests`, `page_kind_tests`, `page_state_tests`, `wire_shape_tests`, `page_text_tests` as inner modules, reached by `#[cfg(test)] mod tests;` at the end of `messages.rs`. Later tasks add protocol tests there.

- [ ] **Step 1: List the tests before the move**

Run: `S=C:/Users/WINSTO~1/AppData/Local/Temp/claude/f9695ae299308bb5/12bdc39c-c5fd-472a-a9af-9c3824ae7154/scratchpad; cargo test -j 8 -p manifold-view-protocol -- --list 2>/dev/null | grep ': test$' | sed 's/messages::/messages::tests::/' | sort > "$S/proto-before.txt"; wc -l "$S/proto-before.txt"`
Expected: a count N > 0.

- [ ] **Step 2: Move the seven modules verbatim** into `messages/tests.rs`, each keeping its own name and body; fix each inner `use super::*;` to `use super::super::*;` (or put one `use super::*;` at the top of `tests.rs` and keep the inner ones), whichever compiles with no other change.

- [ ] **Step 3: Check nothing was lost or renamed**

Run: `cargo test -j 8 -p manifold-view-protocol -- --list 2>/dev/null | grep ': test$' | sort | diff "$S/proto-before.txt" -` (the before-list already has `tests::` inserted), and `cargo test -j 8 -p manifold-view-protocol`.
Expected: `diff` prints nothing (the same N tests, each now under `messages::tests::<module>::`); all pass. `git diff --stat` shows ~455 lines moved.

- [ ] **Step 4: Commit** `protocol: move messages.rs's inline tests to messages/tests.rs`

---

### Task 2: Protocol: `PageCursor`, `Cursor`, `PointerCancel`, auxclick guard; the lint-set arms

The two new variants break exhaustive matches in five crates. This task lands the protocol together with the arms of the crates in `cargo lint` (the app's `Cursor` arm and the WebView2 cancel arm), so every commit passes the hook. CEF, Servo and WebKitGTK are outside `lint` and do not build from this commit until Tasks 4–6; no gate run happens before Task 11.

**Files:**
- Create: `crates/manifold-view-protocol/src/page_cursor.rs` (the type, `ALL`, `css_name`; its `#[cfg(test)]` items `PAGE_CURSOR_VARIANTS = 35` and the exhaustive `page_cursor_slot`, spec "Protocol")
- Modify: `crates/manifold/src/debug/export/tests.rs` (the export test)
- Modify: `crates/manifold-view-protocol/src/lib.rs:43-44` (version and log line), the module list and re-exports; `messages.rs` (`ViewToHost` after `PageText` ~:645, `InputEvent` after its last variant `Char` (:247), `DRAG_GUARD_SCRIPT` :395 and its doc comment above it); `messages/tests.rs` (`wire_shape_tests`)
- Modify: `crates/manifold/src/process_manager.rs` (`ViewTab.cursor`), `process_manager/webkit.rs:176` and the `fake_fed` literal (:370) and :1105 literal; `crates/manifold/src/event_loop/view_message.rs` (arm beside `AudioPlayingChanged`, :161-165); `crates/manifold/src/debug/export.rs:57-67` (`page_cursor` in `focus_state` and its doc comment). The export is the field's first non-test reader, so the commit passes `-D warnings` (dead code).
- Modify: `crates/manifold-view-webview2/src/input.rs` (arm before `KeyDown` ~:209; import `COREWEBVIEW2_MOUSE_EVENT_KIND_LEAVE` at :23-35)

**Interfaces:**
- Produces:
  - `pub enum PageCursor { None, Default, Pointer, … ZoomOut }` (35, spec order), derives `Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default`.
  - `impl PageCursor { pub const ALL: [PageCursor; 35]; pub fn css_name(self) -> &'static str }`.
  - `ViewToHost::Cursor { cursor: PageCursor }`; `InputEvent::PointerCancel { buttons: u8 }`.
  - `manifold_view_protocol::PageCursor` re-exported. Hosts write `PageCursor::None` in full, never a glob import, so `None` does not shadow `Option::None`.
  - `ViewTab.cursor: PageCursor` (`pub(crate)`), starting `Default`.
  - `EXPORTSTATE` `focus_state` gains `"page_cursor": <css_name of the focused tab's ViewTab.cursor, or null>`.

- [ ] **Step 1: Write the failing protocol tests**

In `page_cursor.rs`'s own `#[cfg(test)] mod tests`:
```rust
#[test]
fn all_lists_every_variant_in_declaration_order() {
    assert_eq!(PageCursor::ALL.len(), PAGE_CURSOR_VARIANTS); // 35
    for (i, c) in PageCursor::ALL.iter().enumerate() {
        assert_eq!(*c as usize, i);
        assert_eq!(page_cursor_slot(*c), i); // exhaustive match, no wildcard
    }
}
#[test]
fn css_names_are_the_keywords() {
    assert_eq!(PageCursor::None.css_name(), "none");
    assert_eq!(PageCursor::ContextMenu.css_name(), "context-menu");
    assert_eq!(PageCursor::NwseResize.css_name(), "nwse-resize");
    assert_eq!(PageCursor::ZoomOut.css_name(), "zoom-out");
    let names: std::collections::HashSet<_> = PageCursor::ALL.iter().map(|c| c.css_name()).collect();
    assert_eq!(names.len(), 35);
}
```
In `messages/tests.rs::cookie_message_tests` (its private `round_trip` helper lives there, :772-778):
```rust
#[test]
fn every_cursor_round_trips() { for cursor in PageCursor::ALL { /* round_trip(ViewToHost::Cursor { cursor }) == itself */ } }
```
In `messages/tests.rs::wire_shape_tests`: `VIEW_TO_HOST_VARIANTS` 17 → 18 with a `view_slot` arm and a `view_samples` entry; `INPUT_EVENT_VARIANTS` 7 → 8 with an `input_slot` arm and an `input_samples` entry appended at the end (so `host_samples`' `remove(1)` is undisturbed); the fingerprint bytes gain `frames(&PageCursor::ALL.map(|cursor| ViewToHost::Cursor { cursor }))` next to the `FailureKind` line (~:1099); `RECORDED_FOR_VERSION` 11 → 12.
A new test in `page_text_tests`' neighbour position (or a `drag_guard_tests` module in `messages/tests.rs`):
```rust
#[test]
fn drag_guard_cancels_drags_and_swallows_button_zero_auxclick() {
    assert!(DRAG_GUARD_SCRIPT.contains("'dragstart'"));
    assert!(DRAG_GUARD_SCRIPT.contains("'auxclick'"));
    assert!(DRAG_GUARD_SCRIPT.contains("e.button === 0"));
    assert!(DRAG_GUARD_SCRIPT.contains("stopImmediatePropagation"));
}
```

- [ ] **Step 2: Run to see them fail**

Run: `cargo test -j 8 -p manifold-view-protocol`
Expected: compile errors (`PageCursor`, `Cursor`, `PointerCancel` undefined).

- [ ] **Step 3: Implement the protocol**

`page_cursor.rs` as in Interfaces; `css_name` is one exhaustive match (the one copy of the 35 names). `DRAG_GUARD_SCRIPT` becomes the dragstart line plus, in the same string, `addEventListener('auxclick', e => { if (e.button === 0) { e.preventDefault(); e.stopImmediatePropagation(); } }, true);`; its doc comment gains one sentence on why (spec "Cancel", g1). `PROTOCOL_VERSION` 12 with the log line "12: `ViewToHost::Cursor` and `InputEvent::PointerCancel` (page cursor)".

- [ ] **Step 4: Run; set the fingerprint**

Run: `cargo test -j 8 -p manifold-view-protocol`
Expected: only the fingerprint assert fails, printing the new value; copy it into `RECORDED_FINGERPRINT`, rerun, all pass.

- [ ] **Step 5: App arm and WebView2 arm, test first**

App test (in `view_message.rs`'s test module):
```rust
#[test]
fn a_cursor_report_is_stored_on_the_tab_and_dropped_without_one() {
    // live tab via ViewTab::fake_fed; feed.send(ViewToHost::Cursor { cursor: PageCursor::Pointer }); app.drain_view_ipc();
    // assert tab's ViewTab.cursor == PageCursor::Pointer
    // a Cursor for a NodeId with no ViewTab: handle_view_message returns without panic, nothing changes
}
```
And in `debug/export/tests.rs`: `export_state_names_the_focused_tabs_cursor_or_null` (focused live tab with `cursor = Pointer` → `"pointer"`; no focused tab → `null`).
Then: `ViewTab.cursor` field (and its line in the three literals); the arm `ViewToHost::Cursor { cursor } => if let Some(tab) = … { tab.tab.cursor = cursor }`. WebView2: `InputEvent::PointerCancel { .. }` sends one `SendMouseInput(COREWEBVIEW2_MOUSE_EVENT_KIND_LEAVE, COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE, 0, POINT { x: 0, y: 0 })`, the spike's arm.

- [ ] **Step 6: Verify**

Run: `cargo test -j 8 -p manifold-view-protocol` and, through `run.ps1 -Kind probe -Name pc-t2`, `cargo test -j 8 -p manifold -- view_message debug::export` and `cargo lint -j 8 -- -D warnings`.
Expected: all pass; lint clean.

- [ ] **Step 7: Commit** `protocol 12: PageCursor, ViewToHost::Cursor, InputEvent::PointerCancel; auxclick guard`

---

### Task 3: WebView2 reports the cursor

**Files:**
- Create: `crates/manifold-view-webview2/src/cursor.rs`
- Modify: `crates/manifold-view-webview2/src/main.rs` (mod list :13-23; register after :245 beside `audio::register`; drain after :500-504 beside `pending_audio_playing`)

**Interfaces:**
- Consumes: `PageCursor` (Task 2).
- Produces: `pub(crate) fn register(comp: &ICoreWebView2CompositionController) -> windows::core::Result<Rc<RefCell<Option<PageCursor>>>>`, the same shape as `audio::register` (`audio.rs:20-44`: it returns its slot): a `CursorChangedEventHandler` reads `Cursor()` and `SystemCursorId()` (null handle via `is_invalid()`) and writes the slot; `main.rs` keeps the returned slot beside `pending_audio_playing` and drains it with `take()`. `pub(crate) fn page_cursor(id: u32, has_handle: bool) -> PageCursor`.

- [ ] **Step 1: Failing test** in `cursor.rs`:
```rust
#[test]
fn system_ids_map_to_their_kinds() {
    use PageCursor as C;
    let idc = |r: PCWSTR| r.0 as usize as u32;
    for (id, want) in [(idc(IDC_ARROW), C::Default), (idc(IDC_IBEAM), C::Text), (idc(IDC_WAIT), C::Wait),
        (idc(IDC_CROSS), C::Crosshair), (idc(IDC_HELP), C::Help), (idc(IDC_HAND), C::Pointer),
        (idc(IDC_APPSTARTING), C::Progress), (idc(IDC_SIZEALL), C::Move), (idc(IDC_NO), C::NotAllowed),
        (idc(IDC_SIZEWE), C::EwResize), (idc(IDC_SIZENS), C::NsResize), (idc(IDC_SIZENESW), C::NeswResize),
        (idc(IDC_SIZENWSE), C::NwseResize)] {
        assert_eq!(page_cursor(id, true), want);
    }
}
#[test]
fn id_zero_is_none_without_a_handle_and_default_with_one() {
    assert_eq!(page_cursor(0, false), PageCursor::None);
    assert_eq!(page_cursor(0, true), PageCursor::Default);
    assert_eq!(page_cursor(32_999, true), PageCursor::Default);
}
```
- [ ] **Step 2:** `cargo test -j 8 -p manifold-view-webview2 cursor` → FAIL (undefined).
- [ ] **Step 3:** Implement `page_cursor` (one table of 13 `(IDC_*, PageCursor)` pairs, `Default` otherwise, `None` for id 0 with a null handle), `register`, the slot, and the drain that sends `ViewToHost::Cursor` when the slot holds a value.
- [ ] **Step 4:** `cargo test -j 8 -p manifold-view-webview2` and `cargo lint -j 8 -- -D warnings` → pass.
- [ ] **Step 5: Commit** `webview2: report the page cursor (CursorChanged)`

---

### Task 4: CEF: cursor report, cancel arm, input gate

**Files:**
- Create: `crates/manifold-view-cef/src/input_gate.rs`
- Modify: `nav_handler.rs` (`on_cursor_change` after `on_title_change` in `wrap_display_handler!`; slot type `SharedCursor` and `new_shared_cursor()`; `ViewDisplayHandler::new` :25 gains the slot), `client.rs:170` (`ClientBuilder::build` passes it), `main.rs` (caller :172; `Resize` arm :264-271 and `Input` arm :272-277 go through the gate; the loop takes the cursor slot where it takes `nav_state.take_message()`), `render_handler.rs` (`ViewRenderHandler::new` returns a painted-size cell beside `SharedSize`; `on_paint` :68-86 writes it after its guard :77-80), `input.rs` (:74 match gains `PointerCancel { .. } => host.send_capture_lost_event()`)

**Interfaces:**
- Consumes: `PageCursor`, `InputEvent::PointerCancel`.
- Produces:
  - `pub(crate) const CURSOR_TABLE: &[(cef_cursor_type_t, PageCursor)]` (the spec's table, every one of the 50 values listed once) and `pub(crate) fn page_cursor(t: cef_cursor_type_t) -> PageCursor` (search in order, `Default` when absent).
  - `pub(crate) struct InputGate { target: (u32, u32), open: bool, held: VecDeque<InputEvent> }` with
    - `fn resized(&mut self, width: u32, height: u32)` — the `HostToView::Resize` fields as they arrive (u32, messages.rs:274); a zero dimension changes nothing (as `view_rect` ignores it, `render_handler.rs:49`); a size equal to `target` changes nothing; a new size sets `target` and `open = false`;
    - `fn painted(&mut self, size: (u32, u32))` — a paint that arrived since the last call (the loop passes the cell only when `on_paint` wrote it): sets `open` when `size == target` (a paint at another size leaves it as it was);
    - `fn push(&mut self, event: InputEvent)` — queues every input;
    - `fn drain(&mut self) -> Vec<InputEvent>` — when open, takes everything held, in order; else empty. The loop has one send site for input, after each turn.
    - Start: `target` is the initial size (`DEFAULT` 1024×768 until the first `Resize`), `open` false. A same-size `Resize` leaves it open. Because a new size closes it, a stale frame of the old size that CEF delivers after `was_resized()` records the old size and does not open it (spec "CEF input gate"), and a bounce-back (A → B → A) stays closed until a paint at A arrives after it. The argument to `painted` is the paint-size cell's value taken (`Cell<Option<(u32,u32)>>::take`), so one paint is counted once.

- [ ] **Step 1: Failing tests** in `input_gate.rs` and `nav_handler.rs` (or a `cursor_table` test module):
```rust
#[test] fn input_before_the_first_paint_is_held_and_replayed_in_order()
//  gate at start; push(MouseMove a), push(MouseDown b); drain() empty; painted(1024,768); drain() == [a, b]
#[test] fn a_resize_to_a_new_size_holds_until_a_paint_at_that_size()
//  painted(1024,768); resized(800,600); push(x); drain() empty; painted(1024,768) -> drain() empty; painted(800,600) -> drain() == [x]
#[test] fn a_resize_to_the_current_size_holds_nothing()
#[test] fn a_zero_dimension_resize_changes_nothing()
#[test] fn a_stale_old_size_paint_after_a_resize_does_not_open_it()
//  painted(1024,768); resized(800,600); push(x); painted(1024,768) -> drain() empty
#[test] fn a_bounce_back_resize_holds_until_a_paint_at_the_old_size_after_it()
//  painted(A); resized(B); resized(A); push(x); drain() empty; painted(A) -> drain() == [x]
#[test] fn the_cursor_table_covers_every_cef_value_once() {
    assert_eq!(CURSOR_TABLE.len(), cef_cursor_type_t::CT_NUM_VALUES as usize); // 50
    // no duplicate first element (O(n^2) PartialEq scan)
    assert_eq!(page_cursor(CT_HAND), PageCursor::Pointer);
    assert_eq!(page_cursor(CT_CUSTOM), PageCursor::Default);
    assert_eq!(page_cursor(CT_MIDDLE_PANNING_VERTICAL), PageCursor::AllScroll);
    assert_eq!(page_cursor(CT_DND_LINK), PageCursor::Alias);
}
```
- [ ] **Step 2:** `cargo test -j 8 -p manifold-view-cef` → FAIL (also fails to compile on the missing `PointerCancel` arm from Task 2).
- [ ] **Step 3:** Implement the gate, the table and the cancel arm; wire the gate: the `Input` arm calls `gate.push(event)`; the `Resize` arm calls `gate.resized(width, height)`; after each loop turn, `if let Some(size) = painted_cell.take() { gate.painted(size) }`, then send everything `drain()` returns. `on_cursor_change` signature `fn on_cursor_change(&self, _browser: Option<&mut Browser>, _cursor: cef::CursorHandle, type_: CursorType, _custom_cursor_info: Option<&CursorInfo>) -> c_int`, writes the slot, returns 1. The loop sends `ViewToHost::Cursor` when it takes a value.
- [ ] **Step 4:** `cargo clippy -j 8 -p manifold-view-cef --all-targets -- -D warnings` and `cargo test -j 8 -p manifold-view-cef` (through `run.ps1 -Kind probe -Name pc-t4`) → pass.
- [ ] **Step 5: Commit** `cef: report the page cursor, cancel by capture loss, hold input until painted at size`

---

### Task 5: Servo: viewport clamp, cancel arm, cursor poll

**Files:**
- Modify: `crates/manifold-view-servo/src/main.rs` (`translate_input_event` :263 and its one caller, the `HostToView::Input` arm; the viewport for the clamp is the `width`/`height` u32 loop locals the `Resize` arm updates; `webview_point` :389; the shown-view drain after :215; a `last_cursor` loop local near :103-106)

**Interfaces:**
- Consumes: `PageCursor`, `InputEvent::PointerCancel`.
- Produces:
  - `fn translate_input_event(event: InputEvent, viewport: (f32, f32)) -> Vec<ServoInputEvent>`: every point-carrying event's point is clamped to `[0, w-1] × [0, h-1]`; `PointerCancel { buttons }` becomes a move to (0, 0) then one `MouseUp` per set bit of `buttons` (left, right, middle order), nothing for 0.
  - `fn page_cursor(c: servo::Cursor) -> PageCursor` (1:1 by name).
  - `fn cursor_report(last: &mut PageCursor, now: PageCursor) -> Option<ViewToHost>` — `Some(Cursor)` only on a difference; `last` starts `Default`.

- [ ] **Step 1: Failing tests:**
```rust
#[test] fn a_point_outside_the_viewport_is_clamped_to_its_edge_pixel()
//  MouseMove at (-5, 900) with viewport (800, 600) -> one move at (0, 599)
#[test] fn a_cancel_releases_each_held_button_at_the_corner()
//  PointerCancel { buttons: buttons::RIGHT } -> [move (0,0), MouseUp Right at (0,0)]; buttons: 0 -> []
#[test] fn two_equal_polled_kinds_send_one_report()
//  last = Default; cursor_report(&mut last, Pointer) is Some; again Pointer -> None
```
- [ ] **Step 2:** Build in the Servo target. `CARGO_TARGET_DIR=target-servo cargo test -j 8 -p manifold-view-servo` through `run.ps1 -Kind probe -Name pc-t5 -MaxMemGB 16` (cold ≈ 33 min; check `peak_commit_mb` of the last Servo build first) → FAIL.
- [ ] **Step 3:** Implement; the caller sends each event of the `Vec`. The drain reads `webview.cursor()` for the shown view each tick and sends `cursor_report`'s result.
- [ ] **Step 4:** Same command → pass; `CARGO_TARGET_DIR=target-servo cargo clippy -j 8 -p manifold-view-servo --all-targets -- -D warnings` → clean.
- [ ] **Step 5: Commit** `servo: clamp points to the viewport, cancel by a corner release, poll the cursor`

---

### Task 6: WebKitGTK: cursor from the hit test, button-8 cancel

**Files:**
- Modify: `crates/manifold-view-webkitgtk/src/input.rs` (`send_input` :31-37, match :69-125, `send_button_or_motion_event` :231-276), `main.rs` (slot after :283-289; drain at :595-597)

**Interfaces:**
- Consumes: `PageCursor`, `InputEvent::PointerCancel`, `DRAG_GUARD_SCRIPT` (already installed in every frame, now with the auxclick listener).
- Produces:
  - `pub(crate) fn cancel_release(buttons: u8) -> Option<(u32, f64, f64)>`: `Some((8, 0.0, 0.0))` when `buttons != 0`, else `None`. The arm sends that as a `ButtonRelease` with an empty modifier state through `send_button_or_motion_event`.
  - `pub(crate) fn page_cursor(is_link: bool, is_editable: bool) -> PageCursor`: link → `Pointer`, editable → `Text`, else `Default`; wired from `connect_mouse_target_changed(|_, hit, _| …)` with `hit.context_is_link()` and `hit.context_is_editable()`.

- [ ] **Step 1: Failing tests:**
```rust
#[test] fn a_cancel_with_buttons_held_is_one_button_8_release_at_the_corner() {
    assert_eq!(cancel_release(buttons::RIGHT), Some((8, 0.0, 0.0)));
    assert_eq!(cancel_release(buttons::LEFT | buttons::RIGHT), Some((8, 0.0, 0.0)));
    assert_eq!(cancel_release(0), None);
}
#[test] fn the_hit_test_maps_links_and_editables() { /* (true,false)->Pointer, (false,true)->Text, (false,false)->Default */ }
```
- [ ] **Step 2:** In WSL: `CARGO_TARGET_DIR=target-linux cargo test -j 8 -p manifold-view-webkitgtk` → FAIL.
- [ ] **Step 3:** Implement the two functions, the arm, the signal and the slot drain (send `ViewToHost::Cursor` when the slot holds a value).
- [ ] **Step 4:** Same command, plus `cargo clippy -p manifold-view-webkitgtk --all-targets -- -D warnings` in WSL → pass.
- [ ] **Step 5: Commit** `webkitgtk: cursor from the hit test; cancel by a button-8 release`

---

### Task 7: Button events pass the send queue's cap

**Files:**
- Modify: `crates/manifold/src/process_manager/view_io.rs:136-153` (`SendQueue::push`; bypass after the coalesce attempt, before `len >= cap`, modelled on `push_last` :151); `process_manager/view_io/tests.rs` (near :124)

**Interfaces:**
- Produces: `SendQueue::push` queues `HostToView::Input(InputEvent::MouseDown{..} | MouseUp{..} | PointerCancel{..})` past the cap. (The real `MouseUp` benefits at once; `PointerCancel` from Task 9.)

- [ ] **Step 1: Failing test:**
```rust
#[test] fn button_events_are_queued_past_the_cap()
//  fill with 256 non-mergeable messages; push(MouseUp) and push(PointerCancel) return true; push(Navigate) returns false
```
- [ ] **Step 2:** `cargo test -j 8 -p manifold -- view_io` (via `run.ps1`) → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Same → pass.
- [ ] **Step 5: Commit** `app: button events bypass the send queue's cap`

---

### Task 8: Window bounds in `pointer_in_content`; one `covered` helper

Only changes that are live on their own: everything that nothing reads until the rule exists (`pointer_inside`, `shown()`, `count_for`, the cursor arms) lands in Task 9, so no commit carries dead code or a parameter added only to be removed.

**Files:**
- Create: `crates/manifold/src/event_loop/pointer/tests.rs` (first step: move `pointer.rs`'s current test block there, verbatim)
- Modify: `crates/manifold/src/event_loop/pointer.rs` (gains `pointer_in_content`, moved from `event_loop.rs:389` with the bounds added); `links/gestures.rs:477` (calls the helper)

**Interfaces:**
- Produces:
  - `pub(super) fn pointer_in_content(&self, x: f64, y: f64) -> bool` (`impl App` in `pointer.rs`; the arms in the parent `event_loop.rs` call it) — today's chrome and divider test plus `0 <= x < width && y < height`, the physical size `viewport.rs` reads (1024×768 with no window). Its three callers (move, press, wheel) keep their conditions until Task 9.
  - `pub(crate) fn covered(ctx: &egui::Context, p: egui::Pos2) -> bool` — `ctx.layer_id_at(p).is_some_and(|l| l.order != egui::Order::Background)`; a free fn in `links/gestures.rs`'s parent or another module both `links` and `event_loop` already import from without a cycle (implementer's pick; name it in the commit).

- [ ] **Step 1:** Move the existing tests to `pointer/tests.rs`; `cargo test -p manifold -- event_loop::pointer` → the same 5 pass.
- [ ] **Step 2: Failing tests** (in `pointer/tests.rs`):
```rust
#[test] fn content_ends_at_the_window_edges()
//  App::default(): pointer_in_content(1023.0, 700.0) true; (1024.0, 700.0), (-1.0, 700.0), (500.0, 768.0) false
#[test] fn a_background_panel_inside_content_is_not_covered_but_a_foreground_area_is()
//  one frame with an egui::Area (Order::Foreground) over content: covered at its centre, not on bare content
```
- [ ] **Step 3:** `cargo test -p manifold -- event_loop::pointer` → FAIL.
- [ ] **Step 4:** Implement.
- [ ] **Step 5:** Same → pass; `cargo test -p manifold -- links::gestures` → pass; `cargo lint -j 8 -- -D warnings` clean.
- [ ] **Step 6: Commit** `app: window bounds in pointer_in_content; one covered helper`

---

### Task 9: The rule and the press gesture

The heart of the spec: "The press gesture", "The rule", "Its users". Read those three sections of the spec in full before starting.

**Files:**
- Modify: `crates/manifold/src/event_loop/pointer.rs` (rewrite `Press`; delete the free fns `pressed`, `released`, `held_on`, whose logic folds into `on_mouse_input` and `on_cursor_moved` (a page gesture's move carries `press.held`; no other move carries buttons); move `on_mouse_input` :452-511 and `on_wheel` :513-530 here from `event_loop.rs`), `pointer/tests.rs` (the five tests of the deleted fns go; the gesture tests below cover their cases); `event_loop.rs` (the pointer arms pass only what the methods need; `consumed_by_egui` still gates `side_button_nav`, which `on_mouse_input` now reads with `showing_tab_view()` itself, and `on_key` :318 unchanged); `event_loop/frame.rs` (`settle_press` after `run_ui` :64 and before `sync_tab_visibility` :66; `on_window_focus` :234 `press = None` → `cancel_press()`; the test literal ~:455); `tabs.rs:810-815` (`respawn_tab`: `press = None` when `press.page == Some(id)`); `click_count.rs` (`count_for`; delete `current()`, rewriting its two test asserts at :63 and :92 to `count_for`); `process_manager.rs` (`pub(crate) fn shown(&self) -> bool` for the private `shown` field :244; counts toward the 1,200 budget, see Task 10); `event_loop.rs` (`PageInput.pointer_inside: bool`; the `CursorMoved` arm :284-302 becomes `self.on_cursor_moved(position.x, position.y)`; new `CursorLeft` and `CursorEntered` arms)

**Interfaces:**
- Consumes: `covered`, `pointer_in_content` (Task 8); the cap bypass (Task 7); `InputEvent::PointerCancel`.
- Produces (all `impl App` in `pointer.rs` unless noted):
  - `pub(crate) struct Press { pub(crate) page: Option<NodeId>, pub(crate) held: u8 }` — `held` never empty; `press` is `None` when it empties.
  - `pub(crate) fn focused_view_tab(&self) -> Option<NodeId>` — `showing_tab_view()` (`viewport.rs:32`), `self.transition.is_none()`, focused node is a tab whose `ViewTab::shown()` is true.
  - `pub(crate) fn point_owner(&self) -> Option<NodeId>` — `None` while `press` has `page: None`; else `focused_view_tab()` if `pointer_inside && pointer_in_content(cursor_pos) && !covered(&self.egui_ctx, cursor_pos / ppp)`.
  - `pub(crate) fn settle_press(&mut self)` — if `press.page` is `Some(p)` and `Some(p) != focused_view_tab()`, `cancel_press()`.
  - `pub(crate) fn cancel_press(&mut self)` — for a page gesture whose node still has a live `ViewTab`: send `PointerCancel { buttons: held }` and set that tab's `hover = None` (Task 10 adds `hover`; in this task, only the send); then `press = None`. For an app gesture: `press = None`, nothing sent.
  - `ViewTab::shown(&self) -> bool`; `ClickCounter::count_for(&self, button: MouseButton) -> u8` = the count when `button` is the last counted button, else 1 (1 after `reset`).
  - `pub(crate) fn on_cursor_left(&mut self)` clears `pointer_inside`; `pub(crate) fn on_cursor_entered(&mut self)` sets it.
  - `pub(crate) fn on_cursor_moved(&mut self, x: f64, y: f64)`: sets `cursor_pos` and `pointer_inside`, `settle_press`, then the move goes to `press.page` during a page gesture, else to `point_owner()`; a page gesture's move carries `press.held`, any other move 0.
  - `pub(super) fn on_mouse_input(&mut self, state, button, consumed_by_egui)`: `side_button_nav` first (as today, still gated by `consumed_by_egui` and Tab view), then the `translate_mouse_button` return, then `settle_press`; press: a button already in `held` → `cancel_press` first; then `point_owner()` decides: a node → `MouseDown` (count: `click_counter.press(..)` when it starts the gesture, else `count_for`), start or join the page gesture; none → start an app gesture (`click_counter.reset()`) or join an app gesture's `held`; during a page gesture an egui press joins nothing. Release: a bit in a page gesture's `held` → `MouseUp` (count `count_for`) to `page` at the current point, wherever it is; else drop it, leaving an app gesture's `held` if there. The right/middle bypass and its comment are deleted.
  - `pub(super) fn on_wheel(&mut self, delta)`: `settle_press`, then send to `point_owner()`; no move follows.
  - `view_modes.rs`'s `finish_swap`, `restart_with`, the spawn-failure fallback and `wake_tab` all reach `respawn_tab`, so its one reset covers them.

- [ ] **Step 1: Failing tests** — one `#[test]` per bullet of the spec's "Checks" → "The rule holds/fails", "The press gesture", "First move", "Return at the same point", "Wheel", "Press routing", and Review Focus 5. Names (each asserts exactly the bullet's outcome, with `peer.sent()` batched per test):
  - `the_rule_holds_over_content`, `the_rule_fails_over_a_foreground_area`, `_during_a_transition`, `_after_cursor_left`, `_after_a_captured_release_outside`, `_past_the_right_edge_without_cursor_left`, `_after_entered_without_a_move_then_holds_after_the_next_move`, `_on_a_json_view_where_a_press_starts_an_app_gesture`, `_after_a_press_on_padding_moved_onto_and_off_the_area`
  - `a_page_drag_keeps_its_moves_over_a_popup_the_chrome_and_outside`
  - `focus_loss_cancels_once_and_the_late_release_reaches_no_tab`, `a_focus_round_trip_with_no_frame_still_cancels`
  - `a_tab_switch_then_a_right_press_before_the_frame_sends_one_cancel_and_no_press`
  - `the_frame_after_a_focus_change_cancels_and_the_release_reaches_neither_tab`, `a_move_or_press_before_that_frame_cancels_at_the_event`
  - `leaving_tab_view_or_opening_an_image_mid_drag_cancels_before_the_hide`
  - `restart_swap_and_spawn_fallback_mid_drag_end_the_gesture_without_a_cancel`
  - `a_focus_change_and_the_release_in_one_batch_cancel_once`
  - `a_chord_on_content_gets_all_four_events_and_ends_at_the_last_release`
  - `a_right_press_over_a_popup_or_the_strip_during_a_left_drag_reaches_no_tab`
  - `a_chord_begun_on_a_popup_reaches_no_tab`, `left_on_a_popup_then_right_on_content_reaches_no_tab`
  - `a_second_press_of_a_lost_button_cancels_then_presses` (page and app gesture)
  - `a_navigation_mid_drag_sends_no_cancel_and_the_release_arrives`
  - `a_double_click_drag_keeps_count_two_on_its_release_and_a_chord_button_counts_one` (+ the right-release-first and popup-press variants)
  - `back_with_history_keeps_the_gesture_back_to_the_trail_parent_cancels_it`
  - `page_chrome_page_clicks_at_one_point_count_one`
  - `after_a_cancel_a_move_reaches_the_tab_and_the_left_release_does_not`
  - `a_release_outside_after_cursor_left_reaches_the_owner_at_the_last_point`
  - `closing_the_tab_mid_drag_ends_the_gesture_without_a_send` (Review Focus 5)
  - `one_cursor_moved_from_chrome_into_content_sends_one_move`
  - `a_return_at_the_same_point_lets_a_press_and_wheel_through`
  - `a_wheel_over_content_sends_one_scroll_and_no_move_over_a_popup_none_even_mid_drag`
  - `a_right_press_on_content_reaches_the_page_and_on_a_popup_does_not`, `a_right_press_just_after_a_popup_closes_reaches_the_page` (spec "Its users": pins the deleted bypass)
  - `cursor_left_clears_inside_and_entered_sets_it`, `count_for_is_the_count_for_the_last_button_and_one_for_another`

  Each test that needs a frame calls, in the frame's order, `app.settle_press()`, `app.sync_tab_visibility(false, Instant::now())`, on the output of `app.egui_ctx.run_ui(..)`. If `pointer/tests.rs` passes ~1,000 lines, split it by area into `pointer/tests/{rule,gesture}.rs` (mechanical).
- [ ] **Step 2:** `cargo test -p manifold -- event_loop::pointer` (via `run.ps1 -Kind probe -Name pc-t9`) → FAIL.
- [ ] **Step 3:** Implement as in Interfaces.
- [ ] **Step 4:** `cargo test -p manifold -- event_loop tabs click_count` and `cargo lint -j 8 -- -D warnings` → pass. Then the whole app suite once: `cargo unit -j 8` via `run.ps1 -Kind probe -Name pc-t9-unit`.
- [ ] **Step 5: Commit** `app: one point rule and a press gesture route page input; PointerCancel ends it`

---

### Task 10: `sync_page_pointer`: re-entry move, cursor write, clearers

**Files:**
- Modify: `crates/manifold/src/process_manager.rs` (`ViewTab.hover: Option<(f64, f64)>`, `None` in the three literals; `set_visible(false)` sets `hover = None` :310) — keep the file ≤ 1,200 (Task gate below)
- Modify: `event_loop/pointer.rs` (`sync_page_pointer`, `page_cursor_icon`), `event_loop/frame.rs` (call after `sync_tab_visibility` :66, before `handle_platform_output` :70; `let mut output`), `event_loop/view_message.rs` (clearer in the `NavigationStateChanged` arm :41-92: compare the fragment-free url via `UrlParts` before `node.url` is assigned), `pointer.rs`'s `on_cursor_moved` and `cancel_press` (store and clear `hover`)

**Interfaces:**
- Consumes: everything from Task 9; `ViewTab.cursor` (Task 2).
- Produces:
  - `pub(crate) fn sync_page_pointer(&mut self, out: &mut egui::PlatformOutput)`: if `press` is `None`, `point_owner()` is `Some(id)` and that tab's `hover != Some(cursor_pos)`, send one `MouseMove` at `cursor_pos` (buttons 0) and set `hover = Some(cursor_pos)`; then if `point_owner()` is `Some(id)`, `out.cursor_icon = page_cursor_icon(tab.cursor)`; else write nothing (so during a page drag over the chrome or a popup egui's cursor stays).
  - `fn page_cursor_icon(c: PageCursor) -> egui::CursorIcon` — one exhaustive match: `Pointer→PointingHand`, `EwResize→ResizeHorizontal`, `NsResize→ResizeVertical`, `NeswResize→ResizeNeSw`, `NwseResize→ResizeNwSe`, `EResize→ResizeEast` (and the seven siblings), `ColResize→ResizeColumn`, `RowResize→ResizeRow`, every other by the same name.
  - Clearers: `set_visible(false)`; `cancel_press`; a navigation report whose loading is false where the tab was loading, or whose fragment-free url changed.
  - **Size gate for `process_manager.rs`:** after the change, `cargo test -p gate limits`; if it reports over 1,200, first move the `#[cfg(test)]` `ViewTab` fakes block (:355-430) into `process_manager/fakes.rs` as its own commit, then apply this task's change.

- [ ] **Step 1: Failing tests** (pointer/tests, view_message tests) — one per spec "Checks" → "`sync_page_pointer`" bullet, plus:
  - `the_icon_map_is_one_to_one` (35 distinct icons over `PageCursor::ALL`)
  - `sync_page_pointer_sets_the_icon_when_the_rule_holds_and_leaves_it_otherwise`
  - `one_reentry_move_after_a_focus_change_and_none_next_frame`
  - `a_load_end_or_a_new_path_sends_one_and_a_fragment_change_none`, `a_new_path_report_after_a_reentry_move_sends_another`
  - `a_to_b_to_a_within_a_frame_sends_a_nothing`
  - `a_popup_closed_unmoved_sends_none_closed_after_a_move_sends_one`
  - `a_new_tab_gets_one_once_shown_while_still_loading`
  - `a_framed_hidden_tab_switched_to_gets_one_after_its_set_visible`
  - `no_reentry_move_during_a_page_gesture`
  - `a_spawn_result_replacing_the_focused_payload_gets_one_once_shown`
  - `during_a_page_drag_over_a_popup_the_icon_stays_eguis`, `with_none_stored_a_drag_over_the_chrome_leaves_the_icon`
  - `focus_loss_then_the_next_frame_with_the_rule_holding_sends_one_reentry_move`
- [ ] **Step 2:** `cargo test -p manifold -- event_loop` via `run.ps1` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Same → pass; `cargo test -p gate limits` → pass; `cargo lint -j 8 -- -D warnings`; `cargo unit -j 8` via `run.ps1 -Kind probe -Name pc-t10-unit` → pass.
- [ ] **Step 5: Commit** `app: show the page's cursor; re-entry move after focus, navigation and hide`

---

### Task 11: Gate `cursor` stage, docs, first engine runs

**Files:**
- Create: `crates/gate/src/cursor.rs` (`#[cfg(windows)]`: the stage, `EXPECT`); `crates/gate/src/state/tests.rs` (first step: move `state.rs`'s 246-line test block there verbatim)
- Modify: `crates/gate/src/probes.rs` (`fn cursor_page() -> String`, built from `PageCursor::ALL` plus the extra cells, and `const CURSOR_NEXT_PAGE: &str`, beside the wheel's `PAGE`, since `probes.rs` is not `cfg(windows)` and `Site` serves them; `Site` arms `/cursor`, `/cursor-next`, `/m` before the default arm :239; `/m` mirrors `/w`: `note(format!("{} {}", param("t"), param("c")))`, 204); `state.rs` (`pub fn page_cursor(&self) -> Option<&str>` beside `focused_url` :340); `main.rs` (`#[cfg(windows)] mod cursor;` in the sorted list; `Stage::work("cursor", crate::cursor::cursor)` after `wheel` :164); `all.rs` (four rows, each after its `wheel` row and the same shape, `all.rs:229-232`: `Step { stage: "cursor", env: &[("VIEWS", <engine>)], engine: <None for webview2, else Some(engine)>, ..step("cursor[-<engine>]", Mode::Ui) }`; `ui_mode_keeps_the_store_free_steps_in_order` :461-482); `README.md:180,182,188`; `PARKED.md:73,208,210`; the spec (status, stale facts)

**Interfaces:**
- Consumes: `EXPORTSTATE` `page_cursor` (Task 2), `PageCursor::css_name`, verbs `MOUSEMOVE`, `MOUSEDOWN`, `MOUSEUP`, `CLICK`, `WHEEL`, `NEWTAB`, `PREVTAB`, `NEXTTAB`, `WAITIDLE`, `EXPORTSTATE`.
- Produces:
  - Fixture cells: one per keyword (id = its `css_name`), a `url()` cell with `crosshair` fallback (`url-crosshair`), `link` (`<a href>`), `input`, `scroll` (plain area with a link < 83 px below, one wheel notch), `nav` (link to `/cursor-next`, whose `cursor: wait` area sits at the same point), `drag` (a link to `#hit` beside text; a `grab` area that is `grabbing` while `:active`), `switch` (`default` → `wait` on `visibilitychange` to hidden). Each cell's `mousemove`, `mousedown`, `mouseup` beacon `/m?c=<cell>&t=<type>`.
  - `const EXPECT: &[(&str, [Option<&'static [PageCursor]>; 4])]`, `None` meaning not asserted with the reason as a `//` comment on the row (engines `webview2`, `cef`, `servo`, `webkit`), rows from the spec's host sections: WebView2's 13 named, its folds, its unnamed → `Default`, `none`/`context-menu` → `None`, `url-crosshair` → `[Crosshair, Default]`; CEF 1:1 except `all-scroll` → `Move` and `url-crosshair` → `Default`; Servo 1:1 (rows inferred until its first run); WebKitGTK `link` → `Pointer`, `input` → `Text`, `default` → `Default`, all others `None` (hit test sees no CSS cursor); `grab`/`grabbing` on WebView2 → `None` (unnamed kind, h1).
  - The stage `pub(crate) fn cursor(ctx: &mut Ctx) -> io::Result<()>` (the `Stage::work` body type, `main.rs`), taking `exe` and `work` from `ctx` as `probes::wheel` does (:440-441), via `for_each_view("cursor", …)` with the `wheel` stage's preamble (`settle`, wait for `/cursor`, `export_until(tabview)`, `WAITIDLE`); the separator rule (visit `link`, or `input` when the cell expects `Pointer`, and wait for its kind before each cell); polls re-send the move except in the scroll, nav and switch cells; the drag cell's three parts and the switch cell as the spec's "Gate `cursor`" says; a second tab via `NEWTAB` and back via `PREVTAB`, polling `focused_url` so a frame runs while it is focused.

- [ ] **Step 1:** Move `state.rs`'s tests to `state/tests.rs`; `cargo test -j 8 -p gate` → same count passes.
- [ ] **Step 2: Failing tests:** `page_cursor_reads_the_export` in `state/tests.rs` (fixture JSON with `"page_cursor": "pointer"` and with `null`); `the_cursor_page_has_a_cell_per_keyword` in `probes.rs`'s tests (every `css_name` appears as an id, plus the eight extra cells); the updated `ui_mode_keeps_the_store_free_steps_in_order` (… `wheel`, `cursor`, `wheel-cef`, `cursor-cef`, `wheel-servo`, `cursor-servo`, `wheel-webkit`, `cursor-webkit` …) and `the_readme_names_every_step`. Run `cargo test -j 8 -p gate` → FAIL.
- [ ] **Step 3:** Implement the stage, the arms, the rows, README's three places.
- [ ] **Step 4:** `cargo test -j 8 -p gate` and `cargo lint -j 8 -- -D warnings` → pass.
- [ ] **Step 5: Docs, same commit as the stage:** `PARKED.md` — replace "A page never changes the pointer" (:208) with "Image cursors" (trigger: a site whose image cursor matters) and "WebView2 unnamed cursor kinds" (trigger: one looking wrong on a site in use; keeps the 2026-11-11 probe evidence and `git show b0a37d81:docs/superpowers/specs/2026-11-11-page-cursor-design.md` for the script design; notes `context-menu` hides the pointer); "Input fidelity gaps" (:210) drops its first gap and gains the no-leave case and the lost-release limit with its trigger; FORGET-ID-GROUPS (:73) excuse wording; a new "Servo reload hand" entry (trigger: Servo's hand seen after a reload). The spec: fix the stale facts (below).
- [ ] **Step 6: Commit** `gate: cursor stage on four engines; README, PARKED`
- [ ] **Step 7: First runs, one engine at a time,** each `cargo build -j 8 -p manifold -p manifold-view-webview2 -p manifold-view-pdfium -p gate` (plus the engine's host) then the stage directly, `VIEWS=<engine> target/debug/gate.exe cursor` (as README runs `gate key` per engine), through `run.ps1 -Kind gate -Name pc-cursor-<engine> -Detach` with a watcher. Order: `webview2`, `cef`, `webkit` (`SITE_HOST` per README), `servo`. For each failing row: fix the code if the app is wrong; if the engine differs from the table, fix the row with the run id; if a cell the spec marks "not asserted until first run" fails on an engine, set that row's entry to `None` with the reason as a comment and add a `PARKED.md` entry (the scroll cell's "a move after a wheel scroll"), and report it. Commit each fix with its run id.
- [ ] **Step 8: Pre-merge gate,** `full` tier (engine and session code changed), through `run.ps1 -Kind gate -Name pc-full -Detach` per repo CLAUDE.md "Gate"; set the row's headline; report CPU load and Defender state.
- [ ] **Step 9:** Spec and plan `status: done` once Step 8 passes (any leftover goes to `PARKED.md` first); commit.

**Stale spec facts to fix in Step 5** (found by grounding 2026-11-12):
- "Protocol" paragraph: `messages.rs` was 1,153 lines with every test module counted; Task 1 moved them to `messages/tests.rs`, so the reason given for a separate `page_cursor.rs` is now one home per type, not size.
- `event_loop.rs:332` (minimized arm, twice) → `:321`; "`event_loop.rs` (598 lines)" → 582.
- `process_manager/webkit.rs:174` → `:176`.
- "A new payload ends it": the callers of `respawn_tab` include `wake_tab` (`node_ops.rs:131`).
- Searched, `pointer_inside` bullet: add that the bounds moved to `pointer_in_content` in round 21 (the App section is current).
- Host tests "WebKitGTK" and "Servo": name the pure helpers (`cancel_release`, `translate_input_event`, `cursor_report`) the tests call.

---

## End-state fit

| Change | Target location | Replaces | Deletes |
|---|---|---|---|
| `PageCursor`, `css_name` | `manifold-view-protocol/src/page_cursor.rs` | — | — |
| `Cursor`, `PointerCancel`, auxclick guard | `messages.rs` | — | — |
| Protocol tests | `messages/tests.rs` | seven inline test modules | ~455 counted prod lines |
| WebView2 cursor | `manifold-view-webview2/src/cursor.rs` | — | — |
| CEF cursor and gate | `nav_handler.rs`, `input_gate.rs` | CEF dropping input before its first sized paint | — |
| Servo clamp, cancel, poll | `manifold-view-servo/src/main.rs` (`translate_input_event`) | `Option` return; unclamped points | — |
| WebKitGTK cursor, cancel | `manifold-view-webkitgtk/src/{main,input}.rs` | — | — |
| Pointer state and rules | `manifold/src/event_loop/pointer.rs` (+ `pointer/tests.rs`) | three routing conditions (move, press, wheel), `pressed`'s "another page" case | the right/middle bypass and its comment; the free fns `pressed`, `released`, `held_on` and their five tests; `ClickCounter::current`; `on_mouse_input`, `on_wheel`, `pointer_in_content` bodies in `event_loop.rs` |
| Frame hooks | `event_loop/frame.rs` | `press = None` on focus loss | — |
| `covered` | one helper | the closure in `links/gestures.rs` | the closure |
| `ViewTab.hover`, `.cursor`, `shown()` | `process_manager.rs` | — | — |
| `Press { page: Option<NodeId>, held }`, `PageInput.pointer_inside`, `focused_view_tab`, `point_owner`, `settle_press`, `cancel_press`, `on_cursor_{moved,left,entered}`, `sync_page_pointer` | `event_loop/pointer.rs` | t1's `Press { page: NodeId }` | — |
| `press` reset | `tabs.rs` `respawn_tab` | — | — |
| `page_cursor` key | `debug/export.rs` `focus_state`; gate `State::page_cursor()` | — | — |
| `ClickCounter::count_for` | `click_count.rs` | `current()` | `current()` |
| Changelog (spec End-state) | the next version bump's entry, not this plan (VERSIONING.md: written at the bump) | — | — |
| Send cap bypass | `process_manager/view_io.rs` | a button event dropped at the cap | — |
| Gate stage | `gate/src/cursor.rs`; fixture pages and `Site` arms in `probes.rs`; `state/tests.rs` | — | — |
| Docs | `PARKED.md`, `README.md`, the spec | "A page never changes the pointer"; the first input-fidelity gap; FORGET-ID-GROUPS excuse wording (now "the frame after a node goes cancels a gesture on it") | those two texts; adds "Image cursors", "WebView2 unnamed cursor kinds", "Servo reload hand", and to Input fidelity gaps the no-leave case and the lost-release limit with its trigger |

No stopgap is created; nothing is parked by the plan beyond the spec's own entries (image cursors, WebView2 unnamed kinds, Servo reload hand, lost-release limit), all added in Task 11.

## Line budgets

`limits.rs` (run by `cargo unit` and `cargo test -p gate limits`) checks each: `messages.rs` ~710 prod after Task 1; `process_manager.rs` ≤ 1,192 (fallback split in Task 10); `pointer.rs` ~330 prod, tests external; `event_loop.rs` ~500; `frame.rs` ~363 prod, test block ~102; `view_message.rs` test block ~111 → ~190; `gate/src/state.rs` ~380 after its tests move; `cursor.rs` ~400; `probes.rs` 735 → ~840 prod.

## Verification cadence

- Per step: the narrow `cargo test` named in the step (seconds to a few minutes; via `run.ps1` when over a minute).
- Per task: `cargo lint -j 8 -- -D warnings` (pre-commit hook), plus the host crate's own test command for host tasks.
- After Tasks 9 and 10: `cargo unit -j 8` once each.
- Task 11: four engine gate runs, then one `full` gate run. Servo's cold build (~33 min) is the longest single step; its test build in Task 5 warms `target-servo` for Task 11.
