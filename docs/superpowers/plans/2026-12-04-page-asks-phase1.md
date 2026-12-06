---
status: done
---

# Page asks, phase 1: WebView2 profiles per jar Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A non-ephemeral jar's WebView2 tabs keep their sign-ins, localStorage and IndexedDB across close, sleep and restart. A swap to another engine still drops localStorage and IndexedDB until phase 2's storage handoff. Each jar gets its own WebView2 user-data folder per generation. The jar file stays the cross-engine copy of cookies. Every host is pulled once more before it ends. Clear Site Data starts a new generation.

**Tech Stack:** Rust (nightly 1.100), webview2-com 0.39.1, serde/serde_json, std `File::try_lock`, winit 0.30.

**Spec:** `docs/superpowers/specs/2026-12-04-page-asks-files-permissions-signin-design.md`, Part A and "Phases" item 1. This plan does not restate the spec's cookie rules. It cites them by heading ("Cookies", "Ending a host", "Clear Site Data", "Liveness"). Where it departs from them, the departure is a Decision below, flagged.

## Global Constraints

- Change one task at a time, in order. `main` stays green after every commit: `cargo fmt --all --check`, `cargo lint -j 8 -- -D warnings`, and the task's targeted tests. `cargo unit` runs at the end of each task through `run.ps1` (below).
- Layout limits (`crates/gate/src/limits.rs`): production files under 1,200 lines, inline `mod tests {` blocks under 250, and `App` at its cap of 60 fields, so add **no `App` field**; new state goes on `jar::CookieState` (`App::cookies`, jar.rs:435) or `tabs::SpawnTracker` (`App::spawns`). `process_manager.rs` (1,174 lines) and `gate/src/jar.rs` (799, which this plan roughly doubles) are split first, in Task 1.
- Tests: `process_manager/tests.rs` (1,246 lines) takes call-site edits only; every new test goes in the new module's own `tests.rs`.
- No test touches the real `%APPDATA%\manifold`: every path function takes its root as a parameter, `profile::site_data_dir()` is called once (in `App::load`) and is `None` under `cfg(test)`, and tests pass `store::testutil::temp_dir`. `profile::tests` must keep passing.
- No migration code (memory "No migration until users"): old per-pid WebView2 folders of persistent jars are never converted, and `sweep_webview2_profiles` keeps deleting them.
- Credential payloads (`Seed`, `Pulled`) are never `{:?}`-printed or logged by value; log counts only.
- Host env names are `pub const ENV_*` in `host_env.rs` (guard at `limits.rs:261`). Phase 1 adds none (D7).
- Runs over a minute go through `~/.claude/runs/run.ps1` from bash (`-Kind probe` for `cargo unit`, `gate` for stages, `bench` for the memory run). New code and runs wait on an observable condition with a deadline, never a fixed sleep, and assert order or generous bounds, never a tight wall-clock window; the `reuse` run's `SLEEP 14` moves unchanged.

## End-state fit

| Change | Lives in (end state) | Replaces | Deletes |
|---|---|---|---|
| `Drop for ViewTab` and `ViewTab::end`, the reaper thread | `process_manager/reaper.rs` (Task 1 move; Task 6 rewrite) | inline kill and the Tcp-only reaper | see Task 6 "Deleted" |
| `Prepared`, `prepare_*` | `process_manager/prepare.rs` (Task 1) | same code in `process_manager.rs` | none (move) |
| `HostSpawn` (one spawn request) | `process_manager.rs` | the 7 positional parameters of `spawn_tab`; `prepare: fn(ViewKind, Option<&Path>)` | none |
| per-spawn `socket_id` | `process_manager::fresh_socket_id`, called once per spawn before `prepare` | tab-id socket with stale-pipe fallback | `fresh_fallback_socket_id`, `SOCKET_ID_FALLBACK_COUNTER`, `listen_local_pair_with_retry`'s retry |
| host's jar binding | `ViewTab::jar: Option<HostJar>` (`process_manager.rs`, type in `jar.rs`) | `CookieState::jar_tabs` | `jar_tabs` |
| last pull and exit wait | the reaper thread's return value (`Ended`), applied in `about_to_wait` and at quit | `final_cookie_pull` at quit; nothing on close | `final_cookie_pull`, `QUIT_PULL_WAIT` |
| generations, cleared floor | `profiles::Gens` on `CookieState::site`; `site-data/gens.json` | `jar_reseed` (pull filter and switch marker) | `jar_reseed` |
| profile paths, lock, leases, stale sweep | `process_manager/profiles.rs` (the spec's file, 226 lines today); `profile::site_data_dir()` | per-pid folder + slot for persistent jars (throwaway keeps them) | none |
| seat (first / deferred / joiner) and promotion | `tabs/seat.rs` (new, Task 8), state in `SpawnTracker::seating` (`reset` clears it; `process_manager` never sees it); a joiner is a flag on the `ProfileLease` | seed-every-host | none |
| wire 17: `Seed`, `Pull { last }`, `Pulled { last, json }` (bare cookie array), `Seeded`; `SeedBody` | `manifold-view-protocol/src/messages.rs` | `SetCookies`, `GetCookies`, `Cookies` | those three |
| WebView2 mode | `manifold-view-webview2/src/main.rs`; `PermissionRequested` handler in `ask.rs` | `in_private: bool`; default-profile fallback | the fallback (`main.rs:882-888`) and the "not seeding the shared profile" guard |
| Clear Site Data | `jar/defs/lifecycle.rs` (`clear_site_data`), `jar/defs/label.rs`, `node_menu.rs` | Clear Cookies | the "Clear Cookies" wording; `NodeAction::ClearJarCookies` (renamed) |
| one keep set | `fetched.rs` `full_keep` (shared by backing prune and site sweep) | the keep computation inline in `prune_backing_files` | none |
| docs | Task 11 | statements that only cookies persist | those statements, marked superseded |

Each departure from the spec is tagged `spec deviation` where it is decided (the Decisions, Task 2's wire note, Task 10's restore and renew runs), and Task 11 links them from the spec. Phase 2 builds on these rows: its CEF host per jar adds `site-data/cef/` and a `kind` to `ProfileKey` and `profile_dir`, storage enters through a `PulledBody` at wire 18 beside the control link (it keeps phase 1's `last` tag), and CEF must send `Seeded` once CEF hosts are seated (phase 1's CEF host does not). None of this table's rows is undone.

## Decisions taken in this plan

Each decision lists its options, marks the option no surveyed project uses as *(novel)*, and names the pick. `[confirm]` is kept only on decisions that deviate from the spec or fill a gap in it (D2 to D9); D1 is internal and carries none. Details that no option excludes (the toast text, the cache cap, the browser-exit wait, the gen bump on "ephemeral on") are stated once, in the task that builds them.

Searched (deletion pass): tried deleting `HostJar` (the reaper cannot reach the UI from `Drop`: stays), the `cleared` floor (ephemeral toggles must not switch tabs: stays), `Seeded` (`Window` also fires on a seed timeout, webview2 `main.rs:361`: stays), the lease registry (the spec sweeps after every exit: stays). Removed: the reaper's `mpsc` channel and a second `Wake` (D6; `HostSpawn.wake` is the host reader's, kept), the lock static, the `persistent` flag and `lock_held()` (root `None` means throwaway), `PERSISTENT_KINDS` and `ProfileKey.kind` (phase 2 adds them with CEF), `PulledBody` (phase 2), the 1 s pull budget (spec's single 2 s budget), the app-side seed timer for a silent first host (Task 2 makes the host send `Seeded` when its own 5 s seed wait times out or fails; a host that hangs after landing without sending it leaves joiners waiting until the user acts: PARKED in Task 8), a per-host `gen` env name (the folder path carries it), an ack for `replace: false`.

- **D1: one `HostSpawn` struct** (the whole spawn request, passed by value to `spawn_tab` and by `&mut` to each `prepare`), not 4 more positional parameters. A novel rival, running `prepare` on the UI thread, loses because it creates folders and claims slots.
- **D2 [confirm, spec deviation]: a joiner waits on a new `ViewToHost::Seeded` ack.** The spec says "first navigation".
    - Options: (a) `Window`, which also fires on a seed timeout; (b) the first `NavigationStateChanged`, the nearest existing report of a navigation, which also fires for an error page or a redirect and so proves nothing about the seed; (c) `Seeded`, sent after any applied `Seed`; (d) *(novel)* no app deferral: the first host writes a `seeded` marker file in the profile folder and a joiner's host waits for it.
    - Pick: (c). (d) loses because a first host that ends before seeding leaves the joiners nobody to clear and seed, and the spec requires the promoted joiner to seed from the jar.
- **D3 [confirm, spec deviation]: `HostJar { key: ProfileKey, cookies: TabCookies }` lives on `ViewTab` as `jar: Option<HostJar>`, set at landing** for every tab with a jar, as `jar_tabs` is today. The reaper pulls only a host whose kind has `Tag::Jars`. The spec has the reaper take the host's `jar_tabs` entry; here the binding rides on the `ViewTab`.
    - Options: (a) keep `jar_tabs` and send the reaper a copy; (b) re-key `jar_tabs` by socket id; (c) the `ViewTab` field; (d) *(novel)* an `Arc<Mutex<HostJar>>` shared by the tab and `CookieState`.
    - Pick: (c). The binding dies with its host, so no failed-spawn, sleep or swap path leaves a stale entry. (d) loses: two owners and a lock per merge for a value only the UI thread and, after the end, the reaper touch.
- **D4 [confirm, spec deviation]: generations with a `cleared` floor replace `jar_reseed` entirely.** The spec keeps `jar_reseed` for switch timing.
    - Options: (a) the spec's; (b) `Gens { gen (persisted), cleared (memory) }`: a pull is dropped when `host.key.gen < gen[jar]`, a host switches when `host.key.gen < cleared[jar]`; (c) *(novel)* the switch rule reads the generation out of the folder path.
    - Pick: (b): one mechanism, no per-tab set to forget. (c) is the same test through string parsing.
    - Deviation: `gens.json` entries are never removed (the spec removes one after its jar's sweep). Removing one would let a restored jar restart at gen 0 and revive a cleared folder that is still busy; keeping it costs a few bytes.
    - Deviation: the sweep deletes a folder only when `gen < current` (the spec: not the current one), so a folder above the loaded generation would be kept. *Since 2026-12-05 (i1):* `Gens::load` raises each jar to its highest folder, so none is above it; the case left is PARKED "gens.json loss revives a cleared generation".
- **D5 [confirm, spec deviation]: live profiles are tracked by RAII leases, and seating lives in `tabs/seat.rs`.** The spec's End-state rows read `ViewTab`s and reapers and put the logic in `tabs/jar_pull.rs` and `tabs.rs`.
    - Options: (a) scan `nodes` for live `ViewTab`s plus a reaper list; (b) a registry `Arc<Mutex<Leases>>` (Task 8: a `Live { running, ending }` count per key and a `taken` counter); a `ProfileLease` is held by the `ViewTab`, moves to its reaper (`running` to `ending`), comes back inside `Ended` and is dropped on the UI thread after that host's last pull is merged; (c) *(novel)* try an exclusive open of the folder's `lockfile`.
    - Pick: (b): exact from spawn until the UI has merged, and the `ending` count is what makes D8 possible. (c) loses: WebView2 holds the lock only while its browser lives, not during host start.
- **D6 [confirm, spec deviation]: reaper results are the thread's return value, and quit goes through the same path.**
    - Options: (a) a new `UserEvent` (no proxy reachable from `Drop`, none at quit); (b) `mpsc::Sender` plus a wake in `HostSpawn`, drained in `about_to_wait`, with a blocking `recv_timeout` at quit, and a quit-only pull path; (c) *(novel)* the reaper thread returns `Ended`, the handles live in the static `REAPERS`, `about_to_wait` joins those whose `is_finished()`, and quit joins all.
    - Pick: (c): no channel, no second deadline, one path for close and quit. Cost: a result applies up to 100 ms late (`IDLE_FRAME`, `MINIMIZED_TICK`).
    - Deviation: every host, with or without a jar, gets one 2 s budget (`HOST_EXIT_WAIT`) from when its reaper starts, shared by the pull, the `Shutdown` flush and the exit wait, before the kill (the spec: persistent hosts only). It runs off the UI thread and a healthy host exits at once. At quit the reapers run in parallel, so quit waits at most 2 s in total. A WSL host's wait drops from 3 s to 2 s, and it is killed after that as before.
    - Deviation: the final pull covers every host with a jar whose kind has `Tag::Jars` (ephemeral-jar and second-instance hosts too), not only persistent ones. One rule, and today's quit pull already pulls every jar tab.
    - Risk: a WSL host killed at 2 s may leave its Linux process tree running (`wsl.exe` dies, the tree can outlive it). Trigger: orphaned webkit processes seen after a quit or a close; fix then: a longer budget for Tcp hosts only. Quit joins every reaper (`join_reapers(true)`) before `close_store`, so exit never cuts one off.
    - Consequence: the quit order is written once, in Task 6 "Quit".
- **D7 [confirm, spec deviation]: the WebView2 host's mode is read from `ENV_WEBVIEW2_PROFILE`:** set means `InPrivate` with that name, absent means `Persistent` on `ENV_WEBVIEW2_USER_DATA`. The spec adds env names.
    - Options: (a) a new `ENV_WEBVIEW2_MODE`; (b) the existing variable's presence.
    - Pick: (b). The deleted fallback was the only other reader of "absent". No novel option survived: a third signal copies the same bit.
- **D8 [confirm, spec deviation]: a spawn onto a profile whose only host is still exiting waits for it** (up to the reaper's 2 s budget), as the spec does for CEF roots. The spec names CEF roots only. It is seated like a joiner behind a first: the same deferral and promotion. A key the sweep is deleting is held as `ending` (Task 9), so the same deferral covers it.
    - Options: (a) join and accept that the new environment may attach to a browser that is closing; (b) defer through the seat mechanism until `ending == 0`; (c) *(novel)* the host retries environment creation until it succeeds.
    - Pick: (b). (c) loses: attaching to a dying browser does not fail, it hands back a dead one. Cost: Restart View on a jar's last host takes up to 2 s longer.
- **D9 [confirm, spec gap]: in `Persistent` mode the WebView2 host creates no kill-on-close job of its own.** Today every host puts itself in one (`main.rs:103-105`; `job.rs:1-6`: browsers it starts die with it), so with two hosts on one folder the first host's exit would kill the shared browser and every sibling tab. The spec assumes the browser outlives its first host.
    - Options: (a) skip the host's own job when `Persistent`: the host is already a member of the app's `VIEW_JOB`, so its browser inherits that and dies with the app; the last host closing makes the browser exit by itself, which Task 7's `BrowserProcessExited` wait sees; (b) keep the host job and set `SILENT_BREAKAWAY_OK`, which depends on which job assignment runs first.
    - Pick: (a); `InPrivate` hosts keep their job. *Revised in the final review's fix pass (2026-12-05): InPrivate hosts share one folder too (the app's `<root>/<pid>`), so the first one's job closing hung its siblings (gate `jar` `privatetwo`, red on the old host in run `2026-12-05-p1-privatetwo2`); no WebView2 host makes a job now.* Confirmed by the spike run `2026-12-05-d9-job-spike` (raw under `%LOCALAPPDATA%\claude-runs\manifold\`, source `probe-src\d9_spike.rs`): in all 6 runs two hosts on one folder shared one browser pid; with each host in its own kill-on-close job the second host failed once the first exited (3 of 3: navigation timed out, `ProcessFailed` and `BrowserProcessExited`), and without that job it kept working (3 of 3). Residual risks: the browser was still alive 3 s after its last host exited in 3 of 6 runs, so a closed jar's folder can stay busy for several seconds (the sweep's busy retry defers it, and nothing treats that as a failure) and a spawn onto it may attach to a browser that is still exiting (D8's risk (a); Task 8's `reopen` with `ROUNDS=20` is the check, and a failing round gets a longer `BrowserProcessExited` wait or D8 (c)); a force-killed last host leaves its browser alive until the app exits. Task 8's `twotab` close-first leg is a regression check.

## Files

- Create:
    - `crates/manifold/src/process_manager/reaper.rs`, `reaper/tests.rs`, `prepare.rs`, `prepare/tests.rs`, `profiles/tests.rs`
    - `crates/manifold/src/tabs/seat.rs`, `tabs/seat/tests.rs`
    - `crates/gate/src/jar/support.rs` (Task 1: the helpers), `crates/gate/src/jar/profiles.rs` (the new runs)
- Modify (each task lists its own):
    - app: `process_manager.rs`, `process_manager/profiles.rs`, `process_manager/webkit.rs` (its own `ViewTab`, :176), `process_manager/tests.rs` (call sites only), `process_manager/view_io.rs`
    - app, tabs and session: `tabs.rs`, `tabs/jar_pull.rs`, `tabs/spawn_result.rs`, `closed.rs`, `closed/pending.rs`, `groups.rs`, `session_files.rs`, `session_sync/tests/{spawn.rs, view_modes.rs}`
    - app, jars: `jar.rs`, `jar/defs/{lifecycle.rs, label.rs, tests.rs}`, `node_menu.rs`, `node_menu/tests.rs`, `popups/confirm.rs`, `popups/confirm/tests.rs`
    - app, rest: `event_loop.rs`, `event_loop/view_message.rs`, `fetched.rs`, `profile.rs`, `main.rs`, `main/tests.rs`, `caps/pattern.rs` (doc), `debug/verbs.rs`, `debug/tests.rs`
    - protocol: `lib.rs`, `messages.rs`, `messages/tests.rs`, `host_env.rs`, `transport/tests.rs`
    - hosts: `manifold-view-webview2/src/{main.rs, jar_cdp.rs, ask.rs, scheme.rs}`, `manifold-view-cef/src/main.rs`, `manifold-view-servo/src/main.rs`, `manifold-view-webkitgtk/src/main.rs`
    - gate: `crates/gate/src/jar.rs`, `crates/gate/src/stress.rs` (make `MEMORY` `pub(crate)`)
    - docs: `PARKED.md`, `README.md`, `docs/devlog.md`, `docs/superpowers/specs/2026-10-02-jars-design.md`, `docs/superpowers/specs/2026-10-02-user-data-survey.md`, the spec

---

### Task 1: Splits (mechanical), activation

Place: `process_manager/reaper.rs` (host ending) and `process_manager/prepare.rs` (per-engine spawn preparation), submodules of `process_manager`; `gate/src/jar/support.rs` (the cookie server and jar-file helpers), so the new runs have room.

**Files:**
- Create: `process_manager/reaper.rs`, `process_manager/prepare.rs`, `crates/gate/src/jar/support.rs`
- Modify: `process_manager.rs` (submodule list at :1114-1157), `crates/gate/src/jar.rs`, this plan's and the spec's front matter

**Interfaces:** unchanged. `Prepared` stays `pub(crate)` and its fields become `pub(super)`; `prepare_plain`, `prepare_cef`, `prepare_webview2` and `reap_host` become `pub(super)`; `impl Drop for ViewTab` moves with `reap_host`, reaching private fields through `super::`. In the gate, `Req`, `header`, `user_of`, `cookie_server`, the DPAPI and jar-file readers, `host_jar_lines` and `profile_names` (everything above the `Instance` driver) move to `support.rs`, `pub(super)`.

- [ ] **Step 1: Activate.** Set this plan's front matter and the spec's to `status: active`.
- [ ] **Step 2: Move the code.** `Prepared` and the three `prepare_*` (PM:911-964) to `prepare.rs`; `impl Drop for ViewTab` and `reap_host` (PM:409-483) to `reaper.rs`; the gate helpers to `support.rs`. Move code only; change no logic and no comment text.
- [ ] **Step 3: Verify.** Run `cargo fmt --all && cargo lint -j 8 -- -D warnings && cargo test -p manifold process_manager`, then `cargo unit` through `run.ps1` (the limits test checks the sizes). Expected: ok, 0 failed.
- [ ] **Step 4: Commit.** `refactor: move host ending to reaper.rs and prepare_* to prepare.rs; gate jar helpers to jar/support.rs`.

### Task 2: Wire 17 (`Seed`, `Pull`, `Pulled`, `Seeded`)

Place: `manifold-view-protocol/src/messages.rs` owns the messages and their JSON bodies. Each host's message loop handles them. **[confirm, spec deviation]** The wire bumps twice: 17 here, 18 in phase 2 (`PulledBody` with `storage`, the CEF control link), and the `Pulled` body stays the bare cookie array. The spec has one bump; a single bump at the end of phase 2 would leave phase-1 hosts and app mismatched on `main`.

**Files:**
- Modify: `crates/manifold-view-protocol/src/{lib.rs, messages.rs, messages/tests.rs, host_env.rs, transport/tests.rs}`, `crates/manifold-view-webview2/src/{main.rs, jar_cdp.rs}`, `crates/manifold-view-cef/src/{main.rs, jar_cookies.rs}`, `crates/manifold-view-servo/src/main.rs:186`, `crates/manifold-view-webkitgtk/src/main.rs:497`, `crates/manifold/src/{tabs/jar_pull.rs, event_loop/view_message.rs, process_manager.rs, process_manager/view_io.rs, caps/pattern.rs, jar.rs}`, `crates/manifold/src/session_sync/tests/{spawn.rs, view_modes.rs}`, `crates/manifold/src/main/tests.rs`, `crates/manifold/src/process_manager/tests.rs`

**Interfaces:**
- `PROTOCOL_VERSION: u32 = 17` (lib.rs:56, and the doc line beside it).
- `HostToView::Seed(String)` replaces `SetCookies(String)` (messages.rs:318). `HostToView::Pull { last: bool }` replaces `GetCookies` (:322).
- `ViewToHost::Pulled { last: bool, json: String }` replaces `Cookies(String)` (:692); `json` stays the bare cookie array, and the host echoes the `last` it was asked with. The flag lets the reaper tell its final reply from a periodic reply already queued or in flight when the tab closed (Task 6). New `ViewToHost::Seeded`.
- The seed body, in `messages.rs`, generic so each side parses with its own cookie type and its own `serde_json`:
  ```rust
  #[derive(Serialize, Deserialize)] pub struct SeedBody<C> { pub replace: bool, pub cookies: Vec<C> }
  ```
  It does not use `deny_unknown_fields`, so phase 2 adds `storage` as a `#[serde(default)]` field.
- `host_env::await_cookies` and `ENV_AWAIT_COOKIES` keep their names (phase 2 removes them from CEF). They match `Seed` instead of `SetCookies`.
- The app sends `replace: true` to every host in this task (today's seed-every-host behaviour), so behaviour does not change.
- WebView2 host:
    - `seed_cookies(webview, in_private: bool, body)`:
        - with `replace`, it runs `Network.clearBrowserCookies` before `Network.setCookies`, even when `cookies` is empty (a cleared generation must not keep stale cookies; test `seed_plan_clears_on_replace_even_when_empty` on a pure `seed_plan(&SeedBody) -> Vec<&'static str>` that `seed_cookies` follows);
        - with `replace: false`, it reads `Network.getAllCookies` and sets only `jar_cdp::missing_from(&jar, &live) -> Vec<Value>`, the jar cookies whose `(name, domain, path)` the profile lacks;
        - it sends `ViewToHost::Seeded` when the seed wait ends, however it ends: applied, timed out (today's host sends only `Window` then, :337-339) or the set failed. One `seed_done` function does it on the startup path and the late path (:450), so a deferred joiner never waits on a silent host.
    - `Pull { last }`: the flag is bound to its own request. The CDP completion closure (main.rs:457-471) captures `last` when the request is made, and `pending_cookies` (main.rs:311) becomes a queue of `(last, json)` pairs drained in order at :578, so two reads in flight keep their own flags and a periodic reply is never sent as `last: true`. A failed read still sends nothing.
    - `in_private: bool` stays until Task 7 replaces it by `Mode`.
- CEF host: parses `SeedBody` and ignores `replace` (it is always `true` for CEF: only persistent WebView2 joiners get `false`); seeds as today (:316 and the startup seed). It does not send `Seeded`: only WebView2 is ever seated, so nothing would read it, and phase 2 adds it with CEF's seat. Its pull state (main.rs:317, :435-441) becomes `Option<(bool, PullHandle)>`, set from the request's own `last` at :317 and echoed at :440; a newer `Pull` replaces an older one, and the older one is then never answered (the reaper's final request is always the newest). The CEF host has no seam for a pull test, so this is checked by reading the code.
- Servo and WebKit: their arms rename to `HostToView::Seed(_) | HostToView::Pull { .. } => {}`.

- [ ] **Step 1: Failing protocol tests.** In `messages/tests.rs`, rename the variants in the round-trip test and the variant tables (the compiler lists them) and set `RECORDED_FOR_VERSION` to 17; the hand-counted variant constants at `messages/tests.rs:267-271` change too (`Seeded` adds one on the view-to-host side; the renames keep the other counts). Add `seed_body_round_trips_and_ignores_unknown_fields` (a `SeedBody` round trips; `{"replace":false,"cookies":[],"storage":{}}` parses) and `seeded_round_trips`. Run `cargo test -p manifold-view-protocol`. Expected: compile errors on the renamed variants.
- [ ] **Step 2: Protocol types.** Rename the variants and add `Seeded` and `SeedBody`. Update `host_env.rs` (`await_cookies`, `StartupMessages` and their tests) and `transport/tests.rs`. Re-record the fingerprint by the procedure at `messages/tests.rs:573-581`. Run `cargo test -p manifold-view-protocol`. Expected: `test result: ok`.
- [ ] **Step 3: `missing_from` test.** In `jar_cdp.rs` tests, add `missing_from_keeps_only_cookies_the_profile_lacks`. Input: a jar `[a@x/, b@x/]` and a live `{"cookies":[{"name":"a","domain":"x","path":"/","value":"other"}]}`. Expected: only `b`. A jar cookie with the same name on a different path is kept. Then implement `missing_from`.
- [ ] **Step 4: Hosts.** Change the WebView2, CEF, Servo and WebKit arms as in Interfaces. `ViewToHost::Seeded` is sent exactly once per seed wait (applied, timed out or failed); add `seed_done_sends_seeded_on_applied_timeout_and_failure` and `pull_reply_echoes_last` to the webview2 tests (the latter on the pure queue: `Pull{false}` then `Pull{true}` with both completions pending, then both complete: the replies are `(false, stale)` then `(true, fresh)`). Run:
  ```bash
  cargo test -p manifold-view-webview2 && cargo lint -j 8 -- -D warnings
  ```
  Expected: ok. CEF and WebKit are outside `lint`. Then `cargo check -p manifold-view-cef` as a hard step (its build script needs the CEF download that the gate's `download-cef` step and README "Windows-side crates" provide, built with `depot_tools` off `PATH` as README shows: fetch it, never skip), and `cargo check` of Servo and WebKit only where README "Building Servo on its own" says they build and `grep -rnE "SetCookies|GetCookies|ViewToHost::Cookies" crates/` (expected: no output; the comment mentions at `manifold-view-cef/src/jar_cookies.rs:107`, `process_manager.rs:1044` and `jar.rs:452` are reworded in this task). The commit message lists any host crate left unverified; Task 11 step 4 checks them before the phase closes.
- [ ] **Step 5: App.**
    - `seed_landed_host` (jar_pull.rs:175) sends `HostToView::Seed(serde_json::to_string(&SeedBody { replace: true, cookies }))`.
    - `start_pull` sends `HostToView::Pull { last: false }`.
    - `handle_view_message`'s `Cookies` arm (view_message.rs:27-32) becomes `Pulled { json, .. }`, body unchanged.
    - A new `ViewToHost::Seeded => {}` arm, which Task 8 fills.
    - Update the test sites listed above (the helper at `main/tests.rs:464` that parses `SetCookies` parses a `SeedBody { replace, cookies }`), `view_io.rs:321` and the `caps/pattern.rs:92-93` doc.
- [ ] **Step 6: Verify.** Run `cargo fmt --all && cargo lint -j 8 -- -D warnings && cargo test -p manifold jar`. Expected: ok. Then `cargo unit` through `run.ps1 -Kind probe -Name p1-t2`. Expected: 0 failed.
- [ ] **Step 7: Commit.** `protocol 17: Seed/Pull/Pulled with JSON bodies, Seeded ack`.

### Task 3: `HostSpawn` and a fresh `socket_id` per spawn

Place: `process_manager.rs` (`HostSpawn`, `spawn_tab`, `fresh_socket_id`) and `process_manager/prepare.rs`.

**Files:**
- Create: `process_manager/prepare/tests.rs`
- Modify: `crates/manifold/src/process_manager.rs`, `process_manager/prepare.rs`, `process_manager/webkit.rs`, `process_manager/view_io.rs` (the :57 doc on socket-id reuse), `process_manager/tests.rs`, `crates/manifold/src/tabs.rs` (`spawn_tab_async`)

**Interfaces:**
```rust
pub(crate) struct HostSpawn {
    pub kind: ViewKind,
    pub tab_id: NodeId,
    pub socket_id: String,          // fresh_socket_id, made once per spawn before prepare (every prepare_* reads it)
    pub initial_url: String,
    pub custom_cef: Option<PathBuf>,
    pub settings: HostSettings,
    pub owner_hwnd: Option<u64>,
    pub wake: view_io::Wake,
}
pub fn spawn_tab(spawn: HostSpawn) -> Result<ViewTab, SpawnError>;
pub(crate) fn fresh_socket_id(tab_id: NodeId) -> String; // "{tab_id}-{pid}-{n}", n from one AtomicU64
// ViewDesc::prepare: fn(&mut HostSpawn) -> Result<Prepared, SpawnError>  (rows :104/:126/:149/:173); `&mut` so Task 8's prepare can take the profile out
```
Task 8 adds `profile: Option<PersistentProfile>`. Its doc comment states that it is the whole spawn request.

- [ ] **Step 1: Implement.** Add `HostSpawn` and change the signature and the `prepare` fn type. Every `prepare_*` reads what it needs from the `&mut HostSpawn`. The socket block (PM:1019-1030) binds `spawn.socket_id` once. Delete `SOCKET_ID_FALLBACK_COUNTER`, `fresh_fallback_socket_id` (PM:662-670) and the retry in `listen_local_pair_with_retry` (PM:624); rename it `listen_local_pair` if only the retry made it different. Rewrite `ViewTab::socket_id`'s doc (PM:221-227): fresh per spawn. `spawn_tab_async` builds the `HostSpawn`. `webkit.rs:176`, the one other `ViewTab` constructor, keeps its TCP naming (socket id = tab id; WebKit has no frame file and no jar), so `remove_frame_file`'s prefix match must still hold for both id shapes.
- [ ] **Step 2: Test** in `prepare/tests.rs`, `fresh_socket_ids_differ_and_never_prefix_match_a_frame_file`: two ids for one tab differ; `remove_frame_file(&tab.to_string())` leaves `manifold-frame-{id}-g0.bin` of a `"{tab}-{pid}-{n}"` id in place (frame_buffer.rs:45 requires digits after `-g`) and still removes the tab-id shape WebKit uses (`"7"`).
- [ ] **Step 3: Verify.** Run `cargo fmt --all && cargo lint -j 8 -- -D warnings && cargo test -p manifold process_manager`, then `grep -rn "fresh_fallback_socket_id\|SOCKET_ID_FALLBACK" crates/`. Expected: tests ok; no grep output. Then `cargo unit` through `run.ps1 -Kind probe -Name p1-t3`. Expected: 0 failed.
- [ ] **Step 4: Commit.** `process_manager: HostSpawn request, fresh socket_id per spawn; delete the stale-pipe fallback`.

### Task 4: `HostJar` on `ViewTab`; delete `jar_tabs`

Place: the type `HostJar` in `jar.rs`, beside `TabCookies`. The field lives on `ViewTab`. Kept apart from Task 5 (considered and rejected: a fold): this one is a pure refactor with no behaviour change, and Task 5 already touches about 25 files; one commit that moved the binding and defined generations would not bisect. The price is the sites touched twice (Step 2).

**Files:**
- Modify: `crates/manifold/src/jar.rs`, `process_manager.rs` (and `fake_fed`, :335), `process_manager/webkit.rs` (`jar: None`), `tabs.rs` (`pending_jar_switch` :753; `spawn_tab_async`: `TabSpawnOutcome.jar` is `Option<ProfileKey>`, `gen: 0`), `session_sync/tests/costs.rs:175`, `tabs/jar_pull.rs`, `tabs/spawn_result.rs`, `jar/defs/label.rs:215,227`, `jar/defs/lifecycle.rs:318-332`, `main/tests.rs`, `jar/tests.rs:488-511`, `session_sync/tests/spawn.rs`

**Interfaces:**
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub(crate) struct ProfileKey { pub jar: NodeId, pub gen: u64 } // jar.rs: a jar and its generation, the one pair used everywhere (outcome, host, registry, folder name)
pub(crate) struct HostJar { pub key: ProfileKey, pub cookies: TabCookies } // jar.rs; key.gen is 0 until Task 5
pub(crate) jar: Option<HostJar>,   // ViewTab field; set at landing for every tab that has a jar (D3), else None
impl App { pub(crate) fn merge_pull(&mut self, host: &mut HostJar, json: &str) -> bool; } // the one merge
```
- `spawn_tab`, `webkit.rs` and `fake_fed` build a `ViewTab` with `jar: None`; `HostSpawn` is unchanged.
- `seed_landed_host(id, key: Option<ProfileKey>, tab: &mut ViewTab)` (it took `&ViewTab` and `Option<NodeId>`; its one caller, `spawn_result.rs:67`, binds `mut tab` and passes `&mut tab` and the outcome's key, which `spawn_tab_async` builds with `gen: 0` until Task 5) sets `tab.jar = key.map(|key| HostJar { key, cookies })`, with `TabCookies::seeded` when the kind has `Tag::Jars` and `default()` otherwise. A host that never lands has no binding, so nothing pulls it.
- `apply_pulled_cookies(tab_id, json)` (jar_pull.rs:65) takes the tab's `HostJar` out of its `ViewTab`, calls `merge_pull` (the body of today's function) and puts it back.
- Releasing a hold leaves `tab.jar` alone (`finish_sleep` can return `Stay`, and the tab keeps running); only `ViewTab::end` takes it. `apply_pulled_cookies` and `merge_pull` do nothing for a tab with `jar: None` (an ended tab, or one whose spawn never landed).

- [ ] **Step 1: Failing test.** In `jar/tests.rs`, add `pull_merges_through_the_hosts_own_binding`: a `fake_fed` `ViewTab` with `jar: Some(HostJar { .. })` gets a `Pulled` body with a new cookie; the jar holds it, `tab.jar` is still set (no hold exists), and `CookieState` has no `jar_tabs` field. Add `pull_on_a_tab_without_a_binding_is_ignored`: a tab with `jar: None` gets a `Pulled` and nothing changes. Run `cargo test -p manifold pull_`. Expected: compile failure.
- [ ] **Step 2: Implement.** Delete `jar_tabs` (jar.rs:435-446) and its line in `forget` (:463). Move every reader: `pending_jar_switch` and `label.rs:215,227` read `tab.jar.as_ref().map(|h| h.key.jar)`; `clear_jar_cookies` iterates live `ViewTab`s. The tests that set `jar_tabs` by hand (`main/tests.rs`, 28 `jar_tabs`/`jar_reseed` sites, the `jar_reseed` ones changed in Task 5, and `jar/tests.rs:488-511`) set `tab.jar` on a live `fake_fed` tab instead. `jar_reseed` stays in this task, keyed by tab id as today: Task 5 depends on `HostJar`, so the sites it rewrites (`label.rs`, `tabs.rs`, `lifecycle.rs`, the tests) are touched twice, the price of a green `main` at every commit.
- [ ] **Step 3: Verify.** Run `cargo fmt --all && cargo lint -j 8 -- -D warnings && cargo test -p manifold jar`, then `grep -rn "jar_tabs" crates/manifold/src`. Expected: ok; no grep output. Then `cargo unit` through `run.ps1 -Kind probe -Name p1-t4`. Expected: 0 failed.
- [ ] **Step 4: Commit.** `jar: the host's jar binding lives on its ViewTab (HostJar); delete jar_tabs`.

### Task 5: Generations, the lock, Clear Site Data

Place:
- `process_manager/profiles.rs`: `Gens`, `SiteData`, the lock (spec's file). `mod profiles` is private today (`process_manager.rs:1120`); it becomes `pub(crate) mod profiles` here, since `jar.rs` and `tabs` use its types.
- `profile.rs`: `site_data_dir`.
- `jar/defs/lifecycle.rs`: `clear_site_data`.

**Files:**
- Create: `process_manager/profiles/tests.rs`
- Modify: `PARKED.md`, `process_manager.rs` (`pub(crate) mod profiles`), `process_manager/profiles.rs`, `profile.rs` (and `tests_have_no_profile_dir` ~:206), `main.rs` (`App::load`), `jar.rs` (`CookieState::site`; `jar_reseed` out; `forget`), `tabs/jar_pull.rs` (`merge_pull` gen rule, `apply_pulled_cookies` filter :66-68), `tabs.rs` (`spawn_tab_async` reads `gens.current(jar)` instead of `0`; `pending_jar_switch` :753), `tabs/spawn_result.rs` (landing), `jar/defs/{lifecycle.rs:130-144,318-332, label.rs:215,227,267-275, tests.rs:300-321,403-404,522-523}`, `node_menu.rs:77,599,1021`, `node_menu/tests.rs:972`, `debug/verbs.rs:851-859`, `debug/tests.rs:203,398-402`, `popups/confirm.rs:257`, `jar/tests.rs`, `main/tests.rs:21,54`, `session_sync/tests/spawn.rs:693`, `crates/gate/src/jar.rs` (the strings that say Clear Cookies; the grep in Step 5 finds them)

**Interfaces:**
```rust
// profile.rs
pub(crate) fn site_data_dir() -> Option<PathBuf>;            // dir()?.join("site-data"); None under cfg(test)
// profiles.rs
pub(crate) fn take_lock_at(dir: &Path) -> Option<File>; // create_dir_all(dir), open dir/lock, File::try_lock; None if held or unusable (an I/O error is logged to stderr here)
#[derive(Default, Clone)] pub(crate) struct Gens { gen: HashMap<NodeId, u64>, cleared: HashMap<NodeId, u64> }
impl Gens {
    pub(crate) fn load(root: Option<&Path>) -> Gens;          // missing or unreadable: empty
    pub(crate) fn current(&self, jar: NodeId) -> u64;         // 0 if absent
    pub(crate) fn is_cleared(&self, key: ProfileKey) -> bool; // key.gen < cleared(key.jar); the "empty jar" tooltip and `pending_jar_switch` (which adds its own `jar != current_jar`) use it
    pub(crate) fn bump(&mut self, jar: NodeId, root: Option<&Path>);  // gen + 1; writes gens.json (store::atomic::replace)
    pub(crate) fn clear(&mut self, jar: NodeId, root: Option<&Path>); // bump, then raises `cleared` to the new gen
}
#[derive(Default)] pub(crate) struct SiteData { pub(crate) root: Option<PathBuf>, _lock: Option<File>, pub(crate) gens: Gens, /* Task 8 adds `pub(crate) live: Registry`, the lease registry */ } // Default: root None, no lock (CookieState derives Default; App::default() reads nothing)
impl SiteData {
    pub(crate) fn open(dir: Option<PathBuf>) -> (SiteData, Option<String>); // lock, then Gens::load; root is None unless the lock is held; Some(notice) when a dir was given and the lock was not taken
    #[cfg(test)] pub(crate) fn for_test(root: PathBuf) -> SiteData;         // root Some, no lock file
}
// lifecycle.rs
pub(crate) fn clear_site_data(&mut self, id: NodeId);         // renamed from clear_jar_cookies
```
- **A profile is persistent iff `root` is `Some`**: the lock is a field of `SiteData` (no static, no flag), taken by `App::load`, which runs before any task that reads `site-data/` (the sweeps that run before it touch only per-pid folders). The second instance has `root: None`, so it reads and writes no gens file: `gens.json` has one writer, the lock's holder.
- **`App::load`** builds `SiteData::open(profile::site_data_dir())` after `Self::new`. When `open` returns a notice it pushes it on `toasts.save_toast_queue` and stderr, once: "Sign-ins are not saved in this window: another Manifold holds the profile, or it cannot be locked." `App::default()` reads nothing (CLAUDE.md "Tests and the user's profile").
- **Gen on spawn.** `spawn_tab_async` reads `gens.current(jar)` (Task 4 wrote `0`) into the outcome's `ProfileKey`, and `seed_landed_host` copies the key into `HostJar`. A Clear that lands during an in-flight spawn leaves the landing host on the old generation: its pulls are dropped (`merge_pull`) and `is_cleared` makes it switch when out of sight, so landing needs no extra check; `main/tests.rs:482-495`, which asserts a Clear during a spawn needs no handling, is rewritten to assert exactly that.
- **`merge_pull`** returns `false` and changes nothing when `host.key.gen < gens.current(host.key.jar)`. That one check covers running hosts, the reaper's last pull (Task 6) and a tab closed just before a Clear; Task 6 therefore lands with the filter already in place.
- **`clear_site_data`** does today's clear (empty the jar's cookies, mark dirty), then `gens.clear(id)`, then `sweep_jar_switches()`. Task 9 adds the sweep request.
- **`after_jar_ephemeral_changed(id, on)`** calls `gens.bump(id)` when `on`. Turning it off needs no bump: the gen bumped at "on" has no folder, so the jar starts empty. Clear is local only (`clear_jar_cookies` has no remote path).
- **Confirm text** (`jar_confirm_text`, Clear arm): title `format!("Clear site data in {}?", label)`; detail "Sign-ins, cookies and the data sites stored are removed. Open tabs restart on the empty jar when next out of sight; anything signed in before then is not kept."; button "Clear". **Menu item:** "Clear Site Data...". `NodeAction::ClearJarCookies` becomes `ClearSiteData`; `JarConfirm::Clear` and the debug verb `CLEARJAR` keep their names (the verb calls `clear_site_data`).

- [ ] **Step 1: Failing unit tests** in `profiles/tests.rs`, each using `store::testutil::temp_dir`:
    - `bump_persists_and_reloads`: `Gens::load` returns the new gen; the floor is memory only (a reloaded `Gens` has `is_cleared` false for the old key); `bump` leaves it alone.
    - `clear_raises_the_floor_bump_does_not`.
    - `second_lock_on_one_dir_is_refused`: `take_lock_at(d)` is `Some`, a second call is `None`, after the first is dropped a third is `Some`.
    - `open_without_the_lock_is_throwaway_with_one_notice`: with the lock held elsewhere, `SiteData::open(Some(d))` has `root: None` and `Some(notice)`; `open(None)` has neither.
- [ ] **Step 2: Failing app tests** in `jar/tests.rs`, each with `app.cookies.site = SiteData::for_test(temp_dir(..))` and a live `fake_fed` tab holding a `HostJar`:
    - `last_pull_from_before_a_clear_is_dropped`: a host at gen 0, then `clear_site_data`; `merge_pull` with a cookie returns `false`, and the jar stays empty and its dirty state is as the clear left it (the pull marks nothing).
    - `running_hosts_pull_after_a_clear_is_dropped_and_it_switches`: after the clear, `is_cleared(host.key)` is true and its `Pulled` is dropped.
    - `ephemeral_on_bumps_gen_and_drops_old_pulls_but_does_not_switch`.
    - In `profile.rs`: `tests_have_no_profile_dir` also asserts `site_data_dir().is_none()`.
- [ ] **Step 3: Implement** the Interfaces. Delete `jar_reseed` (jar.rs:446, `forget` :480), the filter at jar_pull.rs:66-68, and its uses at `tabs.rs:753`, `label.rs:215,227` and `lifecycle.rs:318-332`: they now call `gens.is_cleared` or `merge_pull`. `CookieState::forget` destructures `site: _` with a comment that profile state is per jar and outlives a node.
- [ ] **Step 4: Rename and texts.** Update every test that names the old flow to the new strings and names, in the same commit as the rename: `node_menu/tests.rs:972`, `debug/tests.rs:203,398-402`, `jar/defs/tests.rs:300-321,403-404,522-523`, `session_sync/tests/spawn.rs:693`, `main/tests.rs` (its `jar_reseed` sites, :21, :54 and :482-495).
- [ ] **Step 5: Verify.** Run:
  ```bash
  cargo fmt --all && cargo lint -j 8 -- -D warnings && cargo test -p manifold profiles && cargo test -p manifold jar && cargo test -p manifold profile
  ```
  Expected: ok. Then `grep -rniE "jar_reseed|clear_jar_cookies|ClearJarCookies|clear cookies" crates/` (case-insensitive, gate included). Expected: no output; reword any comment hit in this commit. Then `cargo unit` through `run.ps1 -Kind probe -Name p1-t5`. Expected: 0 failed.
- [ ] **Step 6: Commit.** `jar: generations with a cleared floor replace jar_reseed; Clear Site Data; site-data lock`. The commit includes the PARKED entry from D4.

### Task 6: The reaper for every host; quit through it

Place: `process_manager/reaper.rs` (`ViewTab::end`, the thread, `REAPERS`, `join_reapers`). The lease types arrive in Task 8, with their first user (nothing here may be dead code at this commit).

**Files:**
- Create: `process_manager/reaper/tests.rs`
- Modify: `process_manager/reaper.rs`, `process_manager.rs` (`begin_shutdown` :299; `ViewTab::ended`; `shutdown_started` :389), `process_manager/webkit.rs` (`ended: false`; `fake_fed` :335 and `spawn_tab` are in `process_manager.rs`), `process_manager/view_io.rs` (`Writer::shutdown_started` :269), `closed/pending/tests.rs:240-258`, `main.rs:627` (`finish_cache_removals` stays after `drop(app)`), `process_manager/profiles.rs:47-54` (its doc), `event_loop.rs:174-184,227-235`, `tabs.rs:407-423`, `tabs/jar_pull.rs` (`final_cookie_pull`, `QUIT_PULL_WAIT`, `apply_done`), `closed.rs:106`, `closed/pending.rs:223`, `groups.rs:102`, `session_files.rs:519`, `session_sync/tests/spawn.rs:696-735`

**Interfaces:**
```rust
// reaper.rs
pub(super) const HOST_EXIT_WAIT: Duration = Duration::from_secs(2);   // one budget per host, from the thread's start: pull, Shutdown flush and exit wait (spec "Ending a host"; D6)
pub(crate) struct Ended { pub last: Option<(HostJar, String)> }       // Task 8 adds `lease`
pub(super) static REAPERS: Mutex<Vec<JoinHandle<Ended>>>;            // every host-ending thread, Tcp included; folder removals and sweeps are on CACHE_REMOVALS
pub(super) struct Ending { kind, child: Option<Child>, writer, events_rx, frame_map, socket_id, cache_dir, profile_slot, jar, stuck }
pub(super) fn spawn(e: Ending) -> io::Result<JoinHandle<Ended>>;      // the thread body; tests call this and join
impl ViewTab { pub(crate) fn end(&mut self); }                       // what Drop does; idempotent through `ViewTab::ended`
pub(crate) fn join_reapers(all: bool) -> Vec<Ended>;                 // false: the handles that report is_finished() (about_to_wait); true: every handle (quit)
// App (tabs/jar_pull.rs)
pub(crate) fn apply_done(&mut self, done: Vec<Ended>);               // merges the last pulls (Task 8: drops the leases); about_to_wait calls it with join_reapers(false), quit with join_reapers(true)
pub(crate) fn end_all_hosts(&mut self);                              // ViewTab::end on every live tab
```
- **Thread order:**
    1. If `jar.is_some()`, the kind has `Tag::Jars` and the host is not stuck: send `Pull { last: true }`, then read `events_rx` until `Pulled { last: true, .. }` (a `Pulled { last: false, .. }`, queued or in flight from a periodic pull, is dropped: the final reply supersedes it), a closed channel (a crashed host) or the thread's deadline (`HOST_EXIT_WAIT` after it starts), dropping other messages. This pulls every host with a jar, wider than the spec's persistent hosts (a deviation, D6).
    2. `writer.shutdown()`; `wait_finished` up to `SHUTDOWN_FLUSH`, skipped when stuck.
    3. Every host then gets until the same deadline to exit before the kill (deviation, D6): a healthy host exits at once, so the wait costs nothing. A stuck host is killed at once; no child (tests) skips the wait.
    4. Drop `frame_map`, `remove_frame_file(socket_id)`, `remove_cache_dir(dir, slot)` (unchanged: it starts its own retry thread on `CACHE_REMOVALS`, so the reaper does not wait for the folder, and a reaper pushes nothing to `REAPERS`).
    5. Return `Ended { last }`. If the thread cannot be started, `end` kills the child at once without waiting (the one thing its comment at PM:436-439 allows on the UI thread) and logs it.
- **`ViewTab::end` (Drop calls it):** returns at once if `ended`, else sets it (a new `ViewTab` bool, `false` in `spawn_tab`, `webkit.rs` and `fake_fed`). A tab with no child (a `fake_fed` fake) sends `writer.shutdown()` itself, as today's Drop does before its child check, and ends there. Every other kind, Tcp (WebKit/WSL) included (`webkit.rs` builds the same parts), leaves `Shutdown` to the reaper (order 2), after the pull if the host has one. With a child it reads `stuck` first, then takes the parts out of fields that stay in place: `child.take()`, `writer.clone()` (`Clone`, view_io.rs:213), `mem::replace(&mut events_rx, mpsc::channel().1)`, `mem::take(&mut frame_map)` (`FrameMap: Default`), `cache_dir.take()`, `profile_slot.take()`, `jar.take()`, and starts the reaper, which sends `Shutdown` (order 2). A second call, and the real `Drop` after a quit-time `end`, stop at the marker. Tests never give a tab a child, so nothing they do pushes to `REAPERS`. The one test seam for results is `#[cfg(test)] ViewTab::end_for_test(&mut self) -> Ended`: `end` on a childless tab that returns `Ended { last: None }` (Task 8 adds its lease) instead of starting a thread; seat and sweep tests feed it to `apply_done`.
- **`apply_done(Ended)`:** `merge_pull` the `last` pull (Task 5's generation check drops one from before a Clear); `merge_pull` marks the jar dirty. Task 8 drops the lease after the merge.
- **Quit (D6).** `exiting` becomes: `flush_pending_settings`; `end_all_hosts`; `apply_done(join_reapers(true))` (the reapers run in parallel, so this join is the one shared deadline, 2 s at most); `flush_dirty_jars(None)`; `close_store`. `main` keeps `finish_cache_removals()` after `drop(app)`, as today: it joins cache-dir removals and sweeps (on `CACHE_REMOVALS`) in a loop until the list is empty, and its doc (`process_manager/profiles.rs:47-54`) is rewritten, since WebKit reaps now use `Ending`.
- **Deleted:** `final_cookie_pull` and `QUIT_PULL_WAIT`; `Drop`'s Tcp branch and the separate `reap_host` Tcp thread (Tcp hosts use `Ending`); `begin_shutdown`, `begin_tabs_shutdown`, `begin_view_shutdown` and their four callers' lines (each tab's drop now starts its own parallel reaper, which is what the batching bought); the PM:436-439 comment; `SHUTDOWN_FLUSH`'s use in `Drop` (it stays in the reaper); `FakePeer::shutdown_started` (PM:389) and `Writer::shutdown_started` (view_io.rs:269), which only the test below read; the tests `quitting_sends_every_view_shutdown_before_the_drop` and `the_tabs_under_a_group_all_get_shutdown_together` (`session_sync/tests/spawn.rs`), whose property the reaper tests cover.

- [ ] **Step 1: Check what is deleted.** Read each `begin_tabs_shutdown` and `begin_view_shutdown` caller and confirm each exists only to overlap `SHUTDOWN_FLUSH`; report any other use instead of deleting it. Confirm `flush_dirty_jars` writes only jar files (it calls `save_jar`).
- [ ] **Step 2: Failing tests** in `reaper/tests.rs`. A `fake_fed` tab gives the peer; `Ending::from_fake(&mut tab)` (`cfg(test)`) takes its parts with `child: None`. Every wait is a join or `recv` with a 10 s deadline; assert order and content, never elapsed time.
    - `reaper_pulls_then_shuts_down_and_returns_the_last_pull`: the peer answers `Pull { last: true }` with `Pulled { last: true, json: "[]" }` and then sees `Shutdown`, in that order; the result is `Ended { last: Some((_, "[]")) }`.
    - `stale_periodic_pulled_is_not_the_final_reply`: the peer queues `Pulled { last: false, json: "[stale]" }` before and after the request, then answers with `last: true` and `"[]"`; `last` holds `"[]"` (fails if the reaper takes the first `Pulled`).
    - `silent_host_is_shut_down_once_its_budget_ends`: the peer never answers; it sees `Pull { last: true }` then `Shutdown`, and `last` is `None`.
    - `crashed_host_ends_the_pull_wait_early`: the peer drops its end; `last` is `None` and the join returns.
    - `stuck_host_ends_without_a_pull`: `stuck: true`; the peer sees only `Shutdown`.
    - `host_without_tag_jars_is_never_pulled`.
    - `end_on_a_childless_tab_sends_shutdown_once`: `end()` twice, then the drop; the peer received exactly one `Shutdown`.
    - `reaper_removes_the_frame_file_after_exit`: a frame file created under the id's name (through the protocol crate's own naming) is gone after the join.
    - `last_pull_from_before_a_clear_is_dropped_by_apply_done`: the Task 5 case, through `apply_done`.
    - In `closed/pending/tests.rs`, `finishing_shuts_the_tabs_down_once_with_one_deadline` becomes `finishing_shuts_the_tabs_down_once`: after the finish, each tab's peer received exactly one `Shutdown`, as its last message, and no other `Shutdown`; the `shutdown_started` comparison goes with the field, and the one-deadline half is the reapers' parallel join (childless tabs shut down inline, so the test never touches `REAPERS`; no test pushes to or joins it).
- [ ] **Step 3: Implement** the Interfaces, the `Drop`/`end` split and the quit path. Delete the listed items.
- [ ] **Step 4: Verify.** Run:
  ```bash
  cargo fmt --all && cargo lint -j 8 -- -D warnings && cargo test -p manifold reaper
  ```
  Expected: ok. Then `grep -rn "final_cookie_pull\|begin_view_shutdown\|begin_tabs_shutdown\|begin_shutdown\|QUIT_PULL_WAIT" crates/`. Expected: no output.
- [ ] **Step 5: Full unit run.** Run `powershell -NoProfile -File "$USERPROFILE/.claude/runs/run.ps1" -Kind probe -Name p1-t6 -Command "cargo unit"`. Expected headline: `cargo test: N passed, 0 failed`.
- [ ] **Step 6: Commit.** `process_manager: every host ends on a reaper thread with a last pull; quit joins them`.

### Task 7: The WebView2 host's `InPrivate | Persistent` mode

Place: `manifold-view-webview2/src/main.rs` (mode and environment), `scheme.rs` (environment options), `ask.rs` (`PermissionRequested`).

**Files:**
- Modify: `PARKED.md`, `crates/manifold-view-webview2/src/{main.rs, scheme.rs, ask.rs}`

**Interfaces:**
```rust
enum Mode { InPrivate { profile: String }, Persistent }   // main.rs; from ENV_WEBVIEW2_PROFILE (D7)
fn create_composition_controller(env, hwnd, mode: &Mode) -> Result<(..., ...), Error>; // :864; no fallback
pub fn environment_options(mode: &Mode) -> ...;            // scheme.rs:31; Persistent adds "--disk-cache-size=67108864"
pub fn deny_engine_permission_saving(webview: &ICoreWebView2); // ask.rs; PermissionRequested -> SetSavesInProfile(false)
```
- **InPrivate:** if the runtime lacks `ICoreWebView2Environment10`, or `CreateCoreWebView2ControllerOptions` fails, the host exits through `or_exit` with "This WebView2 runtime cannot open private tabs (needs Environment10)". The fallback at `main.rs:882-888` is deleted. **[confirm, spec deviation]** The spec puts that reason on the failed card; here the host's exit text reaches only the log, because the card takes its reason from `SpawnError`/`Crashed`. This commit adds PARKED "Environment10 reason on the failed card" (trigger: a user report; evidence `main.rs:882-888`).
- **D9 job rule:** `main.rs:103-105` calls `job::kill_on_close` and `assign_self` only when `matches!(mode, Mode::InPrivate { .. })` (the mode is read before the job). `Persistent` logs `eprintln!("jar: persistent profile {folder}")` beside InPrivate's existing `jar: InPrivate profile {name}` line (:879), which Task 10's `second` reads.
- **Both modes seed and pull.** The `in_private` guards at :456 and :807-811 go. Every use site of `in_private` (:203, :339, :450, :456, :807) reads `mode`.
- **`Shutdown` (:559-566):** `Close()`, then in `Persistent` mode wait up to 1.5 s for `BrowserProcessExited` (registered at environment creation, pumped with the existing `wake.wait(deadline)`, no sleep), then return; InPrivate returns at once. The event fires only for a folder's last host, so siblings spend the full 1.5 s inside the reaper's budget, off the UI thread. The pull runs before `Shutdown`, so this wait gets only the budget the pull left, and after D9 a sibling killed while it waits does not touch the browser. The browser can outlive its last host by several seconds (spike, D9: alive 3 s later in 3 of 6 runs), so the wait is best effort: a timeout is not an error, the host returns, and the folder is simply busy until Task 9's sweep retries it.
- **`PermissionRequested`** is a new handler (the host has none today), registered in both modes. It sets only `SavesInProfile(false)` through `ICoreWebView2PermissionRequestedEventArgs3` and leaves the decision `Default`. Phase 3 answers from the jar.

- [ ] **Step 1: Check the API.** Confirm `ICoreWebView2PermissionRequestedEventArgs3` and `add_BrowserProcessExited` exist in webview2-com 0.39.1 (grep the vendored crate); if either does not, stop and report. Grep every caller of `environment_options` and pass `mode` through each.
- [ ] **Step 2: Unit tests** (main.rs tests from :923, or a new `mode` test file if the inline block nears 250 lines):
    - `mode_from_env`: profile set gives `InPrivate`, unset gives `Persistent`.
    - `persistent_options_cap_the_disk_cache`: the additional arguments contain `--disk-cache-size=67108864` for `Persistent` and not for `InPrivate`.
- [ ] **Step 3: Implement** the Interfaces.
- [ ] **Step 4: Verify.** Run `cargo fmt --all && cargo lint -j 8 -- -D warnings && cargo test -p manifold-view-webview2`. Expected: ok. Check `wc -l crates/manifold-view-webview2/src/main.rs` minus its test block: under 1,200 production lines. Then `cargo unit` through `run.ps1 -Kind probe -Name p1-t7`. Expected: 0 failed.
- [ ] **Step 5: Commit.** `webview2 host: InPrivate|Persistent mode; no default-profile fallback; SavesInProfile off; disk cache cap; browser-exit wait`.

### Task 8: Persistent profiles in the app: leases, seats, deferral, promotion

Place:
- `process_manager/profiles.rs`: the lease registry, `PersistentProfile`, `claim`, `profile_dir`.
- `tabs/seat.rs`: seat decision, deferral, promotion, `Seeded`.
- `prepare.rs`: `prepare_webview2` reads `HostSpawn::profile`.

**Files:**
- Create: `tabs/seat.rs`, `tabs/seat/tests.rs`, `crates/gate/src/jar/profiles.rs`
- Modify: `PARKED.md`, `process_manager/profiles.rs`, `process_manager/profiles/tests.rs`, `process_manager/prepare.rs`, `process_manager.rs` (`HostSpawn`, `ViewTab::lease`, `lease` in `fake_fed`), `process_manager/webkit.rs` (`lease: None`), `process_manager/reaper.rs` (`Ending.lease`, `Ended.lease`), `tabs.rs` (`spawn_tab_async` :358 split; `SpawnTracker::test_leases` (`cfg(test)`); `SpawnTracker::seating`, `reset`, `forget`'s destructure, which lists `test_leases` too), `tabs/jar_pull.rs` (`seed_landed_host`, `apply_done` drops the lease), `tabs/spawn_result.rs`, `event_loop/view_message.rs` (`Seeded` arm), `event_loop.rs` (`about_to_wait` calls `seat_sweep` after `apply_done`), `node_store.rs:395` (`forget_id`), `jar/defs/lifecycle.rs` (`is_ephemeral` to `pub(crate)`), `crates/gate/src/jar/support.rs`, `crates/gate/src/all.rs:266` (`SKIP_RUNS`), `crates/gate/src/jar.rs` (`twotab`, `reuse`, `ten`, `switchnow`, `switchclear`), `session_sync/tests/spawn.rs` (the landing helper takes the tab's lease from `test_leases`)

**Interfaces:**
```rust
// profiles.rs (D5; ProfileKey is Task 4's)
pub(crate) struct Live { pub(crate) running: usize, pub(crate) ending: usize }
pub(crate) struct Leases { pub(crate) live: HashMap<ProfileKey, Live>, pub(crate) taken: u64 }   // `taken` counts every claim ever made: the sweep's staleness check (Task 9)
pub(crate) type Registry = Arc<Mutex<Leases>>;
pub(crate) struct ProfileLease { registry: Registry, key: ProfileKey, ending: bool, pub(crate) joiner: bool }   // `joiner`: `running > 0` at the claim; `seed_landed_host` reads it
impl ProfileLease { pub(crate) fn end(&mut self) /* running -> ending */ }   // Drop decrements the count it holds and removes a zero entry
pub(crate) fn profile_dir(root: &Path, key: ProfileKey) -> PathBuf; // root/webview2/<jar>-<gen>
pub(crate) struct PersistentProfile { pub dir: PathBuf, pub lease: ProfileLease }
pub(crate) enum Claim { Throwaway, Defer, Seat(PersistentProfile) }
impl SiteData {
    pub(crate) fn claim(&self, kind: ViewKind, key: Option<ProfileKey>, ephemeral: bool) -> Claim;
    //   The seat decision and the lease in one call under one registry lock: not persistent (`kind` is not WebView2, `root` is `None`, `key` is `None`, or the jar is `ephemeral`) -> `Throwaway`; `running > 0` -> `Seat` with a joiner lease; `ending > 0` (a host still exiting, or the sweep deleting the key) -> `Defer`; else `Seat` with a first's lease. The lease (running + 1, `taken` + 1) is part of the `Seat`; `taken` counts claims only (the sweep's `ProfileLease::deleting`, Task 9, adds one `ending` and leaves it alone), so no lease is ever asked for separately and the `ending` check is atomic with it. `ephemeral` is `App::is_ephemeral(jar)` for the spawn's resolved jar (lifecycle.rs, private today: Task 8 makes it `pub(crate)`; `resolve_jar`'s bool means "fell back to Default", not this).
    pub(crate) fn live(&self, key: ProfileKey) -> (usize, usize);   // (running, ending)
}
// ViewTab gains `lease: Option<ProfileLease>`; reaper.rs: Ending.lease, Ended.lease
// tabs/seat.rs
pub(crate) struct Seating { pub(crate) first: Option<NodeId>, pub(crate) waiting: VecDeque<TabSpawn> }
// tabs.rs: SpawnTracker gains `seating: HashMap<ProfileKey, Seating>`. `reset` clears it with `spawning`; `forget`'s destructure lists it. Not in SiteData: process_manager must not see tabs types
impl App {
    fn seat_for(&mut self, spawn: TabSpawn, key: Option<ProfileKey>, ephemeral: bool) -> Option<(TabSpawn, Option<PersistentProfile>)>;   // Some: launch now with its profile (None: throwaway; a joiner's lease has `joiner: true`); None: deferred, the spawn is on `waiting`. Takes the lease itself through `site.claim`
    pub(crate) fn on_seeded(&mut self, tab: NodeId);
    pub(crate) fn seat_sweep(&mut self);                         // about_to_wait, after apply_done
    pub(crate) fn drop_waiting_joiner(&mut self, tab: NodeId) -> bool;   // from forget_id
}
```
- `HostSpawn` gains `profile: Option<PersistentProfile>`. `prepare_webview2` takes it with `Option::take`, and `Prepared` gains a `lease` field that `spawn_tab` moves into the `ViewTab`. For `None`: as today (per-pid folder, slot, `ENV_WEBVIEW2_PROFILE`). For `Some`: `ENV_WEBVIEW2_USER_DATA = dir`, no profile env (so the host reads `Persistent`, D7), `cache_dir: None`, `profile_slot: None`.
- `ViewTab::end` (and `end_for_test`) also calls `lease.end()` and puts the lease in `Ending` (`Ended.lease` for `end_for_test`); the reaper returns it in `Ended.lease`; `apply_done` drops it after the `merge_pull`. So a spawn made after the reaper finished but before its result applies still sees the profile `ending`, and never seeds from a jar that lacks the last pull.
- **`spawn_tab_async` is split.** The bookkeeping half (in-flight count, `spawning`, `queue_create`, generation, jar resolve), then the seat (`seat_for`, which returns the spawn with its profile), then the launch half (the test early return to `test_spawns`, otherwise the thread). The lease is taken on the UI thread by `claim`, before the folder exists, so tabs restored together see each other and the sweep's live check (Task 9) cannot miss a new folder. The bookkeeping half runs once per spawn (it counts it in flight); a released waiter re-runs only the jar resolve and the `gens.current` read, then `seat_for`, then the launch half. Under `cfg(test)` the lease `seat_for` returned, before the early return, is parked in `SpawnTracker::test_leases: HashMap<NodeId, ProfileLease>`. `TabSpawnOutcome` and `test_spawns` keep their shapes (the joiner flag lives on the lease), so no outcome construction site changes.
- **`seat_for`** first looks for an existing `Seating` itself, but only for a spawn that could be persistent (`kind` is WebView2 and the jar is not ephemeral; with no `site.root` no `Seating` ever exists): if one exists, it defers without calling `claim`. Otherwise it calls `site.claim(kind, key, ephemeral)` once, which takes the lease itself, so nothing asks for one afterwards, and matches the `Claim`. A deferred waiter holds no lease:
    1. `Throwaway` (not persistent: an ephemeral jar, a non-WebView2 kind, a lockless `site`): launch at once as a first with no profile, no `Seating`, no key; this covers every lockless spawn;
    2. `Defer` (an existing `Seating`, found before `claim`; or the profile is only ending, which includes a key being deleted by the sweep, from `claim`): push on `waiting`, creating `Seating { first: None }` if none exists (D8); the ending check and the lease share one lock, and the `Seating` check is UI-thread state, so no window opens between them;
    3. `Seat` with a joiner lease (`running > 0`): launch as a joiner with that profile;
    4. `Seat` with a first's lease: create `Seating { first: Some(tab) }` and launch as the first with that profile.
- **`on_seeded`** (the `Seeded` arm), when the tab is a `Seating`'s `first`: remove the `Seating`, then release each waiter in order through that re-entry: the first finds the profile `running > 0` and no `Seating`, so it is a joiner, and so is each after it. Removing it is what ends deferral: a later spawn finds no `Seating` and, with the first running, is a joiner at once.
- **A released or promoted waiter** re-resolves the jar and re-reads `gens.current(jar)`, so a Clear that happened while it waited puts it on the new key. A released waiter then goes through `seat_for` (so beside a seeded sibling it is a joiner, `replace: false`, never a first: a `replace: true` seed would wipe the sibling's cookies from the jar). A promoted waiter whose key is unchanged is the new first (`seat_sweep`, below); one whose key changed is seated through `seat_for` on the new key. A respawn is an engine swap or crash recovery: the old host's last pull is in the jar, and `replace: false` adds only cookies the profile lacks (spec "Cookies", swap leg); for a same-engine respawn it adds nothing.
- *Since 2026-12-05 (h1):* `ProfileLease.joiner` became `seed: Seed` (`Replace`, `Merge`, `Join`); a first host replaces only a folder marked synced (page-asks spec, "Cookies"). The two bullets below describe the plan as written.
- **`seed_landed_host`** sends `SeedBody { replace: !joiner, cookies }` with `joiner = tab.lease.as_ref().is_some_and(|l| l.joiner)`: the jar's cookies when `!joiner || purpose == Respawn`, none otherwise. The tab's `TabCookies` baseline is exactly the cookies sent (empty for a plain joiner), so the joiner's first pull cannot read a sibling's removal as its own delete. A joiner is pulled right after (`start_pull`). It logs `seed replace=<bool> cookies=<n>` (counts only). A failed spawn or a discarded landing drops its lease with the tab, so no cleanup rule exists and a later respawn of the same tab id is seated afresh.
- **`seat_sweep`**, for each `Seating`:
    - `first` is `Some` but the profile has `running == 0` (the first ended or failed before `Seeded`): set `first = None`;
    - `first` is `None` and the key is not live (`running + ending == 0`): pop the oldest waiter and re-read its key: if it is unchanged, call `claim` as it is (the sweep owns the `Seating`, so it does not look for one): `Seat` makes it the first (`replace: true`; it seeds from the jar, which holds the dead host's last pull) and sets `first = Some(it)`, `Defer` (the key is ending again) puts it back at the front of `waiting`, and `Throwaway` cannot happen, since only persistent spawns are ever deferred; if a Clear changed it, seat it through `seat_for` on the new key;
    - `first` is `None` and nothing waits: remove the `Seating`.
- **`forget_id`** calls `drop_waiting_joiner`: remove the tab from `waiting`, decrement `tab_spawns_in_flight`, remove it from `spawning`.
- A session replace clears `seating` with `spawning` (`SpawnTracker::reset`), so a stale waiter is never promoted into the new session, and decrements `tab_spawns_in_flight` by the waiters it dropped, releasing `tabs_spawned_waiters` at 0 (`forget_id` does the same for one), or the debug reader and the camera would wait forever.
- A first host that lands and then hangs without sending `Seeded` (Task 2's hosts send it on their own seed timeout or failure; a hung one sends nothing) leaves its joiners deferred until the user closes that tab: the only timeout, `LOCAL_CONNECT_TIMEOUT`, ends before landing. No timer is added. **[confirm, spec deviation]** The spec bounds this by the spawn timeout; Task 11 step 2 corrects its risk line. This commit adds PARKED "post-landing deadline on `Seating.first`" (why: rare, and the user can close the tab; trigger: a report of tabs that never load after a restore; evidence: `process_manager.rs:1069-1080`). Once the first ends, `seat_sweep` promotes (D5, D8).

- [ ] **Step 1: Failing tests.** In `profiles/tests.rs`: `profile_dir_is_root_webview2_jar_gen`; `lease_moves_from_running_to_ending_and_clears_on_drop`. In `reaper/tests.rs`: `ended_applies_the_last_pull_then_releases_the_lease` (an `Ended` built by hand with a lease whose registry shows `ending: 1`: before `apply_done` it still shows it; after, the jar holds the cookie and the entry is gone). In `tabs/seat/tests.rs`, each with `App::default()`, `cookies.site = SiteData::for_test(temp_dir(..))`, a non-ephemeral jar, spawns to `test_spawns`, landings through the session_sync spawn helpers with `fake_fed` tabs that take their `lease` from `SpawnTracker::test_leases` and their `ProfileKey` from `ProfileKey { jar, gen: site.gens.current(jar) }` (passed as `seed_landed_host`'s `key`) ("the first ends" is `end_for_test()` on the landed tab, Task 6's seam, then `apply_done(vec![ended])`):
    - `restore_seats_one_first_and_defers_the_rest`: three `Restore` spawns of one jar. One reaches `test_spawns` with a first's lease, two wait, `tab_spawns_in_flight == 3`.
    - `seeded_releases_waiters_as_joiners`: after the first lands and `on_seeded`, both waiters reach `test_spawns` with joiner leases (`test_leases`); a landed joiner's `Seed` has `replace: false` and empty cookies (also for a waiter released beside an already-`Seeded` running sibling: never `replace: true`), its baseline is empty (a jar cookie a sibling removed is not deleted by the joiner's first pull), and a `Pull` follows.
    - `spawn_after_seeded_is_a_joiner_at_once`: first lands, `on_seeded`, then a new spawn goes to `test_spawns` with a joiner lease and no deferral.
    - `respawn_of_the_first_tab_joins_a_running_sibling`: first and a sibling seeded and running; a `Respawn` of the first is a joiner and its `Seed` has the jar's cookies with `replace: false`.
    - `respawn_waiter_carries_the_jar`: a `Respawn` deferred behind a first is released as a joiner whose `Seed` carries the jar's cookies.
    - `first_ending_before_seeded_promotes_the_oldest_waiter`: the first lands and is dropped (or its spawn returns `Err`) and its result applied, before `Seeded`. After `seat_sweep` the oldest waiter is in `test_spawns` with a first's lease and the other still waits; `Seeded` from the promoted one then releases it. A second round leaves the key ending again before `seat_sweep`: `claim` gives `Defer` and the waiter is back at the front of `waiting`.
    - `new_spawn_queues_behind_a_seating_with_no_first`: with `Seating { first: None }`, an idle key and one waiter, a new spawn is pushed behind the waiter and not seated as first; `seat_sweep` then seats the older waiter first.
    - `clear_while_a_waiter_is_deferred_relaunches_it_on_the_new_generation`: once released by `on_seeded`, once promoted by `seat_sweep`.
    - `failed_joiner_then_first_seeds_with_the_jars_cookies`: a joiner's spawn returns `Err`; the same tab id is then seated first, and its `Seed` has `replace: true` and the jar's cookies.
    - `session_replace_drops_deferred_waiters`: after `SpawnTracker::reset`, `seating` is empty, `seat_sweep` launches nothing, and `tab_spawns_in_flight` is the old count minus the dropped waiters.
    - `closing_a_waiting_joiner_cancels_its_spawn`: `forget_id(waiter)` leaves one waiter, `tab_spawns_in_flight == 2`, and after `on_seeded` only the remaining waiter launches.
    - `spawn_onto_an_ending_profile_waits_for_it`: a profile with `ending: 1` and `running: 0`: the spawn defers, and after the lease drops `seat_sweep` launches it as a first.
    - `spawn_after_a_reaper_finishes_but_before_its_result_applies_is_not_first`.
    - `ephemeral_non_webview2_and_lockless_tabs_are_throwaway_and_first`: an ephemeral jar, a CEF tab, and `site.root == None` each get `Throwaway`, no profile and no `Seating`.
- [ ] **Step 2: Implement** the Interfaces. Check `wc -l` on `tabs.rs`: the split must not grow it past 950. Run `cargo lint` after the lease types and `claim` land together with their first caller, not before.
- [ ] **Step 3: Gate runs** (in `gate/src/jar/profiles.rs` and `jar.rs`). Steps 3 to 5 land in this task's one commit: first create `profiles.rs` and make the `impl Probe` methods it calls `pub(super)`.
    - `twotab` becomes pass/fail with a close-first leg, the regression check for D9: tab A logs in, tab B opens and asks `/whoami?b`, `CLOSETAB` on A (the folder's first host), B asks `/whoami?b2`. Both tabs are on the default jar's persistent folder, and both of B's requests are authenticated with A's session (the spec's "two tabs share a login").
    - `reuse` and `ten`: `Probe::run` becomes a thin wrapper over a new `Probe::run_on(&self, name, engine, path, ephemeral: bool, then)`: `ephemeral` imports `[default_jar_node(), Self::jar_node("je", "Ephemeral") with the persisted ephemeral flag (the implementer reads the field name from `jar_def`), tab with "jar": "je"]` instead of `[default_jar_node(), tab]`. `run` passes `false` and its callers (`login`, `fresh`, `cef`, `webview2`, `twotab`) are unchanged; `reuse` and `ten` call `run_on(.., true, ..)`. The run's tabs, C included, are on that jar (check when implementing that tabs opened with `NEWTAB` from it inherit its jar); C still holds `manifold_0` and `reuse`'s and `ten`'s assertions on `manifold_1` stay true.
    - `login_runs` (`fresh`): its message and `check_is` say "a reused profile name carried no cookies across runs"; reword them to the generation folder: a fresh jar file over the default jar's existing gen-0 folder starts unauthenticated, because the first host's `replace` seed clears the folder's cookies.
    - `switchnow` and `switchclear` drop the keeper tab: per-jar folders share no browser between jars. `switchclear` asserts on the new generation (the replacing host's request is unauthenticated and no pull refills the jar).
- [ ] **Step 4: Run `reopen`** (default, 1 round; `ROUNDS=20` for the risk row):
    - `gate/src/jar/profiles.rs` (created in Step 3, registered in `jar.rs`). `reopen` reads `ROUNDS` (default 1). `respawn50` and Task 10's `memory` are explicit-only: this task is the one owner of the jar stage's `SKIP_RUNS` edit (`all.rs:266`; a name with no run yet is inert; `wanted` skips them, and `RUNS=respawn50` on a direct `gate.exe jar` runs one).
    - `cookie_server` in `support.rs` gains an `/ls` page: it writes `localStorage.k = <query>` and echoes the stored value.
    - Each round: one WebView2 tab on a persistent jar signs in (round 1 also checks the cookie), writes `k = i`, then `CLOSETAB`, `REOPENTAB`, and the reopened page reports `k`. A sibling round follows: two tabs on one jar write different keys, the non-last tab is closed and then the last (the pull runs before `Shutdown`, so the sibling's browser-exit wait gets only the leftover budget), and both keys read back after reopening. Expected: every round reads back.
    - Run `reopen` in the default stage and once with `ROUNDS=20` through `run.ps1 -Kind gate`. If a round fails, report it before changing `HOST_EXIT_WAIT`; if only the pull or only the exit is short, split the budget then, not before.
- [ ] **Step 5: Risk run `respawn50`** (explicit-only, in `profiles.rs`): one WebView2 tab on a persistent jar gets `RESTARTVIEW` 50 times with `WAITTABS` after each, interleaved with `SLEEPNODE` and wake. Expected: every restart lands with a frame (`EXPORTSTATE` shows the tab live), and no `manifold-frame-*` file from an ended host is left after `QUIT`. Build `cargo build -j 8 -p manifold -p manifold-view-webview2 -p gate` first, then run `RUNS=respawn50` through `run.ps1 -Kind gate -Name respawn50 -Command 'target\debug\gate.exe jar'` from bash and record the row.
- [ ] **Step 6: Verify.** Run:
  ```bash
  cargo fmt --all && cargo lint -j 8 -- -D warnings && cargo test -p manifold seat && cargo test -p manifold profiles && cargo test -p manifold reaper
  ```
  Then `cargo unit` through `run.ps1 -Kind probe -Name p1-t8`. Expected: 0 failed.
- [ ] **Step 7: Commit.** `tabs: persistent WebView2 profile per jar generation; seats at spawn, joiners deferred until Seeded, promotion`. The commit includes the PARKED entry above.

### Task 9: The stale-profile sweep

Place: `process_manager/profiles.rs` (`sweep`, `parse_profile_name`). `fetched.rs` (`full_keep`) is the one keep set, shared with `prune_backing_files`.

**Files:**
- Modify: `process_manager/profiles.rs`, `process_manager/profiles/tests.rs`, `fetched.rs` (:72-129; `release_backing` :105 stays `&self` and calls `request_site_sweep`), `tabs/jar_pull.rs` (`build_sweep`, `request_site_sweep`), `jar/defs/lifecycle.rs` (`clear_site_data`), `event_loop.rs:161` (resume trigger) and `about_to_wait`'s call, `process_manager/reaper/tests.rs` (the sweep test)

**Interfaces:**
```rust
// fetched.rs: split before add
pub(crate) fn full_keep(base: HashSet<String>, named_dir: Option<PathBuf>) -> Option<HashSet<String>>; // base ∪ session::backing_names; None when the named sessions cannot be read (callers skip pruning, as today)
// profiles.rs
pub(crate) fn parse_profile_name(name: &str) -> Option<ProfileKey>;   // rsplit_once('-')
pub(crate) struct SweepInput { pub(crate) root: PathBuf, pub(crate) base_keep: HashSet<String>, pub(crate) named_dir: Option<PathBuf>, pub(crate) gens: Gens, pub(crate) live: Registry, pub(crate) taken: u64 /* `leases.taken` at the snapshot */ }
pub(crate) fn sweep(input: SweepInput);   // on a thread whose handle goes on CACHE_REMOVALS (quit joins it after close_store); lists root/webview2/* and calls remove_if_stale on each
pub(crate) fn remove_if_stale(root: &Path, key: ProfileKey, keep: &HashSet<String>, gens: &Gens, taken: u64, live: &Registry) -> bool; // the one delete rule below, checked under the lock
impl App {
    fn build_sweep(&self) -> Option<SweepInput>;   // pure: None unless site.root.is_some() && may_prune(); clones the gens and the registry handle
    pub(crate) fn request_site_sweep(&self);       // build_sweep, then starts the thread
}
// about_to_wait: `let done = join_reapers(false); let any = !done.is_empty(); apply_done(done); if any { request_site_sweep() }`; quit calls only `apply_done`, so it never sweeps
```
- **One delete rule:** a folder `<jar>-<gen>` is deleted iff `(jar not in full_keep || gen < gens.current(jar))` and `(jar, gen)` is not live (`running + ending == 0`), where `gens` and `base_keep` are snapshots taken on the UI thread and liveness is read from the registry under its lock immediately before each removal. The snapshots can go stale: a jar created after them is absent from `base_keep`, and its host may already have ended. So, under the same lock, an unkept-jar deletion is also refused when `leases.taken` differs from the snapshot's `taken` (a lease was taken since, the next sweep decides); a stale-generation deletion needs no such check, since generations only grow. Names that do not parse are never touched. In the same critical section as the check, `remove_if_stale` takes `ProfileLease::deleting(registry, key)`, a constructor on the existing lease type that adds one `ending` to the key, sets `ending: true` and does not touch `taken` (so one deletion does not make the next unkept deletion in the same sweep look stale); it then releases the lock and removes and retries outside it, and the guard's Drop is the existing lease decrement, after success or a busy give-up alike. An overlapping sweep fails the same check, and a spawn defers through `ending` (D8), so a key is neither deleted twice nor leased under a deletion, and a busy folder never blocks `claim` or a lease drop on the UI thread. Removal retries while busy, as `remove_cache_dir` does. A closed jar's folder can stay busy for several seconds after its last host exits (D9's spike), so a give-up is quiet and the next sweep tries again; nothing counts it as a failure.
- **Triggers:** resume (beside `prune_backing_dirs`); `about_to_wait`, once per non-empty batch of `Ended` results and after `apply_done` (so the lease is dropped and the profile that just ended is no longer live); quit never sweeps; `release_backing` of a jar; the end of `clear_site_data`. A trigger that arrives while a sweep runs starts another sweep: two overlap safely, because `remove_if_stale` checks liveness under the lock before each removal. An empty batch requests none. A deferral behind an ending profile is `seat_sweep`'s, not this sweep's.

- [ ] **Step 1: Refactor first, own commit.** Move the keep computation out of `prune_backing_files` into `full_keep`. Run `cargo fmt --all && cargo lint -j 8 -- -D warnings && cargo test -p manifold fetched`. Commit `refactor(fetched): one keep set`.
- [ ] **Step 2: Failing tests** in `profiles/tests.rs`, each building folders in `temp_dir` and calling `sweep` or `remove_if_stale` directly:
    - `profile_name_round_trips_through_the_folder_name`: `parse_profile_name(&profile_dir(..).file_name())` gives the key; `"abc"`, `"x-y"` and `"<jar>-12a"` give `None`.
    - `sweep_deletes_stale_generations_and_unkept_jars_only`: folders `j-0`, `j-1` (current 1), `k-0` and `m-0` (jars not kept) and `notes`. Only `j-1` and `notes` remain: one sweep removes the stale generation and both unkept jars, so a second unkept-jar deletion follows one that held a `deleting` lease, which fails if `deleting` bumps `taken`.
    - `sweep_never_deletes_a_live_profile`: `j-0` is stale but has a lease, so it stays.
    - `remove_if_stale_skips_a_profile_that_gained_a_lease`: take the lease for an unkept jar's folder, then call `remove_if_stale` on it; it stays.
    - `remove_if_stale_holds_the_key_as_ending_until_it_returns`: while a call retries on a folder with a file held open, `live(key) == (0, 1)`, `claim` is `Defer`, and a second `remove_if_stale` on the same key returns `false` without touching the folder; after a successful removal and after a busy give-up the entry is gone and `claim` is `Seat`.
    - `unkept_jar_is_skipped_when_a_lease_was_taken_after_the_snapshot`: snapshot `taken`, take and drop a lease for any key, then `remove_if_stale` on an unkept jar's folder: it stays; a stale-generation folder in the same state is removed.
    - `sweep_ignores_names_that_are_not_profiles`.
    - In `reaper/tests.rs`: `sweep_input_after_the_lease_drops_omits_the_ended_profile`: an app built with `session_sync`'s `app_on` (a journal, so `may_prune()` holds; `App::default()` has none) and `SiteData::for_test`; after `apply_done(vec![ended])`, `build_sweep()` is `Some` and its `live` registry no longer holds the ended profile's key; with `site.root == None` it is `None`.
    - `busy_removal_does_not_block_other_leases`: while `remove_if_stale` retries on a stale folder with a file held open, taking and dropping a lease for another key returns.
- [ ] **Step 3: Implement** the Interfaces and triggers.
- [ ] **Step 4: Verify.** Run `cargo fmt --all && cargo lint -j 8 -- -D warnings && cargo test -p manifold profiles && cargo test -p manifold fetched && cargo test -p manifold reaper`. Expected: ok. Then `cargo unit` through `run.ps1 -Kind probe -Name p1-t9`. Expected: 0 failed.
- [ ] **Step 5: Commit.** `profiles: stale-profile sweep after restore, host exit, jar delete and Clear`.

### Task 10: The gate's `jar` stage rewrite and the memory run

Place: `crates/gate/src/jar/profiles.rs` (the new runs), registered in `jar.rs`; `jar/support.rs` holds the helpers (Task 1).

**Files:**
- Modify: `PARKED.md`, `crates/gate/src/jar.rs`, `crates/gate/src/jar/{support.rs, profiles.rs}`, `crates/gate/src/stress.rs:146` (`MEMORY` `pub(crate)`) (`all.rs`'s `SKIP_RUNS` was already extended with `memory` in Task 8)

New here (the earlier runs are Task 8's), each pass/fail on the gate's own `--profile-dir`:
- `restore`: a real restart.
    - Sign in, then `QUIT`, then delete the default jar's profile folder, then start the app again on the same `--profile-dir`.
    - The focused tab must come back signed in: with its profile gone, the only source is the jar file, so this proves the first-host seed path.
    - Then two `NEWTAB`s sent back to back with no `WAITTABS` between: both ask `/whoami` authenticated, and the log shows their `Seed` with `replace: false`. Whether either is briefly deferred behind a still-seeding first or launched at once, both are joiners; the gate asserts that, not the deferral, which the unit tests cover.
    - **[confirm, spec deviation]** The spec's gate list names a check with several tabs at restore. Here it is covered only by the unit test `restore_seats_one_first_and_defers_the_rest`: startup wakes only the focused tab (devlog :354), so a gate run cannot start three at once. The spec's "a tab opened while a sibling is still seeding keeps the sibling's cookies" is likewise covered only by the unit test `seeded_releases_waiters_as_joiners` (the baseline clause). This commit adds PARKED "gate checks of several tabs restored at once, and of a tab opened mid-seed" (trigger: a way to wake several tabs at once, or a host seed delay hook; evidence `session_sync/tests/spawn.rs:432`).
- `sleepls`: a tab writes a localStorage token (`/ls`), then `SLEEPNODE id`, waits (`Instance::export_until`, with its deadline) for the card to read asleep, then wakes it with `GRAPHOPEN` and `WAITTABS`. The reloaded page reads the token back. WebView2 only in phase 1 (the renew deviation below applies).
- `renew`: a hidden iframe from a second local origin (`jar2.localhost`, a `/renew` page on `cookie_server`) renews against the first origin's cookie in a persistent jar. The renew request is authenticated. WebView2 only in phase 1. **[confirm, spec deviation]** The spec's gate list names both engines for the renew check, and its Phases put CEF persistence in phase 2, so the CEF half lands there (CEF renews from its cookie today).
- `clear`: two tabs of one jar are signed in. Close one, then `CLEARJAR` straight after. The other tab switches when out of sight (`TOGGLEVIEW`) and its next request is unauthenticated; the jar file has no `sid` after the next pull; the old generation's folder is gone after its hosts end (polled with a deadline), and the other tab's `/ls` localStorage token is gone with it. No wall-clock window is asserted.
- `second`: a second `Instance` on the same `--profile-dir` while the first runs. Its stderr contains the toast text of Task 5, the listing of `site-data/webview2` is unchanged, and the jar log shows `InPrivate profile` for its tab (throwaway: root is `None`), where the first instance's tab shows `persistent profile` (Task 7's line).
- `memory` (explicit only): arm A is three jars (`NEWJAR` x2 plus default), one WebView2 tab each; arm B is one jar with three tabs. Each arm waits for `WAITTABS`, then polls until the tree's working set changes less than 2% over 3 s (60 s deadline), replacing the fixed 15 s settle of `gate scale`. It prints `stress::MEMORY`'s tree line per arm and writes `headline.txt`: `3 jars: X MB ws / Y MB private; 1 jar x3: X' / Y'`.

- [ ] **Step 1: Rewrite the module doc** (the top of `jar.rs`; this task is its one owner, so it lists Task 8's runs too) to list every run, then implement the new ones with the existing `run`/`step`/`navigate`/`since` helpers. No fixed sleep beyond the moved `reuse` one. Check `wc -l` of `jar.rs` and `jar/profiles.rs` stays under 1,200.
- [ ] **Step 2: Build and run the default runs** (every run but the explicit-only `respawn50`, `memory` and the existing login-group `cef`; a direct `gate.exe jar` does not read the list `all.rs:266` sets for the stage, so the same names are set by hand; `RUNS` empty means all).
  ```bash
  cargo build -j 8 -p manifold -p manifold-view-webview2 -p gate
  powershell -NoProfile -File "$USERPROFILE/.claude/runs/run.ps1" -Kind gate -Name p1-jar -Detach -Command 'set SKIP_RUNS=respawn50 memory cef&& target\debug\gate.exe jar'
  ```
  Arm a watcher on the printed raw dir's `run.json` `"end"`. Expected: every default run passes.
- [ ] **Step 3: Run `memory`** (memory is not timing: no `-Timed`; report the other sessions' load from `run.json` beside the numbers): `RUNS=memory powershell -NoProfile -File "$USERPROFILE/.claude/runs/run.ps1" -Kind bench -Name p1-memory -Command 'target\debug\gate.exe jar'`. Expected: a headline with both arms. Write the finding into the devlog with the run id.
- [ ] **Step 4: Commit.** Run `cargo fmt --all && cargo lint -j 8 -- -D warnings`, then `cargo unit` through `run.ps1 -Kind probe -Name p1-t10` (expected: 0 failed). Message: `gate jar: per-jar WebView2 profile runs (restore, sleepls, renew, clear, second, memory); keeper dropped`. The commit includes the PARKED entry above.

### Task 11: Docs, PARKED, full gate, close the plan

**Files:**
- Modify: `README.md` (~:198), `docs/devlog.md` (:267, :283, :353, :355, :357), `docs/superpowers/specs/2026-10-02-jars-design.md` (:13-16, :131-186, :187-188, :193-196), `docs/superpowers/specs/2026-10-02-user-data-survey.md` (:15-17), `PARKED.md`, the spec, this plan (`CHANGELOG.md` gets no entry: entries are written at the bump, VERSIONING.md)

- [ ] **Step 1: Mark superseded statements.** At each listed line, mark the statement that only cookies persist, that every WebView2 tab is InPrivate, or that pooled profile names serve every tab as superseded by the page-asks spec for WebView2, and link to it. The CEF parts, and any statement that storage is lost on an engine swap, stay current until phase 2. In the jars-design :131-186, :187-188 and :193-196 blocks rewrite only the WebView2 statements, to point at the spec's Part A.
- [ ] **Step 2: Spec edits.**
    - Risks lines "Frame file per spawn", "Graceful exit" and "Memory": add the run ids of `respawn50`, `reopen` (`ROUNDS=20`) and `memory`.
    - Correct the spec's risk line that bounds a hung first host by the spawn timeout: it ends at landing, so a post-landing hang waits for the user (PARKED "post-landing deadline on `Seating.first`").
    - Add one link to this plan's Decisions to the spec's "Decided" list, as the phase-1 record of every `spec deviation`.
- [ ] **Step 3: Docs check.** Run:
  ```bash
  grep -rniE "InPrivate|jar_reseed|jar_tabs|site_data|clear cookies|final_cookie_pull|SetCookies|GetCookies|manifold_[0-9]|per-pid" README.md docs/ PARKED.md ROADMAP.md NOTES.md CLAUDE.md 2>/dev/null
  ```
  Fix or list every hit that is not historical (dated devlog entries stay).
- [ ] **Step 4: Full gate.** First `cargo check` any host crate Task 2's commit message lists as unverified.
  ```bash
  powershell -NoProfile -File "$USERPROFILE/.claude/runs/run.ps1" -Kind gate -Name p1-full -Detach -Command 'cargo build -j 8 -p manifold -p manifold-view-webview2 -p manifold-view-pdfium -p gate && target\debug\gate.exe all "%RUN_DIR%\gate-log.txt" full'
  ```
  Arm the `run.json` watcher, then set the row's headline from the log's last lines. Report CPU load and Defender state from `run.json`. Expected: `full` passes. Make no tree edits while it runs.
- [ ] **Step 5: Close the plan.** Set this plan's front matter to `status: done`. The spec's stays `active`, because phases 2 and 3 remain.
- [ ] **Step 6: Commit.** `docs: phase 1 of page asks (WebView2 profiles per jar); runs recorded`.
