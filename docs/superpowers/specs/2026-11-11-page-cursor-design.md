---
status: draft
---

# Page cursor

The OS pointer over a web tab's content shows the cursor the page asks for: a hand over links, an I-beam over text, resize arrows over handles, and the fallback keyword of a `url()` cursor where the engine gives one. Today it is always the arrow (`PARKED.md` "A page never changes the pointer"). This is the first page-UI item of v0.12 "Web tabs feel native" (`ROADMAP.md`).

Decided 2026-11-11 (Decide groups d, e and f in the session that wrote this spec):

- **d1:** the kind set is the full set of CSS cursor keywords. WebView2 reports some of them folded (see its host section), so on it the full set holds only up to those folds.
- **e1:** image cursors fall back to a keyword now; carrying the image is parked.
- **f1:** WebKitGTK reports only the coarse kinds its hit test gives.

Two choices are still open and are marked **(pending h)** and **(pending i)** below. Review round 6 left three findings that exist only if i keeps the routing change, and are fixed once i is decided:

- `cursor_pos` as an `Option` leaves no point for a release outside the window, the focus-loss `MouseUp`, or `last_pointer_point`'s drop fallback (`frame.rs`), so the last point has to stay as its own value.
- The press owner keeps the first button only. A chord (left down, right down, left up) clears it early and drops the right release, and an owner whose release was lost without a focus change is never replaced. It needs an owner per held button.
- Whether winit on Windows sends `CursorLeft` during a held-button drag is unverified.

Searched:

- **One computed-style script for every engine**, in place of the four native mappings. Rejected:
    - It costs an async script round trip on every change.
    - It gives nothing on a page that runs no script (PDF in CEF, error pages) or inside a cross-origin frame.
    - The native kinds the engines already report are exact and synchronous.
    - It survives only as WebView2's fallback for the kinds that engine reports without a name (pending h).
- **A recorded "cursor written" field for `EXPORTSTATE`.** Removed: the export computes it from the rule and the stored cursor. The cost: the gate cannot catch a bug in the write itself, which only the unit tests cover.
- **Servo's `notify_cursor_changed`, a slot and an initial-cursor send.** Removed: the host polls `webview.cursor()` and compares it with what it last sent, which also covers a view promoted to shown.
- **Per-engine trust that callbacks fire only on change.** Removed: every host compares with the kind it last sent and sends only a difference. Only Servo's change check was read in source; WebView2's and CEF's were not.
- **A per-site hook at each focus assignment** (`self.focused =` is set in 11 places). Removed: one per-frame edge covers tab switch, popup close, transition end and respawn (see "Re-entry").
- **egui's own `egui_wants_pointer_input` as the rule.** Rejected:
    - It judges the pointer at the last frame's `interact_pos`, not at the event's own position, so the first move from chrome into content is dropped.
    - While a button is down it reduces to `egui_is_using_pointer`, which a press on a widget with no sense (popup padding) never sets.
- **`native_drag_tab` plus `egui_is_using_pointer` for presses.** Replaced by one press owner (below). Between them, these two missed four cases: a press on padding dragged onto content, a release lost to Alt+Tab, a right or middle drag, and a press over chrome.
- **Deleting the re-entry move**, accepting a stale cursor until the next move. Rejected: after Ctrl+Tab, a click on a link or a popup closed by keyboard, the wrong cursor and the wrong page hover stay until the user moves. One field and one comparison fix both.
- **A "pointer in window" flag or parameter.** Removed: `cursor_pos` becomes an `Option`, cleared on `CursorLeft`.
- **Evaluating the whole rule at frame time** with egui's own predicates, which read a current position there. Rejected: moves, presses and wheel must be routed when they arrive, not a frame later, so the rule takes the event's position. The same rule then serves the frame-time cursor, where the position is equally current.
- **Kept, and the cost of keeping it:** `App::page_owns_pointer` remains as a new predicate. It replaces three routing conditions (move, press, wheel) and the right and middle button bypass in `on_mouse_input`, rather than adding a fourth.
- **Clearing the re-entry marker on resize and scale change.** Rejected: winit sends no `CursorMoved` during a live resize or a DPI change, so the stored point no longer names the same page point, and a resize drag would send a move every frame. Those cases are a non-goal.

## Goals

- Every engine host reports the page's cursor, and the app shows it while the page owns the pointer (below).
- One message and one kind set serve all four engines; each host owns only the mapping from its engine's value.
- The app's copy of a tab's cursor equals the engine's last report (on WebView2, once a pending script answers). Showing it is decided per frame, so leaving the content, an open popup, a view transition and a respawn all show the app's own cursor.
- One rule decides whether the page owns the pointer, for moves, presses, the wheel and the cursor alike.

## Non-goals

- **Image cursors.** CEF gives the pixels, WebView2 a cursor handle, and Servo and WebKitGTK give nothing, so there is no common path. A `url()` cursor shows its fallback keyword where the engine gives one (Servo; WebView2 through pending h) and the arrow elsewhere (CEF). Parked, with a trigger: a site whose image cursor matters.
- **The split pane's cursor.** Only the primary pane's focused tab gets a page cursor; the split keeps the arrow. Its page still gets no moves today, because `pointer_in_content` covers the primary pane only.
- **A cursor that changes under a resting pointer without a move or a navigation.** This covers a script changing the element, a window resize and a scale change. An engine that re-derives the cursor only on a move keeps the old one until the next move. Servo refreshes on its own, and Blink may after layout (unverified).
- **Moves while dragging outside the content.** Moves still stop at the content edge during a drag, as now ("Input fidelity gaps" in `PARKED.md`).
- **A leave when the page loses the pointer.** The protocol has no leave event. When a popup opens over the page, the pointer moves to chrome or a transition starts, the page simply gets no more moves. The element under the last point keeps its `:hover` until the page next gets a move. Only the OS cursor switches to the app's. This widens the existing gap in "Input fidelity gaps", and that entry gains this case.

## Shape

### Protocol (`crates/manifold-view-protocol/src/page_cursor.rs`, `messages.rs`, `lib.rs`)

`messages.rs` is 1,110 lines and not in `limits.rs`'s allowlist; its wire-shape module is named `wire_shape_tests`, so `limits.rs` counts it as production. Adding the enum there passes 1,200. So `PageCursor`, `ALL` and their wire-shape additions (`page_cursor_slot`, the `ALL`-order assert) go in a new `page_cursor.rs`; only the `Cursor` variant and its fingerprint frames go in `messages.rs`.

- **`PageCursor`:** a `#[repr(u8)]`, `Copy`, payload-free enum of the 35 CSS keywords, in this order:
    - `None`, `Default`, `Pointer`, `ContextMenu`, `Help`, `Progress`, `Wait`, `Cell`, `Crosshair`, `Text`, `VerticalText`;
    - `Alias`, `Copy`, `Move`, `NoDrop`, `NotAllowed`, `Grab`, `Grabbing`;
    - `EResize`, `NResize`, `NeResize`, `NwResize`, `SResize`, `SeResize`, `SwResize`, `WResize`;
    - `EwResize`, `NsResize`, `NeswResize`, `NwseResize`, `ColResize`, `RowResize`, `AllScroll`, `ZoomIn`, `ZoomOut`.
    - `Default` is the arrow and the type's `Default`.
    - There is no `Auto`, because every engine resolves `auto` before reporting.
    - `PageCursor::ALL` lists all 35, as `FailureKind::ALL` does. `lib.rs` re-exports it with the other message types.
- **`ViewToHost::Cursor { cursor: PageCursor }`:** appended after `PageText`, so existing variant indices stay put. A host sends it whenever its engine reports a cursor.
- **Version:** `PROTOCOL_VERSION` goes 10 → 11, with its log line. The wire-shape test grows as it did for `FailureKind`:
    - `VIEW_TO_HOST_VARIANTS` 17 → 18, and a `view_slot` arm;
    - `PAGE_CURSOR_VARIANTS = 35`, an exhaustive `page_cursor_slot`, and the `ALL`-order assert;
    - frames of `ViewToHost::Cursor` over `PageCursor::ALL` appended to the fingerprinted bytes, so reordering a variant fails the test;
    - new `RECORDED_FOR_VERSION` and `RECORDED_FINGERPRINT`.
    
    Every engine host is rebuilt. pdfium speaks `RENDER_PROTOCOL_VERSION` and doesn't change.

### Hosts

Each host's loop holds the kind it last sent, starting at `Default` (the app's initial copy), and sends `Cursor` only when the engine's current kind differs. A callback engine writes an `Option<PageCursor>` slot the loop takes (latest wins); Servo is read directly. So no host depends on its engine firing only on change, and an engine that starts at another kind sends it on its first tick.

- **WebView2:** a new `cursor.rs`.
    - **Registration:** `cursor::register(&comp_controller)` is called from `main.rs` beside `audio::register`, since the event lives on the composition controller.
    - **The slot:** it holds a `Report`: either `Known(PageCursor)` or `Unnamed` (id 0 with a non-null handle), plus a change counter that every `CursorChanged` bumps.
    - **The loop:** it takes the slot where it takes `pending_audio_playing` (`main.rs`, the drain block after the input loop). A `Known` report is sent as is.
        - An `Unnamed` report starts the script below (pending h) and sends nothing until it answers. Sending `Default` first would flash the arrow over every `grab` or `col-resize` element for the script's round trip. A script that never answers, on a page that blocks or navigates, leaves the previous kind until the next change (Risks).
        - Each `Unnamed` report starts its own script. The counter alone keeps only the newest answer, so no in-flight limit or queue is needed.
        - The `ExecuteScript` completion handler is a boxed `'static` closure the message pump runs later, so it cannot borrow loop locals (the right-click handler clones an `Rc<RefCell<..>>`, `pending_context_menu`). The counter and an answer slot are an `Rc` shared by `cursor.rs` and the handler; the handler only writes the answer, and the loop sends it where it takes the `Known` slot.
        - The `Unnamed` comparison against the last sent value uses `(id, handle)`, so repeated reports of one custom cursor start no new script.
    - **What `CursorChanged` reports** (probed 2026-11-11, run `2026-11-11-cursor-probe-webview2-4`; per-cell log and analysis script in that run's `probe/` folder):
        - It fires on MOVE input alone, with no LEAVE.
        - Each observed id maps to a kind: `IDC_ARROW` → `Default`, `IDC_IBEAM` → `Text`, `IDC_WAIT` → `Wait`, `IDC_CROSS` → `Crosshair`, `IDC_HELP` → `Help`, `IDC_HAND` → `Pointer`, `IDC_APPSTARTING` → `Progress`, `IDC_SIZEALL` → `Move`, `IDC_NO` → `NotAllowed`, `IDC_SIZEWE` → `EwResize`, `IDC_SIZENS` → `NsResize`, `IDC_SIZENESW` → `NeswResize`, `IDC_SIZENWSE` → `NwseResize`.
        - Any other id → `Default`.
        - So these keywords reach the app folded:
            - `all-scroll` as `Move`;
            - `no-drop` as `NotAllowed`;
            - `e-resize`, `n-resize`, `ne-resize`, `nw-resize`, `s-resize`, `se-resize`, `sw-resize` and `w-resize` as their axis.
        - Id 0 with a null handle is `None`.
        - The probe sent no change for the `context-menu` cell, which followed the `none` cell. That is unexplained.
    - **The script, for `Unnamed` (pending h):** cell, vertical-text, alias, copy, grab, grabbing, col/row-resize, zoom-in/out and `url()` come this way. The loop runs one script through `ExecuteScript` at the last point it sent the page, and notes the counter.
        - **The point:** `input::Pointer` gains that point, in physical px, recorded once at the top of `send_input` from any mouse event's `x` and `y`. There are two `MouseUp` arms, so one write there covers both. The script divides it by `window.devicePixelRatio`, as the right-click script in `input.rs` does, so page zoom is included.
        - **The lookup:** it walks `document.elementFromPoint`, descending into open shadow roots and into same-origin frames (offset by the frame's `getBoundingClientRect`), and returns `getComputedStyle(element).cursor`.
        - **The answer:** its last keyword is parsed to a `PageCursor` (a `url()` list ends in its fallback). If the counter moved since the script started, the answer is dropped, because a newer report already went out. Otherwise the parsed kind is sent. `Default` is sent for:
            - an `auto` answer;
            - a cross-origin frame;
            - an unknown keyword;
            - a script error;
            - a null result.
        - **What it can't recover:** the folds above (the 8 one-way resizes, `no-drop`, `all-scroll`), since those come with a named id and never reach the script. So d1's full set holds on WebView2 only up to those folds, whichever way h goes.
- **CEF:** `on_cursor_change` goes into the existing `wrap_display_handler!` in `nav_handler.rs` and returns 1 (handled). It matches the `cef_cursor_type_t` inside the `CursorType` wrapper it receives. The slot is a new `ViewDisplayHandler` field and a new parameter of `ViewDisplayHandler::new`, `ClientBuilder::build` and its caller in `main.rs`, as `SharedMuted` reaches `ViewLoadHandler::new` (`client.rs`). The loop takes the slot where it takes `nav_state.take_message()` (`main.rs`). The mapping, for all 50 values:

    | `CT_*` | `PageCursor` |
    |---|---|
    | `POINTER` | `Default` |
    | `CROSS` | `Crosshair` |
    | `HAND` | `Pointer` |
    | `IBEAM` | `Text` |
    | `WAIT` | `Wait` |
    | `HELP` | `Help` |
    | `EASTRESIZE`, `NORTHRESIZE`, `NORTHEASTRESIZE`, `NORTHWESTRESIZE`, `SOUTHRESIZE`, `SOUTHEASTRESIZE`, `SOUTHWESTRESIZE`, `WESTRESIZE` | `EResize`, `NResize`, `NeResize`, `NwResize`, `SResize`, `SeResize`, `SwResize`, `WResize` |
    | `NORTHSOUTHRESIZE`, `EASTWESTRESIZE`, `NORTHEASTSOUTHWESTRESIZE`, `NORTHWESTSOUTHEASTRESIZE` | `NsResize`, `EwResize`, `NeswResize`, `NwseResize` |
    | `COLUMNRESIZE`, `ROWRESIZE` | `ColResize`, `RowResize` |
    | `MIDDLEPANNING`, the eight `*PANNING` (east to west), `MIDDLE_PANNING_VERTICAL`, `MIDDLE_PANNING_HORIZONTAL` | `AllScroll` |
    | `MOVE` | `Move` |
    | `VERTICALTEXT`, `CELL`, `CONTEXTMENU`, `ALIAS`, `PROGRESS`, `NODROP`, `COPY`, `NONE`, `NOTALLOWED`, `ZOOMIN`, `ZOOMOUT`, `GRAB`, `GRABBING` | the keyword of the same name |
    | `CUSTOM` | `Default`: CEF passes the image, not the fallback keyword |
    | `DND_NONE`, `DND_MOVE`, `DND_COPY`, `DND_LINK` | `NoDrop`, `Move`, `Copy`, `Alias` |
    | anything else (the type is `#[non_exhaustive]`) | `Default` |

    Whether Chromium sends `CT_MOVE` for `all-scroll` is not yet run; the gate's first CEF run settles it.
- **Servo:** the per-tick drain of the shown view (`main.rs`) reads `webview.cursor()` (servo 0.8.0 `webview.rs:411`) and maps it 1:1 from `servo::Cursor`. No delegate method and no slot.
    - A new `WebView` starts at `Pointer`, the hand (`webview.rs:189`), so the first tick sends it. The re-entry move (below) makes Servo hit-test at once, and it reports `Default` over anything that isn't a link, so the hand shows only until that first hit test.
    - A view promoted to shown is compared on the next tick like any other, so it needs no special case.
- **WebKitGTK:** `mouse-target-changed` gives a hit-test result: a link maps to `Pointer`, an editable to `Text`, anything else to `Default`. The slot sits beside `pending_audio_playing` (`main.rs`). The signal's behaviour is inferred and is checked in its first WSL run.

### App (`crates/manifold`)

- **Storage:** `TabPayload` gains `cursor: PageCursor` beside `audio_playing` (`node.rs`). The seven literal sites take `Default::default()`: `bench.rs`, `card_kind.rs`, `debug/export/tests.rs`, `event_loop/view_ipc.rs`, `node.rs`, `session_sync/tests.rs` and `tabs/spawn_result.rs`. A respawn builds a new payload, and its host reports again. Sleep builds an `UnloadedTabPayload`, which has no such field.
- **Message arm:** `handle_view_message` stores the cursor on any tab, focused or not, beside the `AudioPlayingChanged` arm. The copy mirrors the engine's state.
- **Mapping:** one exhaustive `PageCursor → egui::CursorIcon` match, the only place that knows both types. It is 1:1, since egui 0.36.2 has all 35.
- **The pointer's position:** `page_input.cursor_pos` becomes `Option<(f64, f64)>` (physical px).
    - The `CursorMoved` arm sets it, the debug verbs' synthetic moves included, and a new `CursorLeft` arm clears it. `CursorLeft` falls to `_ => {}` today.
    - Its three readers already need a position: `last_pointer_point` (`frame.rs`), `on_mouse_input` and `on_wheel`. A press or wheel event only comes with the pointer inside, so they read it as present.
- **The press owner:** `page_input.press: Option<Press>` replaces `native_drag_tab`. `Press` is `Page(NodeId)` or `App`.
    - **Setting it:** the first press while no press is in progress sets it: `Page(focused)` if the press went to the page, else `App`. That covers a press on a popup, its padding, chrome or anything else egui draws.
    - **Clearing it:** the release of that same button clears it, and so does `on_window_focus(false)`.
    - **Its releases:** while it is `Page(tab)`, every button's release goes to that tab, wherever it lands. `native_drag_tab` did this for the left button only.
    - **Focus loss:** `on_window_focus(false)` with `Page(tab)` first sends that tab a `MouseUp` at the last point. A release lost to Alt+Tab would otherwise leave the host's held button set (`Pointer::left_held` in WebView2 `input.rs`), as `release_drag` already guards for link and card drags.
- **The rule (pending i):** `App::page_owns_pointer(&self) -> bool` holds when all of these are true:
    - the app shows Tab view, and no view transition runs;
    - `cursor_pos` is present and `pointer_in_content(pos)` holds;
    - the press decides it. With `Page(focused)` the rule holds, and with `App` or a `Page` of another tab it fails. With no press, it holds unless something egui draws above the background covers the point.
        - "Covers" is `egui_ctx.layer_id_at(pos / ppp)` with an order other than `Background`. It is the `covered` closure of `links/gestures.rs`, which this extracts into one helper used by both places.
        - **A Background panel inside content would count as page area.** It works today only because `pointer_in_content` already excludes the chrome panel. egui's own `is_pointer_over_egui` special-cases this with `root_ui_available_rect`.

    The point is the current one, and only the layer rects come from the last frame. So a move from chrome into content is judged where it lands. A press on popup padding owns the pointer for the app until its release, even after a drag onto content. A page drag-select keeps its moves across a popup.
- **Its users (pending i):**
    - **The `CursorMoved` arm:** it sends `MouseMove` when the rule holds, in place of `!consumed_by_egui && pointer_in_content`. Today a page gets moves, and shows hover effects, under an open menu, because `consumed` on a move is only `egui_is_using_pointer` (egui-winit 0.36.2 `lib.rs:356`).
    - **`on_mouse_input`:** a press goes to the page when the rule holds, in place of `consumed_by_egui` with its right and middle button bypass, which is deleted.
        - The bypass's comment blames egui-winit for reporting a right press as consumed everywhere. egui-winit 0.36.2 has no per-button case (`lib.rs:338-344`, `799-842`), so the cause is unverified. A stale `egui_is_using_pointer`, from a context menu, is a guess.
        - The press tests cover a right press just after a popup closes.
        - `side_button_nav` keeps `consumed_by_egui`, since it is app navigation, not page input.
    - **`on_wheel`:** it sends to the page when the rule holds.
    - **The cursor and re-entry**, below.
    - **The transition condition is new for moves:** the arm checks only `in_tab_view` today, so a page also stops getting moves during a view transition.
- **Applying it:** `App::sync_page_pointer(&mut self, out: &mut egui::PlatformOutput)` runs in `run_egui_frame` (`event_loop/frame.rs`) after `run_ui` returns and before `handle_platform_output`. The binding becomes `let mut output`, so the clone passed to `handle_platform_output` and the returned output both carry the change. When the rule holds, it writes the focused tab's mapped cursor into `out.cursor_icon`; otherwise it writes nothing.
    - **Why not `ctx.set_cursor_icon`:** the output was already taken out of the context when `run_ui` returned (egui 0.36.2 `end_pass`, `context.rs:2686`), so a call there would land in the next pass.
    - Every frame starts from egui's own cursor, so nothing needs resetting.
- **Re-entry:** `PageInput.hover_current: Option<NodeId>` names the tab whose hover is known to match the pointer. It is set when a `MouseMove` reaches a tab that is ready for input.
    - **Ready for input:** a live tab whose view has framed (`ViewTab::first_frame.framed()`) and has delivered a frame since the last `Resize` sent to it. `framed()` alone is sticky and size-blind (`FirstFrame`, `process_manager.rs`): a tab framed at card size and then shown in Tab view reads framed in the frame its `Resize` goes out, and CEF drops input before its first frame at Tab view's size (`probes.rs`, the wheel probe). So `ViewTab` gains one bool, cleared where `viewport.rs` sends `Resize` and set when a frame arrives.
    - **Clearing it:** whatever can change what lies under the pointer without a move clears it:
        - a frame where the rule fails;
        - a `Resize` sent to that tab;
        - a `Scroll` sent to the page;
        - that tab's loading flag going from true to false (`load_ended` in `view_message.rs`), so the move lands on the settled new document. That covers a click on a link, back and forward, a reload and Servo's swap to a new view on a load;
        - `handle_tab_spawn_result` installing a new payload. That covers respawn, engine swap, crash restart, restore and wake, since they keep the `NodeId`.
    - **Not covered:** keyboard scrolling (PageDown, Space, arrows), hash and `pushState` navigation that never loads, and anything the page changes by script. The next real move fixes them.
    - **The move:** when the rule holds, the focused node is a tab ready for input, and `hover_current` is not that tab, `sync_page_pointer` sends it one `MouseMove` at the current point. The engine re-derives hover and cursor.
    - **What it covers:**
        - a tab switch by keyboard, a popup closed by keyboard, the end of a transition, and a return to Tab view;
        - a new engine, once its first frame is up. Before that, CEF drops input (the wheel probe in `probes.rs`), so a move sent earlier would be lost and still marked as delivered;
        - a new page under a resting pointer once its navigation finishes loading;
        - content scrolled under a resting pointer. The move follows the `Scroll` in the host's queue, so the engine hit-tests after it scrolls. A smooth scroll that is still animating is caught only at its start.
    - It needs no hook at the 11 focus assignments.
    - A reset of the stored cursor would not do: the engine would not report again, because it never changed.
- **Debug:** `EXPORTSTATE` gains `page_cursor`: the focused tab's stored keyword when the rule holds, else `null`. The export computes it from the same rule and stored cursor `sync_page_pointer` reads, with no recorded state. So the gate proves the report and the rule end to end; the write into `cursor_icon` is proven only by the unit tests. The gate's `State` (`gate/src/state.rs`) gains a `page_cursor()` accessor.

## Checks

- **Protocol:** the wire-shape test as above, plus a round trip of every `PageCursor` value.
- **App unit tests,** each on `ctx.run_ui(input, |ui| app.build_ui(ui))` in Tab view with a fake-fed tab (`ViewTab::fake_fed`):
    - **Storage:** `ViewToHost::Cursor` through `drain_view_ipc` sets `TabPayload.cursor`.
    - **The rule holds:** over content.
    - **The rule fails:**
        - over a Foreground area placed on content;
        - during a transition;
        - after `CursorLeft`;
        - after a press on that area's padding, moved onto it, and also moved off it onto content, with no page event sent through to the release.
    - **The press owner:**
        - The rule holds over that area after a left or right press on content.
        - After `on_window_focus(false)`, it fails there and the tab got one `MouseUp`.
    - **First move:** a single `CursorMoved` from chrome into content sends one `MouseMove`.
    - **Press routing:** a right press on content reaches the page and one on a popup doesn't, with the bypass gone.
    - **`sync_page_pointer`:**
        - It sets `cursor_icon` when the rule holds and leaves it alone otherwise.
        - It sends one re-entry move after a focus change with the pointer on content, and none on the next frame.
        - It sends one after a `Scroll` and after the tab's loading flag goes from true to false.
        - It sends none to a tab whose view hasn't framed, and one once it has.
        - It sends none to a framed tab in the frame a `Resize` goes to it, and one after its next frame.
        - It sends one after a spawn result replaces the focused tab's payload.
- **Host unit tests:**
    - **WebView2:** the `IDC_*` table, and the keyword parser: `"url(x.png) 4 4, crosshair"` → `Crosshair`, `"grab"` → `Grab`, `"auto"` and garbage → `Default`.
    - **CEF:** the mapping over every value from 0 to 49.
    - **Every host's send-on-difference:** two equal reports send one `Cursor`.
- **Gate `cursor`:** a fixture page served from `http.rs` holds:
    - one cell per keyword;
    - a `url()` cell with a `crosshair` fallback;
    - a cell inside a same-origin `iframe` with `cursor: grab`;
    - an `<a href>` cell and an `<input>` cell, which WebKitGTK's hit test needs.

    **The stage:**
    - It starts with the `wheel` stage's preamble: wait for Tab view, then `WAITIDLE`. Input sent before the view's first frame at Tab view's size is dropped (`probes.rs`, the wheel probe).
    - It moves to each cell's centre and polls `EXPORTSTATE` `page_cursor` until it matches, with a deadline, since the report is asynchronous. Each poll re-sends the move, so a dropped move is retried.
    - Cells are ordered so that adjacent ones differ after folding, because hosts send only differences. The first cell (`text`) differs from every engine's initial cursor (`Default`; Servo's `Pointer`). The `context-menu` cell follows a non-arrow cell.
    - **WebKitGTK** asserts only its `<a href>` (`Pointer`) and `<input>` (`Text`) cells, visited alternately with a `Default` cell between them, since every other cell maps to `Default` and would match with no report at all. Its other rows are marked not asserted.

    The expectations are one table, keyed by engine and cell. Its first rows come from the probe and the sources. Rows not yet run are marked: CEF and Servo throughout, WebView2's `context-menu` and iframe cells, and WebKitGTK's two asserted cells. They are fixed on the first run of each engine, citing its run id.

    **The steps:** one `Step` per engine in `gate/src/all.rs`'s `STEPS` (`cursor`, `cursor-cef`, `cursor-servo`, `cursor-webkit`) at `Mode::Ui`, as `wheel` is.
    - All four use one stage, registered once as `Stage::work("cursor", ...)` in `gate/src/main.rs` beside `wheel`, and differ only in engine and env. The webkit step is `env: VIEWS=webkit` with `engine: Some("webkit")`, like `wheel-webkit`. The runner takes `SITE_HOST` from the caller's environment for webkit steps (`all.rs`).
    - These tests move with it: `the_readme_names_every_step` (README "Headless mode" lists the steps) and `ui_mode_keeps_the_store_free_steps_in_order`.

## End-state fit

- **New:**
    - In the protocol crate: `page_cursor.rs` (`PageCursor`) and `ViewToHost::Cursor`.
    - `crates/manifold-view-webview2/src/cursor.rs`, and the last point on `input::Pointer`.
    - The cursor arm in the CEF display handler, the `webview.cursor()` read in Servo's drain and the WebKitGTK signal wiring.
    - `ViewTab`'s framed-since-resize bool.
    - In the app:
        - `App::page_owns_pointer` and `App::sync_page_pointer`;
        - the `TabPayload.cursor` field;
        - `PageInput.hover_current`, and `PageInput.press` with its `Press` enum, replacing `native_drag_tab`;
        - the `CursorLeft` arm, and `cursor_pos` as an `Option`;
        - the gate `State::page_cursor()` accessor;
        - the shared `covered` helper.
    - `crates/gate/src/cursor.rs` with its fixture and per-engine `STEPS`.
- **Replaces (pending i):** the routing conditions of the `CursorMoved` arm, `on_mouse_input` and `on_wheel`.
- **Deletes:**
    - The right and middle button bypass in `on_mouse_input`.
    - `PageInput.native_drag_tab`, folded into `PageInput.press`.
    - The inline `covered` closure in `links/gestures.rs`, which moves to the helper.
    - `PARKED.md` "A page never changes the pointer" is replaced by a parked entry for image cursors (e1's trigger), and one for WebView2's `context-menu` if the gate confirms the probe.
- **Changelog:** a `PROTOCOL_VERSION` 10 → 11 notice line, and under Added, "the pointer shows the page's cursor".

## Risks

- **The script's lag (pending h):** WebView2's answer comes a few milliseconds after the change, so for that long the previous kind shows over the kinds it covers. The counter drops an out-of-date answer. A script that never answers, on a blocked or navigating page, leaves the previous kind until the next change.
- **The routing change (pending i):** presses, wheel and moves now use one position rule, where today they use egui's `consumed`.
    - A page gets no new moves or wheel under a popup. That is the intended fix, though the last hover stays (Non-goals, "A leave").
    - Anything that relied on egui consuming a press over content now goes to the page. The press tests pin the known cases.
- **Layer rects from the last frame:** a popup that opens in this frame does not yet cover its area for the event that opened it. Popups open on a press or a key, not on a move, so no page move is misrouted.
- **Engine values not yet run:** CEF's, Servo's and WebKitGTK's kinds come from source or memory. The gate table records what each engine's first run shows.
