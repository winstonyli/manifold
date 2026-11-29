---
status: active
---

# Custom window decorations Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the OS caption with three caption buttons at the right end of the existing 38 pt toolbar row, keeping drag, resize, snap and the snap-layouts flyout native on Windows.

**Architecture:** One new module, `window_frame`, owns the button layout, the stored rects of last pass's interactive widgets and a pure hit test `hit`. On Windows a subclass of the app window answers `WM_NCHITTEST` from `hit` and drives the maximize button's non-client hover and click; on Linux the same `hit` drives winit's `drag_window` and `drag_resize_window`. The DWM border is removed at creation, and the `WM_NCACTIVATE` caption code in `native_host/active.rs` is deleted.

**Tech Stack:** Rust, winit 0.30.13, egui 0.36.2, windows-sys 0.59, egui_phosphor.

**Spec:** `docs/superpowers/specs/2026-11-29-custom-decorations-design.md` (approved ah1; border decided ai1). The hit order, the stored rects and the button behaviour are as the spec's "The hit test", "What is stored" and "The caption buttons"; this plan does not restate them.

## Global Constraints

- No new `App` fields: `APP_FIELDS_MAX` is exact at 60 (`crates/gate/src/limits.rs:13`). Frame state lives in `window_frame` statics or egui temp data.
- No `ShowWindow`, `SendMessage`, `SetWindowPos` or other `WINDOW_CALLS` names outside the allowlist (`limits.rs:391`, `window_calls_stay_on_the_call_thread`): maximize and restore go through `PostMessageW(WM_SYSCOMMAND, SC_MAXIMIZE | SC_RESTORE)`, as `DefWindowProc` does for a native button.
- Code used on one platform only carries `#[cfg_attr(not(windows), allow(dead_code, reason = "..."))]` or its mirror, as `nc_active` does today; `cargo lint -j 8 -- -D warnings` passes.
- Files under 1,200 lines; tests in `window_frame/tests.rs` (`#[cfg(test)] mod tests;`).
- Every commit: `cargo fmt --all` and the lint; no `--no-verify`. Runs over a minute (`cargo unit`, the gate) go through `~/.claude/runs/run.ps1` (`-Kind probe` for tests, `-Kind gate` for the gate). Python, if used, only as `python -P f.py < /dev/null`.

## Review Focus

1. A view whose band is covered by a click-sensing egui region (graph canvas, panel resize handle, a central `interact`): the window would not drag. Test: Task 3 `every_view_leaves_a_caption_gap`.
2. Accessible names clashing with existing controls ("Close" is a node-menu and selection-bar item): debug commands find controls by name. Test: Task 3 `caption_button_names_are_unique`.
3. A press elsewhere released over maximize, or a press on it released after leaving: no toggle. Test: Task 4 `take_press_toggles_only_its_own_press`.
4. The top resize strip over close or a toolbar widget: the widget wins. Test: Task 1 `top_strip_yields_to_interactive`.
5. The gate's Tab walk and position clicks: the three buttons are new focusable controls in the band (`gate/src/state.rs:84` `bar_stops`), and the reserve narrows the 816 pt headless row. Expected: the gate still passes. Check: `gate ui` after Tasks 2 and 3.

## Files

- Create `crates/manifold/src/window_frame.rs`, `window_frame/win32.rs`, `window_frame/tests.rs`.
- Modify `main.rs`, `theme.rs`, `identity.rs`, `chrome_ui.rs`, `event_loop.rs`, `event_loop/frame.rs`, `native_host/active.rs`, `native_host.rs`, `native_host/tests.rs`, `telemetry.rs`, `crates/manifold/Cargo.toml`, `crates/gate/src/limits.rs`, `scripts/lift.ps1`, `PARKED.md`.

---

### Task 1: The hit test

**Files:** Create `crates/manifold/src/window_frame.rs`, `window_frame/tests.rs`; modify `main.rs` (`mod window_frame;` beside `mod theme;`), `crates/manifold/Cargo.toml` (add `Win32_UI_HiDpi` to windows-sys).

**Interfaces (Produces):**
- `pub(crate) enum Hit { Client, Caption, Maximize, Edge(winit::window::ResizeDirection) }` (`Debug, Clone, Copy, PartialEq, Eq`).
- `pub(crate) const BUTTON_WIDTH_POINTS: f32 = 46.0;` (Windows 11's caption button width).
- `pub(crate) fn button_rects(size: egui::Vec2, scale: f32) -> [egui::Rect; 3]`: minimize, maximize, close, left to right, flush right, each `BUTTON_WIDTH_POINTS * scale` by `CHROME_HEIGHT_POINTS * scale` from y = 0.
- `pub(crate) fn resize_border(scale: f32) -> f32`: Windows `GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)` with `dpi = (96.0 * scale).round()`; elsewhere `6.0 * scale`.
- `pub(crate) fn hit(size: egui::Vec2, scale: f32, maximized: bool, interactive: &[egui::Rect], point: egui::Pos2) -> Hit` (physical px, client coordinates; y < 0 is the top edge).

- [ ] **Step 0:** set this plan's front matter to `status: active`.
- [ ] **Step 1: Write the failing tests** (`const S: f32 = 1.5; let size = vec2(1200.0, 800.0); let b = resize_border(S);`, the button rects included in `interactive` since they are widgets):
  - `edges_and_corners`: `(1, 400)` → `Edge(West)`; `(1199, 400)` → `Edge(East)`; `(600, 799)` → `Edge(South)`; `(1, 799)` → `Edge(SouthWest)`; `(1, 1)` → `Edge(NorthWest)`; `(600, -1)` → `Edge(North)`; `(600, b - 0.5)` → `Edge(North)`.
  - `no_edges_when_maximized`: the same points maximized are not `Edge`; `(600, 1)` → `Caption`.
  - `buttons`: the centres of `button_rects(size, S)` → `Client`, `Maximize`, `Client`; again with `size = vec2(2560, 1392)` maximized, close's centre x within `BUTTON_WIDTH_POINTS * S` of 2560.
  - `band_and_interactive`: `r = Rect::from_min_size(pos2(100, 10), vec2(80, 40))`: `(300, 30)` → `Caption`; `(120, 30)` → `Client`; `(300, CHROME_HEIGHT_POINTS * S + 1)` → `Client`.
  - `top_strip_yields_to_interactive`: `r` from y = 0: `(120, 1)` → `Client`; close's centre x at y = 1 → `Client`; `(1199, 1)` over close → `Edge(East)` (only the top component yields).
  - `band_wide_scrim_leaves_buttons`: one rect over the whole band plus the buttons: maximize's centre → `Maximize`; `(300, 30)` → `Client`.
- [ ] **Step 2:** `cargo test -p manifold window_frame` fails to compile (`hit` undefined).
- [ ] **Step 3: Implement** the items above with a module doc (spec "Home"). Edges: west/east/north/south flags, north when `point.y < border`, north dropped when `point` is in any `interactive` rect, the remaining pair mapped to `ResizeDirection`; no flags fall through to the spec's rules 2-4.
- [ ] **Step 4:** the same command passes.
- [ ] **Step 5: Commit** `window_frame: the hit test and button layout`.

### Task 2: Stored rects and the toolbar row

**Files:** Modify `window_frame.rs`, `window_frame/tests.rs`, `identity.rs:141-171` (`controls_in`), `theme.rs:615-629` (`toolbar_panel`), `event_loop/frame.rs:78`.

**Interfaces:**
- Produces:
  - `pub(crate) fn widget_rects(ctx: &egui::Context) -> Vec<egui::WidgetRect>` in `identity.rs`: the walk `controls_in` does today (every layer, frontmost first, copied out of `ctx.viewport` because `to_global` locks the context), now shared; `controls_in` calls it.
  - `pub(crate) fn interactive_rects(ctx: &egui::Context) -> Vec<egui::Rect>` (pure): after `run_ui` (`prev_pass` is then the pass just finished, egui `context.rs:2745`), from `widget_rects`, those with `sense.senses_click() || sense.senses_drag()`, `identity::to_global(ctx, w.layer_id, w.interact_rect)`, kept if they intersect the band, times `ctx.pixels_per_point()`.
  - `pub(crate) fn update_interactive(ctx: &egui::Context)`: `*INTERACTIVE.lock() = interactive_rects(ctx)` over `static INTERACTIVE: Mutex<Vec<egui::Rect>>`, and `pub(crate) fn interactive() -> Vec<egui::Rect>`. Only the app and the subclass touch the static; tests use `interactive_rects` (parallel tests would race on it).

- [ ] **Step 1: Write the failing tests** (a bare `egui::Context`, `pixels_per_point = 1.0`, screen 800x600, two passes, assertions on `interactive_rects` after the second):
  - `label_in_toolbar_adds_no_rect`: a `toolbar_panel` holding `ui.label("Title")` → empty (covers the row's `ScrollArea` too: it senses drag only when its content overflows).
  - `button_adds_its_rect`: one `ui.button("x")` → one rect inside the band.
  - `clipped_widget_frees_band`: a row of buttons wider than the row → the last rect ends at or before the row's visible right edge (`interact_rect` is clipped).
  - `toolbar_reserves_buttons`: an 800 pt row with `ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.button("r"))` → that button's right edge ≤ `800 - 3 * BUTTON_WIDTH_POINTS`.
- [ ] **Step 2:** they fail.
- [ ] **Step 3: Implement** `widget_rects` (and switch `controls_in` to it), `update_interactive`, `interactive`. In `toolbar_panel`: `ui.style_mut().interaction.selectable_labels = false`; on the `ScrollArea`, `.scroll_source(ScrollSource { drag: DragScroll::Never, ..Default::default() })` and `.max_width((ui.available_width() - 3.0 * BUTTON_WIDTH_POINTS).max(0.0))`. In `run_egui_frame`, right after `run_ui`: `crate::window_frame::update_interactive(&ctx);`.
- [ ] **Step 4:** the tests pass; `cargo unit` through `run.ps1 -Kind probe -Name decorations-t2-unit` passes (a test that pinned a toolbar width is updated, not deleted, and named in the commit).
- [ ] **Step 5: Commit** `window_frame: store last pass's interactive rects; toolbar row reserves the caption buttons`.

### Task 3: The caption buttons and Linux drag

**Files:** Modify `window_frame.rs`, `window_frame/tests.rs`, `chrome_ui.rs:136-160` (`build_ui`), `event_loop.rs:290,343`, `event_loop/frame.rs`.

**Interfaces:**
- Consumes: `button_rects`, `hit`, `interactive`, `resize_border`.
- Produces: `pub(crate) fn caption_buttons(ctx: &egui::Context, window: Option<&winit::window::Window>)`: an `egui::Area` (`Order::Tooltip`, id `"caption_buttons"`, top-right) with three buttons at `button_rects(screen size, 1.0)`. Glyphs from `egui_phosphor::light`: `MINUS`; `SQUARE`, or `COPY` when maximized; `X`. Accessible names exactly `"Minimize window"`, `"Maximize window"` or `"Restore window"`, `"Close window"` (`WidgetInfo::labeled`, as `card.rs:1227`). Close fills red on hover. Maximize draws hovered when egui hovers it or, on Windows, `win32::max_hovered()` (Task 4; until then the `#[cfg(windows)]` term is a literal `false`, replaced in Task 4). Clicks, by pointer, keyboard or accesskit: minimize `window.set_minimized(true)`; maximize `window.set_maximized(!window.is_maximized())`; close sets the egui temp bool `Id::new("close_window")`.

- [ ] **Step 1: Write the failing tests** (`App::default()` through `build_ui`, as `popups/view_picker_tests.rs:15`; accesskit on, as `graph_ui/tests.rs:247`):
  - `caption_button_names_are_unique`: the three names each appear exactly once in the tree.
  - `buttons_above_foreground_area`: two passes with an `Order::Foreground` `Area` over the band and `caption_buttons` → `ctx.layer_id_at(close's centre)` is the `"caption_buttons"` layer (second pass: `layer_id_at` reads last pass's areas).
  - `every_view_leaves_a_caption_gap`: Graph view with cards, Graph view empty, Settings (`build_settings_page`'s test setup) and Tab view with one tab (build it as the existing Tab-view tests do; if none renders a tab headless, cover the three others and say so in the report): two passes, then `hit(.., &interactive_rects(&ctx), p)` is `Caption` for at least one `p` on the band's centre line.
- [ ] **Step 2:** they fail.
- [ ] **Step 3: Implement** `caption_buttons`, called at the end of `build_ui` (after `build_ui_inner`, so every view has it) with `self.window.as_deref()`. `fn take_close_request(&self) -> bool` on `App` (removes the `"close_window"` temp bool from `self.egui_ctx`), checked with `event_loop.exit()` (as `CloseRequested`) after both callers of `run_egui_frame`: `window_event` (`event_loop.rs:343`) and `draw_asked_frame`'s path (headless, where the gate can click it).
- [ ] **Step 4: Linux:** in `run_egui_frame`, `#[cfg(not(windows))]`, not headless, after `update_interactive`: with the pointer's latest position in physical px and `h = hit(size, ppp, window.is_maximized(), &interactive(), pos)`, on `primary_pressed()`: `Caption` within `click_count::MULTI_CLICK_TIME` and `MULTI_CLICK_SLOP` of the last `Caption` press (kept in a `static Mutex<Option<(Instant, Pos2)>>`, cleared on use) toggles maximized; otherwise `Caption` records the press and calls `drag_window()`. Not egui's `button_double_clicked`: egui sets it on release, which the window manager's drag grab swallows. `Edge(d)` with `primary_pressed()` calls `drag_resize_window(d)`; `Maximize` does nothing here (egui's button handles it). For `Edge(d)` set `output.platform_output.cursor_icon` to the matching `CursorIcon::Resize*`, as `sync_page_pointer` does (`event_loop/pointer.rs:121`).
- [ ] **Step 5:** tests pass; `cargo unit` (run.ps1, probe) passes; `cargo unit-linux` in WSL builds and passes (README "Linux"); `target/debug/gate.exe all LOG ui` (run.ps1 `-Kind gate`, detached, after the CLAUDE.md "Gate" build) passes. A gate failure from the new Tab stops or the narrower row is fixed in this task.
- [ ] **Step 6: Commit** `window_frame: caption buttons on every view; drag and edge resize on Linux`.

### Task 4: The Windows subclass and the deletions

**Files:** Create `window_frame/win32.rs`; modify `window_frame.rs` (`#[cfg(windows)] pub(crate) mod win32;`), `window_frame/tests.rs`, `event_loop.rs:55-80,120-127,418` (`resumed`, `on_resized`), `native_host/active.rs`, `native_host.rs:19`, `native_host/tests.rs:424-428`, `theme.rs:2,449,577-580`, `event_loop/frame.rs:339`, `telemetry.rs:9`, `Cargo.toml:61-62,74`, `gate/src/limits.rs:373`, `scripts/lift.ps1:447,469`, `PARKED.md`, the spec.

**Interfaces:**
- Consumes: `hit`, `interactive`, `button_rects`, `caption_buttons`.
- Produces:
  - `fn take_press(pressed: &AtomicBool, over_max: bool) -> bool` in `window_frame.rs` (platform-neutral so it tests everywhere; allow dead code off Windows): `pressed.swap(false) && over_max`.
  - `pub(crate) fn install(app: u64)` in `win32.rs`: `SetWindowSubclass` with the frame proc, and `DwmSetWindowAttribute(DWMWA_TRANSITIONS_FORCEDISABLED, 1)` moved from `native_host/active.rs` `hook::install`.
  - `pub(crate) fn max_hovered() -> bool` over `static MAX_HOVERED: AtomicBool`; `static MAX_PRESSED: AtomicBool`.

- [ ] **Step 1: Write the failing test** `take_press_toggles_only_its_own_press`: a fresh flag with `over_max` → false; set, `over_max` → true and the flag is cleared; set, `over_max = false` → false and cleared; set, cleared by a leave (`store(false)`), `over_max` → false.
- [ ] **Step 2:** it fails.
- [ ] **Step 3: Implement** `take_press`, `max_hovered`, `install`, and the proc:
  - `WM_NCHITTEST`: the point from `lParam` sign-extended (`(lparam & 0xffff) as i16`, `(lparam >> 16) as i16`) so monitors left of or above the primary work; `ScreenToClient`; `size` from `GetClientRect`; scale `GetDpiForWindow / 96`; `IsZoomed`; return the code for `hit(..)`: `HTCLIENT`, `HTCAPTION`, `HTMAXBUTTON`, or `HTLEFT`/`HTRIGHT`/`HTTOP`/`HTBOTTOM`/`HTTOPLEFT`/`HTTOPRIGHT`/`HTBOTTOMLEFT`/`HTBOTTOMRIGHT`.
  - `WM_NCMOUSEMOVE`: hovered = `wParam == HTMAXBUTTON`; on a change store it, call `TrackMouseEvent(TME_NONCLIENT | TME_LEAVE)` when it turned true, and `InvalidateRect(hwnd, null, 0)` (winit raises `RedrawRequested` from `WM_PAINT`). `WM_NCMOUSELEAVE`: both flags false, invalidate.
  - `WM_NCLBUTTONDOWN` on `HTMAXBUTTON`: set `MAX_PRESSED`, return 0 (no classic button drawn). `WM_NCLBUTTONUP`: if `take_press(&MAX_PRESSED, wParam == HTMAXBUTTON)`, `PostMessageW(hwnd, WM_SYSCOMMAND, if IsZoomed { SC_RESTORE } else { SC_MAXIMIZE }, 0)`; return 0 on `HTMAXBUTTON`, else forward.
  - Everything else: `DefSubclassProc`.
  - `resumed`: both branches `.with_decorations(false)` (the headless branch's own call goes); the real window also `.with_undecorated_shadow(true)` and `.with_border_color(None)` (`WindowAttributesExtWindows`, winit's `Color::NONE`, which is `DWMWA_COLOR_NONE`; ignored on Windows 10). After `native_host::install`, `#[cfg(windows)] crate::window_frame::win32::install(app)` (real window only: `owner_hwnd` is `None` headless).
  - Wire `win32::max_hovered()` into `caption_buttons`.
- [ ] **Step 4: Delete** (spec "What it deletes"; ruling: the `WM_NCACTIVATE` answer goes without a foreground trace. On Windows egui's focus is `app_active` (`frame.rs:64-67`), egui-winit's `WindowFocused` only clears held keys and modifiers, and a host taking the foreground already sends `WM_KILLFOCUS`, which raises winit's `Focused(false)` whatever `WM_NCACTIVATE` answers. If the user wants it confirmed, `lift.ps1 -Check ctrlclick` on request.)
  - `native_host/active.rs`: `APP_ACTIVE` and its store in `set_active`, `nc_active`, `refresh_caption` and its call, `caption_proc`, `SUBCLASS_ID`, the subclass and transitions calls in `hook::install` and their imports; module and `hook` docs updated. The `nc_active` test and its import in `native_host.rs`.
  - The `caption` trace target: the `Resized` trace in `on_resized` (`event_loop.rs:418`), its description in `telemetry.rs:9`, and `caption` in `lift.ps1`'s filter and notes (lines 447, 469).
  - The `active.rs` entry in `WINDOW_CALLS_ALLOWED` (`limits.rs:373`), which now matches nothing.
  - Stale title-bar wording: `theme.rs:2,449,577-580` (the `window_theme` deferral sentence; "winit owns the title bar" becomes the theme of the window's system parts), `frame.rs:339`, `Cargo.toml:61-62` (`apply_dark_titlebar`) and `:74` (the `Win32_UI_Shell` reason becomes the frame subclass).
  - `PARKED.md`: the "caption stays inactive after Alt+Tab" entry; the caption sentence of "A Ctrl+click's new host takes the foreground".
- [ ] **Step 5:** `grep -rn "nc_active\|refresh_caption\|APP_ACTIVE\|caption_proc\|\"caption\"\|title bar\|titlebar" crates/ scripts/ docs/ *.md` shows only intended lines; `cargo unit` and the lint pass (run.ps1); the gate at the tier `target/debug/gate.exe tier` advises passes (run.ps1 `-Kind gate`, detached; CPU load and Defender reported).
- [ ] **Step 6: Commit** `window_frame: native hit test on Windows; delete the WM_NCACTIVATE caption code`; then the spec and this plan to `status: done`.

### After the tasks (on request, foreground)

- The user's by-hand check (spec Checks): drag, double-click, every edge, Aero Snap, Win+arrows, the snap-layouts flyout and the maximize hover, Alt+Space, the border after Alt+Tab and Ctrl+click.
- The spec's `lift.ps1` frame check: a drag on the band moves the window, a drag on the right edge widens it. Not built by this plan: it is added only if the user asks for the run.

## End-state fit

| Change | Target | Replaces | Deletes |
|---|---|---|---|
| `Hit`, `hit`, `button_rects`, `resize_border`, stored rects, `caption_buttons`, `take_press`, Linux drag | `window_frame.rs` | the OS caption and its buttons | — |
| Shared widget walk | `identity::widget_rects` | the walk inside `controls_in` | — |
| App-window subclass (hit test, maximize hover and press), transitions attribute | `window_frame/win32.rs` | `caption_proc` and the subclass and transitions calls in `native_host/active.rs` | `nc_active` and its test, `refresh_caption`, `APP_ACTIVE`, `SUBCLASS_ID`, the `caption` trace target, the `active.rs` window-calls allowlist entry |
| Border removed, undecorated plus shadow | `event_loop.rs` `resumed` window attributes | the decorated window and its border | the headless branch's own `with_decorations(false)` |
| Button reserve, no drag-to-scroll, no selectable labels | `theme::toolbar_panel` | — | — |
| Close button exit | `event_loop.rs` `window_event`, beside `CloseRequested` | — | — |

The foreground hook stays in `native_host/active.rs`; `app_active` keeps its users (egui `raw_input.focused`, the hand-back). Nothing is parked by this plan; the `lift.ps1` frame check is on request, as the spec says.
