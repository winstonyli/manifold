---
status: draft
---

# A re-entry move that engines cannot drop

## Problem

After a clearer (a tab hide, a cancel, a load end, a url change; page-cursor spec "Clearing it"), the app sends the
page a re-entry `MouseMove` at the pointer so that its hover and cursor refresh (`App::sync_page_pointer`,
`crates/manifold/src/event_loop/pointer.rs`). It sends one more on the tab's next frame (`Reenter`,
`process_manager/reenter.rs`). The pointer has usually not moved, so the move lands on the point the page last saw.
Two engines then lose its effect:

- **Servo** returns from a move whose hit-test point equals `most_recent_mousemove_point`, before the cursor, hover
  and `mousemove` (`servo-script-0.8.0` `dom/document/document_event_handler.rs:689-698`).
  - Only `MouseLeftViewport` clears that point (`:507-575`, reset at `:573`).
  - A new document starts with no point (`:275`), so Servo's navigation row passes.
  - The same-document clearers lose the move: hide and show, and a url change.
  - A cancel does not, because it moves to the corner first.
  - This is from the source; no run.
- **WebView2**, measured (Evidence):
  - After a navigation, the new page gets no move at all: `nav-moved` fails.
  - After a tab switch, the page does get the move (`reentry-moved` passes), but WebView2 does not report the cursor
    the page set while hidden: `switch-hidden` reads `default` instead of `wait`, in 3 runs of 4.
  - A leave before the move fixes both.
  - Where WebView2 drops or skips this is not located. Tip-of-tree Chromium shows no same-point check, so it is
    probably Microsoft's `SendMouseInput` layer (an inference).

So the `wait` cursor set while the page was hidden, and WebView2's hover on a new page after a navigation, stay stale
until the user moves (PARKED.md "WebView2 and Servo drop a move at the point the page last saw"). CEF and WebKitGTK
take a same-point move, and their rows pass today.

## Evidence

The WebView2 probe (2026-11-12, throwaway, reverted) had the host send `SendMouseInput(LEAVE)` at (0,0) before any
move at the same point as its last one. The WebView2 cells `switch-hidden`, `reentry-moved` and `nav-moved` were
asserted in the gate.

| Arm | Runs | `nav-moved` | `switch-hidden` | `reentry-moved` |
|---|---|---|---|---|
| with the leave | `pc-leave-webview2-on-2`, `-on-3`, `-on-4` | 3/3 pass | 3/3 pass | 3/3 pass |
| without it (gate edit only) | `-off`, `-off-2`, and `-off-batch` runs 2 and 3 | 0/4 pass | 1/4 pass | 4/4 pass |

All run ids carry the prefix `2026-11-12-`.

- The first `-on` run refused to start: `manifold.exe` was older than its sources.
- The first run of `-off-batch` failed 16 unrelated cells (links read `default`, clicks lost), so it is excluded. Its
  cause was not read.
- The leave went before both re-entry moves, so the probe does not show which of the two reached the page. Tests
  settle that.
- Servo is from the source only. Servo's own test sends the same leave (`servo-0.8.0/tests/webview.rs:400-403`).

## Design

After each clearer, the page has to forget its last point once, at the next move the app sends it with no button
held. The `Reenter::Armed` state already marks "a clearer ran, and no idle move has gone out since". So that one move
goes out as a distinct event.

- **Protocol** (`crates/manifold-view-protocol/src/messages.rs`): `InputEvent::ReenterMove { x: f64, y: f64,
  modifiers: u8 }`, appended after `PointerCancel` (variant order is the wire format).
  - Doc: "A move with no button held to a page that may have lost track of the pointer: its tab was hidden, its
    document changed, or a press was cancelled. It must reach the page and refresh its hover and cursor, even at the
    point the page last saw."
  - `PROTOCOL_VERSION` goes 12 -> 13. The history line in `lib.rs`: "13: `InputEvent::ReenterMove`, the first idle
    move after a clearer."
- **App** (`process_manager/reenter.rs`, `impl ViewTab`): one `send_move(x, y, buttons, modifiers, at) -> bool` serves
  both move sites, `on_cursor_moved` and `sync_page_pointer`.
  - With no button held and `reenter == Armed`, it sends `ReenterMove`. Otherwise it sends `MouseMove`.
  - If the send was accepted, it calls `moved_to(at)`.
  - `moved_to` advances `Armed` to `AwaitFrame` only for an idle move. A move during a gesture records `hover` but
    leaves `Armed`: a leave mid-press would end the press on WebView2, so the first idle move after the gesture is the
    re-entry.
  - `Reenter`'s second pass (`AwaitFrame` -> `framed` -> `Idle`) is a plain `MouseMove`.
  - No field is added. `process_manager.rs` is at 1199 of its 1,200-line limit (`gate/src/limits.rs`), so the method
    and its doc live in `reenter.rs`.
- **Queue** (`view_io.rs`): `Writer::send` and `ViewTab::send` return whether the message was queued. They return
  false for a refused push and for a finished or closed writer. This is its own commit.
  - Today `moved_to` records `hover` for a move that never left, and the page stays stale. That is fixed for every
    move.
  - With a closed writer, `hover` stays `None` and the sync retries one push per frame until the tab is gone, which is
    cheap.
  - A refused `ReenterMove` leaves `Armed`, so the next send retries it.
  - `coalesce` merges only `MouseMove` into `MouseMove`. A `ReenterMove` is never merged, and nothing moves past it.
  - It is dropped when the queue is full, like any move.
- **Hosts**, one arm each:
  - **WebView2:** `SendMouseInput(LEAVE)` at (0,0) with no keys, then the `MOVE`. The leave is the call
    `PointerCancel` makes, and the two arms share one helper.
  - **Servo:** `translate_input_event` returns
    `[MouseLeftViewport(MouseLeftViewportEvent::default()), MouseMove(..)]`.
  - **CEF and WebKitGTK:** the move their `MouseMove` arm sends, with no buttons, through a helper both arms call.
    Their engines take a same-point move.
  - The PDF view (`manifold-view-pdfium`) has no `InputEvent` use. The CEF input gate (`input_gate.rs`) holds and
    replays any event in order. Neither changes.

## What the page sees

- **WebView2 and Servo, once per clearer:** `mouseout`/`mouseleave`, then `mouseover`/`mouseenter`/`mousemove` on the
  element under the pointer.
  - A hover menu that closes on `mouseleave` closes and reopens, and a CSS `:hover` transition restarts.
  - Clearers that run before any idle move share one re-entry. A navigation that reports its url and its load end
    separately therefore costs one pair, unless a move went out between them.
  - Servo, and probably WebView2, may report `default` between the leave and the move. The app draws the newest
    cursor, so this shows only if a frame falls between them (inference). The gate cells check only the final cursor.
- **Path or query rewrites on the live page.** A url change is a clearer (`event_loop/view_message.rs:69-74`, address
  or query; a fragment-only change is not one, `url_parts.rs`). So on WebView2 and Servo, any same-document path or
  query rewrite under a resting pointer now gives the page a leave/enter pair and a `mousemove`. That covers SPA
  routes, search-as-you-type, and infinite scroll that rewrites `?page=`. Autocomplete lists and hover highlights may
  flicker once per rewrite.
  - This is the one clearer the page itself triggers while the user rests the pointer, so it is the one new
    behaviour a resting user can see. The other clearers follow a user or app action, and their leave/enter pair is
    what a real leave and return would give.
  - A page that rewrites its url from `mouseenter`, `mouseover` or `mousemove` can loop: rewrite, clearer, re-entry,
    rewrite. Each turn costs a frame, and only the page's logic stops it.
  - This loop already existed on CEF and WebKitGTK (page-cursor spec "Clearing it"). It is new on WebView2 and Servo,
    where the move used to be lost.
  - The cost is parked with a trigger, not special-cased by clearer (End-state fit).
- **A freshly loaded tab:** its first load end is a clearer, so its first idle move is a `ReenterMove`.
  - Servo sends no leave when nothing is hovered.
  - On WebView2 the leave goes to an unhovered page and is inferred to be a no-op.
- **A real move first:** if the user moves before the first sync, the real move is the re-entry. A sub-pixel move that
  lands on the same page point still reaches the page.
- **The pointer off the page** (over the chrome or a popup, outside the window, or over another tab's pane): nothing
  is sent and `Armed` waits. The first move over the page is the re-entry: a leave then an enter, which matches the
  real crossing.
- **After a cancel:**
  - WebView2's cancel is itself a `LEAVE`, so its page sees two leaves before the enter. The second comes with nothing
    hovered and is inferred to be a no-op. The `PointerCancel` doc's "no closing event" means no `pointerup` or
    `mouseup`.
  - Servo's cancel moves to the corner. Its re-entry adds a leave of the corner element (with Servo's
    `set_cursor(None)` and `Status(None)`, `:566-573`) before the move enters the real one. It is kept: one rule is
    simpler than an exception for one clearer.
- **A Servo view just swapped in** (reload, `Views::load`) has no hovered context, so its leave is a no-op.
- **CEF and WebKitGTK:** unchanged.
- **Not covered:** the app still sends nothing when the pointer leaves the page for the chrome, a popup or outside the
  window (page-cursor spec Non-goals). That would be a real leave event, with real arms on all four engines.

## Hazards

- **Servo ordering:** the constellation turns `MouseLeftViewport` into a synthetic leave and sends it to the hovered
  pipeline as `ScriptThreadMessage::SendInputEvent` (`constellation_webview.rs:225-262`). Script appends it to its
  pending input events.
  - If an older move is still pending, a newer move replaces it in its earlier slot
    (`document_event_handler.rs:289-306`), so the move can run before the leave.
  - The page then has no hover until `Reenter`'s second pass, which gets through because the leave ran after the move
    and reset the point. In the normal order (leave, then move) the move sets the point again, so Servo drops the
    plain second pass as a same-point move and nothing is lost. The second pass matters only on CEF and WebKitGTK,
    and on WebView2 if step 1 below fails.
  - This needs a move still pending in the same frame, which is rare. It comes from the host sending two Servo events,
    so it holds for every wire shape.
- **The leave acts only once a move has reached the view:** the constellation sends it only when a browsing context is
  hovered, and every `MouseMove` sets one.
- **WebView2 after a load end:** if the first pass reaches WebView2 before the new document takes input, the plain
  second pass lands at the same point and may be dropped. The probe cannot tell, so implementation step 1 is the gate
  run that settles it (Tests).
  - If `nav-moved` fails, the fallback is to send a `ReenterMove` whenever `hover` is `None` with no button held. Both
    passes then qualify, because `clear_hover` and `framed` set it. This is one condition, with no new state.
  - With the fallback, the page sees a second pair a frame or more later, possibly mid-motion, and a fresh tab's first
    move qualifies too.

## Open decision

**Shape of the re-entry on the wire.** The review rounds ranked these differently: round 1 the variant, round 2 a
flag, rounds 3-4 the reset, round 5 the variant, round 6 the reset again. Rounds 5 and 6 each found the other
shape's cost overstated; both costs are stated below as round 6 checked them. Each keeps the same app rule (the `Armed` read in `send_move`)
and the same host behaviour.

- **`InputEvent::ReenterMove { x, y, modifiers }`** (this spec):
  - It is one message, so it is atomic in the queue: no ordering case and no partial failure. It needs no new
    `coalesce` or cap rule, since `coalesce` merges only `MouseMove` and a full queue drops it like a move.
  - All four arms do something.
  - Cost: a second move-shaped event that repeats `MouseMove`'s fields. Its CEF and WebKitGTK arms need a move
    helper shared with `MouseMove`.
- **`InputEvent::PointerReset` (round 6 suggests the name `PointerLeave`), with no fields, sent before a plain
  move:**
  - It names only the extra step. Servo's arm is the single `[MouseLeftViewport]`, WebView2's is the existing leave
    call, and CEF and WebKitGTK get empty arms with no helper.
  - A later real "pointer left the page" event (Not covered) could grow out of it by giving CEF and WebKitGTK real
    arms. `ReenterMove` cannot serve that case.
  - Cost: two sends. `send_move` returns early if the reset is refused; if the reset is accepted and the move
    refused, the reset repeats next frame, which is harmless because a leave is idempotent. That is one line.
  - Against today, a queued reset ends the queue's newest message, so an armed idle move no longer merges into a
    queued move when the queue is full: it is dropped and retried, the same outcome as a refused `ReenterMove`.
  - Named `PointerLeave`, it would mean "the pointer left the page" while the app sends it only before a re-entry,
    not at a real leave (Not covered), so the name would promise more than it does until that case is built.
- **A `reenter: bool` on `MouseMove`:** a field on every move and a `coalesce` rule that ORs it. Ranked last.

## Searched

The deletion pass over five rounds removed:

- the `hover == None` condition, replaced by `Armed`. It is kept only as the fallback.
- a `reset_pending` field, replaced by `Armed` with `moved_to` advancing only on idle moves.
- the queue-cap exemption.
- the `coalesce` rule.
- a field at every `MouseMove` constructor.
- a `Final` state in the fallback.
- the open decision on the second pass, now a gate result.

It also added the refused-send fix, which applies to every move.

Rejected alternatives:

- **A real `PointerLeave` now:** it would also serve the Non-goals case. But CEF's leave takes a point whose effect is
  unverified, and WebKitGTK needs a crossing event the host does not build. The page-cursor spec's spike saw a
  `leave-notify` at (-1,-1) do nothing without a held-button mask (`2026-11-11-page-cursor-design.md:192`). Both
  would add page churn on engines that take same-point moves. It waits for the Non-goals case.
- **Two plain moves, one to a fixed point and one to the real point:** no protocol change. But the page gets hover and
  a cursor from whatever sits under the fixed point, which is worse than a leave, and CEF and WebKitGTK pay for it
  with no benefit. Rejected.
- **A host-local leave on a same-point move** (the probe's shape): no protocol change, but each host keeps its last
  point and guesses a re-entry from a repeat, when the app knows. Rejected.
- **A leave at each clearer** instead of at the send: four call sites, input to a hidden WebView2, and a leave ahead of
  a frame's worth of real moves. Rejected.
- **A re-entry for selected clearers only** (hide and cancel, plus load end on WebView2), to spare url rewrites: a
  per-clearer, per-engine table. Rejected in favour of parking the churn with a trigger.
- **`PointerCancel` as the re-entry:** only WebView2's cancel is a leave. CEF's is a capture-lost event. Servo and
  WebKitGTK release at the corner, and send nothing for `buttons == 0` (`manifold-view-servo/src/main.rs:294-296`).
  Kept separate; WebView2 shares the leave call. Sending `PointerCancel { buttons: 0 }` as the leave is rejected for
  the same reason: it would mean both "end a press" and "forget the pointer".
- **Dropping `Reenter`'s second pass:** not here. CEF and WebKitGTK lose the first pass after a load end because they
  report the load end before the new document takes input. Those hosts could hold the report until their first frame
  after it, which would delete `AwaitFrame`, `framed` and the second pass. That is a host change on two engines,
  parked with a trigger.
- **A jiggled point, or CDP `mouseMoved` at a sub-pixel offset:** per-engine constants or a WebView2-only path.
  Rejected (survey 2026-11-12).
- **Dropping the gate's 3 px retry step** (`cursor.rs` `RETRY_STEP`): no. It serves the gate's own real moves to a
  cell.

## End-state fit

| Change | Location | Replaces | Deletes |
|---|---|---|---|
| `InputEvent::ReenterMove`, version 13 and its history line | `manifold-view-protocol/src/messages.rs`, `lib.rs` | - | - |
| wire-shape test | `messages/tests.rs`: `INPUT_EVENT_VARIANTS` 8 -> 9, `input_slot` slot 8, a sample in `input_samples`, `RECORDED_FOR_VERSION`, `RECORDED_FINGERPRINT` | - | - |
| `send_move`; `moved_to` advances only on an idle move | `process_manager/reenter.rs` | the two move sends and their `moved_to` calls in `event_loop/pointer.rs` | - |
| send reports whether it queued (own commit) | `view_io.rs` `Writer::send`; `process_manager.rs` `ViewTab::send`, same line count | - | - |
| host arms | WebView2 `input.rs` (leave helper shared with `PointerCancel`); Servo `translate_input_event` and its test helper `shape` (learns the leave); CEF and WebKitGTK `input.rs` (a move helper shared by both arms) | - | - |
| unit tests | `pointer/tests.rs`: `show` prints `re` for a `ReenterMove`. A first pass after a clearer changes `mv0` to `re` (`pointer/tests.rs:247,557`; `tests/sync.rs:85,91,102,108,120,173,225,258,274,298`; the plan confirms each). The popup, chrome and outside test's collector (`pointer/tests.rs:226`) reads only `MouseMove` and learns `ReenterMove`. Second passes (`sync.rs:263,277,303`) and moves with no clearer before them stay `mv0` (`sync.rs:53,82,140,151,161,184,194,244`; `tests.rs:340,591,602`: a new `ViewTab` starts `Idle`). `view_io/tests.rs` | - | - |
| gate cells | `gate/src/cursor.rs` `EXPECT` (`:93-95`): WebView2 `switch-hidden` (`Wait`), `reentry-moved`, `nav-moved`; Servo `reentry-moved` | `UNREACHED` | in the `:87-92` comment, the "WebView2 and Servo drop the re-entry move" and "so neither is asserted for WebView2" sentences (the Servo hidden-page sentence stays) |
| docs | below | - | PARKED "WebView2 and Servo drop a move..." |
| changelog | none now. At the next bump the `PROTOCOL_VERSION` notice reads 10 -> 13 (VERSIONING.md: no Unreleased section) | - | - |

The docs edits:

- **`messages.rs` `PointerCancel` doc:** "no closing event" means no `pointerup` or `mouseup`; WebView2's page now sees
  an enter after it.
- **Page-cursor spec "Clearing it":** "The move" bullet, and the sentence "does not help an engine that drops a
  same-point move". Its `Reenter` line (`:271`, "`AwaitFrame` once a move reaches the tab, the re-entry move or a
  real one") becomes "once an idle move reaches the tab".
- **Code docs:** `reenter.rs` `moved_to` (`:23-24`: only an idle move advances `Armed`); `pointer.rs`
  `sync_page_pointer` (`:108-111`: the move it sends is a `ReenterMove` while armed).
- **Page-cursor spec Non-goals:** unchanged. The protocol still has no leave event.
- **PARKED.md:**
  - "Input fidelity gaps" gains a pointer to this fix and keeps the missing real leave.
  - New entry "A re-entry per url rewrite": loops or flicker on WebView2 and Servo from same-document url rewrites.
    Trigger: such a page is seen.
  - New entry "Load end before input is ready": CEF and WebKitGTK hold the report until their first frame, which
    deletes `Reenter`'s second pass. Trigger: the second pass causes a bug.
- **Devlog:** an entry with the probe table.

Servo's `switch-hidden` stays `UNREACHED`. Since `a9c6018d` its host calls `hide()`, but `hide()` fires no
`visibilitychange` (PARKED "Servo's hidden pages stay visible").

## Tests

- **Unit** (`pointer/tests/sync.rs`, `pointer/tests.rs`):
  - After each clearer, the first idle move is `re`, whether it is a real move or the sync's.
  - `Reenter`'s second pass is `mv0`. This flips if the Hazards fallback is taken.
  - Two clearers before a move give one `re`.
  - A move during a gesture is `mv<buttons>`, and the first idle move after it is `re`.
  - A tab with no clearer yet sends `mv0`.
  - After a clearer while the pointer is over a popup, the first move over the page is `re`.
  - A refused move leaves `hover` and `Armed` unchanged, so the next sync resends it.
- **Queue** (`view_io/tests.rs`):
  - A `ReenterMove` between two moves is not merged with either.
  - `Writer::send` returns false when the queue is full or the writer is closed.
- **Protocol:** the wire-shape test above.
- **Servo `translate_input_event`:** `ReenterMove` gives `[MouseLeftViewport, MouseMove]` at the point.
- **Gate `cursor` on all four engines,** with the cells above asserted.
  - First rebuild every host at protocol 13. The CEF host and the WSL WebKitGTK host are built separately, and a
    stale one fails with a version `Skew`, not a cell.
  - For WebView2 this is implementation step 1: if `nav-moved` fails, apply the Hazards fallback and say so.
  - `reentry-moved` passes on WebView2 without the fix (Evidence), so it is a regression guard there.
  - The `drag` cell, which runs a cancel, must still pass.
