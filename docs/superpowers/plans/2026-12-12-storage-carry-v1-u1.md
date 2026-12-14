---
status: done
---

# Storage carry v1 and u1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Both hosts read a pull's storage in a DevTools isolated world, so a value holding a lone UTF-16 surrogate rides a swap from WebView2 (v1). On an engine swap, the same read also carries the origin's IndexedDB, up to 1 MiB, and the user is told which databases stayed behind (u1).

**Architecture:**
- **One read.** A step machine in the protocol crate (`StorageRead`) drives ordered DevTools calls: `Page.getFrameTree`, `Page.createIsolatedWorld`, `Runtime.evaluate` of `storage_read.js` (web storage), and on a deep read a second `Runtime.evaluate` of `idb_read.js` (IndexedDB). It replaces both hosts' two `DOMStorage.getDOMStorageItems` calls. Each host only forwards each reply and sends the next call.
- **Whatever arrived goes.** At its deadline a host sends `read.body()`, the web storage and, if it came, the IndexedDB dump: a slow or throttled IndexedDB read never costs the web storage, and no page timer is needed.
- **One carry.** IndexedDB rides `StorageBody` as `indexed: Option<IdbDump>`. The landing host writes it in the existing first-document apply script (`idb_write.js`). `StorageBody::drop_kept()` is the one rule for what a sleep or a non-`replace` landing keeps.
- **Deep only on a swap.** `Pull { last, deep }`; only `start_swap_to`'s pull sets `deep`.

**Tech Stack:** Rust workspace; `manifold-view-protocol`, `manifold-view-webview2` (`webview2-com` 0.39.1), `manifold-view-cef` (`cef` 152.1.0), `manifold`, `gate`; JavaScript run by the engines. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-11-storage-carry-followups-design.md`, s6 (decided v1) and s5 (decided u1, a1, b2). Background: plan D10 in `docs/superpowers/plans/2026-12-06-page-asks-phase2.md:120-130`.

## Global Constraints

- **Order.** This plan lands after `docs/superpowers/plans/2026-12-11-jar-passkeys.md`.
  - It builds on that plan's `PULL_ID_BASE` (CEF message ids) and its `PROTOCOL_VERSION` bump.
  - Precondition before Task 4: `grep -n PULL_ID_BASE crates/manifold-view-cef/src/jar_cookies.rs` hits. If the passkey plan has not landed, stop and ask.
- **Protocol.** `PROTOCOL_VERSION` goes to the next free number, with a history line ("`Pull { last, deep }`").
  - `RECORDED_FOR_VERSION` and `RECORDED_FINGERPRINT` in `messages/tests.rs` are re-recorded in the same commit.
  - `StorageBody`, `StorageArea` and `PulledBody` keep their JSON shape. `indexed` is an optional field and is absent when `None`.
- **Never log a value.** Storage values, IndexedDB records and database names are page data. Logs carry counts, byte sizes, origins and durations only (`pull_log_line`).
  - `IdbDump` derives no `Debug`; its `dbs` is a `StorageArea` (raw page JSON, compared by text, never decoded).
- **Exact values.**
  - World name: `"manifold-storage"`.
  - Budget: `IDB_BUDGET = 1_048_576` and `IDB_READ_TOTAL = 1_200` ms (both passed into `idb_read.js`), counted in UTF-16 code units of tagged JSON by the running estimate below (up to about 3 MiB of UTF-8 for non-Latin text, far under the 128 MiB frame). It applies per origin, and whole databases are filled smallest first.
  - `DEEP_READ_WAIT = 2 s` (provisional; parked in Task 6).
  - `STORAGE_READ_WAIT` stays 500 ms; from Task 6, `host_env::read_wait(deep)` is the one place that picks a wait.
  - Toast text: `Offline data for {host} stayed on {engine}: {names}`. `{names}` is the left-behind database names joined by `", "`.
- **File limits.**
  - No production file may pass 1,200 lines (`crates/gate/src/limits.rs`). `messages.rs` (1,098 lines) only loses code here.
  - No inline `mod tests` block may reach 250 lines.
- **Python.** Any script an implementer writes runs as `python -P file < /dev/null`, never `python -`.
- **Builds.**
  - CEF crate checks need the CEF download (README "Building"). Its unit tests run as `cargo test -p manifold-view-cef jar_cookies`.
  - Its run check is the `jar-cef` gate step (`crates/gate/src/all.rs:270-275`).
  - Before each commit: `cargo fmt --all` and `cargo lint -j 8 -- -D warnings`.

## Decisions this plan assumes

- **Message ids on CEF (my call).** CEF documents DevTools message ids as incremental and unique, so each step gets its own: pull `seq`'s step `k` (0..4) is `PULL_ID_BASE.wrapping_add(seq.wrapping_mul(4).wrapping_add(u32::from(k)) as i32)`, and `pull_of(id)` is `(id.wrapping_sub(PULL_ID_BASE) as u32) / 4`. `begin_pull` keeps `pull_seq.wrapping_add(1)`; like the passkey plan's ids, they stay positive and unique below 2^29 pulls, which no session reaches. The observer sends the next call from inside `on_dev_tools_method_result` (Task 0 checks CEF allows it).
- **Left-behind databases are names only (cut in review).** The toast is the only consumer, and it shows names. So `left` is `Vec<String>`, and the spec's per-database `why` and size are not carried. Adding them later is additive.
- **A late or failed IndexedDB read says so (my call; beyond the spec).** `IdbDump.unread` gives the "could not be read before the switch" toast, so the spec's promise that the user hears what stayed behind holds when names are unknown. Dropping it would cut a field and a toast string, at the cost of a silent loss in that case.
- **The wait is chosen by the host at pull start (my call).** `read_wait(deep)` is stored on `PullEntry` and `JarPull` because CEF's `JarPull` holds only a slot handle, not the read; asking the read would bring back the slot lookup a cut removed.
- **Two evaluates on a deep read (my call).** Web storage is a synchronous evaluate (`storage_read.js`); IndexedDB is a second evaluate with `awaitPromise` (`idb_read.js`), so the host can send the first without the second.
- **The toast queues when the deep reply is stashed for a swap (my call; superseded 2026-12-14: decided at the landing, see the spec's s5 note).**
  - The spec says "after the swap lands". At stash time the tab's engine is still the old one, which the text names, and the carry needs no new field to remember it.
  - The statement is true either way: a swap that falls back leaves the data on that engine, and the user sees its own failure toast.
- **Tagged values, pinned so read and write agree.** JSON values pass as they are, except:
  - `Date` → `{"$date": ms}`, with `null` for an invalid date (decoded as `new Date(NaN)`);
  - `ArrayBuffer` → `{"$ab": b64}`;
  - a typed array or `DataView` → `{"$view": ctorName, "b": b64}`;
  - `Blob` → `{"$blob": b64, "type": t}`;
  - `Map` → `{"$map": [[k, v], ...]}`;
  - `Set` → `{"$set": [...]}`;
  - `BigInt` → `{"$big": "123"}`;
  - `NaN`, `Infinity`, `-Infinity`, `-0` → `{"$n": "NaN"}` and so on;
  - `undefined` → `{"$u": 1}`;
  - a plain object with any own key starting with `$`, or an own `__proto__` key → `{"$obj": {...}}`, so page data never reads as a tag;
  - any other value (`CryptoKey`, `File`, checked before `Blob`, `RegExp`, `Error`, image data) or a cyclic reference skips its whole database into `left`.
  - Base64: the binary string is built in 32 KiB slices (`String.fromCharCode.apply` per slice), the slices are joined, and `btoa` runs once on the whole; never one `fromCharCode` call over a whole buffer.
  - Keys are tagged the same way.
  - Both sides build objects with `Object.defineProperty(o, k, {value, enumerable: true, writable: true, configurable: true})`, never `o[k] = v`, so a `__proto__` key stays an own, enumerable property.
  - The write decodes with the exact inverse. `$view` constructors come from a fixed allowlist of the typed-array names and `DataView`, never `globalThis[name]`.

## Review Focus

1. **A page that hides or replaces `localStorage`, `indexedDB` or `JSON`.** The read runs in the isolated world, so the page's main-world changes don't reach it. Covered by the gate's `&gone` steps (Task 5) and an `/idb` page that deletes `window.indexedDB` (Task 8).
2. **A slow, throttled, blocked or huge IndexedDB read.** Web storage must still ride: it is its own step, and the host sends `read.body()` at its deadline (Task 6 `a_deep_read_past_its_deadline_still_gives_web_storage` and its host deadline tests). Sizes are counted before any binary is encoded (Task 6 Step 3).
3. **A database deleted between `databases()` and the read's `open`**, which would create an empty one: Task 6 Step 3 aborts it; Task 0's spike and the gate's `/idb` reads (Task 8) are the runnable checks for the scripts.
4. **One bad record or store on the landing side**, which would lose the database: Task 6 Step 4. No listed test makes a `put` or a create throw, so the per-record `try` and the abort path rest on review of `idb_write.js`; the gate's `?seed` (Task 8) runs only the decode path. A delete blocked by another tab's connection delays the site's own open until that connection closes; it is parked (Task 6 Step 4), since skipping it would cost the write's ordering.
5. **The landing site upgrading its database while a carry or read connection is open**: every connection closes on `versionchange` (Task 6), and Task 8's last step opens `/idb?v=5` after the carry.

## End-state fit

| Change | Lives in | Replaces | Deletes |
|---|---|---|---|
| Storage types and functions | new `manifold-view-protocol/src/storage.rs` (+ `storage/tests.rs`) | their copies in `messages.rs:300-461` | nothing (a move, Task 1) |
| Step machine `StorageRead::{start, offer, finished, body}`, `ReadCall` | `storage.rs` | `StorageRead::{for_url, origin, params, offer, done}` | the origin parser (`messages.rs:386-408`), `origin()`, `StorageArea::from_items`, their tests (`messages/tests.rs:150-209`) |
| `storage_read.js`, `idb_read.js` | `manifold-view-protocol/src/` | the DevTools `DOMStorage` read | none |
| WebView2 chained steps | `manifold-view-webview2/src/jar_cdp.rs` (`start_pull`, `PullReplies::step`); its tests move to `jar_cdp/tests.rs` | two parallel calls and `storage_part(id, local, ..)` | the `local` flag; `PullEntry.read: Option` becomes `StorageRead` |
| CEF chained steps | `manifold-view-cef/src/jar_cookies.rs` (`pull_id`, `pull_of`, `StorageSlot::offer`, `StorageObserver`, `send_storage_read`) | the two-area id pair (`message_ids`) | `send_storage_read`'s `url` parameter and the `main_frame().url()` read in `browser.rs` `begin_pull` |
| `Pull { last, deep }`, protocol bump | `messages.rs`, `lib.rs` | `Pull { last }` | none |
| `StorageBody.indexed`, `IdbDump`, `drop_kept()`, `left_toast()`, `idb_write.js` | `storage.rs` | the inline `body.local = None` in `stash` and `seed_storage` (`tabs/jar_pull.rs:63-65`, `:80-82`) | those two inline drops |
| `DEEP_READ_WAIT` | `host_env.rs` | none | none |
| Swap's deep pull and the left-behind toast | `manifold/src/tabs/jar_pull.rs` (`pull_cookies(id, deep)`, `stash_pulled`), `view_modes.rs` `start_swap_to` | none | none |
| Gate | `gate/src/jar/profiles.rs` `swapls`, `gate/src/jar/support.rs` `/idb` | the "other way is parked" note (`profiles.rs:398-399`) | none |
| Docs | `PARKED.md`, spec s5/s6, phase-2 plan D10 and `:491`, the page-asks spec's IndexedDB lines (`:90`, `:92`, `:161`, `:193`, `:232`, `:246`, now one link) | the parked texts | the PARKED entries "A WebView2 pull whose page storage holds a lone UTF-16 surrogate…", "The storage read names its origin by a deprecated key", "IndexedDB in the jar's storage handoff" |

---

### Task 0: Falsifiers on CEF and WebView2 (throwaway)

The spec's checks that are still open, plus one the design adds:
- v1 on CEF: the three calls answer without enabling a domain.
- Whether a named world is reused; a new one per pull may grow memory.
- Whether the read sees storage after `&gone`.
- `awaitPromise` through `Runtime.evaluate {contextId}` on both engines.
- u1's write ordering on CEF 152 and WebView2.
- That CEF lets the observer send the next DevTools message from inside `on_dev_tools_method_result`.
- That the write ordering also holds on the real carry paths: arm a hand-built `SeedBody.storage` whose apply script does the same delete-then-open, and read it back from a page that opens the database at load.

Run these before Task 1. If any check is falsified, stop and report, because the design changes. The fallback for the last check is to queue the next call in the `StorageSlot` and send it from the host loop's next tick (`browser.rs` `pull_wake`).

**Files:** code changes in a throwaway worktree only; the results are one docs commit on `main` (Step 3).

- [ ] **Step 1: Patch the read path.**
  - Work in a worktree from `main`. For the CEF build there, follow the memory note "CEF build in a worktree": a short `CARGO_TARGET_DIR` plus a junction.
  - Replace each host's storage read with the three calls. On CEF, each next call is sent from inside the observer.
  - The evaluate passes `awaitPromise: true` (only the spike's; Task 2's step 2 stays synchronous). Its expression is an async function. It returns `JSON.stringify({origin: location.origin, local: localStorage.length, session: sessionStorage.length, ord: await ordering()})`.
  - `ordering()` first does, unawaited, `indexedDB.deleteDatabase('spike')` and then `open('spike', 3)`, putting one record holding this pull's nonce (the pull's seq) in `onupgradeneeded`. In the same task it then does a second `open('spike')` and resolves with the nonce that second open reads, or -1. Both connections close in `onsuccess` and `onversionchange`, so the next pull's delete is not blocked.
  - Log the reply's length, the `executionContextId` and the time per step. Never log values.
- [ ] **Step 2: Run** `swapls` on each engine through `~/.claude/runs/run.ps1 -Kind probe -Name v1u1-spike-<engine>`.
  - For CEF, use `VIEWS=cef RUNS=swapls` (the `jar-cef` env). For WebView2, use `VIEWS=webview2 RUNS=swapls`, with `swapls` taken out of `SKIP_RUNS`.
  - Expected on both engines:
    - every evaluate answers in under 50 ms;
    - `ord` equals the pull's seq on every pull;
    - the `&gone` pulls report non-zero `local` and `session`, and `typeof indexedDB` is `"object"` in the isolated world (add `idb: typeof indexedDB` to the evaluate's object).
  - On every pull after the first, note whether the `executionContextId` is new. If it is, also record the host's private bytes after 50 pulls; `respawn50`'s loop is the model.
- [ ] **Step 3: Record** the result in the spec's s5 and s6 decision notes, with the run ids, on `main`. The wrapper writes the rows into the worktree's `docs/runs.md`; copy them to `main`'s. Commit as `docs: v1/u1 falsifier results`. Then delete the worktree and its target dir.
  - If a new world is made per pull and the bytes grow, add a parked entry ("isolated world per pull") with the measured growth as evidence. That entry holds Task 2 until it gets a ruling.

### Task 1: Move storage out of `messages.rs` (mechanical)

**Files:**
- Create:
  - `crates/manifold-view-protocol/src/storage.rs`
  - `crates/manifold-view-protocol/src/storage/tests.rs`
  - `crates/manifold-view-webview2/src/jar_cdp/tests.rs`
- Modify:
  - `crates/manifold-view-protocol/src/messages.rs:300-461`
  - `crates/manifold-view-protocol/src/lib.rs:28-30`
  - `crates/manifold-view-protocol/src/messages/tests.rs` (its storage tests move out)
  - `crates/manifold-view-webview2/src/jar_cdp.rs:325-554` (its inline tests move out; that block is 230 lines, near the 250 limit)

**Interfaces:**
- Produces the same public names, re-exported from `lib.rs`: `StorageBody`, `StorageArea`, `StorageRead`, `storage_apply_script` and `pull_log_line`.
- No caller changes.

- [ ] **Step 1: Move the protocol code.** Move `StorageBody`, `StorageArea`, `pull_log_line`, `StorageRead` and `storage_apply_script` into `storage.rs`, with their doc comments.
  - Move the tests that use them into `storage/tests.rs`.
  - Leave `SeedBody` and `PulledBody` in `messages.rs`, importing `StorageBody`.
  - Reword `StorageArea`'s doc to "raw page JSON, kept as the engine returned it and never decoded", since Task 6 reuses it for the IndexedDB dump.
- [ ] **Step 2: Move the WebView2 tests.** Move `jar_cdp.rs`'s `mod tests` body into `jar_cdp/tests.rs`, leaving `#[cfg(test)] mod tests;` behind.
- [ ] **Step 3: Run** `cargo unit -j 8` and `cargo lint -j 8 -- -D warnings`. Expected: the same test count as before the moves, all pass, no warnings.
- [ ] **Step 4: Commit** with the message `protocol, webview2: move the storage carry and jar_cdp tests into their own files`.

### Task 2: The isolated-world read (protocol)

**Files:**
- Create: `crates/manifold-view-protocol/src/storage_read.js`
- Modify: `crates/manifold-view-protocol/src/storage.rs`, `crates/manifold-view-protocol/src/storage/tests.rs`

**Interfaces:**
- Produces (exported from `lib.rs`):
  - `pub struct ReadCall { pub step: u8, pub method: &'static str, pub params: String }`: `step` is the call's index (0 from `start`); Task 2's first test asserts it for each call, and WebView2 ignores it.
  - `impl StorageRead`:
    - `pub fn start() -> (StorageRead, ReadCall)` (Task 6 adds `deep`);
    - `pub fn offer(&mut self, reply: Option<&str>) -> Option<ReadCall>`: the next call, or `None` once the read is finished (a reply after that changes nothing);
    - `pub fn finished(&self) -> bool`: every step answered, or one failed;
    - `pub fn body(&self) -> Option<StorageBody>`: what has arrived: `None` until the web-storage step parsed (a failed call, an unparsable reply or a `null` value leave it `None`), then the web storage. Hosts send it when the read is finished or at the deadline, whichever is first. This replaces `done`.
- The calls, in order:
  - step 0: `Page.getFrameTree` with `{}`. The read takes `frameTree.frame.id` from its reply.
  - step 1: `Page.createIsolatedWorld` with `{"frameId": id, "worldName": "manifold-storage"}`. The read takes `executionContextId`.
  - step 2: `Runtime.evaluate` with `{"expression": "(<storage_read.js>)()", "contextId": n, "returnByValue": true}`.
    - A reply with `exceptionDetails` counts as failed.
    - `result.value` is either `null` or a string, which is parsed a second time as `{origin: String, local: Box<RawValue>, session: Box<RawValue>}`.

- [ ] **Step 1: Write the failing tests** in `storage/tests.rs`. They drive `start` and `offer` with canned reply text:

```rust
#[test]
fn the_read_runs_three_steps_and_keeps_a_lone_surrogate_escaped() {
    let (mut read, call) = StorageRead::start();
    assert_eq!(call.step, 0);
    assert_eq!(call.method, "Page.getFrameTree");
    let call = read.offer(Some(r#"{"frameTree":{"frame":{"id":"F1"}}}"#)).unwrap();
    assert_eq!((call.step, call.method), (1, "Page.createIsolatedWorld"));
    assert!(call.params.contains(r#""frameId":"F1""#) && call.params.contains("manifold-storage"));
    let call = read.offer(Some(r#"{"executionContextId":7}"#)).unwrap();
    assert_eq!((call.step, call.method), (2, "Runtime.evaluate"));
    assert!(call.params.contains(r#""contextId":7"#));
    let value = r#"{\"origin\":\"https://a.test\",\"local\":[[\"k\",\"\\ud800x\"]],\"session\":[]}"#;
    assert!(read.offer(Some(&format!(r#"{{"result":{{"type":"string","value":"{value}"}}}}"#))).is_none());
    assert!(read.finished());
    let body = read.body().unwrap();
    assert_eq!(body.origin, "https://a.test");
    assert!(storage_apply_script(&body).contains(r#"[["k","\ud800x"]]"#));
}

#[test]
fn a_failed_step_null_page_or_exception_reads_nothing() {
    // Each case: finished() and body() == None, and no further call: step 1 answers None; the evaluate's value is
    // null; the evaluate answers with exceptionDetails. After each, offer(Some(..)) returns None and changes nothing.
}

#[test]
fn every_script_is_one_function_expression() {
    // STORAGE_READ_JS (and, from Task 6, IDB_READ_JS and IDB_WRITE_JS) trimmed starts with "(" or "function" or
    // "async" and ends with "}" (no trailing ";" or comment), so "(<js>)(..)" is an expression.
}
```

- [ ] **Step 2: Run** `cargo test -j 8 -p manifold-view-protocol storage`. Expected: FAIL, because `start` is not defined.
- [ ] **Step 3: Implement `storage_read.js`** as one arrow function taking no argument (`include_str!` as `STORAGE_READ_JS`, spliced after `.trim()`).
  - It returns `null` unless `location.protocol` is `http:` or `https:` and `location.origin !== "null"`.
  - Otherwise it returns `JSON.stringify({origin: location.origin, local: entries(localStorage), session: entries(sessionStorage)})`. `entries` loops `key(i)` and `getItem`.
- [ ] **Step 4: Implement the step machine** and delete `for_url`, `origin`, `params`, `from_items`, `done` and their tests, which Task 1 moved to `storage/tests.rs`: `storage_read_origin_matches_location_origin`, `storage_read_carries_a_lone_surrogate_unchanged`, `storage_read_refuses_entries_that_are_no_list`, `storage_read_joins_two_halves`, `storage_read_params_name_origin_and_area`. `apply_script_embeds_values_as_json_literals` stays.
  - The hosts stay broken until Tasks 3 and 4, so those three tasks commit together at the end of Task 4.
- [ ] **Step 5: Run** `cargo test -j 8 -p manifold-view-protocol storage`. Expected: PASS.

### Task 3: WebView2 chains the steps

**Files:** Modify `crates/manifold-view-webview2/src/jar_cdp.rs` (`start_pull` `:200-227`, `PullEntry` `:229-256`, `PullReplies::storage_part`), `jar_cdp/tests.rs`.

**Interfaces:**
- Consumes: Task 2's `StorageRead::start`, `offer`, `finished` and `body`, and `ReadCall`.
- Produces:
  - `start_pull` keeps its signature (Task 6 adds `deep`).
  - `PullReplies::start(&mut self, last: bool, now: Instant, read: StorageRead) -> u64`.
  - `PullReplies::step(&mut self, id: u64, reply: Option<&str>) -> Option<ReadCall>`, which replaces `storage_part`.

- [ ] **Step 1: Update the tests.**
  - `read()` becomes `StorageRead::start().0`.
  - `both` becomes `finish(replies, id)`, which feeds the three canned replies of Task 2's first test through `step`.
  - Add `a_reply_after_the_entry_answered_sends_no_next_call`: `step` on a drained id returns `None`.
  - The existing `pull_reply_echoes_last` and the deadline tests keep their assertions, rewritten as step sequences: a page with no storage origin is now a `null` evaluate value, so `a_pull_with_no_read_answers_at_once` feeds that; `a_failed_storage_half_answers_at_once` fails step 1; `a_missing_storage_half_waits_for_the_deadline` leaves step 2 unanswered.
- [ ] **Step 2: Run** `cargo test -j 8 -p manifold-view-webview2 jar_cdp`. Expected: it fails to compile, because `step` is missing.
- [ ] **Step 3: Implement** the chained read.
  - `start_pull` stops reading `Source`. It sends the first call through a private `send_step(webview, replies, id, call)`.
  - `send_step`'s completion handler binds `let next = replies.borrow_mut().step(id, reply);` as its own statement, so the borrow ends before it calls `send_step` again (edition 2021 keeps an `if let` scrutinee's borrow alive through the body).
  - A `CallDevToolsProtocolMethod` that fails to send counts as `step(id, None)`.
  - `PullEntry.read` becomes a plain `StorageRead`, so `storage_in` is `read.finished()`, and `drain` sends `read.body()`. The deadlines keep `STORAGE_READ_WAIT` (Task 6 makes it per pull).
- [ ] **Step 4: Run** the same command. Expected: PASS.

### Task 4: CEF chains the steps

Precondition (Global Constraints): `PULL_ID_BASE` exists.

**Files:**
- Modify: `crates/manifold-view-cef/src/jar_cookies.rs` (`message_ids`, `pull_of`, `StorageSlot`, `StorageObserver`, `send_storage_read`)
- Modify: `crates/manifold-view-cef/src/browser.rs` (`begin_pull`, `:710-720`)
- Modify: `crates/manifold-view-cef/src/jar_cookies/tests.rs`:
  - `site_answers` (`:279-283`) feeds the three canned step replies in order;
  - the test at `:325` offers `None` to `pull_id(3, 0)`;
  - (Line numbers are as before the passkey plan, which edits this file first; find each test by name.)
  - `pull_at` (`:287`) builds `StorageRead::start().0`;
  - `message_ids_map_back_to_their_pull_and_area` (`:376-390`) becomes `pull_ids_map_back_to_their_pull`.

**Interfaces:**
- Consumes: Task 2's `StorageRead` and `ReadCall`, and `PULL_ID_BASE` from the protocol crate (passkey plan Task 1); the precondition grep matches once that plan's Task 5 has edited `jar_cookies.rs`.
- Produces:
  - `pub fn pull_id(seq: u32, step: u8) -> i32` and `fn pull_of(id: i32) -> u32`, defined as under Decisions, built from `ReadCall::step` (Task 2).
  - `StorageSlot::offer(&mut self, id: i32, reply: Option<&str>) -> Option<(i32, String)>`: the next call's id, `pull_id(seq, call.step)`, and its full `{"id":..,"method":..,"params":..}` envelope, built in the slot from the `ReadCall`; a send that returns 0 is offered back as `None` under that id at once.
  - `pub fn send_storage_read(host: &BrowserHost, seq: u32, slot: &SharedStorage) -> bool`: whether the first call went out (Task 6 adds `deep`).

- [ ] **Step 1: Write the failing tests.**
  - `pull_ids_map_back_to_their_pull`: `pull_of(pull_id(s, k)) == s` for `s` in `[0, 1, 7, 1 << 20]` and `k` in `0..4`, each id positive.
  - `a_stale_pulls_reply_is_ignored`: a slot expecting seq 5 returns `None` for `pull_id(4, 1)`, and its read is untouched.
- [ ] **Step 2: Run** `cargo test -j 8 -p manifold-view-cef jar_cookies`. Expected: it fails to compile.
- [ ] **Step 3: Implement** the chained read.
  - The observer turns `offer`'s `Some(json)` into `send_dev_tools_message(json)` on `browser.and_then(|b| b.host())`; no browser or host is treated like a send that returns 0, after the slot's borrow has ended. A send that returns 0 is offered back as `None` at once, again outside any borrow.
  - It still returns early for the passkey blocker's ids, before `offer`.
  - `begin_pull` stops reading the main frame's URL, because the read decides from `location`. It still passes `None` to `start_pull` when there was no browser or host, or `send_storage_read` returned `false`, so that pull waits for nothing.
  - `StorageSlot::done_for` becomes `finished_for(seq) -> bool` plus `body_for(seq) -> Option<StorageBody>`, and `JarPull` answers with `body_for` when finished or at the deadline.
- [ ] **Step 4: Run** the same command and `cargo clippy -j 8 -p manifold-view-cef --all-targets -- -D warnings` (the `lint` alias leaves CEF out; Task 6 runs it too), then build and gate.
  - Build: `cargo build -j 8 -p manifold -p manifold-view-webview2 -p manifold-view-pdfium -p manifold-view-cef -p gate`, then `target/debug/gate.exe sync-runtime-deps`.
  - Gate: run the `jar-cef` step through `run.ps1 -Kind gate`.
  - Expected: PASS, and the gate step is `ok`.
- [ ] **Step 5: Commit** Tasks 2-4 together, with the message `hosts: read a pull's storage in an isolated world (v1)`. Run `cargo fmt --all` and `cargo lint -j 8 -- -D warnings` clean first.

### Task 5: Gate and docs for v1

**Files:**
- Modify: `crates/gate/src/jar/profiles.rs` (`swapls`, `:391-450`)
- Modify: `PARKED.md`
- Modify: `docs/superpowers/specs/2026-12-11-storage-carry-followups-design.md` s6
- Modify: `docs/superpowers/plans/2026-12-06-page-asks-phase2.md` D10 (`:120`)

- [ ] **Step 1: Add the reverse step.**
  - After the last `got.push(swap_read(inst, "webview2", "u")?)`, add `self.visit_ss(inst, jar, "/ss?u&v=-", "u")?;` (removing `v`, which CEF's own folder still holds), `self.visit_ss(inst, jar, "/ss?u&v&gone", "u")?;` and then `got.push(swap_read(inst, "cef", "u")?);`.
  - Append the `want` row `("a lone UTF-16 surrogate hidden from the page rode WebView2 -> CEF, and a local key removed there stayed removed", (s("Ud800x"), s("none"), true))`: the session value proves the read, and the local `none` proves the carry replaced CEF's stale `v`.
  - Rewrite doc item (5) to say the value "rides both ways", and the doc's route sentence: the tab now ends on CEF. Task 8 updates the doc again for its `/idb` steps.
- [ ] **Step 2: Run** the gate step `jar-cef` through `run.ps1 -Kind gate` (its `RUNS` holds `swapls`; the `jar` step skips it, having no CEF).
  - Expected: `swapls` is `ok` with 8 steps.
  - Every `pull took` line in the host logs is under 500 ms.
- [ ] **Step 3: Update the docs.**
  - Delete two PARKED entries: "A WebView2 pull whose page storage holds a lone UTF-16 surrogate carries no storage" and "The storage read names its origin by a deprecated key".
  - Fix PARKED "A `file://` or `blob:` page carries no storage": the rule now lives in `storage_read.js`.
  - Point the phase-2 plan's `:99` ("joins the two reads"), `:109` (a seed-wait pull completes with no storage at once) and `:128` (origin from the top frame's URL) at the same note.
  - Add a note under D10: "superseded 2026-12-12 by v1: an isolated-world read, out of the page's reach; an opaque-origin top document now gives no storage (its apply never wrote any)", and strike D10's sentence about reading a sandboxed opaque-origin document under its URL's origin.
  - Mark s6 built.
- [ ] **Step 4: Commit** with the message `gate: swapls carries a lone surrogate WebView2 -> CEF; docs for v1`.

### Task 6: IndexedDB rides a deep pull (protocol and every `Pull` site)

**Files:**
- Create: `crates/manifold-view-protocol/src/idb_read.js`, `crates/manifold-view-protocol/src/idb_write.js`
- Modify: `crates/manifold-view-protocol/src/storage.rs`, `storage/tests.rs`
- Modify: `crates/manifold-view-protocol/src/messages.rs` (`Pull`), `lib.rs` (version and its history line at `:57-59`, exports), `messages/tests.rs` (fingerprint; the `Pull` literals at `:91`, `:586`, `:741`), `host_env.rs` (`DEEP_READ_WAIT`; the `Pull` at `:254-256`)
- Modify: every other site that builds or matches `Pull`, each as `Pull { last, deep }` passed on to `start_pull`/`send_storage_read`, or built with `deep: false`. The compiler finds them all; this list is a guide:
  - `crates/manifold-view-webview2/src/main.rs:491`
  - `crates/manifold-view-cef/src/browser.rs:118` and `:569`; `SeedWait.pull` (`:90`) and `take_pull` (`:156`, `:666`) become `Option<(bool, bool)>`; `browser/tests.rs:90-185`
  - `crates/manifold/src/process_manager/reaper.rs:69`
  - `crates/manifold/src/tabs/jar_pull.rs:217` and `:355`
  - `reaper/tests.rs:32`, `session_sync/tests/spawn.rs:680`, `tabs/seat/tests.rs:110`
  - Servo (`main.rs:186`) and WebKitGTK (`main.rs:498`) already match `Pull { .. }`.
- Modify: every `StorageRead::start()` from Tasks 2-4 (tests and hosts) becomes `start(false)` or passes `deep`.
- Modify: every `StorageBody { .. }` literal gains `indexed: None` (`tabs/jar_pull/tests.rs:14`, `:299`, `storage/tests.rs`, `messages/tests.rs`).

**Interfaces:**
- Produces:
  - `HostToView::Pull { last: bool, deep: bool }`.
  - `#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)] pub struct IdbDump { pub dbs: StorageArea, pub left: Vec<String>, #[serde(default, skip_serializing_if = "is_false")] pub unread: bool }`, no `Debug`. A deep read's `body()` always carries `indexed: Some(..)`: the step-3 dump, or `IdbDump { unread: true, .. }` with nothing in it when step 3 failed or had not answered. A shallow read's is `None`, so `None` means only "not asked".
  - `StorageBody.indexed: Option<IdbDump>`, with `#[serde(default, skip_serializing_if = "Option::is_none")]`.
  - `StorageBody::drop_kept(&mut self)`, which clears `local` and `indexed`.
  - `StorageBody::left_toast(&self, engine: &str) -> Option<String>`: "Offline data for {host} stayed on {engine}: {names}" when `left` is non-empty; "Offline data for {host} could not be read before the switch and stayed on {engine}" when `unread`; otherwise (including `indexed: None`) `None`. `{host}` is the origin without its scheme.
  - `payload_bytes` counts the `dbs` text.
  - `pub const DEEP_READ_WAIT: Duration = Duration::from_secs(2)` in `host_env.rs`.
  - `IdbDump` joins the `lib.rs` re-exports.
  - `host_env::read_wait(deep: bool) -> Duration`: `DEEP_READ_WAIT` when deep, else `STORAGE_READ_WAIT`.
  - `StorageRead::start(deep: bool)`; a deep read's step-3 call has `step: 3`. A null or failed step 2 finishes a deep read without sending step 3, and `body()` stays `None` (`a_failed_step_null_page_or_exception_reads_nothing` gains a deep start).
  - WebView2: `start_pull(webview, replies, last, deep)` and `PullReplies::start(&mut self, last, now, read, wait: Duration)`; `PullEntry` stores `wait`, and its deadlines use it. `main.rs:491` passes `Pull`'s `deep`.
  - CEF: `send_storage_read(host, seq, deep, slot)` and `jar_cookies::start_pull(storage, wait: Duration)`; `JarPull` stores `wait` for `storage_pending` and `wake`; `begin_pull` passes `read_wait(deep)` from `SeedWait`'s `(bool, bool)`. Tests' `pull_at` passes `STORAGE_READ_WAIT`.
  - A deep read's step 3: `Runtime.evaluate` with `{"expression": "(<idb_read.js>)(1048576, 1200)", "contextId": n, "returnByValue": true, "awaitPromise": true}` in the same world. Its value is `null` or a string parsed as an `IdbDump`; `body()` then carries it as `indexed`. A failed or unparsable step 3 finishes the read with the web storage and an `unread` dump.

- [ ] **Step 1: Write the failing tests.**

```rust
#[test]
fn a_deep_read_carries_indexed_and_its_left_list() {
    // steps 0-2 as in Task 2; step 3 value: {"dbs":[{"name":"\\ud800d","version":3,"stores":[]}],"left":["cache","keys"]}
    // assert: finished(); body().indexed has left == ["cache","keys"];
    // body().left_toast("WebView2") == Some("Offline data for a.test stayed on WebView2: cache, keys")
    // a body whose step 3 never answered, or whose step 3 value says "unread":true, gives the "could not be read before the switch" text; indexed None gives None
}
#[test]
fn a_deep_read_past_its_deadline_still_gives_web_storage() {
    // steps 0-2 answered, step 3 not: finished() is false, body() has local and session and indexed Some(unread: true);
    // a failed step 3 gives finished() and the same body; a shallow read's body() has indexed None
}
#[test]
fn indexed_is_absent_when_none_and_counted_when_some() {
    // a StorageBody with indexed None serializes without "indexed"; one with Some(IdbDump { unread: false, .. })
    // round-trips, has no "unread" key, and its payload_bytes includes the dbs text
}
#[test]
fn the_apply_script_writes_each_carried_database_after_the_web_storage() {
    // the script holds JSON.parse(<the dbs text as a string literal>) once, after the sessionStorage writes;
    // a body with indexed None contains no "indexedDB"
}
```

  - `every_script_is_one_function_expression` gains `IDB_READ_JS` and `IDB_WRITE_JS`.
  - In `messages/tests.rs`: `Pull { last: true, deep: true }` round-trips, and the fingerprint is re-recorded at the new version.
- [ ] **Step 2: Run** `cargo test -j 8 -p manifold-view-protocol`. Expected: it fails to compile.
- [ ] **Step 3: Implement `idb_read.js`**, an async arrow function taking the budget, called as `(<idb_read.js>)(<IDB_BUDGET>, <IDB_READ_TOTAL>)` from the Rust consts `IDB_BUDGET: usize = 1_048_576` and `IDB_READ_TOTAL: u32 = 1_200` in `storage.rs` (one home for each number; `const _: () = assert!(IDB_READ_TOTAL as u128 + 500 <= DEEP_READ_WAIT.as_millis());`), the algorithm the spec pins plus the review fixes. Each database is handled under its own `try/catch`; a throw sends its name to `left` and the others still ride.
  - **Opening.** For each `indexedDB.databases()` entry, `open(name)`.
    - An `onupgradeneeded` with `oldVersion === 0` sets that database's `aborted` flag and calls `request.transaction.abort()`; the open's `onerror` then skips the name silently. Only an `onerror` without the flag sends the name to `left`.
    - Each connection sets `onversionchange = () => db.close()` and is closed in a `finally`.
    - Databases are read concurrently (`Promise.all` over per-database reads), and the script owns one total deadline, `IDB_READ_TOTAL` = 1,200 ms from its start, passed in beside the budget. At that deadline it returns what is done, with `unread: true` if `indexedDB.databases()` itself had not resolved (no names exist to list); every database still opening or reading (an open queued behind another tab's blocked upgrade, say) goes to `left`, and a connection that arrives later is closed at once. 1,200 ms plus the three setup round-trips stays inside `DEEP_READ_WAIT`; a swapped tab is the visible one, so its timer is not throttled, and if it is the host's deadline still sends the web storage (next bullet's toast covers it).
  - **Reading.** A database with no stores (`db.objectStoreNames.length === 0`) is carried as `stores: []` without a transaction. Otherwise read all its stores in one `readonly` transaction (a consistent snapshot), a cursor per store, tagging synchronously as under Decisions.
    - The tagger adds to the database's running size as it goes: each string's `length`, each key's and tag's text, a fixed 8 per number, boolean or structural token, and `ceil(size * 4 / 3)` per `Blob`, `ArrayBuffer` and view. The count estimates the final `String.length`. Passing `IDB_BUDGET` aborts that database's transaction at once.
    - Blob contents are read (`arrayBuffer()`, then sliced base64) only after the transaction completes, and only for databases that are carried.
  - **Budget.**
    - A database is abandoned as soon as its running size passes `IDB_BUDGET`.
    - An unknown value or a cycle skips the database. Cycles are found on the ancestor stack (pushed on entry, popped on exit), so a shared reference that is not a cycle is written twice. `Boolean`, `Number` and `String` wrapper objects (by `Object.prototype.toString`) and arrays with extra own properties count as unknown.
    - The databases that remain are sorted by size and carried whole, smallest first; the first that does not fit stops it, and it and every later one go to `left`.
    - Every database not carried goes into `left` by name, through `toWellFormed()`.
  - **Value.** `version` is the open connection's `db.version`. `JSON.stringify({dbs: [{name, version, stores: [{name, keyPath, autoIncrement, indexes: [{name, keyPath, unique, multiEntry}], records: [[key, value]]}]}], left})`.
- [ ] **Step 4: Implement `idb_write.js`**, a function of the `dbs` array. It first decodes every record synchronously at its top, using builtins it captured before any page script could run (it runs at document creation), so callbacks only call `createObjectStore`, `createIndex` and `put` on ready values. It then issues every database's delete-and-open pair synchronously in one loop, with no `await` or promise chaining before the last `open` is queued; all per-database work runs in the request callbacks. For each database it:
  - calls `deleteDatabase(name)` and then, in the same task and without waiting for it, `open(name, version)`: the order the spec's spike proved, which puts the write's open ahead of the site's. In `onupgradeneeded`, creates each store and index; a creation that throws calls `request.transaction.abort()`, so that database stays absent (the delete already removed it) rather than half-built at the site's version. It `put`s every record, decoded by the inverse tagging, inside its own `try` (`put(value, key)` when `keyPath === null`; `""` is a valid inline keyPath). Each request's `onerror` calls `preventDefault()` and `stopPropagation()`;
  - closes the connection in `onsuccess` and in `onversionchange`.

  Add a parked entry, "A carry's delete blocked by another tab delays the site's IndexedDB": what (another same-jar tab on the landing engine holding a connection that ignores `versionchange` blocks the delete, and the site's open waits behind it); why parked (skipping needs the delete's answer first, which loses the ordering); trigger (a site hanging after a swap with two of its tabs open); evidence (this plan, Task 6).

  `storage_apply_script` appends `(<idb_write.js>)(JSON.parse(<dbs text as a JSON string literal>));` inside its origin guard, after the web-storage writes. The string literal keeps a `__proto__` key an own property.

  Then bump `PROTOCOL_VERSION` with its history line, and edit every `Pull` site and `StorageBody` literal in the Files list. The hosts take `deep`, but nothing sets it yet.
  - In each host's tests (`jar_cdp/tests.rs`, `jar_cookies/tests.rs`), `a_deep_read_waits_two_seconds_then_answers_with_what_arrived`: cookies and steps 0-2 in at `t0`, step 3 unanswered; not ready at `t0 + 1 s`, ready at `t0 + 2 s`, drains with the web storage and an `unread` dump.
- [ ] **Step 5: Run** `cargo unit -j 8`, then `cargo build -j 8 -p manifold-view-cef`, `cargo test -j 8 -p manifold-view-cef` and `cargo clippy -j 8 -p manifold-view-cef --all-targets -- -D warnings`. Expected: PASS.
  - Add a parked entry, "The deep read's 2 s wait is a guess" (why: the b1 size measurement needs a signed-in browser; trigger: that run, or a swap whose `pull took` is near 2 s; evidence: spec s5).
- [ ] **Step 6: Commit** with the message `protocol: IndexedDB rides a deep pull's storage (u1)`.

### Task 7: The app asks for a deep pull on a swap, with one drop rule

**Files:**
- Modify: `crates/manifold/src/tabs/jar_pull.rs`:
  - `stash` (`:59-67`) and `seed_storage` (`:74-84`);
  - `pull_cookies` (`:211-219`);
  - `stash_pulled` (`:258-273`);
  - `carry_at_quit` (`:440`), which keeps calling `stash(.., true)`.
- Modify: every `pull_cookies` caller, each passing `false` except the swap:
  - `view_modes.rs:271` (`true`);
  - `jar_pull.rs:400`, `tabs/sleep.rs:59`, `tabs.rs:838`;
  - tests at `closed/pending/tests.rs:262` and `session_sync/tests/spawn.rs:679`.

**Interfaces:**
- Consumes: Task 6's `drop_kept`, `left_toast` and `DEEP_READ_WAIT`.
- Produces: `App::pull_cookies(&mut self, id: NodeId, deep: bool)`.

- [ ] **Step 1: Write the failing tests** beside `jar_pull.rs`:
  - `a_swap_asks_for_a_deep_pull_and_a_periodic_pull_does_not`: drive `start_swap_to` and `pull_cookies(id, false)`, and check the sent `Pull`'s `deep`.
  - The existing `stash` and `seed_storage` tests' `body()` helper gains an `indexed` value, and each `local.is_none()` assertion gains `&& indexed.is_none()`, and the stash test asserts `session` is kept.
  - `a_shallow_reply_never_replaces_a_stashed_deep_carry`: stash a deep reply, then a shallow one during the same swap; `indexed` survives.
  - `a_swap_reply_with_left_databases_queues_one_toast`: the toast queue holds exactly `left_toast(view_label(old))`. A sleep reply with the same body queues none, and a shallow reply (`indexed: None`, a periodic pull already pending when the swap began) landing during a swap queues none. (Superseded 2026-12-14: the toast is decided at the landing; see the spec's s5 note.)
- [ ] **Step 2: Run** `cargo test -j 8 -p manifold jar_pull`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - `stash` and `seed_storage` call `drop_kept()` in place of `body.local = None`.
  - `pull_cookies` sends `Pull { last: false, deep }`.
  - `stash_pulled`, when `swapping`, queues `left_toast` before it stashes, and keeps an existing carry whose `indexed` is `Some` rather than replace it with a reply whose `indexed` is `None` (a periodic pull that began after the deep reply). (Superseded 2026-12-14: the toast is decided at the landing; see the spec's s5 note.)
  - Add `const _: () = assert!(DEEP_READ_WAIT.as_millis() < COOKIE_HOLD.as_millis());` beside `COOKIE_HOLD`, and reword its doc comment to name both longest honest answers (an empty-store CEF pull and a deep read).
- [ ] **Step 4: Run** `cargo unit -j 8`. Expected: PASS.
- [ ] **Step 5: Commit** with the message `app: a swap asks for IndexedDB and names what stayed behind`.

### Task 8: Gate for u1, and docs

**Files:**
- Modify: `crates/gate/src/jar/support.rs`: a new `IDB_PAGE`, routed beside `/ss` at `:90`.
- Modify: `crates/gate/src/jar/profiles.rs` (`swapls`).
- Modify: `PARKED.md`.
- Modify: `docs/superpowers/specs/2026-12-11-storage-carry-followups-design.md`.
- Modify: `docs/superpowers/specs/2026-12-04-page-asks-files-permissions-signin-design.md` (`:90`, `:92`, `:161`, `:193`, `:232`, `:246`).

- [ ] **Step 1: Add the `/idb` page.** It exercises every tag, both store kinds, the budget and the skip, and reports two halves through the existing `/ssr` path, so `read_ss` reads them unchanged: `/ssr?i=<r summary>&x=<rest summary>`.
  - On load it opens `d` at the version in `?v=` (default 3). It also opens `d2` (default version 1). In `onupgradeneeded` it creates each store and index only when `objectStoreNames.contains(..)` or `indexNames.contains(..)` is false, so a 3 to 5 upgrade leaves the schema alone. For `d` it creates store `s` out-of-line (no keyPath) with index `i` on keyPath `o.n`, and store `t` with `{keyPath: 'id', autoIncrement: true}`. It closes its connection after reading and on `versionchange`.
  - `?seed` puts into `s`:
    - record `r` = `{d: new Date(5), ab: new Uint8Array([1,2,3]).buffer, b: new Blob(['hi'], {type: 'text/plain'}), o: {n: 1, deep: {x: 'y'}}}`;
    - record `q` under key `new Date(7)` = `{m: new Map([[1, 'a']]), st: new Set([2]), bi: 3n, nan: NaN, nz: -0, u: undefined, f: new Float32Array([1.5]), $x: 1}`, plus an own `__proto__` property `{p: 1}` set by `Object.defineProperty(q, '__proto__', {value: {p: 1}, enumerable: true, writable: true, configurable: true})` (structured clone copies only enumerable own properties);
    - into `t`, `{v: 'w'}` (key generated);
    - into `d2`'s store `z` (out-of-line), `{v: 'z'}` under key 1. The page opens `d2` at load, so a write that queued `d2`'s pair after an `await` would lose to the page's own open and read `d2-`.
  - `?seed` also creates database `big` (one store, one 1,200,000-character string) and database `k` (one record holding a `CryptoKey` from `crypto.subtle.generateKey`).
  - `?del` deletes `r`. `?gone` deletes `window.indexedDB` after reading.
  - Every mode (`?seed`, `?del`, a plain read) reports only after all its transactions fired `oncomplete` and its connections closed, and `?seed` reports by reading the seeded values back.
  - `<r summary>` is `none` when `index('i').get(1)` finds nothing, else the tokens `d<ms>`, `ab<bytes joined>`, `b<blob text>`, `n<o.n>`, `x<o.deep.x>` joined by `_`; a field that does not read back gives `-`. A full carry reads `d5_ab123_bhi_n1_xy`.
  - `<rest summary>` is the tokens `m<map.get(1)>`, `s<set has 2 ? 2 : ->`, `b<bi>`, `nan<isNaN ? 1 : 0>`, `nz<Object.is(nz, -0) ? 1 : 0>`, `u<'u' in q && q.u === undefined ? 1 : 0>`, `f<f[0]>`, `x<q.$x>`, `p<own __proto__ .p>`, `t<t's first v>`, `d2<d2's z[1].v, or ->`, `big<1 if databases() lists big else 0>`, `k<same for k>`, joined by `_`; `none` when `q` is missing. A full carry onto a fresh engine reads `ma_s2_b3_nan1_nz1_u1_f1.5_x1_p1_tw_d2z_big0_k0`.
- [ ] **Step 2: Extend `swapls`.** The tab is on CEF after Task 5. Append:
  1. `visit_ss(..."/idb?seed", "i")`;
  2. `visit_ss(..."/idb?gone", "i")`, so the page hides `indexedDB` from itself;
  3. `got.push(swap_read(inst, "webview2", "i")?)`;
  4. `visit_ss(..."/idb?del", "i")`, then `visit_ss(..."/idb", "i")`, so the landing page only reads and a stale `r` on CEF would show;
  5. `got.push(swap_read(inst, "cef", "i")?)`;
  6. `got.push(self.visit_ss(inst, jar, "/idb?v=5", "i")?)`, the site's own upgrade after the carry.

  The delete check runs WebView2 -> CEF on purpose: CEF is the engine whose folder holds a stale `d` (from step 1), the spec's "deleted on CEF" case mirrored.

  Append these `want` rows, in this order and last (`R` = `ma_s2_b3_nan1_nz1_u1_f1.5_x1_p1_tw_d2z`):
  - `("IndexedDB rode CEF -> WebView2: every tag, both store kinds; the over-budget and CryptoKey databases stayed behind", (s("d5_ab123_bhi_n1_xy"), format!("{R}_big0_k0"), true))`
  - `("a record deleted on WebView2 stayed deleted on CEF; CEF keeps its own big and k (the u1 Con)", (s("none"), format!("{R}_big1_k1"), true))`
  - `("the site upgraded its database on CEF after the carry", (s("none"), format!("{R}_big1_k1"), true))`
- [ ] **Step 3: Run** the gate step `jar-cef` through `run.ps1 -Kind gate`.
  - Expected: `swapls` is `ok` with 11 steps. Every swapls landing is a `replace` landing (its steps (1)-(2) prove it), so step 5's `none` shows the carry replaced CEF's stale copy of `d`, and each landing reloads the tab's current `/idb` URL, whose open of `d` succeeds at the carried version.
  - In the host logs, each swap's `pull took` is under `DEEP_READ_WAIT`.
- [ ] **Step 4: Update the docs.**
  - Delete PARKED "IndexedDB in the jar's storage handoff".
  - Add PARKED "A carried autoIncrement store's key generator restarts above its highest carried key" (IndexedDB exposes no generator position; a site reusing ids after a swap is the trigger).
  - Add PARKED "A database deleted or left behind on the old engine survives on the landing one" (the u1 Con; the gate's `big1_k1` row shows it; trigger: a site that misbehaves on a stale database after a swap).
  - Add PARKED "v1 not re-measured on a signed-in Discord on CEF" (spec s6 open question; trigger: a signed-in run, or a CEF storage carry missing keys).
  - Extend PARKED "A periodic pull already pending when a swap starts…" with "that reply carries no IndexedDB".
  - Extend PARKED "A carry's values reach renderers that never use them" with "up to 1 MiB of IndexedDB".
  - Mark s5 built, with b1 still held, and note in s5 the plan's departures: `left` holds names only; the toast is queued at stash time, naming the old engine; `IdbDump.unread` and its "could not be read" toast were added; the gate's delete check runs WebView2 -> CEF. (Superseded 2026-12-14: the toast is decided at the landing; see the spec's s5 note.)
  - Fix the phase-2 plan's `:491` (IndexedDB "has no gate check of its own") to name `swapls`'s `/idb` steps.
  - In the page-asks spec, replace the "not carried" claims on its IndexedDB lines with one link to the followups spec s5 (the one home for what rides and its budget); update `swapls`'s doc comment for the `/idb` steps.
- [ ] **Step 5: Commit** with the message `gate: swapls carries IndexedDB both ways; docs for u1`. Then set the plan's front matter to `status: done`.
