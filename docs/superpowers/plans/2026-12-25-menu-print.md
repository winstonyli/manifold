---
status: active
---

# Page menu, print, outside links and CEF scale (v0.15) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On WebView2 and CEF a page can be right-clicked, printed to a PDF card, and hand its mail, phone and app links to their programs, and a CEF page is drawn at the display's scale.

**Architecture:** The menu and the outside link are two new asks (`Ask::Menu`, `Ask::Launch`) on the page-ask system. Print is a request to the host and one reply, which becomes a PDF card. One small record on each tab (`Turn`) limits what a page may do outside itself, and one module (`outside.rs`) is the only code that opens a file or link in another program.

**Tech Stack:** Rust workspace; egui 0.36; `webview2-com` 0.39.1; `cef` 152.1.0; `windows` 0.62; the `gate` crate.

**Spec:** `docs/superpowers/specs/2026-12-24-menu-print-design.md`. It is the authority; this plan adds only file names, signatures, order and tests. Section numbers below are its Design sections.

## Global Constraints

- **Wire.** New variants go at the end of their enums (postcard encodes by position). `PROTOCOL_VERSION` goes 22 -> 23 once, in Task 5, with a history line in `lib.rs`. Every task that changes a message updates `messages/tests.rs`: `RECORDED_FOR_VERSION` (23), `RECORDED_FINGERPRINT` (the failing test prints it), the variant counts, `host_slot`/`view_slot` and one sample per new variant.
- **Size limits** (`crates/gate/src/limits.rs`, run by `cargo unit`). No production file over 1,200 lines; an allowlisted file must equal its entry; `App` has exactly 60 direct fields, so new app state goes into an existing group. Near the limit: `node_menu.rs` 1,112, `settings/page.rs` 1,127, WebView2 `main.rs` 1,045, `messages.rs` 1,026, `probes.rs` 1,019.
- **Tests.** None reads or writes the real `%APPDATA%\manifold`: `profile::content_dir()` is `None` under `cfg(test)`, so code that needs the folder takes it as a parameter, and tests pass `store::testutil::temp_dir`.
- **The user's machine.** No test and no headless run opens a program or changes the clipboard. The clipboard is shared with the user's own desktop, so no gate check picks Copy, Cut, Copy Image or a Copy Address row.
- **Page text** (link, selection, page title) is never logged; a log names a scheme at most (`scheme_for_log`).
- **No engine UI.** Every new hook answers in the host. A held engine handle is finished exactly once on every path.
- **Commits.** `cargo fmt --all` and `cargo lint -j 4 -- -D warnings` before each; `cargo unit -j 4` before each that touches Rust. `lint` and `unit` leave out CEF, Servo and WebKitGTK:
  - a task that edits `manifold-view-cef` also runs `cargo test -j 4 -p manifold-view-cef`;
  - a task that changes a protocol enum also runs `cargo check -j 4 -p manifold-view-servo` (the first one is a cold build of about 33 minutes; check free disk first) and checks `manifold-view-webkitgtk` in WSL as README "Building" describes.
- **Runs** over about a minute go through `~/.claude/runs/run.ps1` with `-Affinity CFF`. No source edit while a gate stage runs. Build before a stage: `cargo build -j 4 -p manifold -p manifold-view-webview2 -p manifold-view-pdfium -p gate`, plus `-p manifold-view-cef` and `target/debug/gate.exe sync-runtime-deps` for a CEF run. A stage runs on CEF with `VIEWS=cef`.
- **Python** only as `python -P file < /dev/null`, from a file written first.
- **Copy** (exact strings).
  - Section headers: `Link`, `Image`, `Text`, `Page`.
  - Rows: `Open in New Tab`, `Open in Another Jar...`, `Copy Link Address`, `Save Link`, `Open in <program>`, `Open Image in New Tab`, `Copy Image`, `Copy Image Address`, `Save Image`, `Undo`, `Redo`, `Cut`, `Copy`, `Paste`, `Select All`, `Search for "<first 30 characters>"`, `Back`, `Forward`, `Reload`, `Print`, `Inspect`.
  - Print toasts: `Saved as a PDF card`; `Couldn't print this page`; `Printing took too long`; `Nothing to print here` (no live page tab in focus); `<engine label> can't print`; `Press Ctrl+P to print the whole page` (a frame asked).
  - Launch box: `<host> wants to open <program>`, buttons `Block` and `Allow`. Launch toasts: `Links that start with <scheme>: can't be opened`; `No program is set up for <scheme>: links`.
  - No turn left: `This page tried to print or open a program on its own`.

## Review Focus

1. **A held engine handle left unfinished** on some exit (answer, withdrawal, navigation, crash, close): the page freezes or its next menu never comes. Pinned by the `Held` drop tests (Tasks 8, 9) and the `menu` stage's navigate-with-menu-open row (Task 8).
2. **A page acting without the user**: printing on load in a loop, opening mail from the page a link led to, or acting on a held key's repeats. Pinned by `turn.rs` tests (Task 6) and the `launch` stage's on-load rows (Task 11).
3. **A jar file that stops parsing** because a grant changed shape, which would drop its cookies. Pinned by `an_old_jar_files_grants_still_read` (Task 10).
4. **A late or forged `Printed`**: the wrong file becomes a card, or a file outside the content folder is deleted. Pinned by `a_reply_for_another_path_is_dropped` and `a_stray_reply_never_deletes_outside_the_folder` (Task 5).
5. **CEF input that never starts** because a cropped or rounded paint never equals the target, at any fractional scale. Pinned by the crop table (Task 2) and the `scale` stage.

## Rulings made while planning

The spec is silent or impossible to follow literally here. Each is mine, open to correction.

- **Gate check for Copy.** The spec's "pick Copy from the menu and paste it back" would overwrite the user's clipboard on every gate run. The stage picks **Select All** instead (Task 8, Step 6).
- **Program names when recording.** In tests and `--headless`, `outside::program` returns `Test Program` for every scheme except `nothing-handles-this`, so results don't depend on what the machine has installed. (On this one, `mailto:` is registered but no program is chosen, so in real use a mail link shows "No program is set up".)
- **Origin on CEF.** `on_before_browse` names the frame that navigates, not who asked, so a frame that sends the top page to `mailto:` counts as the page.
- **Refused list.** It also takes Chromium's `local+` prefix, which the spec does not name.
- **Mail and phone links from a frame** of another origin always get the box: the spec's step 3 is read as asking for the page's own origin in both of its cases.
- **A typed app link** (`zoommtg://..`) gets the box named after the page it was typed over; Task 1 parks it. A typed `mailto:` without `//` never reaches the engine: the address bar searches for it or adds `https://`, as today.
- **A stray `Printed` file** is removed only when it is an orphan `<id>.pdf` in the content folder. The spec says "its file removed"; taken literally, a host could delete any file.

---

### Task 1: Probe the engines (throwaway)

Answers the spec's five unproven items plus two found while planning. Host edits are made in the main tree, never committed, and reverted at the end.

**Files:** throwaway edits in `crates/manifold-view-webview2/src/`, `crates/manifold-view-cef/src/` and a scratch page; Modify: `docs/devlog.md`, `PARKED.md`.

- [ ] **Step 1: Probe each row headless, two runs a row**, and record the result.

| # | Question | If yes | If no |
|---|---|---|---|
| 1 | WebView2: with a `ContextMenuRequested` deferral held 60 s, do page timers run, and does the answer still work? | as designed | finish the event at once and run commands with `CallDevToolsProtocolMethod("Input.dispatchKeyEvent", commands: [..])`; leave Copy/Save Image and Save Link out of `can` |
| 2 | WebView2: do `saveImageAs` and `saveLinkAs` reach `DownloadStarting` with no window? | in `can` | leave them out of `can` |
| 3 | WebView2: the `Name` of the items for the nine commands (expected `undo`, `redo`, `cut`, `copy`, `paste`, `selectAll`, `copyImage`, `saveImageAs`, `saveLinkAs`) | use them | use the names read |
| 4 | WebView2: is `Location` equal to the sent `SendMouseInput` point at `RasterizationScale` 1.25? | use as is | multiply by the scale |
| 5 | CEF: does `download_image` of an image that needs a cookie succeed? | in `can` | leave `CopyImage` out of `can` on CEF |
| 6 | Outside links: `mailto:` on CEF; a `target=_blank` one on both; does WebView2 raise `NavigationStarting` for one? | see Task 11 | see Task 11 |
| 7 | Print, then navigate at once: does the reply come, and with success? | as designed | the 60 s lapse covers it |

- [ ] **Step 2: Save the patch, then revert.** `git diff > "$LOCALAPPDATA/claude-runs/manifold/2026-12-25-v015-probe/probe.patch"`, then `git restore` the edited files by name. Expected: `git status --short` shows only the devlog.
- [ ] **Step 3: Add the results to `docs/devlog.md`** beside the two v0.15 spike entries, and the spec's "Parked with this spec" items and the typed app link (Rulings) to `PARKED.md` (what, why, trigger, evidence, status). Set the spec and this plan to `status: active`. Commit `docs: v0.15 engine probes`. If row 1 or 4 came out "no", stop and tell the user before Task 8.

### Task 2: CEF at the display's scale

**Files:**
- Create: `crates/manifold-view-cef/src/scale.rs`; `crates/gate/src/asks/scale.rs`
- Modify: `crates/manifold-view-cef/src/{render_handler,input,input_gate,browser,main}.rs`; `crates/manifold/src/viewport.rs:19,101,141`; `crates/manifold/src/tab_view.rs:537,577`; `crates/manifold/src/event_loop/frame.rs:160`; `crates/manifold/src/event_loop.rs:443`; `crates/manifold/src/debug/{reader,verbs,tests}.rs`; `crates/gate/src/asks.rs`; the stale scale comments at `messages.rs:215-235`

**Interfaces:**
- Produces, in `scale.rs` (pure):

```rust
/// The size CEF is told, in CSS pixels: `target / scale`, rounded up.
pub fn view_size(target: (u32, u32), scale: f64) -> (u32, u32);
/// `target` when `painted` lies between it and the largest size rounding can give,
/// `ceil(ceil(target / scale) * scale)`, plus 1 unless `scale` is 1 (the engine rounds in `f32`), on both axes;
/// else `painted` unchanged.
pub fn cropped(painted: (u32, u32), target: (u32, u32), scale: f64) -> (u32, u32);
/// A surface pixel position as CEF's integer view position.
pub fn to_view(at: f64, scale: f64) -> i32;
```

- `InputGate::resized(&mut self, width: u32, height: u32, scale: f64)`: a change of scale alone also closes the gate.
- `HeadlessDebug.scale: Option<f64>`; `App::ppp()` returns it when set; `App::on_scale_factor_changed` becomes `pub(crate)`; verb `SCALE n` (finite, 0.5 to 4).

- [ ] **Step 1: Write the failing tests.** In `scale.rs`:

```rust
#[test]
fn a_rounded_up_paint_is_cropped_to_the_target() {
    for (scale, painted) in [(1.1, (801, 563)), (1.25, (800, 563)), (1.5, (801, 563)), (1.75, (802, 564))] {
        assert_eq!(cropped(painted, (800, 562), scale), (800, 562), "{scale}");
    }
    assert_eq!(cropped((961, 563), (960, 562), 1.2), (960, 562)); // 800 * 1.2 is just over 960 in f32
}
#[test]
fn a_stale_paint_is_not_cropped() {
    assert_eq!(cropped((801, 562), (800, 562), 1.0), (801, 562)); // scale 1 paints exactly
    assert_eq!(cropped((1024, 768), (800, 562), 1.25), (1024, 768));
    assert_eq!(cropped((799, 562), (800, 562), 1.25), (799, 562));
}
#[test]
fn the_view_is_never_smaller_than_the_target() {
    assert_eq!(view_size((800, 562), 1.75), (458, 322));
    assert_eq!(view_size((800, 562), 1.0), (800, 562));
}
#[test]
fn positions_are_divided_by_the_scale() {
    assert_eq!((to_view(125.0, 1.25), to_view(-3.0, 1.0)), (100, -3));
}
```

  In `input_gate.rs`: `a_change_of_scale_alone_holds_until_a_paint`. In `debug/tests.rs`: a `SCALE 1.25` sample, and `scale_must_be_finite_and_in_range` (rejects `0`, `NaN`, `5`). In `viewport.rs`, add `the_window_scale_is_read_in_one_place` on `src_scan::prod_texts()`: the files with `.scale_factor()` on a line not starting `//` are exactly `event_loop.rs` (egui-winit's start-up value), `viewport.rs` and `window_frame.rs` (Linux, has only the window).
- [ ] **Step 2: Run them; they fail** (missing functions). `cargo test -j 4 -p manifold-view-cef -- scale input_gate`; `cargo test -j 4 -p manifold -- scale`.
- [ ] **Step 3: Implement.** `SharedSize` holds the target size and the scale from `Resize.dpi_scale`. `view_rect` uses `view_size`; `screen_info` returns the scale; `on_paint` crops before `painted.set` and `offer_hinted`, keeping the original pitch and clamping the dirty rows to the cropped height. The four position casts in `input.rs` use `to_view`; the wheel passes the scale to `WheelUnits::convert`. Whenever a `Resize` brings a scale other than the stored one (the first on a scaled display does, with a new size), store it, call `notify_screen_info_changed()`, then `was_resized()`. `SCALE n` sets the override, calls `egui_ctx.set_zoom_factor(n / window scale)` (egui-winit reads the window itself, so `ppp()` alone does not reach egui), then `on_scale_factor_changed()`.
- [ ] **Step 4: Run them; they pass.**
- [ ] **Step 5: Add the gate check `scale`** (`Run::scale`, `EXPECT` row `("scale", [true, true, false, false])`): after `SCALE 1.25`, the page's `devicePixelRatio` beacon is 1.25, a click lands on a 20-pixel target, and a select list opens under its element. Click points add `round(38 * ppp)`, with `ppp` read from `EXPORTSTATE`, not the constant `CHROME_HEIGHT`. Run `gate.exe asks` with `VIEWS=webview2`, then `VIEWS=cef`. Expected: `asks: ok` twice.
- [ ] **Step 6: Commit** `CEF pages are drawn at the display's scale`.

### Task 3: Card controls in their own file (mechanical)

`card.rs` is at its ceiling (1,575), so the Print control cannot be added there.

**Files:** Create `crates/manifold/src/card/controls.rs`; Modify `crates/manifold/src/card.rs`, `crates/gate/src/limits.rs:18`

- [ ] **Step 1: Move, unchanged:** `CardControl` and its `impl` (`card.rs:411-457`), `del_verb`, `click_action`, `card_controls` (`:462-507`), `paint_card_control` and `paint_control_square` (`:710-~830`), `App::draw_card_controls` (`:1290-1330`, which becomes `pub(super)` so `card.rs` can still call it). Add `mod controls; pub(crate) use controls::*;` beside the existing re-exports, so no path outside `card.rs` changes.
- [ ] **Step 2: Set the `limits.rs` entry** to the new line count. Run `cargo unit -j 4`. Expected: pass, with no test edited.
- [ ] **Step 3: Commit** `Card controls move to card/controls.rs`.

### Task 4: The launcher, and Print on a PDF card

**Files:**
- Create: `crates/manifold/src/outside.rs`
- Modify: `crates/manifold/Cargo.toml` (`windows` feature `Win32_System_Registry`, which `ShellExecuteExW` needs), `main.rs` (`mod outside;`), `card.rs` (`CardView`, `card_view`), `card/controls.rs`, `node_menu.rs` (`NodeAction::PrintFile`, `apply_node_action`), `debug/reader.rs`, `debug/export.rs`, `crates/gate/src/limits.rs`

**Interfaces:**
- Produces:

```rust
pub(crate) enum Target { Pdf(PathBuf) }                                     // Task 7 adds `Link(String)`
impl App {
    /// The only way out to another program. Records the target instead under `cfg(test)` or `--headless`.
    pub(crate) fn open_outside(&mut self, target: Target);
}
```

- `HeadlessDebug.opened: Vec<String>`, exported by `EXPORTSTATE` as `"opened"`. `CardView.printable: bool`: a PDF node whose `node_file_path` (`reveal.rs:56`) is present.

- [ ] **Step 1: Write the failing tests.** `outside.rs`: `opening_in_a_test_records_it`; `only_a_pdf_path_is_opened_as_paper` (`x.exe`, `x` and `x.pdf.exe` open nothing and toast `Couldn't open this file`; `x.PDF` opens). `card/tests.rs`, copying `card_controls_list_each_cards_buttons...`: `a_pdf_card_with_a_file_has_a_print_button`, and one without a file has none. `limits.rs`, copying `catch_unwind_lives_only_in_the_worker_pool`: `only_outside_rs_opens_programs` (`ShellExecute` in production lines only in `manifold/src/outside.rs`).
- [ ] **Step 2: Run them; they fail.** `cargo test -j 4 -p manifold -- outside card::`
- [ ] **Step 3: Implement.** Windows: `ShellExecuteExW` with `SEE_MASK_NOASYNC`, a null verb and no parameters, on a short-lived thread that initialises COM as apartment-threaded, so a slow program start never blocks the event loop; a failure logs the scheme and error code. Elsewhere: `xdg-open` with one argument. `CardControl::Print` uses `egui_phosphor::light::PRINTER`, tip `Print`.
- [ ] **Step 4: Run them; they pass. Commit** `A PDF card can be opened in its program for paper`.

### Task 5: Ctrl+P saves the page as a PDF card

**Files:**
- Create: `crates/manifold/src/print.rs` + `print/tests.rs`; `crates/manifold-view-webview2/src/print.rs`; `crates/manifold-view-cef/src/print.rs`; `crates/gate/src/asks/print.rs`
- Modify: protocol `messages.rs`, `lib.rs`, `messages/tests.rs`; `process_manager.rs` (`ViewTab.printing`, three literals; `Tag::Print` at `:131`, `:182`); `caps/pattern.rs`; `event_loop/view_message.rs`; `event_loop/fetchers.rs:62`; `shortcuts.rs:25,54,113,293,311`; `popups/dropdowns.rs:649-650`; `process_manager/view_io.rs` (`Print` is essential); the four hosts' `HostToView` matches; `debug/verbs.rs`, `debug/tests.rs`; `gate/src/state.rs:27`; `gate/src/shots/tab_actions.rs:8,18,22`; `crates/manifold/Cargo.toml` (`Win32_Globalization`)
- Delete (each item with its doc comment): `start_print_to_pdf` (`node_ops.rs:166-189`); `debug/reader.rs:207-214`; the PDF arms of `handle_screenshot_result` (`event_loop/frame.rs:279-320`) and their doc lines, with tests `a_failed_print_capture_clears_the_pdf_target` and `an_ordinary_screenshot_never_takes_a_pdf_target`; `pdf.rs` `write_image_as_pdf` with its page constants, unused imports and module doc (`pdf::render` stays); `settings/page.rs:72,380-383,703-708` and the comment at `:350`; the `PRINTTOPDF` verb and sample

**Interfaces:**
- Consumes: `CardControl::Print` (Task 4), for the by-hand check only.
- Produces:

```rust
// protocol
pub enum Paper { A4, Letter }
HostToView::Print { path: String, paper: Paper }
ViewToHost::Printed { path: String, error: Option<String> }
// ViewTab
pub(crate) printing: Option<Printing>,
pub(crate) struct Printing { id: NodeId, path: PathBuf, title: String, since: Instant }
// App, print.rs
pub(crate) fn print_focused(&mut self);                                     // Ctrl+P, Tab actions, PRINT: calls `print_tab`
pub(crate) fn print_tab(&mut self, tab: NodeId);                            // the menu row, window.print()
fn print_into(&mut self, tab: NodeId, dir: Option<&Path>, now: Instant);
pub(crate) fn printed(&mut self, tab: NodeId, path: &str, error: Option<String>, dir: Option<&Path>);
pub(crate) fn lapse_prints(&mut self, now: Instant);                        // each frame, beside sweep_page_asks
fn paper_for_region(region: &str) -> Paper;
```

- [ ] **Step 1: Write the failing tests** in `print/tests.rs`, with `live_tab`, `sent` and `temp_dir`:
  - `ctrl_p_asks_the_host_for_a_pdf_named_by_the_cards_id`: the peer gets `Print` with `<dir>/<id>.pdf`; a second call sends nothing.
  - `an_engine_without_print_toasts` (Servo); `nothing_to_print_toasts` (a note in focus; a sleeping tab; no content folder).
  - `a_printed_page_becomes_a_child_pdf_card`: the file holds `%PDF-1.7`; the card has the allotted id, the tab as parent, the page's title as name and no `source_url`; toast `Saved as a PDF card`.
  - `a_bad_file_or_an_error_makes_no_card`: the file is gone; toast `Couldn't print this page`.
  - `a_reply_for_another_path_is_dropped`: the pending print stays, and that file is removed.
  - `a_stray_reply_never_deletes_outside_the_folder`: a path in another folder, one with `..`, a `.txt`, and the file of an existing card all survive.
  - `a_print_lapses_after_a_minute`: at 61 s it is gone with a toast, and Ctrl+P works again.
  - `paper_follows_the_region`: `US`, `CA`, `MX` give Letter; `GB`, `JP` and an empty string give A4.

  In `shortcuts.rs`, the reference row reads `("Ctrl+P", "Print the page")`.
- [ ] **Step 2: Run them; they fail.** `cargo test -j 4 -p manifold -- print::`
- [ ] **Step 3: Implement the protocol and the app.** `Shortcut::PinToggle` becomes `Shortcut::Print`; the chord table keeps its 24 entries. The Pin row loses its key text, and a `Print` row with `Ctrl+P` is added. `pin_shortcut` stays for the selection bar and `TOGGLEPIN`. The file check is `content::read_head` then `content::passes(ContentKind::Pdf, ..)`; the card is placed as `insert_download_node` places one (`node_store.rs:216`), through `insert_pdf_node_with_id`. A stray file is removed only if `content::owned_content_file(dir, ..)` holds for its own stem as an id, its extension is `pdf` and no node has that id. The region is `GetLocaleInfoEx(LOCALE_NAME_USER_DEFAULT, LOCALE_SISO3166CTRYNAME)`; off Windows, the part after `_` in `LC_ALL`, `LC_PAPER` or `LANG`.
- [ ] **Step 4: Implement the hosts.** WebView2: `ICoreWebView2_7::PrintToPdf` with settings from `ICoreWebView2Environment6::CreatePrintSettings`, page size in inches (A4 8.27 x 11.69, Letter 8.5 x 11), header and footer off. CEF: `BrowserHost::print_to_pdf` with the same sizes and `display_header_footer: 0`. Both send exactly one `Printed`, including when the call itself fails. Servo and WebKitGTK ignore `Print`.
- [ ] **Step 5: Run the tests; they pass.** Also `cargo test -j 4 -p manifold-view-protocol`.
- [ ] **Step 6: Add the gate check `print`** (`EXPECT` row, both engines): `PRINT` on a page holding a known word yields a PDF card whose exported state has the tab as parent, and whose file's text holds the word. The gate reads it with the workspace's `pdfium-render` and `pdfium-auto`, set up as `manifold-view-pdfium` does (new dependencies of `crates/gate`). In `tab_actions.rs`, `TAB_ACTIONS_PIN` becomes `Pin` and the check drives `TOGGLEPIN` only. Run `asks` on both engines and the `shots` stage that covers Tab actions.
- [ ] **Step 7: Commit** `Ctrl+P saves the page as a PDF card`.

### Task 6: A page's turn, and `window.print()`

**Files:**
- Create: `crates/manifold/src/turn.rs`; `crates/manifold-view-protocol/src/print_script.js`
- Modify: `node.rs` (`TabPayload.turn`), `tabs/spawn_result.rs:88` and the test literals; `event_loop/pointer.rs:208`; `event_loop.rs:488-523`; `viewport.rs:213`; `trail/nav.rs:93`; `shortcuts.rs:364`; `debug/verbs.rs:344,348` (`TYPE`, `KEYPAGE`); `print.rs`; `event_loop/view_message.rs`; protocol `messages.rs`, `lib.rs`, `messages/tests.rs`; WebView2 `ask.rs:182-228,321`, `main.rs:335,629`; CEF `render_process_handler.rs:267`, `client.rs:126-143`

**Interfaces:**
- Produces:

```rust
/// What a page may do outside itself: one thing for each time the user acts on its tab.
pub(crate) struct Turn { left: bool, input: Option<(Instant, String)> }
impl Turn {
    pub(crate) fn new(opened_here: bool) -> Self;
    /// The user loaded, reloaded or went back or forward. Clears `input`.
    pub(crate) fn renew_by_load(&mut self);
    /// The user pressed the mouse or a fresh key on the committed page `page`.
    pub(crate) fn renew_by_input(&mut self, page: &str, now: Instant);
    /// Uses the turn. `None`: there was none. `Some(true)`: a press or key within `GESTURE_WINDOW`
    /// renewed it and `page` is still the page it was on.
    pub(crate) fn spend(&mut self, page: &str, now: Instant) -> Option<bool>;
}
// protocol
ViewToHost::PrintRequested { frame: bool }
```

- `App::spend_turn(&mut self, tab: NodeId, now: Instant) -> Option<bool>` toasts the no-turn text with `queue_toast_once` when `None`. Task 10 uses it. `GESTURE_WINDOW` is re-exported from the protocol crate's `lib.rs`.

- [ ] **Step 1: Write the failing tests.** In `turn.rs`: `a_turn_is_used_once`; `input_on_this_page_is_asked_for_within_the_window` (`Some(true)` at 4 s, `Some(false)` at 6 s); `the_next_page_is_not_asked_for` (input on `/a`, spent on `/b`, gives `Some(false)`); `a_restored_tab_starts_without_one`; `a_load_renews_but_is_not_asked_for`. In `event_loop/pointer/tests.rs` or beside `page_key`: `a_held_keys_repeats_do_not_renew`, `a_release_or_a_scroll_does_not_renew`. In `session_sync/tests/`: `a_synced_navigation_does_not_renew`. In `print/tests.rs`: `a_page_prints_once_per_turn`, `a_page_in_the_background_does_not_print` (its turn is kept), `a_frames_print_only_toasts`, `the_users_print_leaves_the_turn`.
- [ ] **Step 2: Run them; they fail.** `cargo test -j 4 -p manifold -- turn print:: renew`
- [ ] **Step 3: Implement.** `send_input` becomes `&mut self` and renews on `MouseDown`. `page_key` renews on a press whose code is not already in `page_input.keys_down`; `TYPE` and `KEYPAGE`, which bypass it, renew the same way. `load_url`, `send_nav_action` and the reload shortcut call `renew_by_load`; `session_sync/remote.rs:137`, the theme reload (`event_loop/frame.rs:391`), wake and swap do not. At spawn, `Turn::new(!purpose.lands_existing())`. The script is `(post) => { window.print = () => post("print"); }`, installed beside `SELECT_SCRIPT` in every frame of both hosts; each host routes the line `print` before its select parser, with `frame` true from a child frame. WebView2's `ask::register` has no sender, so it also returns a queue that `main.rs` drains and sends, as `pending_popup` is.
- [ ] **Step 4: Run them; they pass.** Extend the `print` gate check: a page that calls `print()` on load in a new tab gives one card, and calling it from a timer three more times gives none. Run `asks` on both engines.
- [ ] **Step 5: Commit** `A page's own print works, once per user action`.

### Task 7: The menu ask: protocol and app

Raised by tests only until Task 8; `ContextMenuLink` keeps working until Task 9.

**Files:**
- Create: `crates/manifold-view-protocol/src/outside_scheme.rs`; `crates/manifold/src/page_asks/menu.rs` + `menu/tests.rs`; `crates/manifold/src/page_asks/launch.rs` (`refused_scheme` only)
- Modify: protocol `messages.rs`, `ask_table.rs`, `lib.rs`, `messages/tests.rs`; `process_manager/asks.rs:36,55`; `page_asks.rs:112,149`; `event_loop/pointer.rs`; `tabs.rs:523`; `shortcuts.rs:364,486`; `outside.rs`; `debug/export.rs:121`; the `Answer` matches at WebView2 `ask.rs:352` and CEF `ask.rs:233`

**Interfaces:**
- Consumes: `open_outside`, `Target` (Task 4); `print_tab` (Task 5).
- Produces:

```rust
// protocol
pub enum PageCommand { Undo, Redo, Cut, Copy, Paste, SelectAll, CopyImage, SaveImage, SaveLink } // Copy, Eq
Ask::Menu { at: (f64, f64), link: Option<String>, image: Option<String>, selection: String, can: Vec<PageCommand> }
Answer::Do(PageCommand)
pub const URL_CAP: usize = 10_000;
/// The scheme, lowercased, of a URL that belongs to another program; `None` for one a page keeps.
pub fn outside_scheme(url: &str) -> Option<String>;
// app, menu.rs
enum Act { Do(PageCommand), OpenTab(String), PickJar, OpenInJar(Option<NodeId>), Copy(String), Launch(String),
           Back, Forward, Reload, Print, Inspect }
struct Row { label: String, act: Option<Act> }                              // `None`: a section header
struct Env { program: Option<String>, back: bool, forward: bool, jars: bool, print: bool, devtools: bool }
fn rows(ask: &Ask, env: &Env) -> Vec<Row>;                                  // pure
pub(crate) struct MenuUi { row: Option<u32>, jars: bool }                   // AskUi::Menu(MenuUi)
// app, elsewhere
pub(crate) fn click_page(&mut self, id: NodeId, at: egui::Pos2, button: MouseButton); // pointer.rs: down, then up
pub(crate) fn spawn_tab_in_jar(&mut self, opener: NodeId, url: &str, jar: Option<NodeId>) -> NodeId;
pub(crate) fn reload_tab(&mut self, id: NodeId);                            // the shortcuts call these with the focused tab
pub(crate) fn open_devtools(&mut self, id: NodeId);
pub(crate) fn refused_scheme(scheme: &str) -> bool;                         // launch.rs
// app, outside.rs (here, with their first caller: unused items fail the lint)
Target::Link(String)
/// The program that opens `scheme:` links; `None` when none is set up.
pub(crate) fn outside_program(&self, scheme: &str) -> Option<String>;
/// Quotes, spaces and control characters as %XX; everything else unchanged.
fn escaped(link: &str) -> String;
```

- [ ] **Step 1: Write the failing tests.**
  - Protocol: `outside_scheme` over this table: `mailto:a@b.c`, ` MailTo:x` (leading space, mixed case), `zoommtg://x` and `ftp://h/` are outside; every scheme in the spec's list, `not a url` and an empty string are `None`. `a_menu_url_over_the_cap_is_left_out` (10,001 characters gives `None`; 10,000 stays). `a_menu_admits_only_what_it_can_do` (`Do(Copy)` with `can: [Paste]` becomes `Cancel`). Add `Menu` to `policy_rows_for_todays_kinds` as transient.
  - `outside.rs`: `a_link_is_escaped` (`mailto:a b"c\n` gives `mailto:a%20b%22c%0A`; `%20` stays `%20`).
  - `menu/tests.rs`, on `rows`: `a_link_alone_has_only_the_link_section`; `an_image_link_shows_link_then_image`; `an_outside_link_offers_its_program_and_its_address` (exactly two rows; with no program or a refused scheme, only the address); `a_text_box_shows_what_the_engine_can_do`; `a_plain_page_shows_the_page_section`; `print_and_inspect_need_their_tags`; `no_jars_no_jar_row`; `a_long_selection_is_cut_in_the_search_row`; and over all of the above, `every_menu_has_a_row_to_pick`.
  - `menu/tests.rs`, drawn with `rig`, `raise`, `draw` (the first and last become `pub(crate)` in `page_asks/tests.rs`): `picking_a_command_answers_it`; `picking_an_app_row_cancels_then_acts` (the peer gets `Cancel`, and a tab opens on the opener's jar and engine); `another_jar_swaps_the_rows_and_opens_there`; `a_right_click_outside_cancels_then_clicks_the_page` (the peer gets `Answer(Cancel)`, `MouseDown(Right)`, `MouseUp(Right)` in that order, at that point); `a_left_click_outside_or_escape_only_cancels`; `a_menu_at_the_panes_edge_still_opens`; `a_refused_link_is_not_opened`.
- [ ] **Step 2: Run them; they fail.** `cargo test -j 4 -p manifold-view-protocol -- outside menu`; `cargo test -j 4 -p manifold -- page_asks::menu`
- [ ] **Step 3: Implement.** `build_page_menu` in `menu.rs` turns `rows` into `SelectItem`s for `page_list`, anchored on a 1-point square at `at`, clamped into the pane (a zero-size anchor would cancel). After a `Some(None)` result, if the frame had a secondary click inside the pane and outside the list (its rect is `ctx.memory(|m| m.area_rect(area_id))`), it calls `click_page` after answering. `AskUi::Menu` gets its own arm in `build_page_dialogs` (a missing one fails silently) and in `page_ask_state` (`kind: "menu"`, `at`, `items`, `row`). `OpenTab`, `OpenInJar`, image and search rows go through `page_tab_url_allowed` with the toast texts now in `build_context_menu` (`node_menu.rs:692`). Jar rows come from `jar_menu(id)`, `Inherit` first; the row is hidden when the engine lacks `Tag::Jars`. `Copy` uses `ctx.copy_text`. `outside_program` uses `AssocQueryStringW(ASSOCF_IS_PROTOCOL, ASSOCSTR_FRIENDLYAPPNAME, scheme)`; on Linux it returns the scheme's name. `AskTable` sets an over-cap `link` or `image` to `None`, cuts `selection` at `MESSAGE_CAP`, and drops repeats from `can`. `refused_scheme` is a set: `afp applescript data disk disks file hcp ie.http javascript mk ms-help nntp res shell vbscript view-source vnd.ms.radio` (Chromium's `kDeniedSchemes`, `chrome/browser/external_protocol/external_protocol_handler.cc`, linked in a comment), `ms-msdt search search-ms ms-cxh ms-cxh-full`, any single letter, and any scheme starting `local+`.
- [ ] **Step 4: Run them; they pass. Commit** `The app can draw a page menu`.

### Task 8: WebView2 raises the menu

**Files:**
- Create: `crates/manifold-view-protocol/src/hold.rs` (exported from `lib.rs`; CEF uses it in Task 9); `crates/manifold-view-webview2/src/ask/menu.rs`; `crates/gate/src/asks/menu.rs`
- Modify: WebView2 `ask.rs` (`Handle::Menu`, `answer`, `withdraw_all_then`, `register`), `main.rs:242-262,347,460,676`, `input.rs:48,152-163,181,210-240,288`; `crates/gate/src/asks.rs`; the spec's "Checks" line on Copy

**Interfaces:**
- Produces: protocol `hold.rs`: `pub struct Hold<F: FnMut(Option<i32>)>`, `complete(self, chosen: Option<i32>)`, and a `Drop` that finishes an unfinished one with `None`. WebView2 `ask/menu.rs`: `Held`, a `Hold` over the args and the deferral plus the item ids, with `complete(self, answer: &Answer)`; `pub fn register(webview: &ICoreWebView2, asks: &Asks) -> Result<(), webview2_com::Error>`.

- [ ] **Step 1: Write the failing tests** on pure parts: `item_names_map_to_commands` (the names from Task 1 row 3; an unknown name maps to nothing) and, in `hold.rs`, `a_hold_finishes_once` (complete then drop calls once; drop alone calls once with `None`).
- [ ] **Step 2: Run them; they fail.** `cargo test -j 4 -p manifold-view-webview2 -p manifold-view-protocol -- menu hold`
- [ ] **Step 3: Implement.** `register` adds the `ICoreWebView2_11::add_ContextMenuRequested` handler and then calls `SetAreDefaultContextMenusEnabled(true)`; until then `main.rs` keeps it false. The handler calls `SetHandled(true)` first, then reads the target and items. `can` is the enabled items whose names map. `Do(cmd)` sets `SelectedCommandId` to that item's id. Delete the `elementFromPoint` script and its state; the two right-button `MouseUp` arms become one.
- [ ] **Step 4: Run them; they pass.**
- [ ] **Step 5: Add the gate check `menu`** (`EXPECT` row `("menu", [true, true, false, false])`; Task 9 turns on CEF, so until then run `VIEWS=webview2` only). Rows: `MOUSEDOWN`/`MOUSEUP x y right` on a link shows `kind: "menu"` with the link rows; Select All on the page's text makes the page report its selection; a second right-click elsewhere replaces the first menu; a page that cancels `contextmenu` shows none; a navigation with the menu open clears it, and the next right-click works.
- [ ] **Step 6: Change the spec's Checks line** from "pick Copy from the menu and paste it back" to "pick Select All from the menu and read the page's selection (a gate run must not touch the user's clipboard)". Commit `WebView2 pages have a right-click menu`.

### Task 9: CEF, Servo and WebKitGTK raise the menu; the link menu goes

**Files:**
- Create: `crates/manifold-view-cef/src/menu.rs`
- Modify: CEF `ask.rs` (`CefAsk::Menu`, `end_taken`, `answer`), `client.rs`, `browser.rs`, `main.rs`, `Cargo.toml` (`arboard` 3.6, already in the lockfile, only if Task 1 row 5 was yes); Servo `ask.rs`, `views.rs:90-95,121,315-327` (its `context_menu_link` field goes), `main.rs:261`; WebKitGTK `ask.rs`, `input.rs:14-70,132`, `main.rs:318-329,486,634`
- Delete (each item with its doc comment; the lines say where it starts): CEF `context_menu_handler.rs`; protocol `ContextMenuLink` (`messages.rs:852`) with its test slots and sample; app `view_message.rs:253-269`, `ContextMenuState` (`popups/menus.rs:6`) and `:143-144`, `build_context_menu` (`node_menu.rs:693`, not the `impl App {` above it), `tab_view.rs:407,419,431-432`, `tabs.rs:577,679`; comments at `viewport.rs:18`, `render_process_handler.rs:13`, `messages.rs:921`

**Interfaces:**
- Consumes: `Ask::Menu` (Task 7); `Hold` (Task 8).
- Produces: `CefAsk::Menu(menu::Held)`, where `Held` wraps a `Hold` whose finish cancels the `RunContextMenuCallback`, and carries the `Frame`, the `BrowserHost` and the two URLs (the answer path has no browser argument).

- [ ] **Step 1: Write the failing tests** in CEF `menu.rs`: `edit_flags_map_to_commands` (`CAN_COPY | CAN_PASTE` gives `[Copy, Paste]`); `a_link_can_be_saved_and_an_image_saved_or_copied` (if Task 1 row 5 was no: only saved, and Step 3 has no Copy Image code); `the_point_is_scaled_to_surface_pixels` (`(100, 40)` at 1.25 gives `(125.0, 50.0)`).
- [ ] **Step 2: Run them; they fail.** `cargo test -j 4 -p manifold-view-cef -- menu`
- [ ] **Step 3: Implement CEF.** `run_context_menu` raises the ask and returns 1. Every answer first cancels the callback; then an edit command runs through the `Frame`'s own method, Save Link and Save Image through `start_download`, and Copy Image through `download_image`, then `arboard`.
- [ ] **Step 4: Implement Servo and WebKitGTK:** where they send `ContextMenuLink` today they raise `Ask::Menu` with that point and link, `can: []`, and nothing elsewhere. Servo's handle dismisses its control on any answer, and `Event::Hide` withdraws it. Name WebKitGTK's variant `PageMenu`: its `Menu` is the select's.
- [ ] **Step 5: Delete the link menu** (list above). `rg "ContextMenuLink|ContextMenuState|build_context_menu" crates` and `rg elementFromPoint crates/manifold-view-webview2` print nothing (WebKitGTK still finds its link by that script).
- [ ] **Step 6: Run the tests, then `asks`** on WebView2, CEF and Servo. Expected: `asks: ok`, with the `menu` check on the first two and one more row in it: after `SCALE 1.25` the menu's anchor in `EXPORTSTATE` is the click point.
- [ ] **Step 7: Commit** `CEF pages have a right-click menu, and the old link menu is gone`.

### Task 10: Outside links: protocol, verdict and grants

**Files:**
- Modify: protocol `messages.rs`, `ask_table.rs`, `messages/tests.rs`; `jar.rs:79-105,502-515`; `page_asks.rs`; `page_asks/launch.rs` + `launch/tests.rs`; `page_asks/permission.rs`; `process_manager/asks.rs`; `node_menu.rs:82,150-165,352,874,1087`; `debug/verbs.rs:866`; `debug/export.rs:121`; the grant tests in `jar/tests.rs`, `jar/defs/tests.rs`, `node_menu/tests.rs`, `permission/tests.rs`

**Interfaces:**
- Consumes: `spend_turn` (Task 6), `refused_scheme` and `outside_scheme` (Task 7), `open_outside` (Task 4), `outside_program` (Task 7).
- Produces:

```rust
Ask::Launch { url: String, origin: String }                                 // policy: front_only, bound
/// `None` when `outside_scheme(url)` is `None` or `url` is over `URL_CAP`. The only way a host makes one.
impl Ask { pub fn launch(url: &str, origin: &str) -> Option<Ask>; }
#[serde(untagged)] pub(crate) enum GrantKind { Permission(PermissionKind), Launch(String) }  // in this order
enum Verdict { NoProgram, Refused, Drop, Open, Ask }
struct Facts<'a> { scheme: &'a str, program: bool, own_origin: bool, grant: Option<bool>, turn: Option<bool> }
fn verdict(f: &Facts) -> Verdict;                                           // pure, the spec's four steps
```

- [ ] **Step 1: Write the failing tests.**
  - Protocol: `a_launch_is_only_for_an_outside_url_within_the_cap`.
  - `verdict` as a table: refused scheme gives `Refused`; no program `NoProgram`; `grant: Some(false)` gives `Drop`; `turn: None` gives `Drop`, even with a remembered Allow; Allow on the page's own origin gives `Open`, from another origin's frame `Ask`; `mailto` and `tel` with `Some(true)` give `Open`, with `Some(false)` give `Ask`, from another origin's frame `Ask`; `zoommtg` with `Some(true)` gives `Ask`.
  - `launch/tests.rs`: `a_clicked_mail_link_opens_and_a_second_needs_another_click`; `allow_opens_and_is_remembered_for_the_scheme_only`; `block_is_remembered_and_leaves_the_turn`; `a_frame_of_another_origin_gets_no_remember_tick`; `a_launch_in_a_hidden_tab_is_refused_unseen`; `a_box_whose_tab_moved_opens_nothing`; `a_refused_link_toasts_once`.
  - `jar/tests.rs`: `an_old_jar_files_grants_still_read` (the literal JSON of a jar saved today with `"kind":"Camera"`), and a launch grant round-trips.
  - `node_menu/tests.rs`: Site Permissions lists `open zoommtg: links` and forgets it, and no host gets a `Revoke`.
- [ ] **Step 2: Run them; they fail.** `cargo test -j 4 -p manifold -- launch grant jar::`
- [ ] **Step 3: Implement.** `pre_answer`'s `Launch` arm looks up the grant first and spends the turn only if the scheme is not refused, has a program and is not blocked, then acts on the verdict; only `Ask` queues. `AskTable` cuts `origin` as it does other asks' origins and never cuts `url`, which `Ask::launch` has bounded. The box is its own `AskUi::Launch` with an arm in `for_ask`, `build_page_dialogs` (`build_launch_ask` in `launch.rs`; without the arm the box never draws and the tab stays blocked) and `page_ask_state` (`kind: "launch"`). It reuses `guarded_dialog`, the permission box's remember checkbox and `Choice`. `GrantKind` is not `Copy`: callers clone. `FORGETGRANT` takes a permission's name or a scheme.
- [ ] **Step 4: Run them; they pass. Commit** `Outside links are a site permission`.

### Task 11: The hosts raise outside links

**Files:**
- Create: `crates/manifold-view-webview2/src/ask/launch.rs`; `crates/gate/src/asks/launch.rs`
- Modify: WebView2 `ask.rs` (`Handle::Launch`, `register`, the `NavigationStarting` handler at `:146`), `main.rs:631`; CEF `ask.rs` (`CefAsk::Launch`), `nav_handler.rs:339`, `browser.rs:881`, `life_span_handler.rs:48`; `event_loop/view_message.rs:143`; `crates/gate/src/asks.rs`

- [ ] **Step 1: Write the failing test** in CEF `nav_handler.rs`: `an_outside_link_is_classified_before_the_frame_check`, on a pure `fn step(url: &str, frame_origin: &str, main: bool) -> Step` (`Outside(Option<Ask>)`, `Frame`, `Main`) that `on_before_browse` matches on. `Outside(None)`, a URL over the cap, is cancelled and raises nothing.
- [ ] **Step 2: Run it; it fails.** `cargo test -j 4 -p manifold-view-cef -- outside`
- [ ] **Step 3: Implement.** WebView2: `ICoreWebView2_18::add_LaunchingExternalUriScheme`, `SetCancel(true)` first, then the ask with `InitiatingOrigin`. If Task 1 row 6 found that `NavigationStarting` fires for an outside link, its `withdraw_all` handler skips those. CEF: `on_before_browse` classifies before its non-main-frame return, `withdraw_passkeys` and the nav label, raises the ask and returns 1. A new-window request with an outside URL raises the ask instead of `OpenTabRequested`: in WebView2 at the drain (`main.rs:631`, where `asks` is in scope), in CEF at `browser.rs:881`. The answer needs no engine call.
- [ ] **Step 4: Run it; it passes.**
- [ ] **Step 5: Add the gate check `launch`** (`EXPECT` row, both engines). Rows: a clicked `mailto:` appears in `opened`; one on load shows the box, and Block opens nothing; one in a background tab does neither; a clicked `ms-msdt:` is never in `opened`; Enter (`KEYPAGE`) on a focused `mailto:` link opens it; a `target=_blank` `mailto:` opens nothing in a new tab. If WebView2 stays silent for a scheme this machine has no program for, use one Windows always registers (`ms-settings:`) for the box rows, and say so in the stage's output.
- [ ] **Step 6: Run `asks` on both engines. Commit** `Mail, phone and app links open their programs`.

### Task 12: Docs and the whole check

**Files:** `README.md` (the `gate asks` paragraph, line 190), `PARKED.md:218,224`, `messages.rs` docs, `docs/superpowers/specs/2026-11-22-native-hosting-design.md:71`, `docs/superpowers/specs/2026-11-15-page-asks-design.md:101`, the spec's front matter

- [ ] **Step 1: Update the docs.** Narrow `PARKED.md:224` to Servo and drop the menu from `:218`. Grep the docs for `Print to PDF`, `ContextMenuLink`, `1.0` device scale and `Ctrl+P`. `ROADMAP.md` stays until the tag.
- [ ] **Step 2: Run the full gate** through `run.ps1 -Kind gate` as `CLAUDE.md` "Gate" gives it (`full`), detached, with a watcher. Expected: every stage passes; report CPU load and Defender.
- [ ] **Step 3: Set the spec and this plan to `status: done`. Commit** `docs: v0.15 menu and print is built`.
- [ ] **Step 4: Hand the user the by-hand list** (it takes the screen or the clipboard, so it is theirs to start): the menu over a page shown as the engine's own window; Copy, Cut, Paste and Copy Image; Save Link and Save Image; a real mail program; paper from a PDF card.

---

## End-state fit

| Change | Final home | Replaces | Deletes |
|---|---|---|---|
| Menu rows and actions | `page_asks/menu.rs` | `build_context_menu` | `ContextMenuState`, `Fading` field, Escape chain entries |
| Menu events | host `menu.rs` files | two page scripts, CEF's link-only handler | `context_menu_handler.rs`, `PendingContextMenu`, `ContextMenuLink` |
| One-time finish of a held handle | protocol `hold.rs` | nothing (new; two users) | - |
| Print | app and host `print.rs` | the screenshot PDF | `start_print_to_pdf`, `write_image_as_pdf`, its Settings button, `PRINTTOPDF` |
| A page's turn | `turn.rs`, on `TabPayload` | nothing (new; print and links share it) | - |
| Link verdict, refused list | `page_asks/launch.rs` | the dropped-popup log line, for outside links | - |
| What counts as outside | protocol `outside_scheme.rs` | nothing (new; hosts and app share it) | - |
| Opening programs | `outside.rs` | nothing (new) | - |
| Grants for links | `GrantKind` in `jar.rs` | `Grant.kind: PermissionKind` | - |
| Card buttons | `card/controls.rs` | their place in `card.rs` | about 280 lines of `card.rs` |
| CEF scale | `scale.rs`, `input_gate.rs` | the pinned 1.0 | direct `scale_factor()` readers |

**Guards added:** `only_outside_rs_opens_programs`, `the_window_scale_is_read_in_one_place`, and the lowered `card.rs` ceiling.
