---
status: active
---
# Native hosting of the focused WebView2 tab: implementation plan

> **For agentic workers:** Phases 1 and 3 run under superpowers:subagent-driven-development, one task at a time (Sonnet implementers and reviewers, `model` set on every dispatch; Opus only for the final whole-branch review); Phase 2's spikes run inline, each behind a foreground ask. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The focused WebView2 tab, alone in the pane, is composed by DWM from its own host window, so typing reaches the screen in 18-19 ms instead of 35.

**Architecture:** The host window is created owned by the app, `WS_POPUP`, layered and click-through. The app decides each frame whether it is lifted (`native_host::lift`) and where its holes go. A window-call thread moves the window, cuts its region and hands the foreground over, so the UI thread never calls into a host window. The keyboard goes to whichever window owns it under a per-frame rule. Chords the page must not get come back to the app as `ViewToHost::AppKey`.

**Tech Stack:** Rust; winit 0.30, egui 0.36.2; `windows-sys` 0.59 (app, gate), `windows` 0.62 and `webview2-com` 0.39.1 (host); PowerShell probe harness.

**Spec:** `docs/superpowers/specs/2026-11-22-native-hosting-design.md` (approved 2026-11-22, l1; i1 window-call thread, j1 unbounded events channel, No transitions for §5). Decided 2026-11-22: m1 (`app_wants_keyboard` is a text field, modal, or a pending focus request), o1 (keep `produces_text`), p1 (AppKey queues in `NativeHost.app_keys`).

## Global Constraints

- Phase 1 lands on `main`. Spikes run on throwaway branch `spike/native`, never merged. Phase 3 runs on branch `native-hosting` from `main` (README "Branches").
- CLAUDE.md's formatting, lint, layout-limit and profile rules apply. Near their limits: `process_manager.rs` is at 1,163 of 1,200 lines; `struct App` is at `APP_FIELDS_MAX` = 60. `App::default()` has no window, so everything added is inert there.
- Every run that takes the foreground (spikes, keylat, foreground-watch, `lift.ps1`, a gate stage on the real desktop) needs the user's go-ahead each time, smoke runs included.
- Spike and acceptance builds use `%LOCALAPPDATA%\cargo-targets\manifold-native`. Any `cargo build`, `cargo unit` or `cargo lint` expected to pass a minute (all of Steps 4's full runs; Servo, CEF, WebKitGTK, gate) goes through `run.ps1` after a disk check, and only when no other session holds that `target/` (LONG_RUNS.md); filtered `cargo unit -- <filter>` runs stay bare; subagent briefs repeat the python and wrapper rules.
- `App` methods that `native_host` defines for other modules (`place_native`, `tab_of_hwnd`, `note_foreground`, `apply_handover`, `page_modifiers`, `release_page_keys`) are `pub(crate)`.
- Line refs are as of f1d9ddb7; resolve by symbol.
- Protocol: one bump, `PROTOCOL_VERSION` 15 → 16, all in Task 5. New variants go last. The four control-protocol hosts (CEF, Servo, WebKitGTK, WebView2) rebuild; PDFium speaks only the render protocol.
- Commit trailer: the attribution line given to the executing session. No push, tag or app version bump.
- Before merging: `target/debug/gate.exe all LOG full`, through the wrapper, detached (CLAUDE.md "Gate").

## Review Focus

1. **A page loads or plays, or a hand-over arrives late, while another application is in front:** nothing manifold owns takes the foreground (Tasks 6, 7, 8, 12; Task 3's shown host by Task 12's `foreground-watch -Behind`).
2. **The foreground host dies while it holds the keyboard:** the foreground returns to the app and typing reaches it (S2, Tasks 8, 11).
3. **Ctrl+Tab between two lifted tabs, quickly and repeatedly:** the new host gets the keyboard; no hand-over lost or doubled (Task 9).
4. **A key held across a hand-over:** no key stays down in the page or in winit (app to host: Task 9; host to app: Task 11's `ctrl-k`).
5. **Minimize and restore while a host holds the foreground:** no host shows outside the pane; the keyboard returns to the host without a click (Tasks 8, 9, 11).

## End-state fit

| Change | Target location | Replaces | Deletes |
|---|---|---|---|
| Unbounded events channel | `process_manager.rs`, `process_manager/view_io.rs` | the `sync_channel(EVENTS_CAP)` reader channel | `EVENTS_CAP` and its doc lines, `fake_fed`'s `SyncSender` type |
| Probe harness | `scripts/lift.ps1`, `scripts/g2checks.ps1`, `scripts/s5-desk-probe.ps1` | the session-scratchpad copies | deleted 2026-11-25 (spikes done): `lift.ps1`'s spike-only checks (behave, accel, gate, s1, altspace, handover, caption, hold, restore, winkeys, suspend, focus), their helpers, pages and the C# members only they used, the spike `-HostPixel`, and `scripts/lift-logtail-check.ps1`; kept: `trials`, `frame`, `ct`, `framect`, `place`, `steal`, `placesteal` |
| Host window final form, wndproc | `manifold-view-webview2/src/window.rs` | the off-screen `WS_OVERLAPPEDWINDOW` window | `create_hidden_window` (becomes `create_host_window`), `hide_from_taskbar` unless S1 finds a taskbar button, the "never foreground" comments, the `HOST_SLEEPS` entry for `window.rs` |
| Owner HWND at spawn | `host_env.rs` (`ENV_OWNER_HWND`), `process_manager::spawn_tab`, `tabs.rs::spawn_tab_async`, `NativeHost.app_hwnd` | nothing (new) | `cursor_point`'s own HWND lookup |
| Page scale from the app; pumping retry | host `main.rs` (Resize arm, `retry_while_busy`) | WebView2's monitor-derived scale; `thread::sleep(pause)` | the sleep, its `HOST_SLEEPS` entry (`limits.rs:208`) |
| `KeyCode` +9, `APP_CHORDS`, `app_claims_chord` | `manifold-view-protocol/src/messages.rs`, new `chords.rs` | `claims_chord` and the `mods`/`key`/`codes` columns in `shortcuts.rs` | `claims_chord`, `CTRL_SHIFT`, `claims_chord_before` and its test |
| `Window`, `AppKey`, `ForegroundToApp` | protocol, `view_message.rs`, host `main.rs` | nothing (new) | nothing |
| `lift`, holes, window-call thread, `app_active`, keyboard owner | new `crates/manifold/src/native_host.rs` + `native_host/`; state in `PageInput.native` | winit `Focused` as the Windows focus-loss trigger | the `Focused` arm's `on_window_focus` call on Windows when not headless |
| Watchdog | new `native_host/watchdog.rs` | nothing (new) | nothing |
| Stages on the input desktop | `gate/src/main.rs` (`Stage::on_input_desktop`), `gate/src/desktop/switched.rs` (switched desktop, watchdog, real-input void) | `focus-loss`'s relaunch onto the private desktop, and running on the user's own desktop | nothing |
| Host chords | new `manifold-view-webview2/src/accel.rs` | WebView2's browser accelerators | nothing |
| Painter guard; visible launch form; `native` stage | `gate/src/limits.rs`, `instance.rs`, new `native.rs`, `state.rs`, README | nothing | nothing (`launch_forms.rs:11` gains a pointer to `gate native`) |
| Docs | PARKED "Native hosting" and "Input fidelity gaps", `docs/decisions/2026-11-04-taskbar-hiding-window-styles.md`, `gate/src/focus.rs` header, `on_window_focus` doc, `2026-10-07-link-gestures-design.md`, README's `gate focus-loss` paragraph (`README.md:216`), PARKED "Resizing shows a stretched old frame" (WebView2 now reads `dpi_scale`), spec (§2 `lift` signature at spec:112, its cfg(windows) sentence at spec:109, §6 EXPORTSTATE line at spec:250) | stale lines | stale lines |

---

## Phase 1: groundwork that stands alone (lands on `main` before the spikes)

### Task 1: Unbounded events channel

**Files:**
- Modify: `crates/manifold/src/process_manager.rs:333-338` (`fake_fed`), `:807-818` (`spawn_reader_thread` doc and channel); `process_manager/view_io.rs:26-28`
- Test: `crates/manifold/src/process_manager/tests.rs`
- Also: spec and plan front matter `status: active`; PARKED "Native hosting" status line → `active, plan docs/superpowers/plans/2026-11-22-native-hosting.md`

**Interfaces:**
- Produces: `fake_fed(kind: ViewKind) -> (ViewTab, FakePeer, mpsc::Sender<ViewToHost>)`.

- [x] **Step 1: Invert the existing test** `an_app_that_stops_draining_stops_the_reader_and_loses_nothing` (`tests.rs:267-290`, which asserts the bound) into `an_app_that_stops_draining_never_stops_the_engine`: same feed (1,000 × 65 KB `Cookies`), but wait with a 20 s deadline (`std::time::Instant`, as the neighbouring tests spell it) until `written == N`, then receive all N in order. Doc: "The events channel is unbounded (native hosting §1): an app that stops draining never stops the reader or the engine, and no message is lost." Delete `still_at` if nothing else uses it.
- [x] **Step 2: Run** `cargo test -p manifold an_app_that_stops_draining` → FAIL (the engine stalls near the 256-slot cap).
- [x] **Step 3: Replace both `mpsc::sync_channel(view_io::EVENTS_CAP)` with `mpsc::channel()`**, retype `fake_fed`, delete `EVENTS_CAP` and its doc lines, reword the "survey E3" doc on `frames_never_queue_on_the_events_channel` (`:142`), and rewrite the reader's doc: frames go to `frame` (newest wins); everything else goes through an unbounded channel, so the reader never waits and an engine's pipe write always finishes. The inverted test is the guard: any bound brought back fails it.
- [x] **Step 4: Run** `cargo unit -j 8 -- process_manager view_ipc view_message reenter` → PASS; `grep -rn "EVENTS_CAP\|SyncSender" crates/` → no hits.
- [x] **Step 5: Commit** `process manager: unbounded events channel (native hosting §1)`.

### Task 2: Commit the probe harness

**Files:**
- Create: `scripts/lift.ps1`, `scripts/g2checks.ps1`, copied from `%LOCALAPPDATA%\manifold-spike-g2\src\` (the dot-source already uses `$PSScriptRoot`; `lift_spike.rs` there is S1's starting patch).
- Modify `scripts/lift.ps1`: header (a fork of `keylat.ps1` for the native hosting spikes; every mode takes the foreground); `-Verdict <passes>/<trials>` prints `VERDICT pass k/n` and exits 1 below the bar. A trial passes when its check returns `$true`, meaning every assertion line it prints holds; S2's checks are asserted: a new `handover` check returns `$true` only when every S2 pass condition holds in the trial (it subsumes the printing-only `accel` and `focus`). Each spike's new check is a `Check-<name>` function returning one, with its name added to the `-Check` `ValidateSet` (`lift.ps1:42`) and to the page map (`:335`): `handover`, `hold` and `restore` get a page logging every keydown and keyup, `enumwin` and `suspend` reuse `lat2`.

- [x] **Step 1:** Copy, add the header and `-Verdict`.
- [x] **Step 2: Verify** `powershell -NoProfile -Command "Get-Help scripts/lift.ps1 -Parameter Verdict"` names the parameter (parse only, no launch).
- [x] **Step 3: Commit** `scripts: native hosting probe harness (lift.ps1, from the keylat/overlay surveys)`.

---

## Phase 2: spikes (throwaway; ends in a recorded go/no-go)

Task S*n* runs the spec's spike *n*. Every spike runs on `spike/native` in worktree `../manifold-native-spike`, builds into the Global Constraints target dir and launches through the wrapper (`-Kind probe`, `-Priority Normal`); start the wrapper from the main checkout (its `-Command` changes into the worktree) so the rows land in main's `docs/runs.md`, committed with the go/no-go. **Each run takes the foreground: ask the user before every launch.** `lift.ps1` always needs `-Build <name>=<exe>`. Spikes 2 and 6 pass at `-Verdict 20/20`; a hang over 2 s fails.

### Task S1 (stop): owned, `WS_POPUP`, layered host still captures and draws

- [x] **Result (2026-11-23): pass, default branch (no taskbar button, so `hide_from_taskbar` goes).** Patch on `spike/native`; runs in `docs/runs.md`.
  - Trials `2026-11-23-s1-trials-10` (`-Timed`, lease held, total 17.8%, CPU 8/9 2.0/4.4%, Defender off; `-Order cap,park,lift,lift,park,cap`, 13 per launch, 0 timeouts): input-to-photon median cap 33.7 ms, parked 33.9 ms (park minus cap +0.2 ms), lifted 17.0 ms. The app presented at the same rate in every arm (42.3-45.8 presents/s, display change median 16.7 ms throughout, from `presentmon.csv`), so the parked and lifted rates are within 10% of `cap`. The cap build writes no capture-frame log, so the capture frame rate was compared through the app's presents only. The lifted 17 ms is the native-presentation evidence; `-HostPixel` was not run.
  - `-Check s1` (`2026-11-22-s1-check-5`):
    - capture frames per 2 s: 105-113 lifted, parked by the off file, and covered by Ctrl+K;
    - hosts owned (exstyle `08080020`); the listing rule is false for every host; the taskbar UIA scan finds no host button; after the app minimizes, hosts are hidden and not iconic;
    - after restore, the first capture frame arrives in 12-23 ms (one frame is 17 ms) and the host is back in 70 ms.
    - The Alt+Tab list can't be read: neither UIA client sees below the switcher's XAML island (it read once in 6 launches), so it isn't asserted (fe7957a6).
  - Headless, unowned: `gate smoke` passes (`2026-11-22-s1-smoke-2`).
  - Seen and not asserted: clicking a lifted host makes it the foreground (every lift spike since 2026-11-19 did this; it is S2's subject). A parked host near a 100% monitor reads at scaled coordinates from a system-DPI-aware process; whether it gets a DPI change is for S3.
- [x] **Patch:** `create_host_window(owner)` with the spec §1 styles; the app sets `ENV_OWNER_HWND` (unset when headless); every frame the app moves the host over the pane, and parks it at (-32000, -32000) when a transition, split, graph view or any non-background egui layer covers the pane (`%LOCALAPPDATA%\manifold-spike-g2\src\lift_spike.rs` holds the earlier version).
- [x] **Run:**
  - `lift.ps1 -Check gate -Build lift=<spike exe>`, and `-Check trials -Build cap=<main exe>,lift=<spike exe> -Order cap,lift,lift,cap -Trials 13 -PresentMon` (launched `-Timed`): capture frame rate parked and lifted within 10% of `cap`, pixels correct; `-HostPixel` at the pane shows the lifted window presenting the page natively.
  - The unowned headless form under `gate smoke`.
  - New check `enumwin`: an EnumWindows dump per host pid while Alt+Tabbing and minimizing: no host in Alt+Tab or on the taskbar; other tabs' parked hosts stay non-iconic and out of Alt+Tab after the app minimizes.
  - Frames after restore: the first within two frames.
- [x] **Branch:** a taskbar button keeps `hide_from_taskbar`.

### Task S2 (stop): foreground hand-over and the host's keyboard

- [x] **Result (2026-11-23): pass, no branch taken.** Patch 5874a5eb on `spike/native`, check `-Check handover` (5dafca08); runs in `docs/runs.md`.
  - `2026-11-23-s2-handover-20b`: `VERDICT pass 20/20`, cpu 21%, Defender off. Per trial 26 chords (the 24 rows' `codes`, numpad twins, Alt+Left and Alt+Right) each went host → app (`AcceleratorKeyPressed` handled it, `SetForegroundWindow(owner)` true) and back to the host; 540 accelerator and 520 `MoveFocus Ok` lines, none missing; Escape reached the page and was not handed over (20/20); the hook reported the host (20/20); Alt+F4 closed the app through the host (10/10 even trials); killing the host left the foreground on the app (10/10 odd trials).
  - The earlier `-20` run passed 19/20: in trial 12 a `RemoteApp` window of another program took the foreground mid-trial, and the thread rightly did not take it back.
  - The 250 ms hold must be timed from the hook's edge: timed by the thread's 50 ms poll, 70 of 151 hand-backs came early (as soon as 1 ms), because a host turn shorter than one poll went unseen and the old stamp carried over. Stamped by the hook, 688 of 688 took 250-2217 ms (median 253). This confirms spec §3's rule as written (the hold starts at the hook's edge, Task 9); only the spike's poll-timed stand-in was wrong.
  - What activates the host on a forwarded press: `SendMouseInput` (WM_ACTIVATE inside it, every trial), as f2 found.
  - Alt+Space reaches the owner as `WM_SYSCOMMAND 0xf100`, but no window menu opens (0/20). The app window keeps `WS_CAPTION | WS_SYSMENU` (style `16cf0000`). Today's app opens it 4/4 when it is the foreground (`s2-altspace-base2`, `-Check altspace`; the first baseline sent the press to the host, since the launch click leaves even an unlifted host foreground, f2). So posting `SC_KEYMENU` to a background owner is not enough: lifting loses Alt+Space's window menu until the host hands the foreground over first. Resolved by a1 (spike 923553f5, `2026-11-24-a1-handover-20b`, 18/20 with both failures outside foreground steals): `PostToOwner` first calls `SetForegroundWindow(owner)` when the host is the foreground; the menu then opens 20/20 and stays open 20/20, Alt+F4 10/10, host death 10/10. The hand-back must also wait out menu mode (`GUI_INMENUMODE`): one Escape leaves the app in menu-bar mode (flags `0xc`), and only a second ends it, after which the hand-back lands 20/20.
- [x] **Patch on S1:** a window-call thread calling `SetForegroundWindow(host)`; the host calling `SetForegroundWindow(owner)` after keyboard-only input; `AreBrowserAcceleratorKeysEnabled(false)` with an `AcceleratorKeyPressed` logger; `WM_SETFOCUS` → `MoveFocus` and a `WM_ACTIVATE` logger; an app-side `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` logger; wndproc posts `WM_CLOSE` / `WM_SYSCOMMAND` to the owner.
- [x] **Run** `-Check handover` with `-Verdict 20/20`. Pass when each hand-over direction lands; `AcceleratorKeyPressed` fires for every key in the `codes` of each of today's 24 `shortcuts.rs` `CHORDS` rows (hard-coded in the spike), Escape and Alt+Left; `MoveFocus` runs on every host foreground edge; the hook reports the host; Alt+F4 and Alt+Space reach the owner; killing the foreground host leaves the foreground on the app.
- [x] **Branches:** accelerators stay on with WebView2's window-opening ones marked handled; `MoveFocus` moves to `WM_ACTIVATE`; what activates the host on a forwarded press; the OS does not return the foreground on host death (Task 8 then posts it).

### Task S3: caption, held keys, restore (spec spikes 3 and 4)

- [x] **Result (2026-11-23/24):** all three answered. Checks `-Check caption|hold|restore` in `lift.ps1` (71efdd84); spike patch b42e87c1 on `spike/native`; runs in `docs/runs.md`.
  - Caption (`2026-11-23-s3-caption`), 4/4: when the host takes the foreground the app gets `WM_NCACTIVATE(0)`, `WM_ACTIVATE` inactive and `WM_KILLFOCUS`, and its title row turns the inactive colour (`202020`, as with another window foreground; `0C00D0` when the app is foreground). So the `WM_NCACTIVATE(FALSE)` answer is needed (spec §3's caption fallback).
  - Held keys, verdict (`2026-11-24-s3-hold-20`, cpu 80% from other sessions): `VERDICT pass 20/20`. Every scenario in every trial measured (page log from `srv.err` 60/60), and no modifier stayed held in the page or in winit in any of them (`held-page-*` and `held-winit-*` False 20/20 each). In B, Ctrl went up 8-28 ms after the app edge; in C it went down 6-11 ms after.
  - Held keys, smoke (`2026-11-23-s3-hold`): no modifier stays held, in the page or in winit, in every scenario that measured (A: Ctrl held 1.5 s past the hand-back; B: Ctrl up 47-85 ms after the app edge, inside the 250 ms hold; C: Ctrl down 11-13 ms after the edge); the click and `a` after read `c0`. So the host need not release natively-seen modifiers. Launch 3 loaded the welcome page instead of the probe page (its page readings are unmeasured; the page-load wait now rejects it), and launch 4's scenario A logged no click.
  - Restore (`2026-11-24-s3-restore-2`, launches alternating `lift`, `liftt`, `liftt`, `lift`): with transitions off the host never shows before the app's chrome (0 early samples in 2/2; the host turns visible in the same sample the chrome reaches its colour, settled 29-42 ms after `SW_RESTORE`). The `liftt` control (transitions on) shows the host over a still-fading chrome for 10 samples from +51-56 ms and settles at 216-218 ms. So §5 stays, and it depends on transitions off. Minimize: `lift` hides in one composition, `liftt` fades through `31373A`, `202020`. The first run (`2026-11-23-s3-restore`) gave no reading because a background `SW_RESTORE` left the app under the backdrop form; the check now activates it, and the app was above the backdrop from the first sample (+11-23 ms). Hook-before-hide, minimizing from the app foreground (`2026-11-24-s3-restore-3`, cpu 15%, per-sample `GetForegroundWindow`, 4/4): the minimize moves the foreground to none (no window), not to another window, so no foreground event fires. Windows hides the owned host itself, in the same sample the app turns iconic (+109-116 ms). The question is moot on that path. The `-2` run's hook line was the backdrop form's activation after the watch. From the host foreground (`2026-11-24-b1-restore`, `-2`, 8 launches, cpu 6-7%): `ShowWindow(app, SW_MINIMIZE)`, as a taskbar click does, behaves the same (iconic at +95-116 ms, foreground to none, host hidden in that sample; moot, 8/8). Win+Down does not: with the host foreground the app never minimizes (0/8; the host stays visible and foreground, and gets no `WM_SYSCOMMAND`), while the same injected Win+Down from the app foreground minimizes it (4/4, the `windown-app` control). So lifting loses Win+Down from a focused page, and by inference the other Win+arrow window keys. Resolved by the Win-key hand-over (c1, `2026-11-24-c1-winkeys-4`, `-Check winkeys`, spike 66468f6e, cpu 19-24%, `VERDICT pass 4/4`): the host's `AcceleratorKeyPressed` sees the LWin keydown (the arrow arrives there only as a keyup), handles it and calls `SetForegroundWindow(owner)`, which lands 0.9-2.9 ms after Win down; the hand-back waits while a Windows key is held. Win+Down and Win+Up from the host foreground with a 100 ms gap minimize and maximize 4/4 each, Win held 600 ms then Down 4/4, the app-foreground control 4/4, and a Win tap opens Start, Escape closes it and the host gets the foreground back 4/4; no Meta stays held in the page or winit. An arrow sent in the same instant as Win (gap 0) fails 4/4, since the hand-over has not landed: chords under ~3 ms are lost (an injection artefact; human chords leave tens of ms, inference). RWin and Win+Shift+arrow are untested. Carried into Task 9 (`input_held`) and Task 10 (`Verdict::Shell`). GDI samples arrive once per composition (gaps 16.7 ms mean, max 19-102 ms), not every 4 ms.
- [x] **Patch on S2:** `DwmSetWindowAttribute(app, DWMWA_TRANSITIONS_FORCEDISABLED, TRUE)` (skipped under `MANIFOLD_LIFT_TRANS`, the `liftt` control arm), an app wndproc logger (`WM_NCACTIVATE`, `WM_ACTIVATE`, focus), a winit event logger and precise hook times.
- [x] **Run:**
  - The app caption while its host is foreground (`K.Fg`, a title-bar screenshot).
  - New check `hold`: hold Ctrl across a chord's hand-back, then click; a new page logs every keydown and keyup including modifiers, and the app logs winit `ModifiersChanged`.
  - New check `restore`: sample the screen every 4 ms through restore (no host pixels before the app's), and timestamp the hook against `IsWindowVisible(host)` flipping on minimize (the hook first).
- [x] **Branches:** the `WM_NCACTIVATE(FALSE)` answer needed or not (needed); the host's release of natively-seen modifiers on losing the foreground needed or not (not needed); §5 stays, or switches to the settle-time fallback with the measured settle time (stays, with transitions off).

### Task S5: the gate desktop

- [x] **Result (2026-11-24): fail, branch "real desktop behind the foreground ask".** Probe `scripts/s5-desk-probe.ps1`, run `2026-11-24-s5-desk-probe`: started on `manifold-gate` the way `gate::desktop` starts stages (`CreateDesktopW` plus `lpDesktop`), a form there gets `SetForegroundWindow` false and `GetForegroundWindow` 0 (a desktop that is not the input desktop has no foreground window), and `SendInput` returns 0 with error 5 for a key; `SetCursorPos` fails with 5 too. Only `WindowFromPoint` works. Every check after these needs injected input or a foreground, so the probe stops there and the spike app was not launched: the failure is in the OS calls, before any app is involved. The `ctrl-k`-alone branch does not apply, since more than `GetAsyncKeyState` fails. The same holds for today's `gate focus-loss` (2026-11-25): `-desk` failed only the stale-exe check, and `-desk-2` (`ALLOW_STALE=1`) skipped both cases with "could not take foreground" yet printed `focus-loss: ok`.
  - **Follow-up (2026-11-25): `SwitchDesktop` passes.** Run `2026-11-25-a1-switch-spike`, a throwaway change to `gate::desktop` that was reverted afterwards. `gate native` with `CASES=page-click` started an out-of-process watchdog on `Default`. The watchdog switches back when the gate exits, or after 180 s. The gate then made a new desktop, `manifold-gate-input`, the input desktop with `SwitchDesktop` (it returned 1) and ran the stage there with `run_on`. Both checks passed: "the page is lifted" and "the page logged the click". The case took 2.75 s and the switch back returned 1. So a switched-to desktop has a foreground window and accepts `SendInput`, which the S5 desktop did not. The user's screen shows that desktop while it runs, and the user's real keys go to it, so a case still needs hands-off or a check for input that was not injected. Only `page-click` was run there. The other five cases, `focus-loss`, keylat and lift are untried. Since then all six `native` cases (Task 11 Step 3) and `focus-loss` (Task 8 Step 4) pass there; keylat and lift are still untried.

- [x] **Run:** a probe exe started on `manifold-gate` (via `gate::desktop::run_on`) launches the spike app with `--debug-commands` and checks `GetForegroundWindow`, `WindowFromPoint` at the pane centre and the foreground hook, and that a `SendInput` click and keydown reach the lifted host's page log, and that the app process's `GetAsyncKeyState` sees injected Ctrl and a held mouse button.
- [x] **Branch:** the `native` stage runs on the private desktop (pass), or on the real desktop behind the foreground ask (fail, or `ctrl-k` alone moves there if only `GetAsyncKeyState` fails; headless then keeps winit `Focused` as its `app_active` source).

### Task S6: a suspended host

- [x] **Run on S3:** new check `suspend`: suspend the lifted host (`NtSuspendProcess` through `Add-Type`), then minimize the app and send `QUIT`, 20 times, each with a 2 s deadline; after each trial resume or kill the host, and end with no spike, app or host process left.
  - The check (`-Check suspend`, spike: `SWP_ASYNCWINDOWPOS` moves as §2, a posted `WM_APP+6` "ping" and a `CloseRequested` log line) steps from the host foreground: a ping alone, minimize, restore, then `WM_CLOSE` (winit `CloseRequested` calls `event_loop.exit()` as `QUIT` does; the `--script` reader can't take `QUIT` mid-run). A step passes when its window state is reached and a ping posted after that is dispatched, within 2 s together, since `IsIconic` can read true while the app's thread is still blocked; exit passes on `CloseRequested` within 2 s and the process gone within 3.2 s (the app's own exit waits, `QUIT_PULL_WAIT` 1 s and `SHUTDOWN_FLUSH` 200 ms, plus a 2 s margin). Build names: `liftc*` leaves the host running (control), `lift*e` skips minimize and restore. Then the app and host must exit by themselves within 5 s of the resume, and nothing of the launch may be left. Earlier forms of the check ran in `-suspend-4` (no ping step; exit bound 2 s, which the control failed once at 2070 ms) and `-suspend-8` (the ping posted right after the minimize, so one dispatched before the minimize blocked could count; a review found it, `-suspend-2` runs the fix).
  - Minimize freezes the app (`2026-11-24-s6-suspend-4`, `2026-11-25-s6-suspend-8`, `2026-11-25-s6-suspend-2`, cpu 15-38%): with the host suspended, 5 of 5 trials sent `ShowWindowAsync(app, SW_MINIMIZE)` from the host foreground, and the app never reached iconic; no ping and no `CloseRequested` came in for over 6 s, until the host was resumed; then the app and host exited by themselves within 5 s. In the 3 trials with a ping step, a ping before the minimize was dispatched in under 6 ms, so the suspend alone does not stall the app. The control arm passed every step in `-8` and `-2` (minimize 26-33 ms, exit 299-403 ms). From the app foreground it freezes the same way (g2, `2026-11-25-g2-appfront-4d`, `lifta`/`liftca`, cpu 61-100% from other sessions): with a left button held on the chrome above the pane so the hand-back waits, the app foreground and the host still lifted, 2 of 2 suspended trials froze at minimize as above, and the control passed (minimize 28-64 ms). The host was not foreground, so its deactivation is not what blocks: the minimize waits on Windows hiding the owned host (inference: the send that hides it, not observed directly). Getting the app foreground took three tries: `SetForegroundWindow` (`-4`) and Ctrl+L (`-4b`, the page took the keydown) were handed back within 250 ms; `-4c` used `WindowFromPoint` to test the lift, which read the app at the probe.
  - Exit alone does not freeze (`2026-11-25-s6-exit-20b`, `lifte`, cpu 16-24%, `VERDICT pass 20/20`): `CloseRequested` in 0-3 ms, the process gone in 1318-1458 ms. Inference, not logged: that is `QUIT_PULL_WAIT` plus `SHUTDOWN_FLUSH` (`final_cookie_pull` skips only a host already unresponsive, and this one was suspended under 2 s). A first attempt, `-exit-20`, stopped at launch 9 with "timed out: page load", before the check ran (8 of 8 passed).
- [x] **Branch:** "watchdog needed" (Task 7 gains it), for minimize; exit needs none.

### Task S7: go/no-go

- [x] Add the spec section "Spike results": a table of spike, pass/fail, branch taken and run id, then the verdict (go, 2026-11-25).
  - **go:** every stop spike passed.
  - **no-go:** name the failed stop spike, set the spec to `status: superseded-by:` a new brainstorm for the in-process DComp fallback, and park the rest of this plan in PARKED with that trigger. Tasks 1 and 2 stay on `main`.
- [x] For each non-default branch taken, revise the spec's design text and write its rules, names and tests into the Phase 3 task it changes (Phase 3 is written for the default branches only, each spike's pass outcome): taskbar (Task 3), `MoveFocus` trigger (Task 3), accelerators (Task 10), host-death foreground (Task 8), caption (Task 8), host modifier release (Tasks 3, 10), §5 (Task 8), gate desktop (Tasks 8, 11: the `Stage::on_input_desktop` modifier, since `run()` relaunches every `Stage::work` onto the private desktop), watchdog (Task 7).
- [x] Bring the spikes' checks to main: `lift.ps1` and `g2checks.ps1` were already there, `s5-desk-probe.ps1` copied (2026-11-25); results in deb4730a, the watchdog and `on_input_desktop` designs with the copy in the next commit.
- [x] Deleted the spike worktree `../manifold-native-spike` and branch `spike/native` (tip 9f180a6f, 7 unmerged commits; 2026-11-25). Spike commit ids cited above are recoverable only until git prunes them.

---

## Phase 3: build (go path, branch `native-hosting`)

### Task 3: Host window in its final form, owned at spawn

**Files:**
- Modify: `crates/manifold-view-webview2/src/window.rs` (whole file), `main.rs:187, 309`
- Modify: `crates/manifold-view-protocol/src/host_env.rs` (`ENV_OWNER_HWND = "VIEW_OWNER_HWND"`)
- Modify: `crates/manifold/src/process_manager.rs:975` (`spawn_tab` gains `owner_hwnd`), `crates/manifold/src/tabs.rs:358-395`
- Create: `crates/manifold/src/native_host.rs` (`mod native_host;` in `main.rs`; `pub(crate) struct NativeHost { app_hwnd: Option<u64> }`, set in `resumed` beside `self.window = Some(window)` (`event_loop.rs:119`), before `restore_session` spawns tabs, from the window handle, headless included (the hook and `cursor_point` need it there; only `owner_hwnd` is `None` headless), `None` only with no window; tests set it); `event_loop.rs` (`PageInput` gains `pub(crate) native: native_host::NativeHost`; *my call*: `App` is at its field cap and this is input-forwarding state)
- Modify: `crates/manifold/src/event_loop/frame.rs:199-212` (`cursor_point` reads `native.app_hwnd`); `crates/gate/src/limits.rs:209` (the `window.rs` `HOST_SLEEPS` entry goes with `hide_from_taskbar`)

**Interfaces:**
- Produces (host): `window::create_host_window(owner: Option<HWND>) -> Result<HWND>`; `window::install(hwnd, Box<WindowState>)` with `WindowState { controller: ICoreWebView2Controller, owner: Option<HWND> }` in `GWLP_USERDATA` (null until set); `fn wndproc_action(msg: u32, has_owner: bool) -> WndAction`, `enum WndAction { MoveFocus, Swallow, PostToOwner, Default }`.
- Produces (app): `NativeHost.app_hwnd`; `spawn_tab(kind, tab_id, initial_url, custom_cef, settings, owner_hwnd: Option<u64>, wake)`.

Rules:
- `owner_hwnd` is read on the UI thread before the worker closure; `None` when `self.headless`. `spawn_tab` sets `ENV_OWNER_HWND` (decimal) when `Some`; only WebView2 reads it.
- `WM_SETFOCUS` → `MoveFocus`. `WM_DPICHANGED` → `Swallow` (returns 0). `WM_CLOSE`, `WM_SYSCOMMAND` → `PostToOwner` with an owner (`SetForegroundWindow(owner)` first when the host is the foreground, then post: S2, a1; Alt+F4 in a host quits the app, through winit `CloseRequested`), `Swallow` without one. Else `Default`.
- The startup `MoveFocus` (`main.rs:244-256`) stays: headless and parked hosts never get `WM_SETFOCUS` and still need the control's logical focus.
- Styles `WS_POPUP`; `WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT` (S1 and Task 11 check them end to end). Created at (-32000, -32000); `SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)` before `ShowWindow(SW_SHOWNOACTIVATE)`.

- [ ] **Step 1: Write the failing tests** `wndproc_routes_focus_dpi_and_close`: each row above, with and without an owner. (`host_variables_are_named_only_in_host_env` covers the new name.)
- [ ] **Step 2: Run** `cargo test -p manifold-view-webview2 wndproc_routes` → FAIL.
- [ ] **Step 3: Implement.** Delete the "never foreground" comments (`main.rs:245-247`, `window.rs:52-59`). Re-grep stale wording (`off-screen`, `WS_OVERLAPPEDWINDOW`, `hidden window`, `create_hidden_window`, `never foreground`) in `window.rs`, `main.rs`, `ask.rs:119`, `download.rs:3`, `popup.rs:6`.
- [ ] **Step 4: Run** `cargo test -p manifold-view-webview2`, `cargo unit -j 8`, lint → PASS. Build, then `gate smoke` and `VIEWS=webview2 gate key` (headless, private desktop) → ok. `process_manager.rs` must stay under 1,200 lines (the `cargo unit` limits test); if not, move the `ENV_OWNER_HWND` env lines into `process_manager/runtime.rs`. Then, after asking (the unowned headless form is the only one with no S1 taskbar check, and it takes the foreground), launch the unowned headless host once on the user's real desktop and run S1's taskbar UIA scan (`scripts/lift.ps1 -Check s1`, its `enumwin` taskbar dump) → no host button; only if a button shows, add `WS_EX_TOOLWINDOW` when `owner` is `None` in `create_host_window` and record it in the spec's Spike results.
  - **Taskbar result (2026-11-25): pass, no button.** Run `2026-11-25-taskbar-unowned` (a scratch script, not kept): the unowned headless host has owner 0 and exstyle `08080020`, is visible, and the taskbar's UIA tree has no element for it. So no `WS_EX_TOOLWINDOW`, and the spec's Spike results stay as they are.
- [ ] **Step 5: Commit** `webview2 host: owned layered click-through window at spawn; wndproc owns focus and close`.

### Task 4: Page scale from the app, and the pumping profile retry

**Files:**
- Modify: `crates/manifold-view-webview2/src/main.rs`: after `resize_controller` (`:203`), `ICoreWebView2Controller3::SetShouldDetectMonitorScaleChanges(false)`; the Resize arm (`:362`) binds `dpi_scale` and calls `SetRasterizationScale(dpi_scale)` before `resize_controller`; `retry_while_busy` (`:650`), its call (`:196`) and tests (`mod tests`, `:836-880`); the "picks itself" comments at `manifold-view-webview2/src/input.rs:261` and `manifold-view-protocol/src/messages.rs:212-215` now say the scale comes from `Resize.dpi_scale`
- Modify: `crates/gate/src/limits.rs:208` (the `main.rs` `HOST_SLEEPS` entry goes)

**Interfaces:**
- Produces: `fn retry_while_busy<T>(wait: Duration, pause: Duration, idle: impl FnMut(Instant), attempt: impl FnMut() -> webview2_com::Result<T>) -> webview2_com::Result<T>`. After each busy error: `idle(Instant::now() + pause)`; an early wake only retries sooner. The call site passes `|until| wake.wait(until)`.

- [ ] **Step 1: Write the failing test** `retry_idles_once_per_busy_error`: `attempt` gives two busy errors then `Ok`, `pause = 0`; asserts `Ok`, three attempts, `idle` called exactly twice. The three existing tests pass `|_| {}`.
- [ ] **Step 2: Run** `cargo test -p manifold-view-webview2 retry` → FAIL (arity).
- [ ] **Step 3: Implement both changes;** `host_loops_do_not_sleep` then requires deleting the entry.
- [ ] **Step 4: Run** `cargo test -p manifold-view-webview2`, `cargo unit -j 8 -- limits` → PASS.
- [ ] **Step 5: Commit** `webview2 host: page scale from Resize; profile retry pumps window messages`.

### Task 5: Protocol 16: nine `KeyCode`s, the shared chord table and three messages

**Files:**
- Modify: `crates/manifold-view-protocol/src/messages.rs` (`key_codes!` rows after `AltRight`, `produces_text` doc; append `ViewToHost::Window { hwnd: u64 }`, `ViewToHost::AppKey { key: KeyCode, modifiers: u8, pressed: bool, repeat: bool }`, `HostToView::ForegroundToApp`), `lib.rs:34-53` (log line, `PROTOCOL_VERSION = 16`), `messages/tests.rs` (text-key test, `HOST_TO_VIEW_VARIANTS` 24, `VIEW_TO_HOST_VARIANTS` 22, `host_slot`/`view_slot`, samples, `RECORDED_*`); the exhaustive `HostToView` matches in `manifold-view-{cef,servo,webkitgtk,webview2}/src/main.rs` gain `HostToView::ForegroundToApp => {}` (Task 6 replaces WebView2's) and the app's `ViewToHost` match ignores the two new variants until Task 6
- Create: `crates/manifold-view-protocol/src/chords.rs` (re-exported from `lib.rs`)
- Modify: `crates/manifold/src/input.rs:37` (`translate_key_code`), `shortcuts.rs:79-139` (`Chord`, `CHORDS`, `claims_chord`), `event_loop.rs:443` (`page_key`); `manifold-view-servo/src/main.rs:413`, `manifold-view-webkitgtk/src/input.rs:232` (F-key arms)

**Interfaces:**
- Produces (protocol): `KeyCode::{F1, F2, F5, F12, Equal, Minus, NumpadAdd, NumpadSubtract, Numpad0}`; `pub struct AppChord { pub keys: &'static [KeyCode], pub modifiers: u8 }`; `pub const APP_CHORDS: &[AppChord]` (24 entries, today's `CHORDS` order); `pub fn app_claims_chord(key: KeyCode, modifiers: u8) -> bool`.
- Produces (app): `shortcuts::egui_key(KeyCode) -> Option<egui::Key>` (`None` only for the six modifier keys), `shortcuts::egui_modifiers(u8) -> egui::Modifiers` (sets `ctrl` and `command` together for CONTROL, as egui-winit on non-mac); `pub(crate) struct Chord { pub(crate) entry: &'static AppChord, pub(crate) action: Shortcut }`.

Values: rows `F1 0x70 "F1"; F2 0x71 "F2"; F5 0x74 "F5"; F12 0x7B "F12"; Equal 0xBB "="; Minus 0xBD "-"; NumpadAdd 0x6B "+"; NumpadSubtract 0x6D "-"; Numpad0 0x60 "0"`. `AppChord.modifiers` holds `CONTROL`, `ALT`, `SHIFT` bits. `app_claims_chord` ignores SHIFT on entries needing Ctrl or Alt and requires Super absent, as `claims_chord` does today; SHIFT only builds the egui modifiers for consume order and replay. `produces_text` keeps its rule (Decide o): `=`, `-`, numpad `+`, `-`, `0` become text keys; the expected count becomes `26 + 10 + 1 + 5`.

- [ ] **Step 1: Write the failing tests.**
  - `shortcuts.rs`: `replaying_each_app_chord_fires_its_action`: for every `APP_CHORDS` entry, exactly one `Chord` has an equal `entry` (`AppChord` derives `PartialEq, Debug`; `CHORDS.len() == APP_CHORDS.len()`), and for every key in `entry.keys`, `fired_shortcuts` over a `RawInput` holding `egui::Event::Key { key: egui_key(k).unwrap(), physical_key: None, pressed: true, repeat: false, modifiers: egui_modifiers(entry.modifiers) }` returns exactly `[action]`; the test gets its `InputState` from a real `egui::Context::run` pass fed the `RawInput`, with `fired_shortcuts` called inside it, and asserts `egui_modifiers(CONTROL).command`.
  - `messages/tests.rs`: `text_keys_are_letters_digits_and_space` becomes `text_keys_type_one_character` over the new set.
- [ ] **Step 2: Run** `cargo test -p manifold-view-protocol`, `cargo unit -j 8 -- shortcuts` → FAIL (not defined).
- [ ] **Step 3: Implement.** The rows, `chords.rs`, log line `/// 16: nine \`KeyCode\`s (F1 F2 F5 F12, = -, numpad + - 0), \`APP_CHORDS\`, \`Window\`, \`AppKey\`, \`ForegroundToApp\`.`, the `translate_key_code`, Servo and WebKitGTK arms, and `fn fired_shortcuts(i: &mut egui::InputState) -> Vec<Shortcut>` extracted from `handle_global_shortcuts` (`shortcuts.rs:177-190`), which consumes `(egui_modifiers(entry.modifiers), egui_key(entry.keys[0]).unwrap())`. `page_key` (`event_loop.rs:443`) calls `code.is_some_and(|c| translate_key_code(PhysicalKey::Code(c)).is_some_and(|k| app_claims_chord(k, modifiers)))`; slim `Chord`; delete `claims_chord` and `CTRL_SHIFT`; retarget `shortcut_chords_are_claimed_and_page_chords_are_not`, `alt_left_and_right_...` and `every_ctrl_shift_chord_is_tried_before_its_plain_ctrl_twin`; delete `the_table_claims_exactly_the_chords_it_did_before` (`:584`) and its oracle `claims_chord_before` (`:558`): `APP_CHORDS` copies today's entries in order, the replay test covers each, and the spec keeps one chord table. Re-record the fingerprint from the wire test's message.
- [ ] **Step 4: Run** `cargo test -p manifold-view-protocol`, `cargo unit -j 8`, lint → PASS. Build Servo per README (its `key_to_servo_code` parses each new `KeyCode` name as a `keyboard_types::Code` and panics on a bad one), and WebKitGTK in WSL (`CARGO_TARGET_DIR=target-linux cargo build -p manifold-view-webkitgtk`, README:76), and CEF with its download (no alias builds it), or say in the report which was not built.
- [ ] **Step 5: Commit** `protocol 16: nine KeyCodes, the shared chord table, Window, AppKey, ForegroundToApp`.

### Task 6: The app's and WebView2's arms for `Window`, `AppKey`, `ForegroundToApp`

**Files:**
- Modify: `crates/manifold/src/event_loop/view_message.rs:14`, `event_loop/frame.rs:65` (replay beside `debug_input_events`); `process_manager.rs:219-258` (`ViewTab.hwnd: Option<u64>`; literals `:339`, `:1083`, `webkit.rs:176`)
- Modify: `native_host.rs` (extend `NativeHost` and its `Default`)
- Modify: `manifold-view-webview2/src/main.rs` (sends `Window` just before `loop {`; `ForegroundToApp` calls `SetForegroundWindow(owner)` only if `fn may_return_foreground(foreground: isize, own: isize) -> bool` holds for `GetForegroundWindow()`, so a late message never steals from another application; Task 10 reuses it)
- Modify: `process_manager/view_io.rs:143-152` (`ForegroundToApp` joins the `essential` set `SendQueue::push` never drops), `view_io/tests.rs`

**Interfaces:**
- Produces: `ViewTab.hwnd`; `App::tab_of_hwnd(&self, hwnd: u64) -> Option<NodeId>`; `NativeHost` gains `{ app_keys: Vec<egui::Event>, last_replayed: Option<Instant>, last_foreground: u64, app_active: bool /* true in Default */ }`, extended by Tasks 7-9 (plain data on every platform; the Win32 bodies in `native_host` are `cfg(windows)` with no-op stubs elsewhere, so `cargo unit-linux` still builds); `NativeHost::drain_app_keys(&mut self, raw: &mut egui::RawInput)`, called in `frame.rs` beside `debug_input_events`, sets `last_replayed` when it drains a key (replay, not receipt; only the foreground host sends chords, so no host id is kept: the event loop runs no arm mid-frame, so by the next arm that frame has run); `fn app_key_event(key: KeyCode, modifiers: u8, pressed: bool, repeat: bool) -> Option<egui::Event>` (`None` for a modifier key, which no sender sends; `physical_key: egui_key(key)`).

- [ ] **Step 1: Write the failing tests:** `window_message_fills_the_tab_hwnd` (via `fake_fed`); `app_key_replays_into_the_next_frame` (push `AppKey{KeyK, CONTROL, true, false}`, `drain_app_keys` into a `RawInput`, run it through `ctx.run_ui(.., |ui| app.handle_global_shortcuts(ui))` as `trail/nav/tests.rs:236` does → quick switch opens); `foreground_to_app_is_queued_past_the_cap`; host: `late_foreground_to_app_does_nothing_when_another_app_is_in_front` (`may_return_foreground`).
- [ ] **Step 2: Run** `cargo unit -j 8 -- view_message view_io native_host` plus `cargo test -p manifold-view-webview2 may_return_foreground` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p manifold-view-protocol`, `cargo test -p manifold-view-webview2`, `cargo unit -j 8`, `cargo unit-linux` in WSL, lint, `cargo build -j 8 -p manifold -p manifold-view-webview2 -p manifold-view-pdfium -p gate` → PASS.
  `process_manager.rs` must stay under 1,200 lines (the `cargo unit` limits test); if not, move the `ENV_OWNER_HWND` env lines into `process_manager/runtime.rs`.
- [ ] **Step 5: Commit** `native host: Window, AppKey and ForegroundToApp arms`.

### Task 7: `lift`, holes and the window-call thread

**Files:**
- Modify: `native_host.rs`; create `native_host/calls.rs` (the thread), `native_host/watchdog.rs` (spec §1 "Watchdog") and `native_host/tests.rs`; `manifold-view-protocol/src/host_env.rs` (`HOST_WINDOW_CLASS`), `manifold-view-webview2/src/window.rs` (the `CLASS_NAME` const there is registered from `HOST_WINDOW_CLASS` via a runtime wide string; `w!` needs a literal)
- Modify: `event_loop.rs` (Moved/Resized/ScaleFactorChanged arms call `self.place_native()`, outside the `!self.headless` block), `event_loop/frame.rs::render_frame` (calls `place_native()` first); `viewport.rs:119` (`content_size_px` becomes `pub(crate)`)
- Modify: `debug/export.rs:60` (`popups_state` (`:449`) calls `native_host::visible_areas`; `focus_state` gains `"native": {"lifted": bool, "hwnd": u64|null, "origin_px": [x,y]|null, "ppp": f32, "keyboard_owner": "host"|"app", "app_hwnd": u64|null}` (`origin_px` is `Lift.origin_client_px`) from `last_desired()` and `NativeHost.owner`), module doc, `debug/export/tests.rs`; `crates/gate/src/state.rs` (`native()` accessor)

**Interfaces:**
- Produces: `RectPx { x: i32, y: i32, w: i32, h: i32 }`; `Lift { hwnd: u64, origin_client_px: (i32, i32), size_px: (u32, u32), holes_px: Vec<RectPx> }`; `fn lift(app: &App, ctx: &egui::Context) -> Option<Lift>` (pure; spec §2's `origin_screen_px` moves to `Desired`, filled by `place_native`); `fn holes(ctx: &egui::Context, pane_px: RectPx, ppp: f32) -> Vec<RectPx>`; `fn visible_areas(ctx: &egui::Context, keep: impl Fn(egui::Order) -> bool) -> Vec<(egui::LayerId, egui::Rect)>`, which `holes` and `debug/export.rs::popups_state` both call, so the gate compares two views of one enumeration; `enum Owner { App, Host(u64) }` and `NativeHost.owner: Owner` (`App` in `Default`; Task 9 writes it); `Desired { lift: Option<Lift>, origin_screen_px: (i32, i32), host_foreground: Option<u64> }` (`Some(h)` while Task 9's rule wants host `h` in front); `fn plan_calls(prev: &Desired, next: &Desired) -> Vec<Call>`, `enum Call { Move { hwnd: u64, x: i32, y: i32 }, Region { hwnd: u64, holes: Vec<RectPx>, size: (u32, u32) }, Foreground { hwnd: u64 } }`; `const PARK: i32 = -32000`; `impl App { fn place_native(&mut self) }` in `native_host.rs` (builds `Desired`, applies `ClientToScreen`, posts); `NativeHost::post(&mut self, d: Desired)` (one-slot mailbox, newest wins); `NativeHost::last_desired(&self) -> Option<&Desired>`; `calls::run(app: u64, call: &Call)` (the thread keeps the `app_hwnd` it started with): `Move` → `SetWindowPos`, `Region` → `CreateRectRgn` + `CombineRgn(RGN_DIFF)` per hole then `SetWindowRgn(hwnd, rgn, TRUE)` (null for none), `Foreground` → `SetForegroundWindow(hwnd)` only if the foreground is not already `hwnd` and `GetAncestor(GetForegroundWindow(), GA_ROOTOWNER)` is the app (the app itself or one of its owned hosts), so a stale hand-over never steals.

Rules (spec §2):
- `lift` is `Some` exactly when `focused_view_tab()` is `Some(id)`, `split_tab.is_none()`, `!pane_waits_for_frame(id)`, `native.app_active`, `!headless`, and the tab's `hwnd` is `Some`.
- Origin `(0, chrome_height_px())`, size `content_size_px()`: in the single-pane case this is the quad rect `content_panes_points` gives, rounded as `content_size_px` rounds. `place_native` applies `ClientToScreen` to fill `origin_screen_px`.
- Holes: each `layer` in `ctx.memory(|m| m.areas().visible_layer_ids())` (last frame's and this frame's) with `order != Background` and `m.area_rect(layer.id)` `Some` and meeting the pane; grow by the positive sides of `ctx.global_style().visuals.popup_shadow.margin()` (spec "Holes"), scale by `ppp`, subtract the pane origin, clip to the pane. `holes_px` and `Region.holes` are pane-relative px, as `SetWindowRgn` wants. A layer with no area (painter-only) gets no hole; Task 11's guard covers those.
- Parking is `Move` to `(PARK, PARK)`. `Region` with no holes passes a null region; else the pane minus the holes, window-relative (`SetWindowRgn` owns it). `Move` uses `SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS`.
- `plan_calls` emits `Move` and `Region` only on change, a different `hwnd` parking the old window first, and `Foreground` on every post whose `host_foreground` is `Some` (`calls::run` makes the repeat a no-op), so the request is a level and no post can lose it.
- Watchdog (`watchdog.rs`, spec §1): needs Task 4's pumping retry (a healthy host in today's `retry_while_busy` sleeps up to 60 s after its window exists). `watchdog::start(app: u64)` runs once from `resumed` when not headless, a thread that every 250 ms enumerates top-level windows and keeps those `probed` passes (`fn probed(owner: u64, app: u64, class: &str, pid: u32, own_pid: u32) -> bool`: `GetWindow(GW_OWNER)` is `app`, `GetClassNameW` is `HOST_WINDOW_CLASS`, a new `pub const HOST_WINDOW_CLASS: &str = "ManifoldWebView2Host"` in `manifold-view-protocol/src/host_env.rs` that `window.rs`'s `CLASS_NAME` is registered from, and `GetWindowThreadProcessId` is not `own_pid`), and probes each with `SendMessageTimeoutW(hwnd, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 250, …)`. `struct Silence` (`HashMap<u64, Instant>` of first-unanswered times; `fn observe(&mut self, hwnd: u64, answered: bool, now: Instant) -> bool` true when `hwnd` has been unanswered for `UNRESPONSIVE_AFTER`, made `pub(crate)` for it; an answer clears the entry; `fn retain(&mut self, live: &[u64])` drops gone windows, so a recycled hwnd never inherits a stale time) decides. Worst case from a hang to the kill: first miss stamped within 0.5 s, then the tick after `UNRESPONSIVE_AFTER`, so about 3 s. A kill is `OpenProcess(PROCESS_TERMINATE)` + `TerminateProcess(…, 1)` and an `eprintln!` naming the pid.
- The pure rules (`foreground_edge`, `handover`) read `native.app_hwnd`. `ClientToScreen` and the thread need the real window: with none (tests, `App::default()`) `origin_screen_px` equals `origin_client_px`, `post` still stores the value `last_desired` returns, and no thread starts; else it starts on the first `post` and ends when the mailbox's sender drops.

- [ ] **Step 1: Write the failing tests** in `native_host/tests.rs`: `lift_requires_every_condition` (the all-hold fixture lifts, then one row per condition broken: no focused tab, split, waiting for the first frame, inactive, headless, no `hwnd`), `lifted_rect_is_the_single_pane_quad`, `holes_cover_a_popup_with_its_shadow_and_skip_background_layers`, `plan_calls_emits_only_changes` (including no holes → a null `Region`, and lift with holes, park, re-lift with none → a null `Region`: a lift after a park or on another `hwnd` always sends `Region`), `switching_tabs_parks_the_old_host_first`, `foreground_is_requested_on_every_post_while_wanted`, `foreground_call_needs_the_app_in_front` (the root-owner check as a pure `fn may_hand_over(foreground_root_owner: u64, app: u64) -> bool`), `a_host_silent_for_unresponsive_after_is_killed` (`observe` false at `t0` and at `t0 + UNRESPONSIVE_AFTER - 1 ms`, true at `t0 + UNRESPONSIVE_AFTER`), `an_answer_resets_the_silence`, `gone_windows_are_forgotten` (`retain`), `only_other_processes_host_windows_are_probed` (`probed`: owned by the app, host class, another pid → true; own pid, another owner, or another class → false); `a_zero_content_size_lift_shows_nothing` (a minimized app's `content_size_px` is (0,0): `lift` gives `Some` with `size_px == (0, 0)`, and `plan_calls` from a parked `prev` emits only `Move` and `Region { size: (0, 0), .. }`, no `Call` variant shows a window, and the `Move` flags const (`MOVE_FLAGS`) contains `SWP_NOACTIVATE` and not `SWP_SHOWWINDOW`); in `debug/export/tests.rs`, `export_names_native_state`.
- [ ] **Step 2: Run** `cargo unit -j 8 -- native_host export` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo unit -j 8`, lint → PASS.
- [ ] **Step 5: Commit** `native host: lift, holes, the window-call thread and the watchdog`.

### Task 8: `app_active` from the foreground hook; no transitions

**Files:**
- Modify: `native_host.rs` (+ `native_host/active.rs`); `event_loop/pacing.rs:8` (`UserEvent::Foreground(u64)`); `event_loop.rs` (`resumed` installs the hook (it lives as long as the process) and the DWM attribute; the `user_event` arm; the `Focused` arm calls `on_window_focus` only off Windows or headless)
- Modify: `event_loop/frame.rs:62-64` (`raw_input.focused = forced || native.app_active` on Windows), `:225-233` (`on_window_focus` doc names the `app_active` edge)
- Modify: `crates/manifold/Cargo.toml` `windows-sys` features: `Win32_UI_Accessibility` and `Win32_UI_Shell` (`SetWindowSubclass`/`DefSubclassProc`); no `Win32_UI_HiDpi` in the app
- Done early (46c8c811; nothing left here): `crates/gate/src/main.rs`: `Stage` gains `input_desktop: bool` and `const fn on_input_desktop(self) -> Self` (spec §6); `work`, `args` and the `sync-runtime-deps` literal set `input_desktop: false`; the `Run::Work` arm of `run()` binds `input_desktop` and, when true, calls `run_stage(name, rest.first().map(PathBuf::from), true, *f)` without `desktop::relaunch()`; `focus-loss` is marked; the `run()` comment (`main.rs:226`, "Every stage that launches manifold runs on the gate's own desktop"), the `desktop.rs:1-9` header and the `focus.rs` header name the exception and that those stages run hands-off, after asking; a unit test `only_listed_stages_skip_the_private_desktop` pins the marked set to `["focus-loss"]` (Task 11 adds `native`). README's `gate focus-loss` paragraph says it runs on the real desktop and asks first.

**Interfaces:**
- Produces: `fn foreground_edge(app: u64, hosts: &[u64], was_active: bool, foreground: u64) -> Option<bool>` (the new `app_active` on a change, else `None`); `App::note_foreground(&mut self, hwnd: u64)`, the one writer of `NativeHost.last_foreground` (Task 6), called by both the hook arm and the per-frame re-read: the only place that reacts to a foreground change: it applies `foreground_edge`, sets `app_active` and `last_foreground`, runs `on_window_focus(false)` on true→false, and calls `place_native`, so a background app, which draws no frames, still parks its host (a minimize moves no foreground: Windows hides the owned host, and the 0x0 `Resized` placement is a no-op on it) (Task 9 adds the hold rule to it); `static PROXY: OnceLock<Mutex<EventLoopProxy<UserEvent>>>` (winit's proxy is `Send`, not `Sync`, as at `pacing.rs:77`).

Rules (spec §3):
- `PROXY` is set in `resumed` before `SetWinEventHook(EVENT_SYSTEM_FOREGROUND, …, WINEVENT_OUTOFCONTEXT)` on the UI thread, which is installed before one `GetForegroundWindow` read when not headless; the callback posts `UserEvent::Foreground(hwnd)` through it.
- Headless, `app_active` is winit's `Focused` (spec §3), whose arm keeps calling `on_window_focus`; `note_foreground` and the per-frame re-read are skipped.
- Caption (spec §3): a `SetWindowSubclass` on the app window, installed in `resumed` when not headless, answers `WM_NCACTIVATE` by calling `DefSubclassProc` with `wParam` from `fn nc_active(asked_active: bool, app_active: bool) -> bool` (`asked_active || app_active`), so the caption stays active while a host holds the foreground and goes inactive once another application does. It reads `app_active` from an `AtomicBool` in `native_host` that `note_foreground` writes, since the subclass proc has no `&App`.
- `hosts` are the `ViewTab.hwnd`s received. A foreground that is neither the app nor a known host is app lost; a null foreground (mid hand-over) is no change.
- Each frame re-reads `GetForegroundWindow` through `foreground_edge`, so a missed event heals: `render_frame` starts with `note_foreground(GetForegroundWindow())` in place of Task 7's `place_native()` call on Windows (one `Desired` per frame), idempotent when nothing changed (it still places); `place_native` never reads the foreground.
- Host death: S2 checks that the OS returns the foreground to the app; tested here only through `foreground_on_an_unknown_window_is_app_lost`, end to end by Task 11's `kill-host`.
- `DWMWA_TRANSITIONS_FORCEDISABLED` is set when not headless.

- [ ] **Step 1: Write the failing tests:** `another_app_in_front_parks_once` (a lift, then the hook reports another app: `Some(false)`, `app_active` false, the mailbox holds `Desired { lift: None, .. }`, `on_window_focus(false)` ran exactly once, and a second report runs it no more); `page_click_hands_to_own_host_without_an_edge`; `missed_event_heals_on_the_next_read` (through `note_foreground` alone: `last_foreground`, `app_active`, and `on_window_focus(false)` once); `foreground_on_an_unknown_window_is_app_lost`; `null_foreground_is_ignored`; `caption_stays_active_while_app_active` (`nc_active`: false/true → true, false/false → false, true/false → true); `headless_takes_app_active_from_focused` (headless, `Focused(false)` sets `app_active` false and runs `on_window_focus(false)` once, and `note_foreground` changes nothing).
- [ ] **Step 2: Run** `cargo unit -j 8 -- native_host` → FAIL.
- [ ] **Step 3: Implement.**
- [x] **Step 4: Run** `cargo unit -j 8`, lint; then, after asking (it takes the foreground), `target/debug/gate.exe focus-loss` (on the switched desktop) → `focus-loss: ok` with no `SKIP` (spike 5). **Result (2026-11-26):** `focus-loss: ok` on the switched desktop, 22 PASS, no `SKIP`, no void, 17 s (run `2026-11-26-i2-focus-loss-switched`); `cargo unit`, lint and fmt pass at eee89571 (run `2026-11-26-i2-unit-lint`).
- [ ] **Step 5: Commit** `native host: app_active from the foreground hook; no transitions`.

### Task 9: Keyboard owner and hand-over

**Files:**
- Modify: `native_host.rs` (+ `native_host/keyboard.rs`; `note_foreground` sets `hold`), `event_loop/frame.rs` (extract `release_page_keys(&mut self)` from `on_window_focus`'s loop at `:235`), `event_loop/pointer.rs:100, 115, 134, 181` and `debug/verbs.rs:350` (read `page_modifiers()`)
- Modify: `crates/manifold/Cargo.toml` `windows-sys` features: `Win32_UI_Input_KeyboardAndMouse`

**Interfaces:**
- Consumes: `Owner`, `NativeHost.owner`, `Desired.host_foreground` (Task 7); `tab_of_hwnd`, `NativeHost.last_replayed`, `NativeHost.last_foreground` (Task 6); `drain_app_keys`, `last_replayed` (Task 6; Task 9 makes `drain_app_keys` also clear `hold`); `note_foreground` (Task 8). The `foreground` passed to `handover`/`tab_of_hwnd` is `native.last_foreground` (written by `note_foreground`); `place_native` still never reads the foreground.
- Produces: `fn keyboard_owner(lift: Option<&Lift>, app_wants_keyboard: bool, held: bool) -> Owner` (the desired owner); `fn handover(owner: Owner, foreground: u64, app: u64, app_active: bool, input_held: bool, in_modal_loop: bool) -> Option<Owner>` (the window the foreground must move to); `App::apply_handover(&mut self, to: Owner)`; `App::page_modifiers(&self) -> u8`; `NativeHost.hold: Option<Instant>`, `NativeHost.requested_app: bool`; `const CHORD_HOLD: Duration = Duration::from_millis(250)`.

Rules (spec §3):
- `app_wants_keyboard = shortcuts::text_field_has_keys(ctx) || self.modal_open() || self.pending_focus.is_some()` (m1): a Ctrl+L request keeps the keyboard with the app until its field draws.
- `in_modal_loop` is `GetGUIThreadInfo(0)`'s `flags & (GUI_INMOVESIZE | GUI_INMENUMODE)` (false off Windows), read in `place_native`: no window subclass, and the frames the drag draws re-run the rule after it.
- `button_down` is `ctx.input(|i| i.pointer.any_down()) || physical_buttons_down()` (`GetAsyncKeyState` of VK_LBUTTON, VK_RBUTTON, VK_MBUTTON; false off Windows): the hook's edge for a click arrives before winit delivers that click. `input_held` is `button_down` or VK_LWIN/VK_RWIN held (`GetAsyncKeyState`): a Win keydown hands the foreground to the app (Task 10) and the shell applies Win+arrow to the foreground window when the arrow goes down, so no hand-back may run while Win is held (c1, S3).
- `place_native` writes `owner = keyboard_owner(..)`, then calls `apply_handover(to)` with `to = handover(owner, foreground, ..)` when `Some`. `handover` returns `App` whenever a host is foreground and the owner is not that host (so Ctrl+Tab from `a` to `b` goes through the app), and `Host(h)` when the app is foreground and the owner is `Host(h)`. `apply_handover(App)`: unless `requested_app`, set it and queue `HostToView::ForegroundToApp` to `tab_of_hwnd(foreground)` (once; it clears on the host→app edge or when `to` stops being `App`); post `host_foreground: None`. `apply_handover(Host(h))`: `release_page_keys()` and clear `page_input.key_modifiers` (both idempotent: a second call finds nothing held); post `host_foreground: Some(h)`.
- `note_foreground`, on a host→app edge (`last_foreground` a known host, new foreground the app): if `requested_app`, clear it; else set `hold = Some(now)` when the pure `fn edge_holds(requested_app: bool, replayed_recently: bool, button_down: bool) -> bool` holds: neither requested, nor a key replayed within `CHORD_HOLD` (its frame has run), nor a button down (a page click activates the app natively, spec §3, and is no chord's hand-back). `drain_app_keys` clears `hold` in the frame that replays a key: the shortcut runs in that `run_egui_frame`, so the `place_native` at the start of `render_frame` already sees its text field or modal. `CHORD_HOLD` passing clears it too. While held, `keyboard_owner` returns `App`.
- `page_modifiers()` returns `GetAsyncKeyState` bits (VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN/RWIN → `modifiers::*`) while the owner is a host, else `page_input.key_modifiers`, through the pure `fn modifiers_for(owner: &Owner, async_bits: u8, winit_bits: u8) -> u8` (test `page_modifiers_follow_the_owner`); `page_key` keeps the winit value (it runs only while the app owns the keyboard).

- [ ] **Step 1: Write the failing tests:** `owner_is_host_only_when_lifted_and_app_wants_no_keys`; `a_focused_button_does_not_take_the_keyboard`; `pending_focus_keeps_the_keyboard_with_the_app` (`pending_focus = Some(FocusTarget::Omni(..))` with no text field focused and no modal → `app_wants_keyboard` true, `keyboard_owner` gives `App`); `no_handover_while_a_button_or_windows_key_is_held_or_sizing_or_inactive`; `unrequested_edge_holds_the_app_until_the_chord_replays`, in both orders (`AppKey` received before the edge, and after), each asserting `host_foreground: None` in every `Desired` posted before the frame that replays the key; `edge_holds_only_for_an_unrequested_buttonless_edge` (rows: requested, recent replay, button down → false); `hold_expires_after_250_ms`; `handover_to_host_releases_keys_down` (a key down in `keys_down` and Ctrl in `key_modifiers`, then `apply_handover(Host)` → the `fake_fed` peer receives the key-up and `key_modifiers` is empty); `rapid_ctrl_tab_hands_over_once_per_step` (a → b → a → b with foreground edges interleaved: the first step gives `Some(App)`, then once the foreground is the app `Some(Host(b))`; one `ForegroundToApp` per step, `host_foreground` naming the new host);
- [ ] **Step 2: Run** `cargo unit -j 8 -- native_host` → FAIL.
- [ ] **Step 3: Implement.** Evaluate inside `place_native`, after `lift`, so each frame posts one `Desired` carrying both.
- [ ] **Step 4: Run** `cargo unit -j 8`, `cargo unit-linux` in WSL (or say it was not run), lint → PASS.
- [ ] **Step 5: Commit** `native host: keyboard owner rule and foreground hand-over`.

### Task 10: Host chords (`accel.rs`)

**Files:**
- Create: `crates/manifold-view-webview2/src/accel.rs`
- Modify: `main.rs` (`Settings3::SetAreBrowserAcceleratorKeysEnabled(false)` beside `:231`; `accel::register(&controller)` beside the handlers at `:276-306`; drain its queue after `wake.wait` as `pending_popup` does; after a chord's `AppKey` is sent, `SetForegroundWindow(owner)`)

**Interfaces:**
- Consumes: `app_claims_chord`, `KeyCode` (Task 5); `ViewToHost::AppKey` (Task 6).
- Produces: `fn key_from_scan(scan: u32, extended: bool) -> Option<KeyCode>` (since 2026-11-25 the fallback of `chord_key`, see the spec's chord paragraph); `fn host_modifiers() -> u8` (`GetKeyState`); `enum Verdict { Chord, Escape, Shell, Page }`; `fn classify(vk: u32, key: Option<KeyCode>, modifiers: u8) -> Verdict` (`Shell` for vk 0x5B/0x5C, before the key lookup).

Values: set-1 scan codes with the extended bit; `0x52` non-extended is `Numpad0`, extended is Insert. F1 `0x3B`, F2 `0x3C`, F5 `0x3F`, F12 `0x58`, Equal `0x0D`, Minus `0x0C`, NumpadAdd `0x4E`, NumpadSubtract `0x4A`; letters, digits, Tab, arrows (extended) and Escape `0x01` per the US set-1 table.

Kinds: `fn pressed(kind: COREWEBVIEW2_KEY_EVENT_KIND) -> bool`, true for `KEY_DOWN` and `SYSTEM_KEY_DOWN`, false for `KEY_UP` and `SYSTEM_KEY_UP` (Alt chords arrive as the system kinds).

Verdicts: `Chord` key-down → `SetHandled(true)`, queue `AppKey { pressed: true, repeat: PhysicalKeyStatus.WasKeyDown }`, then hand the foreground to the owner (only if `may_return_foreground`, Task 6, which owns Review Focus 1's test of it); its key-up then reaches the app natively through winit, and a key-up the host still sees while foreground is forwarded as `pressed: false`. `Escape` → queue the `AppKey`, not handled. `Shell` key-down → `SetHandled(true)` (the page never sees a Meta down whose up goes elsewhere) and hand the foreground to the owner as a chord does, with no `AppKey`; its key-up goes to the app natively. `Page` → untouched.

- [ ] **Step 1: Write the failing tests:** `every_app_chord_key_has_a_scan_code`; `numpad0_and_insert_differ_by_the_extended_bit`; `classify_chords_escape_and_page_keys` (asserts `classify` only; Chord = Ctrl+K, F5, Alt+Left, Alt+Right; Escape = vk 0x1B; Page = Ctrl+C, Ctrl+V, a plain letter, Ctrl+Left; Shell = vk 0x5B and 0x5C even with key `None`); `system_kinds_count_as_presses`.
- [ ] **Step 2: Run** `cargo test -p manifold-view-webview2 accel` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p manifold-view-webview2`, lint → PASS.
- [ ] **Step 5: Commit** `webview2 host: app chords through AcceleratorKeyPressed; browser accelerators off`.

### Task 11: Painter guard, visible launch form and the `native` gate stage

**Files:**
- Modify: `crates/gate/src/limits.rs`: `const PAINTER_SITES: &[(&str, usize)]` with today's five (`manifold/src/chrome_ui.rs`, `graph_ui/hints.rs`, `graph_ui/scene.rs`, `graph_ui/selection_bar.rs`, `graph_ui/suggestions.rs`, 1 each); `window_calls_stay_on_the_call_thread` fails when `SetWindowPos`, `SetWindowRgn`, `SetForegroundWindow`, `MoveWindow` or `ShowWindow` appears in a non-comment production line of `crates/manifold/src` (today only `debug.rs:2` and `main.rs:330` mention them, in comments) outside `native_host/calls.rs` (spec anti-goal: no UI-thread call into a host window); `painters_outside_an_area_stay_listed` counts `layer_painter(` and `Painter::new(` in production lines of `manifold/src`, in `host_loops_do_not_sleep`'s exact-count, listed-but-gone shape.
- Modify: `crates/gate/src/instance.rs` (`Instance::launch_visible(exe, profile, work, log)`: `--debug-commands`, no `--headless`), `launch_forms.rs:11` (its comment names `gate native` and `gate profile --visible` as the visible `--debug-commands` launches); `crates/gate/Cargo.toml` `windows-sys` features: `Win32_UI_WindowsAndMessaging`, `Win32_UI_Input_KeyboardAndMouse`, `Win32_UI_HiDpi`
- Modify: `crates/gate/src/kill_check.rs`, `procs.rs`: first move `suspend` and its ntdll extern from `kill_check.rs` into `procs.rs` as `pub(crate) fn suspend(&Proc)` (`kill_check` calls it); `native.rs` uses it; `stress.rs`'s PowerShell copy stays.
- Create: `crates/gate/src/native.rs` (input by `SendInput`, foreground by `GetForegroundWindow`, host rect and region by `GetWindowRect` / `GetWindowRgn` on `native().hwnd`, minimize by `ShowWindow`, kill by pid); register `Stage::work("native", crate::native::native).on_input_desktop()` in `main.rs` `STAGES` (the `on_input_desktop` modifier, 46c8c811; not in `gate all`, spec §6), and add `"native"` to `only_listed_stages_skip_the_private_desktop`; README names it, says it takes the foreground and asks first, and that it sets `VIEWS=webview2` itself. The stage calls `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)` once at its start, before any window or input call (not in gate `main`); all `native.rs` coordinates are physical px.

Cases:
- `page-click`: the host becomes foreground and the page logs the click.
- `ctrl-k`: `lifted`, every `popup_rects()` rect (points × the exported `ppp`, minus `origin_px`) inside a hole of the host's real region (`GetWindowRgn`, `RectInRegion` false), the foreground on the app, and typed characters land in the palette, not the page; then, with Ctrl held through a second Ctrl+K hand-back, release it and click the page: the page logs Ctrl's key-up and no click with Ctrl, and the next app keystroke has no Ctrl (the foreground and minimize steps use the exported `app_hwnd`).
- `minimize-restore`: no host rect outside the pane at any sample; after restore `GetForegroundWindow()` becomes `native.hwnd` within 2 s and a typed character reaches the page log, with no click.
- `ctrl-l-type`: with the page lifted and foreground, Ctrl+L then typed characters land in the address bar, not the page log (the pending focus request holds the keyboard with the app until the field draws).
- `kill-host`: `lifted: false`, the window gone, the foreground on the app, and Ctrl+L then a typed character lands in the address bar.
- `suspend-minimize` (spec §1 "Watchdog"): suspend the lifted host's process (`NtSuspendProcess`), `ShowWindow(app_hwnd, SW_MINIMIZE)`; the app is iconic within `UNRESPONSIVE_AFTER` + 1.5 s (Task 7's worst case, about 3 s), the suspended pid is gone, and after restore `native.lifted` is false until the restarted host (a new pid and hwnd) presents its first frame, and the "Tab crashed, restarted" toast was queued (the spike form, `lift.ps1 -Check suspend`, was deleted with the other spike checks; it is in git history).

- [ ] **Step 1: Write the failing tests** `painters_outside_an_area_stay_listed` with an empty list → `cargo unit -j 8 -- limits` FAIL; fill in the five → PASS. `window_calls_stay_on_the_call_thread` → PASS (Task 7 put them there).
- [ ] **Step 2: Implement** `launch_visible` and the stage; `cargo unit -j 8 -- limits only_listed_stages` → PASS; `cargo build -j 8 -p manifold -p manifold-view-webview2 -p manifold-view-pdfium -p gate`.
- [x] **Step 3: Run**, after asking (it takes the foreground), `target/debug/gate.exe native` (on the switched desktop) → `native: ok`.
  - **Done 2026-11-25 at f1f8d870.** Run `2026-11-25-h1-native-switched`: all six cases, 41 PASS, no void, 23 s. Run `2026-11-25-h2-ctrl-k-x3`: `ctrl-k` three times, 54 PASS. On the user's own desktop, runs `gate-native` to `gate-native-5` had failed. Run 5's last failure, "ctrl-k: the page logs Ctrl's key-up", does not come back on the switched desktop. Inference, not proven: that failure came from the user's desktop (their own input or another window taking the foreground) rather than from the host. The real-input void would now catch the first of those causes. Run `2026-11-25-h1-void-check` showed the void working: a key press 2.3 s in handed the screen back at once and failed the run with "void: real input (key down)".
- [ ] **Step 4: Commit** `gate: painter guard, visible launch form, native stage`.

### Task 12: Acceptance tooling, docs and acceptance runs

**Files:**
- Modify: `scripts/keylat.ps1:285-300` (`-HostPixel` lifted mode: no `[K]::Move`, probe at the pane), `scripts/foreground-watch.ps1` (`-Behind`: a borderless fullscreen window over the app during the watch), `scripts/lift.ps1` and `g2checks.ps1` (`place`, `frame`, `ct`, `steal` read the production build: arms are `-Build` pairs, `main` before and the branch after, not toggle files; host placement from `GetWindowRect` of EXPORTSTATE `native.hwnd` and `popup_rects`, not the spike log; steals from the script's own foreground hook, not the host focus log)
- Modify: docs per End-state fit; spec and plan `status: done`; PARKED "Native hosting" deleted, with any unmet acceptance item parked first (the accepted costs stay in spec §1, §2, §5, their one home); PARKED "Input fidelity gaps" (and the spec's Docs row) reworded to what remains: F-keys but F1 F2 F5 F12, punctuation but `=` `-`, numpad but `+` `-` `0`, Insert, and no repeat flag on page `KeyDown`.

- [ ] **Step 1:** The script changes; parse-check with `Get-Help`.
- [ ] **Step 2:** Fix each doc, and amend spec §2's `lift` signature (spec:112) to `Lift { hwnd, origin_client_px, size_px, holes_px }`, its cfg(windows) sentence (spec:109) and §6's EXPORTSTATE line (spec:250) to the shipped shapes; grep `Focused(false)`, `claims_chord`, `hide_from_taskbar` (Tasks 1 and 3 grep their own terms) across `docs/`, `crates/`, `README.md`, `PARKED.md` and `ROADMAP.md` and fix every stale live hit; dated plans, specs and devlog entries of finished work stay as written.
- [ ] **Step 3: Acceptance runs:** every item in spec §6 Acceptance, each on request, taking the foreground, through the wrapper. Script forms: keylat `-HostPixel` lifted with `-Timed`; `lift.ps1 -Check placesteal` (g2 drag lag, steals) and `-Check framect` (a3 popup median, p90 and max), both `-Timed`; `foreground-watch.ps1 -Visible -Permissive -Behind`; by hand, a mixed-DPI move (layout and input unchanged), IME candidates at the caret, and Ctrl+wheel and Ctrl+click on a lifted page (zoom and new-tab open). A steal blocks the merge.
- [x] **Step 4:** Full gate (`all LOG full`, detached through the wrapper; CPU load and Defender recorded). **Result (2026-11-26):** all 26 stages exit 0 with 0 failed checks at f6bccb22, in 32 min; CPU 22% at the start and 10.8% at the end, Defender real-time off (run `2026-11-26-i3-gate-full-a4707e2`). No `WITH_ENGINES` was set, so the CEF, Servo and WebKit steps did not run.
- [ ] **Step 5: Commit** `native hosting: acceptance tooling and docs`.
