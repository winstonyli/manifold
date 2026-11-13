---
status: active
---

# Pointer Re-entry Move Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** WebView2 and Servo stop losing the re-entry move after a clearer. The app sends the first idle move after
a clearer as `InputEvent::ReenterMove`, and those two hosts send a leave before the move.

**Architecture:** The change has four parts:
- one new protocol variant (version 12 -> 13);
- one hook point in the app, `ViewTab::send_move` in `process_manager/reenter.rs`, driven by the existing
  `Reenter::Armed` state, which replaces `moved_to`;
- one arm per host;
- a send path that reports whether a message was queued, so the app records `hover` only for a move that left.

**Tech Stack:** Rust workspace; WebView2 (`webview2-com`), Servo 0.8.0, CEF (`cef` 152), WebKitGTK (WSL).

**Spec:** `docs/superpowers/specs/2026-11-12-pointer-leave-design.md` (decisions o1 and q1, 2026-11-12).

## Global Constraints

- `InputEvent::ReenterMove { x: f64, y: f64, modifiers: u8 }` is appended after `PointerCancel` (variant order is the
  wire format).
- `PROTOCOL_VERSION` goes 12 -> 13, history line: "13: `InputEvent::ReenterMove`, the first idle move after a clearer."
- `crates/manifold/src/process_manager.rs` is at 1199 of its 1,200-line limit (`crates/gate/src/limits.rs`). Add no
  line there: rewrite doc comments in place. Check with `wc -l` after Tasks 1 and 3.
- Before each commit, run `cargo fmt --all`, then `cargo lint -j 8 -- -D warnings`.
  - `lint` leaves out the Servo, CEF and WebKitGTK hosts, so each task names their own checks.
  - Never `--no-verify`.
  - Stage by path.
- Commit trailer: the one the session's attribution reminder gives.
- No test touches the real profile (CLAUDE.md "Tests and the user's profile").
- Any build, test or gate run over about a minute goes through `~/.claude/runs/run.ps1`:
  - from bash, with `export MSYS_NO_PATHCONV=1`;
  - with `-Detach` and a watcher (RUNS.md);
  - with the headline set from the log.
  - Warm incremental `cargo unit`, `cargo lint` and single-crate tests take well under a minute, so they run bare.
    A cold build, or one that runs past a minute, goes through the wrapper (`-Kind probe`).
- Python only as `python -P f.py < /dev/null`, never reading stdin.
- No migration code.

## Review Focus

1. **A clearer during a press**, for example a url change mid-drag. Moves during the drag stay `MouseMove` with
   buttons, and the first idle move after the release is the `ReenterMove`, even when the release lands where the
   drag stopped (spec decision q1). Pinned in Task 3 (`a_clearer_during_a_press_waits_for_the_first_idle_move`,
   `a_release_where_the_drag_stopped_still_reenters`).
2. **A refused re-entry**, with the queue full or the writer closed. `hover` stays `None` and `Armed` stays, so the
   next sync resends it. Pinned in Task 3 (`a_refused_reentry_stays_armed`) and Task 1.
3. **A cancel on WebView2.** The page gets two leaves (the cancel's, then the re-entry's) and then the enter. The
   `drag` gate cell must still pass. Pinned in Task 4's gate run.
4. **The pointer over a popup when the clearer runs.** Nothing is sent until the pointer reaches the page, and then
   the move is `re`. Pinned in Task 3 (`a_reentry_waits_while_the_pointer_is_over_a_popup`).
5. **The second pass after a load end on WebView2.** If the first pass lands before the document takes input, the
   plain second pass may be dropped. Settled by Task 4 step 3 (the spec's "implementation step 1"), with the
   Hazards fallback.

## End-state fit

Per the spec's End-state fit table.

- **Replaces:** the two move sends and their `moved_to` calls in `event_loop/pointer.rs`, with `send_move`.
- **Deletes:**
  - `ViewTab::moved_to`;
  - the PARKED entry "WebView2 and Servo drop a move at the point the page last saw";
  - the `cursor.rs` comment's account of dropped moves.
- **Adds:** no field and no state.

## Task 0: Mark the work started

- [ ] Set the spec's and this plan's front matter to `status: active` (VERSIONING.md "Specs and plans"). Commit
  both files alone: `docs: pointer re-entry spec and plan active`.

## Task 1: The send path reports whether it queued

**Files:**
- Modify: `crates/manifold/src/process_manager/view_io.rs` (`Writer::send`, `:236-248`)
- Modify: `crates/manifold/src/process_manager.rs:307-313` (`ViewTab::send` at `:311` and its 3-line doc at `:308-310`;
  same line count)
- Test: `crates/manifold/src/process_manager/view_io/tests.rs`

**Interfaces:**
- Produces: `Writer::send(&self, msg: &HostToView) -> bool` and `ViewTab::send(&self, msg: &HostToView) -> bool`.
  - True when `msg` was queued or merged.
  - False when it was refused (queue full), or the writer is finished or closed.
  - Existing callers ignore the result, so no `#[must_use]`.

- [ ] **Step 1: Write the failing test** in `view_io/tests.rs`:

```rust
#[test]
fn send_reports_whether_the_message_was_queued() {
    let (writer, permits, _bytes) = gated(false);
    assert!(writer.send(&url(0)), "queued");
    // One message can be in the blocked write, so CAP + 2 more always overflows the queue.
    let mut last = true;
    for n in 1..=SEND_QUEUE_CAP + 2 {
        last = writer.send(&url(n));
    }
    assert!(!last, "a full queue refuses");
    drop(permits);
    writer.shutdown();
    assert!(!writer.send(&url(0)), "closed");
}
```

  Adjust the `gated` tuple names to what it returns: `(Writer, mpsc::Sender<()>, ..)`. The sender holds the gate.

- [ ] **Step 2: Run** `cargo test -p manifold --lib -- view_io`. Expected: a compile failure, because `send`
  returns `()`.
- [ ] **Step 3: Implement.**
  - `Writer::send` returns `false` on the finished-or-closed early return, and otherwise the result of
    `state.queue.push(..)`. It still sets `refused` and notifies as today.
  - `ViewTab::send` returns `self.writer.send(msg)`.
  - Reword both doc comments in place to say what the result means. `ViewTab::send` keeps 3 doc lines.
- [ ] **Step 4: Run** `cargo test -p manifold --lib -- view_io` and `wc -l crates/manifold/src/process_manager.rs`.
  Expected: PASS, and at most 1199 lines.
- [ ] **Step 5: Commit:** `process_manager: a send reports whether its message was queued`.

## Task 2: The `ReenterMove` variant and its four host arms

The variant and every exhaustive match on `InputEvent` land in one commit, since none compiles without the others.

**Files:**
- Modify: `crates/manifold-view-protocol/src/messages.rs`: the new variant after `PointerCancel` (`:253`), and the
  `PointerCancel` doc (`:249-252`)
- Modify: `crates/manifold-view-protocol/src/lib.rs:46-47`
- Test: `crates/manifold-view-protocol/src/messages/tests.rs`: `RECORDED_FOR_VERSION` `:156`,
  `RECORDED_FINGERPRINT` `:158`, `INPUT_EVENT_VARIANTS` `:161`, `input_slot` `:219`, `input_samples` `:254`
- Modify: `crates/manifold-view-webview2/src/input.rs`: `send_input` `:114`, the `MouseMove` arm `:130`, the
  `PointerCancel` arm `:211`
- Modify: `crates/manifold-view-servo/src/main.rs`: the `use servo::{..}` list `:12-15`, `translate_input_event`
  `:275`, test helper `shape` `:495`
- Modify: `crates/manifold-view-cef/src/input.rs` (`send_input` `:70`)
- Modify: `crates/manifold-view-webkitgtk/src/input.rs` (`send_input` `:33`)
- Test: `crates/manifold/src/process_manager/view_io/tests.rs`

**Interfaces:**
- Produces: `InputEvent::ReenterMove { x: f64, y: f64, modifiers: u8 }`.
- WebView2: `fn send_leave(..)` takes the composition controller `send_input` holds and sends
  `SendMouseInput(COREWEBVIEW2_MOUSE_EVENT_KIND_LEAVE, COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE, 0, POINT { x: 0, y: 0 })`.
  `PointerCancel` and `ReenterMove` both call it.

- [ ] **Step 1: Write the failing tests.**

  In Servo `main.rs`'s test module:

```rust
#[test]
fn a_reentry_leaves_the_viewport_then_moves_to_the_point() {
    let event = HostInputEvent::ReenterMove { x: 10.0, y: 20.0, modifiers: 0 };
    let out: Vec<_> = translate_input_event(event, (800.0, 600.0)).iter().map(shape).collect();
    assert_eq!(out, vec![("leave".to_string(), 0.0, 0.0, None), ("move".to_string(), 10.0, 20.0, None)]);
}
```

  `shape` gains the arm `ServoInputEvent::MouseLeftViewport(_) => ("leave".into(), 0.0, 0.0, None)`.

  In `view_io/tests.rs`, next to `nothing_merges_across_another_message_or_a_modifier_change`. This test is a
  regression pin on existing `coalesce` and `push` behaviour, so it needs no code beyond the variant:

```rust
#[test]
fn a_reentry_move_merges_with_neither_neighbour_and_a_full_queue_drops_it() {
    let reenter = HostToView::Input(InputEvent::ReenterMove { x: 1.0, y: 2.0, modifiers: 0 });
    let mut queue = SendQueue::default();
    for msg in [mouse(1.0, 0), reenter.clone(), mouse(2.0, 0)] {
        assert!(queue.push(msg));
    }
    assert_eq!(drain(&mut queue).len(), 3);
    for n in 0..SEND_QUEUE_CAP {
        assert!(queue.push(url(n)));
    }
    assert!(!queue.push(reenter), "not a button event: dropped like a move");
}
```

- [ ] **Step 2: Run.**
  - `cargo test -p manifold --lib -- view_io`.
  - `CARGO_TARGET_DIR=target-servo cargo test -j 6 -p manifold-view-servo -- a_reentry`. If `target-servo` is cold
    (a cold build takes about 33 minutes), run it through `run.ps1 -Kind probe` instead. `run.ps1` runs its command
    under `cmd`, so there the form is
    `-Command 'set "CARGO_TARGET_DIR=target-servo"& cargo test -j 6 -p manifold-view-servo -- a_reentry'`
    (as in `docs/runs.md:834`).
  - Expected: both fail to compile, because the variant does not exist yet.
- [ ] **Step 3: Add the variant and bump the version.**
  - The variant's doc, verbatim: "A move with no button held to a page that may have lost track of the pointer: its
    tab was hidden, its document changed, or a press was cancelled. It must reach the page and refresh its hover and
    cursor, even at the point the page last saw."
  - In `lib.rs`, set `PROTOCOL_VERSION` to 13 and add the history line from Global Constraints.
  - In `messages/tests.rs`:
    - `INPUT_EVENT_VARIANTS` becomes 9.
    - `input_slot` gains `InputEvent::ReenterMove { .. } => 8`.
    - `input_samples` gains `InputEvent::ReenterMove { x: 3.0, y: 4.0, modifiers: modifiers::SHIFT }`.
    - Run `cargo test -p manifold-view-protocol` once. Its failure message prints the new fingerprint. Set
      `RECORDED_FOR_VERSION = 13` and `RECORDED_FINGERPRINT` to that value.
  - `PointerCancel` doc: "no closing event" means no `pointerup` or `mouseup`. On WebView2 the page now also sees an
    enter after it, from the re-entry.
- [ ] **Step 4: Add the host arms.** Each arm gets a one-line comment saying why: WebView2 and Servo drop a move at
  the point the page last saw; on CEF and WebKitGTK it is a plain move.
  - **WebView2:** `ReenterMove { x, y, modifiers }` calls `send_leave(..)`, then
    `send_input(.., InputEvent::MouseMove { x, y, buttons: 0, modifiers }, ..)` with `send_input`'s other arguments.
    The `PointerCancel` arm calls `send_leave(..)` and keeps its comment.
  - **Servo:** the arm returns `ServoInputEvent::MouseLeftViewport(MouseLeftViewportEvent::default())`, followed by the
    events of `translate_input_event(HostInputEvent::MouseMove { x, y, buttons: 0, modifiers }, viewport)`.
    - Add `MouseLeftViewportEvent` to the `use servo::{..}` list.
    - Add one sentence to the doc of `translate_input_event`: the leave makes Servo forget the point it last saw, so a
      move at the same point is not dropped.
  - **CEF and WebKitGTK:** the arm calls their own `send_input` again with
    `InputEvent::MouseMove { x, y, buttons: 0, modifiers }`. For CEF that is
    `send_input(browser, InputEvent::MouseMove { x, y, buttons: 0, modifiers }, wheel)`. For WebKitGTK it is
    `send_input(webview, InputEvent::MouseMove { x, y, buttons: 0, modifiers }, keyboard_device, pointer_device,
    pending_context_menu)` (`input.rs:33`).
  - **Servo test helper:** the doc of `shape` (`main.rs:494`) lists the kinds "move", "up" and "down". Add "leave".
- [ ] **Step 5: Verify.** Each command must pass:
  - `cargo test -p manifold-view-protocol`
  - `cargo unit`
  - `cargo lint -j 8 -- -D warnings`
  - the Servo test from step 2, and
    `CARGO_TARGET_DIR=target-servo cargo clippy -j 6 -p manifold-view-servo --all-targets -- -D warnings`
  - `cargo clippy -j 8 -p manifold-view-cef --all-targets -- -D warnings`. The CEF archive is already in
    `target/debug/build/cef-dll-sys/*/out`. If the build script starts a download, stop and report.
  - Each of the three clippy runs uses its own check profile. If one runs cold, past a minute, put it through
    `run.ps1 -Kind probe` in the `set "VAR=..."&` form above.
  - WebKitGTK, in WSL (README "Building"):
    `wsl.exe -d Ubuntu -- bash -lc 'cd "/mnt/c/Users/Winston Li/Documents/GitHub/manifold" && CARGO_TARGET_DIR=target-linux cargo clippy -j 6 -p manifold-view-webkitgtk --all-targets -- -D warnings'`
    (from bash, with `MSYS_NO_PATHCONV=1`)
- [ ] **Step 6: Commit:** `protocol: InputEvent::ReenterMove (version 13), and its arm on each host`.

## Task 3: The app sends `ReenterMove` for the first idle move after a clearer

**Files:**
- Modify: `crates/manifold/src/process_manager/reenter.rs`:
  - add `send_move`;
  - delete `moved_to`;
  - reword the `Reenter::Armed` doc;
  - add an inline `#[cfg(test)] mod tests`. It is small, well under the 250-line inline limit, so it is not split to
    `reenter/tests.rs`;
  - add `use manifold_view_protocol::{HostToView, InputEvent};` (the file has no `use` today).
- Modify: `crates/manifold/src/event_loop/pointer.rs`: `on_cursor_moved` `:90-106`; `sync_page_pointer` `:112-128`
  and its doc `:108-111`
- Test: `crates/manifold/src/event_loop/pointer/tests.rs` (`show` `:94`), `crates/manifold/src/event_loop/pointer/tests/sync.rs`

**Interfaces:**
- Consumes: `ViewTab::send -> bool` (Task 1), `InputEvent::ReenterMove` (Task 2).
- Produces: `pub(crate) fn send_move(&mut self, at: (f64, f64), top: f64, buttons: u8, modifiers: u8)` on `ViewTab`.
  - `at` is the pointer in the window (it becomes `hover`), `top` the chrome height, and the page point is
    `(at.0, at.1 - top)`.
  - With `buttons == 0 && self.reenter == Reenter::Armed` it sends `ReenterMove`; otherwise `MouseMove` with `buttons`.
  - If `self.send(..)` returned true:
    - when `buttons == 0`, it sets `hover = Some(at)` and advances `Armed` to `AwaitFrame`;
    - when a button is held, it sets `hover = Some(at)` only if the tab is not `Armed` (spec decision q1).
  - It replaces `moved_to`, and takes over its doc: "A move to `at`: … A move during a gesture leaves it armed and
    `hover` unset, so the first idle sync after the release is the re-entry, even at the same point."

- [ ] **Step 1: Write the failing tests.**

  In `pointer/tests.rs` `show`, add the arm
  `HostToView::Input(InputEvent::ReenterMove { .. }) => "re".into()`.

  In `reenter.rs`, `mod tests`. As a child module of `process_manager`, it can reach `ViewTab`'s private fields:

```rust
use super::Reenter;
use crate::process_manager::{ViewKind, ViewTab};

#[test]
fn a_refused_reentry_stays_armed() {
    let (mut tab, _peer, _feed) = ViewTab::fake_fed(ViewKind::Servo);
    tab.clear_hover();
    tab.writer.shutdown();
    tab.send_move((1.0, 52.0), 50.0, 0, 0);
    assert_eq!((tab.hover, tab.reenter), (None, Reenter::Armed));
}

#[test]
fn an_accepted_reentry_awaits_the_frame_and_a_held_move_does_not() {
    let (mut tab, _peer, _feed) = ViewTab::fake_fed(ViewKind::Servo);
    tab.clear_hover();
    tab.send_move((1.0, 52.0), 50.0, manifold_view_protocol::buttons::LEFT, 0);
    assert_eq!((tab.hover, tab.reenter), (None, Reenter::Armed), "a held move leaves it armed and unhovered");
    tab.send_move((1.0, 52.0), 50.0, 0, 0);
    assert_eq!(tab.reenter, Reenter::AwaitFrame);
}
```

  In `pointer/tests/sync.rs` (its helpers, and those of `pointer/tests.rs` through `use super::*`). A clearer needs
  `loading` true before a load end (`view_message.rs:70-74`). A second pass needs `note_tab_frame` before the
  `step` (`framed()` runs only there).

```rust
#[test]
fn two_clearers_before_a_move_give_one_reentry() {
    let (mut app, a, mut pa) = settled();
    report(&mut app, a, "https://t/", true);
    report(&mut app, a, "https://t/", false);
    report(&mut app, a, "https://t/next", false);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["re"]), "one re-entry for a load end and a new path");
    app.note_tab_frame(a, Instant::now());
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["mv0"]), "the second pass");
    app.note_tab_frame(a, Instant::now());
    step(&mut app);
    assert_eq!(got(&mut pa), s(&[]), "nothing more");
}

#[test]
fn a_clearer_during_a_press_waits_for_the_first_idle_move() {
    let (mut app, a, mut pa) = settled();
    down(&mut app, Win::Left);
    report(&mut app, a, "https://t/next", false);
    app.on_cursor_moved(CONTENT_B.0, CONTENT_B.1);
    assert_eq!(got(&mut pa), s(&["down Left 1", "mv1"]), "a held move stays a move");
    up(&mut app, Win::Left);
    app.on_cursor_moved(CONTENT.0, CONTENT.1);
    assert_eq!(got(&mut pa), s(&["up Left 1", "re"]), "the first idle move is the re-entry");
}

#[test]
fn a_reentry_waits_while_the_pointer_is_over_a_popup() {
    let (mut app, a, mut pa) = settled();
    sync_frame(&mut app, true); // egui's layer rects lag a frame
    place(&mut app, POPUP);
    report(&mut app, a, "https://t/next", false);
    sync_frame(&mut app, true);
    assert_eq!(got(&mut pa), s(&[]), "over the popup: nothing");
    place(&mut app, CONTENT);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["re"]), "the first move over the page");
}
```

```rust
#[test]
fn a_release_where_the_drag_stopped_still_reenters() {
    let (mut app, a, mut pa) = settled();
    down(&mut app, Win::Left);
    report(&mut app, a, "https://t/next", false);
    app.on_cursor_moved(CONTENT_B.0, CONTENT_B.1);
    up(&mut app, Win::Left);
    step(&mut app);
    assert_eq!(got(&mut pa), s(&["down Left 1", "mv1", "up Left 1", "re"]), "the sync re-enters at the same point");
}
```

- [ ] **Step 2: Run** `cargo test -p manifold --lib -- pointer reenter`. Expected: a compile failure (no
  `send_move`).
- [ ] **Step 3: Implement `send_move` in `reenter.rs` and delete `moved_to`.**
  - `on_cursor_moved`: replace its `send_input` and `moved_to` pair with
    `node.tab.send_move(self.page_input.cursor_pos, chrome, buttons, modifiers)`.
  - `sync_page_pointer`: replace its `send` and `moved_to` pair with `send_move(at, chrome, 0, modifiers)`. It keeps
    its `idle && hover != Some(at)` guard.
  - Read `self.chrome_height_px() as f64` into a local before borrowing the node.
  - Doc rewording:
    - `Reenter::Armed`: "…; its first idle move goes out as `ReenterMove`".
    - `sync_page_pointer`: the move it sends is a `ReenterMove` while the tab is armed.
- [ ] **Step 4: Update the existing assertions and run** `cargo test -p manifold --lib -- pointer reenter`.
  - Exactly these assertions flip from `mv0` to `re`. Line numbers are as at `8fac64de`.
    - `pointer/tests.rs:247,557`
    - `pointer/tests/sync.rs:85,91,102,108,120,173,225,258,274,298`
  - Every other `mv0` stays, the second passes (`sync.rs:263,277,303`) included.
  - A failure anywhere else is a finding. Don't adjust the assertion: stop and report it to the user before going on.
  - Expected after the edit: PASS.
- [ ] **Step 5: Verify.**
  - `cargo unit`: PASS. It includes `gate/src/limits.rs`.
  - `cargo lint -j 8 -- -D warnings`: clean.
  - `wc -l crates/manifold/src/process_manager.rs`: at most 1199.
  - `grep -rn moved_to crates`: nothing.
- [ ] **Step 6: Commit:** `app: the first idle move after a clearer goes out as ReenterMove`.

## Task 4: The gate asserts the cells; step 3 settles the second pass

**Files:**
- Modify: `crates/gate/src/cursor.rs`: `EXPECT` `:93-95` and its comment `:87-92`
- Modify: `docs/runs.md` (rows written by `run.ps1`)

- [ ] **Step 1: Change the cells and the comment.**
  - `EXPECT` columns are [webview2, cef, servo, webkit]:
    - `switch-hidden`: WebView2 `UNREACHED` becomes `kinds!(Wait)`. Servo stays `UNREACHED`.
    - `reentry-moved`: WebView2 and Servo `UNREACHED` become `kinds!(Default)`.
    - `nav-moved`: WebView2 `UNREACHED` becomes `kinds!(Default)`.
  - Replace the comment at `:87-92` with exactly:

```rust
    // After the focus returns the page shows `wait` and gets a `move` line, and after a navigation the new page gets a
    // `move` line, with no move sent from here: the app's re-entry move, which WebView2 and Servo precede with a leave
    // (`InputEvent::ReenterMove`). Servo's page never sees its tab hidden, so `wait` is not set there (PARKED.md
    // "Servo's hidden pages stay visible"). `reentry-moved` and `nav-moved` have no kinds; only whether each is
    // asserted matters.
```

- [ ] **Step 2: Rebuild every host at protocol 13.** A stale host fails with a version `Skew`, not a cell.
  - Windows hosts: build in Step 3's command.
  - Servo: `CARGO_TARGET_DIR=target-servo cargo build -j 6 -p manifold-view-servo`. The host runs from
    `target-servo/debug/manifold-view-servo.exe`.
  - WebKitGTK: the README's WSL build (`CARGO_TARGET_DIR=target-linux cargo build -p manifold-view-webkitgtk`).
- [ ] **Step 3: Run WebView2 first** (this is the spec's "implementation step 1"):

```bash
export MSYS_NO_PATHCONV=1
powershell -NoProfile -File "$USERPROFILE/.claude/runs/run.ps1" -Kind gate -Name reentry-webview2 -Detach -Command 'cargo build -j 8 -p manifold -p manifold-view-webview2 -p manifold-view-pdfium -p manifold-view-cef -p gate && target\debug\gate.exe sync-runtime-deps && set VIEWS=webview2&& target\debug\gate.exe cursor'
```

  - Right after launching, arm a `run_in_background` watcher. It is an `until` loop that exits once the run's
    `run.json` `"end"` is not `null`, with a 15-minute deadline.
  - The headline comes from `out.log`'s last line (`cursor: ok`), so no `headline.txt` is needed.
  - Expected: `cursor: ok`, with no FAIL lines. That covers `nav-moved`, `switch-hidden`, `reentry-moved` and `drag`.
  - **If `nav-moved` fails, take the spec's Hazards fallback:**
    - In `send_move`, the condition becomes `buttons == 0 && (self.reenter == Reenter::Armed || self.hover.is_none())`.
    - Flip to `re` the second passes (`sync.rs:263,277,303`) and every first idle move of a new tab:
      - `sync.rs:53` (in `settled()` itself), `82`, `140`, `161`, `184`, `194`, `244`. `151` stays `mv0`, since its
        tab has `hover` set and is not armed.
      - `tests.rs:340`, `591`, `602`.
    - In `two_clearers_before_a_move_give_one_reentry`, the second pass becomes `re`.
    - Update the spec's Design and Tests to say the fallback was taken. In the same commit, reword the docs of
      `send_move`, `Reenter::Armed` and the `ReenterMove` variant to the widened condition.
    - Rerun Task 3's tests, then this step.
    - Commit the fallback on its own (`app: re-entry fallback, the second pass also goes out as ReenterMove`), and
      say so in Task 5's devlog entry.
- [ ] **Step 4: Run CEF, Servo and WebKitGTK** the same way, one at a time, with these `-Name`s and commands:
  - `reentry-cef`: `set VIEWS=cef&& target\debug\gate.exe cursor`
  - `reentry-servo`: `set VIEWS=servo&& target\debug\gate.exe cursor`
  - `reentry-webkit`: `set VIEWS=webkit&& set SITE_HOST=<ip>&& target\debug\gate.exe cursor`
    - `<ip>` is the WSL gateway, from `wsl.exe -d Ubuntu -- ip route` (README:228). It changes per boot.
    - The template rows are `2026-11-12-pc-cursor-cef-12` and `-webkit-7`, which passed.
  - Expected: `cursor: ok` on each, and each row's headline is set.
- [ ] **Step 5: Commit** `gate: cursor asserts the re-entry cells on WebView2 and Servo`, with `docs/runs.md`.

## Task 5: Docs

**Files:**
- Modify: `PARKED.md`
  - Delete the entry "WebView2 and Servo drop a move at the point the page last saw" (`:210`).
  - "Input fidelity gaps" (`:216`): add one clause pointing at this fix. The missing real leave stays.
  - Add two entries in PARKED's format (What, Why parked, Trigger, Evidence, Status):
    - **"A re-entry per url rewrite":** same-document path or query rewrites give WebView2 and Servo pages a
      leave/enter pair each, and can loop when the page rewrites from hover events. Trigger: such a page is seen.
    - **"Load end before input is ready":** CEF and WebKitGTK could hold the load-end report until their first frame
      after it, which deletes `Reenter`'s second pass. Trigger: the second pass causes a bug.
- Modify: `docs/superpowers/specs/2026-11-11-page-cursor-design.md`, section "Clearing it". Point each of these at
  the new spec:
  - the `:271` `Reenter` line becomes "once an idle move reaches the tab, `ViewTab::send_move`";
  - "The move" bullet;
  - the sentence "does not help an engine that drops a same-point move".
- Modify: `docs/devlog.md`: a new entry "The re-entry move reaches WebView2 and Servo (2026-11-12)". It holds the
  spec's Evidence table, Task 4's run ids, and whether the fallback was taken.
- The spec's and this plan's `status: done` waits for the final review (below).

- [ ] **Step 1: Make the edits, then grep.**
  - Grep the docs for `PointerLeave`, `moved_to`, "drop a move at the point" and "pointer-leave spec".
  - Every live hit must point at the spec or the devlog entry.
  - Hits in run rows and done plans stay as written.
- [ ] **Step 2: Commit:** `docs: re-entry move landed; PARKED entries for url-rewrite churn and the second pass`.

## Final review

Run one whole-branch review on Sonnet (the branch is under about 300 changed lines), with the spec, this plan and the
Review Focus list. Once its findings are fixed, set the spec's and this plan's front matter to `status: done` in a
docs commit. Run the gate tier that `target/debug/gate.exe tier` advises (`full` for a protocol change) only on
request, detached at BelowNormal per CLAUDE.md "Gate".
