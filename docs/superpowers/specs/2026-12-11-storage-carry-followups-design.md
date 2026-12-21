---
status: active
---

# Storage carry follow-ups: IndexedDB, WebView2 lone surrogates, sessionStorage across restart

Three designs drafted 2026-12-11 (s5, s6, s7), each by one agent and checked by one adversarial reviewer who verified the
cites and cut concepts. Each ends in a Decide group for the user; each section notes its decision and build state (s6 built 2026-12-13, s5 built 2026-12-13 with b1 still held). The parked entries
they answer were in `PARKED.md`: "IndexedDB in the jar's storage handoff" (deleted when u1 built it) and, until w1 built it, "sessionStorage across restart" (section
"Page asks"), and "A WebView2 pull whose page storage holds a lone UTF-16 surrogate carries no storage" (section
"Storage at pull"). Line cites are as of commit 83232850. Each design names the spike that could falsify its
recommended option; run that before planning.

## s5: IndexedDB in the handoff

*Decided 2026-12-11: u1. Its spike was a source read, not a run: Firebase Auth (modular SDK, default persistence) keeps
its user only in IndexedDB and deletes any localStorage copy after migrating, so the existing localStorage carry does not
rescue it (`persistence_user_manager.ts` `create`, L207-239 and L316-337 on main; v11.0.0 the same). The IndexedDB carry
is therefore wanted. Its write-ordering spike passed in Chromium 156 (the desktop app's browser pane, 2026-12-11): over a stale v1 database, a carry queued unawaited as `deleteDatabase`, then `open(name, 3)` filling stores, an index and a record in `onupgradeneeded`, was what the site's own `open` saw first, whether it asked no version (3), the same (3) or a newer one (4, its upgrade then ran over the carried data). Checked on CEF 152 and WebView2 2026-12-13 (next note).*

*u1 ordering falsifier, 2026-12-13 (runs `2026-12-13-v1u1-spike-cef-3`, `2026-12-13-v1u1-spike-webview2`; throwaway probe, reverted): on CEF 152 and WebView2, `deleteDatabase` then `open(.., 3)` (record put in `onupgradeneeded`) then a second `open` in the same task read back this pull's own nonce on all 13 evaluated pulls of `swapls` in each run (the nonce is unique per pull, so a stale database would show). On the carry path, an apply script doing the same delete-then-open, read by a page that opens the database at load, saw this landing's nonce on all 5 carrying landings of each run, including CEF's first landing on an empty folder; the landing with another origin saw none. Not falsified.*

*Built 2026-12-13 (plan `2026-12-12-storage-carry-v1-u1.md`, gate `swapls`' `/idb` steps; b1 still held). The plan departed from this section in three places: `left` holds database names only; `IdbDump.unread` and its "could not be read" toast were added; the gate's delete check runs WebView2 -> CEF (CEF's folder holds the stale `d`). The "left behind" toast is decided where the swap lands (`seed_landed_host`, Decide n 2026-12-14), naming the old engine; a landing that does not write the carry (an engine without jars; a shared folder too until Decide s1, 2026-12-21) names every carried database too, and a carry for another jar or generation names none.*

*Decided 2026-12-11 (a1, b2): the budget is 1 MiB per origin, filled smallest database first; each database left behind is named to the user after the swap. The 1 MiB is a guess until the size measurement in section 5 runs.*


**1. Today**

- A pull reads only web storage. Each host calls `DOMStorage.getDOMStorageItems` once for local and once for session: WebView2 at `crates/manifold-view-webview2/src/jar_cdp.rs:204-228`, CEF at `crates/manifold-view-cef/src/jar_cookies.rs:520-530`. The body is `StorageBody { origin, local: Option<StorageArea>, session }` (`crates/manifold-view-protocol/src/messages.rs:302-309`). Each area is raw DevTools JSON text, never decoded (`:311-316`).
- The app keeps the carry with the sending host's `ProfileKey` (`crates/manifold/src/tabs/jar_pull.rs:40-60`). `stash` drops `local` on a sleep (`:55-57`). `seed_storage` drops `local` unless the seed has `replace` (`:65-75`). The swap's carry comes from an ordinary `Pull { last: false }` (`crates/manifold/src/view_modes.rs:271` -> `jar_pull.rs:203-209`).
- The write-back is a synchronous page script (`storage_apply_script`, `messages.rs:443-461`). It runs before the site's scripts: WebView2 uses `AddScriptToExecuteOnDocumentCreated` (`jar_cdp.rs:136-150`); CEF uses `on_context_created` with the `history.length` guard (`render_process_handler.rs:75-88`, `render_process_handler/carry.rs`).
- **What is lost:** IndexedDB on an engine swap. A persistent jar keeps its IndexedDB on disk in its engine root, so a sleep or restart on the same engine already keeps it (CEF: `crates/manifold-view-cef/src/main.rs:122`; spec lines 65-67; the WebView2 side is not separately cited). An ephemeral jar loses IndexedDB on sleep exactly as it loses localStorage (`jar_pull.rs:55-57`).
- The trigger is Firebase Auth: one plain-JSON record in `firebaseLocalStorageDb` (spec line 221). **The same line says Firebase also reads a localStorage copy of that record and moves it into IndexedDB**, so the existing localStorage carry may already keep Firebase signed in across a swap. Unverified; the spike in section 5 checks it. If it holds, the trigger weakens and u4 gains weight. DPoP keys are non-extractable and cannot cross engines under any design (spec line 222).
- DevTools has no IndexedDB write: the `IndexedDB` domain reads and deletes or clears but has no put. This is from memory of the CDP docs, not fetched. Any write-back is a page script, like today's carry.

**2. Searched:** for each addition, what would have to be true for it not to exist:
- A separate IDB message pair: removed; IndexedDB rides `StorageBody`.
- A `Kept` wrapper type and its wire reshape: removed. A new field `indexed` sits beside `local`, and one method `StorageBody::drop_kept()` clears both. `stash` and `seed_storage` call it, so the two `local` rules carry over unchanged.
- A separate IDB carry path or rule: removed.
- Any sleep work: removed, since the profile persists.
- A new deadline constant: kept, because a large read can run past the 500 ms `STORAGE_READ_WAIT` (`host_env.rs:65`).
- The `Pull` flag: kept. Without it every periodic pull serializes the whole IndexedDB. Web storage already reaches 114.5 KiB (devlog:663), and IndexedDB can be several MB (inference).

**3. Options**

**Decide u (how IndexedDB rides an engine swap)**
- u1 **Indexed-area carry** (recommended, novel): no browser or sync system I know of carries IndexedDB between engines (from memory, not surveyed).
    - Types: `StorageBody` gains `indexed: Option<IdbDump>` (raw JSON text like `StorageArea`, never decoded). `drop_kept()` clears `local` and `indexed`.
    - Wire: `Pull { last, deep: bool }`, set only by the swap's pull (`view_modes.rs:271`). `PROTOCOL_VERSION` 18 -> 19 (`lib.rs:60`).
    - Read, both hosts, through CDP calls they already make: `Page.createIsolatedWorld` on the top frame, then `Runtime.evaluate` with `awaitPromise` and `returnByValue` on one shared `IDB_READ_SCRIPT` in the protocol crate. The isolated world keeps the page from hiding `indexedDB`, the same reason D10 used DevTools for web storage. The script dumps each database's name and version, each store's keyPath and autoIncrement, each index's keyPath, unique and multiEntry, and every record.
    - Values use tagged JSON for Date, ArrayBuffer and typed arrays, Blob (base64 plus type), Map, Set, BigInt, NaN, +-Infinity and -0. A database holding a CryptoKey is skipped whole. Budget (a1): 1 MiB of tagged JSON per origin. The script serializes each database, abandoning one as soon as it alone passes 1 MiB, then carries whole databases smallest first while they fit; none is cut partway. Sign-in records (a few KB) therefore always ride, and a large cache costs at most 1 MiB of reading.
    - Left behind (b2): `IdbDump` holds the carried databases as raw JSON plus a decoded `left: Vec<IdbLeft>`, each `{ name, why }` with `why` one of over budget (its size, or "over 1 MiB" when abandoned) and CryptoKey. After the swap lands, the app queues one toast through the existing `queue_toast` (`chrome_ui.rs:12`): "Offline data for {host} stayed on {old engine}: {databases}". My call: the existing toast rather than a new per-tab note, so no new UI concept; nothing is shown when nothing was left.
    - Write: `storage_apply_script` gains, per carried database, `deleteDatabase(name)` then `open(name, version)`, with stores, indexes and every put done inside `onupgradeneeded`. IndexedDB's per-name connection queue should make the site's own `open` wait for that versionchange transaction, so the site sees the data on its first read. That ordering is an inference; the spike tests it.
    - Pro: one carry, one first-document rule, and the D5 and CEF guards reused as they are.
    - Con: a database the site deleted on the other engine but still present in the landing folder survives (`databases()` is async, so it cannot be cleared before the site runs). A periodic pull already in flight when a swap starts supplies the carry without IndexedDB (extends PARKED:286). Large payloads also travel in CEF `extra_info` to every renderer (PARKED:291; `browser.rs:441`).
- u2 **Same carry, read through the DevTools `IndexedDB` domain.** `requestDatabase` gives the schema, `requestData` is paged.
    - Con: values come back as `RemoteObject`s, so each record needs a `Runtime.callFunctionOn` to serialize it: N round trips against one evaluate, and you still need the u1 tagged encoder. Inference; confirm by inspecting one `requestData` reply.
- u3 **Copy the origin's on-disk IndexedDB folder between engine roots** (novel). Rejected:
    - The engines are far apart in Chromium version. CEF is crate 152.1.0 (`Cargo.toml:30`; inference that this is Chromium 152). The WebView2 runtime version was not verified here. An older Chromium cannot be assumed to open a newer backing store.
    - A live host on either root keeps its folder locked (inference; confirm by copying while a host runs).
- u4 **Stay parked.** No new concepts; PARKED:252 stays.
    - Con: Firebase sites sign out on every swap, unless the localStorage copy already rescues them (section 1).

**4. End-state fit (u1)**

| change | lives in | replaces | deletes |
|---|---|---|---|
| `StorageBody.indexed`, `drop_kept()`, `IDB_READ_SCRIPT`, IDB writes in `storage_apply_script` | `manifold-view-protocol/src/messages.rs` | nothing | the two inline `body.local = None` drops (`jar_pull.rs:55-57`, `:70-72`) |
| `Pull { last, deep }`, `PROTOCOL_VERSION` 19 | `messages.rs` (~:508), `lib.rs:60` | `Pull { last }` | none |
| isolated-world read on a `deep` pull | `webview2/src/jar_cdp.rs` `start_pull`; `cef/src/jar_cookies.rs` `send_storage_read` | none | none |
| docs | PARKED:252 (delete), spec lines 65-67 and 136, plan D10 note | "IDB parked" text | the stale lines |

**5. Gate check and spike**
- **Cheapest falsifier first (minutes, no manifold build):** in a Firebase-using test page, check whether a swap with only the localStorage carry keeps the user signed in. Then, in Edge and in a Chromium near 152, run one script that does `deleteDatabase('d')`, then `open('d', 3)` with puts in `onupgradeneeded`, and in the same task a second `open('d')` that reads. If the second open ever sees an empty store, the u1 write fails and the design must change.
- **Gate:** add a `/idb` page to `crates/gate/src/jar/support.rs`, beside `/ss` (`:90`). On load it opens database `d` v3 with an index and reads first. Seed one record holding a Date, an ArrayBuffer, a Blob and a nested object. Extend `swapls` (`gate/src/all.rs:272`): swap WebView2 -> CEF -> WebView2; the page's own first `open` must show the record each time, and a record deleted on CEF stays deleted.
- **Size measurement (b1), measured on Discord 2026-12-21 (q2): no IndexedDB (0 databases, 4 ms), so it set neither the 1 MiB nor the deadline; Gmail is still unmeasured.** Before: the prototype read script `2026-12-11-idb-measure.js` beside this spec (tagged encoder, per-database size, records and read time; it prints no values) ran in the desktop app's browser pane, but that pane is signed in to neither Discord nor Gmail, so both read zero databases (2026-12-11). Rerun it once signed in there, or in a throwaway host build, to confirm the 1 MiB and set the deep-pull deadline.

**6. Open questions**
- How often do you swap engines on a signed-in tab, and which Firebase-backed sites matter? If rarely, or if the localStorage copy already rescues them, u4 holds.
- Is it acceptable that DPoP-bound sessions still sign out on a swap? No option can fix that.

**Review notes**
- Verified as cited: `jar_cdp.rs:204-228` and `:136-150`; `jar_cookies.rs:520-530`; `messages.rs:302-316` and `:443-461`; `jar_pull.rs:40-60` and `:203-209`; `view_modes.rs:271`; `lib.rs:60` (version 18); `Cargo.toml:30` (cef 152.1.0); `main.rs:122` comment; `render_process_handler.rs:75-88`; devlog:663 (114.5 KiB); PARKED:252, :286, :291; spec lines 65-67, 221, 222; `support.rs:90` (`/ss`); `all.rs:272` (`swapls`); `host_env.rs:65` (500 ms).
- Fixed: the CEF carry file is `render_process_handler/carry.rs`, not `carry.rs` at crate root, and the `history.length` guard sits at `render_process_handler.rs:82`. The `view_modes.rs` path is `crates/manifold/src/`, not `tabs/`.
- Added from spec line 221: Firebase also keeps a localStorage copy that it moves into IndexedDB. This undercuts the stated trigger, and the draft omitted it. Added a first spike step and a u4 note.
- Cut the `Kept { local, indexed }` struct and the `IdbArea` type for one new field plus a `drop_kept()` method. That is one fewer type, no `local` field move, and no wire reshape. It still gives one drop rule. Also cut the unverified "Chromium may move to SQLite" claim, and two u3 bullets ("shared store fails for the same reasons", the registry version).
- Could not verify:
    - The WebView2 runtime version (158.0.4370.61): my registry query failed.
    - The CDP `IndexedDB` domain's lack of a put (from memory).
    - Whether WebView2 keeps IndexedDB across sleep. The CEF side is cited; the WebView2 side is only implied by spec lines 65-67.
    - The exact line of `Pull { last }` in `messages.rs` (~508).
    - The `onupgradeneeded` connection-queue ordering.
    - The file-lock claim in u3.
    - Whether the localStorage copy actually rescues Firebase.

---

## s6: WebView2 storage read with lone surrogates

*Decided 2026-12-11: v1. Its WebView2 spike passed (run `2026-12-11-v1-isolated-world-spike`, a throwaway probe in `jar_cdp.rs` `start_pull`, reverted): on every one of 7 pulls of `swapls`, `Page.getFrameTree`, `Page.createIsolatedWorld` and `Runtime.evaluate {contextId, returnByValue}` answered without enabling any domain, in under 10 ms in all, and on the lone-surrogate page the reply arrived holding the escaped `\ud800` text where `DOMStorage` never answers; no read threw. Unchecked: CEF, whether a named world is reused per frame (a new world per pull may grow memory), and whether the read sees storage after `&gone`.*
*v1 falsifiers, 2026-12-13 (same runs): the three calls answered without enabling a domain on CEF 152 (observer sends each next call from inside `on_dev_tools_method_result`) and on WebView2; `awaitPromise` through `Runtime.evaluate {contextId}` worked on both (every evaluate answered, slowest 11 ms from the pull's start to the reply); the isolated world is reused, not new per pull (the `executionContextId` of pull 2 equals pull 1's on every host of both engines, so no memory growth to measure and no parked entry); the `&gone` pulls read non-zero storage (local 1, session 1) with `typeof indexedDB` `"object"` in the world. Not falsified.*

*Built 2026-12-13 as v1 (commit 86b9529e: both hosts read through `Page.getFrameTree`, `Page.createIsolatedWorld`, `Runtime.evaluate` of `storage_read.js`; the `swapls` reverse step, WebView2 -> CEF, carries the lone surrogate: run `2026-12-13-v1-swapls-reverse`). The Decide group below is closed; the "Today" text is the state before v1.*

### 1. Today

- **WebView2:** `start_pull` reads the page URL from `Source`, builds `StorageRead::for_url`, and sends two `DOMStorage.getDOMStorageItems` calls, one per area. Each completion handler calls `storage_part`, which hands the reply to `read.offer` (`crates/manifold-view-webview2/src/jar_cdp.rs:204-223`, `:286-290`). `PullEntry::ready` waits for the cookies, then for both areas or `started + STORAGE_READ_WAIT` (500 ms, `host_env.rs:65`) (`jar_cdp.rs:244-251`). `drain` sends `PulledBody` with `read.done().flatten()` (`:294`, `:306`).
- **Protocol:** `StorageArea` holds the DevTools `entries` text as a `RawValue`, never decoded (`messages.rs:311-316`). `from_items` extracts that text (`:334-341`). `done` gives no storage if either area failed, did not parse, or has not answered (`:427-435`). Equality compares the text (`:318-322`). `storage_apply_script` embeds the text as a JS literal (`:443-449`), so JS decodes it and only the decoded strings matter.
- **CEF:** the same two calls go out with ids `2*seq` and `2*seq+1` (`jar_cookies.rs:448-457`, `:520-533`). The observer applies `from_utf8_lossy` and offers the result (`:504-513`).
- **What is lost:** on WebView2 a lone surrogate means the handler never runs (run `2026-12-11-o4-wv2-surrogate-probe`, PARKED.md:290; the cause is inferred, not shown). The pull goes out after 500 ms with cookies only, and a swap or sleep from WebView2 drops that origin's localStorage and sessionStorage, because `done` needs both areas. The gate covers only CEF -> WebView2 (`crates/gate/src/jar/profiles.rs:383-384`, `:429`).
- **Already considered:** plan D10 (`docs/superpowers/plans/2026-12-06-page-asks-phase2.md:120-130`) listed this isolated-world read as option (b) and rejected it ("needs a world per document"). It rejected saved handles (c, "no hiding place in WebView2") and the iframe (d, observable, blocked by `frame-src`). PARKED.md:290 records "parked by decision (q1, 2026-12-11)".
- **The evidence for the cause:** WebView2's JSON layer refused a `Runtime.evaluate` param holding a `\ud800` escape and answered `null` for `ExecuteScript('\ud800x')` (run `2026-12-11-r2-wv2-surrogate-cause`, PARKED.md:290). So a script read must escape surrogates in JS before returning.

### 2. Searched

Searched: the origin parser in `StorageRead::for_url` (`messages.rs:386-408`) exists only because DevTools wants a `securityOrigin`; a read inside the page returns `location.origin`, so the parser and `origin()` go. `from_items` and the two-area split exist only because DOMStorage reads one area per call; one expression returns both, so they go. A per-engine fallback is unnecessary if one read works on both. Nothing remains to cut from the steps: createIsolatedWorld needs a frame id, so the three calls stay.

### 3. Options

**Decide v (storage read under lone surrogates):**

- v1 **Isolated-world read, both engines** (recommended): replace `DOMStorage.getDOMStorageItems` on both engines with `Page.getFrameTree`, then `Page.createIsolatedWorld {frameId, worldName:"manifold-storage"}`, then `Runtime.evaluate {contextId, returnByValue:true}`.
    - The expression loops `key(i)`/`getItem` and returns `JSON.stringify({origin: location.origin, local, session})`, or null for a non-http(s) page or a throw.
    - `JSON.stringify` writes a lone surrogate as the six characters `\ud800` (well-formed since ES2019), so the reply passes WebView2's JSON layer. The result is double-encoded: the host parses the outer `result.value` string, then takes `local` and `session` from it as `RawValue`, so `StorageArea` keeps the `\ud800` text. Both engines produce the same text.
    - A step machine in the protocol crate replaces `StorageRead`'s `params`/`offer`/`done` with "next call, given the last reply". `jar_cdp.rs` chains handlers; CEF uses one message id per step in place of `message_ids`/`pull_of`.
    - No protocol bump: `StorageBody` and `StorageArea` are unchanged on the wire.
    - Prior art: Playwright and Puppeteer read through a utility world (inference, not checked). Against D10's "a world per document": the world is created only when a pull asks. Whether Blink reuses a named world per frame is unverified, and the spike checks it.
    - Pro: one read path for both engines; deletes `for_url`'s parser, `origin()`, `from_items`, the two-area split and the PARKED entry.
    - Con: three ordered calls instead of two parallel ones; reverses D10's "never through a page script" (the script is out of the page's reach, but still a script); it also replaces CEF's healthy path, which is measured on Discord (52 local keys, 1 session key); a top document sandboxed to an opaque origin was read under its URL origin (D10) and now reads nothing (storage access throws or the origin is `"null"`), though the apply already writes nothing there.
- v2 **Detect the dropped reply, then fall back** (novel): keep DOMStorage, send a cheap DevTools call right after, and on WebView2 start v1's read if that answers while a storage reply is missing. Lost because it keeps two read paths, one engine-specific, and rests on WebView2 answering in send order and on the cheap call being valid on a page session (`Browser.getVersion`; both unverified).
    - Pro: the Discord-proven path stays the healthy one; Con: per-engine special case, deletes nothing.
- v3 **Both reads in parallel, prefer DevTools**: two paths always, double the read cost, deletes nothing.
- v4 **Keep parked** (q1): sites storing lz-string output lose storage on a swap from WebView2.

### 4. End-state fit (v1)

| change | lives in | replaces | deletes |
|---|---|---|---|
| step machine and read expression | `manifold-view-protocol/src/messages.rs` (`StorageRead`) | `params`, `offer`, `done`, `for_url` | origin parser (`:386-408`), `origin()`, `from_items` (`:334-341`), their tests (`messages/tests.rs:150-209`, `cef jar_cookies/tests.rs:295`, rewritten) |
| chained handlers | `manifold-view-webview2/src/jar_cdp.rs` (`start_pull`, `PullEntry`) | two parallel calls (`:208-221`) | the `local` flag of `storage_part` |
| step ids in the observer | `manifold-view-cef/src/jar_cookies.rs` | `message_ids`, `pull_of` (`:448-457`), `send_storage_read` (`:520-533`) | the two-area id scheme |
| reverse-direction gate step | `crates/gate/src/jar/profiles.rs` `swapls` | the "other way is parked" note (`:383-384`) | PARKED.md:290 entry; plan D10 updated |

`STORAGE_READ_WAIT` stays: the evaluate runs on the page's main thread, so a hung page still needs the deadline. `PullEntry.read` stops being an Option once `for_url` is gone, so the non-http(s) case comes from the reply.

### 5. Gate check

- **Proof:** after `swapls`'s last step (`profiles.rs:415-417`, tab ends on WebView2), add a `/ss?u=~&v=~&gone` visit (`support.rs:126` sets, then deletes the globals in one load), then `swap_read(inst, "cef", "u")`. Add `("Ud800x","Ud800x",true)` to `want` (the `check_eq` length follows). The pull log line should show `pull took` under 500 ms. Add a unit test that drives the step machine with canned replies holding `\ud800` text and checks `StorageArea` keeps it.
- **Cheapest falsifying spike** (throwaway worktree, run r2's probe harness): on WebView2 at `/ss?u=~&v=~&gone`, send the three calls. It falsifies v1 if `Runtime.evaluate` with `contextId` fails without `Runtime.enable`; the reply is missing or slow; or the isolated world cannot see storage after `delete window.localStorage` (inference that it can, since each world has its own Window wrapper). A second pull shows whether the named world is reused. Repeat once on CEF.

### 6. Open questions

- Does D10's "never through a page script" also exclude an isolated-world script? If so, only v2 or v4 remain.
- Re-measure v1 on a signed-in Discord before it replaces DOMStorage on CEF? That run needs your sign-in.

### Review notes

**Verified correct:** all `jar_cdp.rs`, `messages.rs`, `host_env.rs:65`, `profiles.rs:383-384/429` and CEF `jar_cookies.rs` citations match, within a few lines. The "both areas lost" claim holds: `done` returns None via `?` when one area is unanswered, then `.flatten()`.

**Changed:**
- Replaced "PARKED's q2/q3" with the actual source. Those labels appear in no repo file; PARKED.md:290 has only q1.
- Fixed line citations: `ready` is `:244`, `storage_in` `:249`, `drain` `:294`/`:306`, D10 `:120-130`, and `message_ids` `:448`.
- Noted that D10 itself listed this option as (b), "novel".
- Added to v1: the double encoding (outer `result.value` string, inner JSON), the CEF healthy-path replacement as a Con, and the sandboxed-origin behaviour change (D10 reads under the URL origin).
- Added to the fit table: `origin()` and the existing tests that call `for_url` (`messages/tests.rs:150-209`, cef `jar_cookies/tests.rs:295`).
- Reworded "Blink reuses a named world" as unverified.
- Marked v2's `Browser.getVersion` on a page session as unverified.
- Gate step: `/ss?u=~&v=~&gone` is valid (set, then delete, in one load); added the `want` entry.
- Trimmed v3 and the Searched line to stay within the draft's length.

**Could not verify** (no cargo, no app, no CDP source here):
- Whether `Page.getFrameTree`, `createIsolatedWorld` and `Runtime.evaluate {contextId}` work on a WebView2 page session without enabling domains.
- Whether createIsolatedWorld reuses a world per name and frame.
- That the reply, not just the handler, is dropped by WebView2's JSON layer; PARKED.md:290 itself calls this inferred.
- Playwright and Puppeteer prior art.
- The Discord figures (52/1), which I took from the plan text only.

---

## s7: sessionStorage across restart

*Decided and built 2026-12-11: w1. The carry is `Jar::carries` (replacing `CookieState.storage_stash`); a quit keeps each live tab's last pull through `App::carry_at_quit`. `gate jar` `restore` checks a restored tab reads its sessionStorage back on WebView2 and CEF (run `2026-12-11-w1-jar-restore`). Not built from section 5: the slept-tab and ephemeral gate legs (unit tests cover both). Open questions answered by default, as assumptions: a clean quit and sleeps persist the carry, a crash does not (no periodic save of tokens); no size cap.*

### 1. Today

- **Quit already pulls storage, then drops it.** `exiting` (event_loop.rs:175-181) calls `end_all_hosts` (jar_pull.rs:420), then `apply_done(join_reapers(true))`, then `flush_dirty_jars(None)`, then `close_store`. Each reaper sends `Pull { last: true }` (reaper.rs:69) and returns the reply in `Ended.last` (reaper.rs:17-18, 104), waiting at most `HOST_EXIT_WAIT` (4 s, host_process.rs:15). A stuck host gets no last pull (reaper.rs:68). Both engines read the top frame's storage for every pull, the last one included: WebView2 in `jar_cdp::start_pull` (jar_cdp.rs:204-222, called at main.rs:491-492), CEF in `begin_pull` (browser.rs:710-720). But `apply_done` merges only `body.cookies` (jar_pull.rs:377-379), so `body.storage` is thrown away. `Ended` doesn't say which tab it came from: `HostJar` is just `{key, cookies}` (jar.rs:528-531).
- **The sleep carry lives only in memory.** `CookieState.storage_stash` (jar.rs:470) is filled by `stash_pulled` (jar_pull.rs:251-264) while a swap or sleep is in flight. For a sleep, `stash` drops `local` (jar_pull.rs:50-60). `wake_tab` hands the entry on only when the card is `Sleeping` (node_ops.rs:124, 133). `seed_storage` applies it only if the `ProfileKey` (jar, gen) matches (jar_pull.rs:65-75; call at 302).
- **Restore already treats every tab as asleep.** Restore builds every tab as `UnloadedState::Sleeping` (session_sync/remote.rs:255) and wakes only the focused and split tabs (remote.rs:515-529). The only missing piece is that `storage_stash` is empty after a restart.
- **What is lost:** the sessionStorage of every tab live at quit (its last pull is dropped), and the stash of every tab already asleep at quit. That signs out MSAL.js and oidc-client-ts tabs on every restart, which is the PARKED trigger (PARKED.md:258).
- **How cookies are protected on disk:** one file per jar, `MJR1` followed by DPAPI-protected JSON (jar.rs:115, 362-370). An ephemeral jar is never written (`save_jar`, lifecycle.rs:310-315). Clear Site Data empties the jar's cookies in place and bumps its generation (lifecycle.rs:330-340).

### 2. Searched

**Searched:**
- A new message: none is needed, since `Pulled` already carries storage.
- A protocol bump: none.
- A session-file field: cut, because the journal is shared with other replicas.
- `StorageCarry.key.jar`: cut under w1, where the containing jar is the key. `gen` stays, because a swap already in flight after Clear Site Data, or turning ephemeral on (lifecycle.rs:130-139, which keeps the jar in memory), must not seed a carry into the new generation.
- A quit-only stash path: cut. The quit's last pull goes through the same `stash`.
- `Jar::save` filtering by generation: cut. `save(&self, dir, id)` has no access to the generations (`site.gens`). `clear_site_data` drops the carries next to `jar.cookies.clear()` instead, and the `gen` check at seed covers the rest.

### 3. Options

**Decide w (where the carry lives across a restart)**

All options share one move: **a restart is "every tab sleeps at quit".**
- `HostJar` gains `tab: NodeId`, set in `seed_landed_host` (jar_pull.rs:321).
- `apply_done` calls `stash(key, storage, sleeping = true)` for a tab whose node exists, with no swap in flight (`swap_in_flight(id).is_none()`, as in `stash_pulled`) and no newer host bound. A closed tab's node is gone, so it stashes nothing. At quit the node's `tab.jar` was taken by `Ending` (reaper.rs:49).
- Wake is unchanged.
- No protocol or engine change on WebView2 or CEF.

- w1 **Carry inside the jar** (recommended, novel): `Jar` gains `#[serde(default)] carries: tab → {gen, StorageBody}`, saved in the jar's existing DPAPI file. `CookieState.storage_stash` is deleted, and its users (sleep.rs:58, tabs.rs:394, node_store.rs:397, view_modes.rs:266/302, node_ops.rs:133) go to the tab's jar. `wake_tab` calls `ensure_jar_loaded` first.
    - Rules that come for free: an ephemeral jar never writes, so its sessionStorage stays off disk; deleting a jar deletes the file; the quit's `flush_dirty_jars(None)` saves it once the stash inserts into `jar_dirty` (jar_pull.rs:167 shows the pattern). `clear_site_data` clears `carries` too.
    - No `FORMAT_VERSION`: the jar file has none (jar.rs:115), and `serde(default)` reads old files.
    - A tab restored asleep keeps its carry in the file until it wakes, across any number of restarts. A tab whose jar changed while asleep finds nothing in its new jar (as today's key check).
    - `Jar` derives `Debug`, `Default` and `PartialEq`, but `StorageBody` and `StorageArea` deliberately have no `Debug` (messages.rs:301-312, "never log one"). `carries` needs a hand-written `Debug` that prints counts only, or the derive would leak tokens.
    - Pro: one encrypted home per jar for everything a sign-in needs; deletes a `CookieState` field and the jar half of the key. Con: per-tab entries in a per-jar file; a tab closed while its jar is unloaded leaves an orphan, so prune on load under `may_prune` (fetched.rs:91).
- w2 **Per-session DPAPI sidecar**: a `<session>.carry` file beside `<session>.local` (store/local.rs:20-22), using `jar::protect`. It holds `storage_stash` as it stands, written after `apply_done` and read into `storage_stash` at restore.
    - Pro: keeps today's in-memory types; closest to Firefox's `sessionstore` and Chromium's Session Storage folder (inference, from general knowledge). Con: a second protected file type, with its own ephemeral filter, generation filter and doc-id check. Clear Site Data and jar delete must also reach into it.
- w3 **Personal state or the session journal**: rejected. `.local` is plaintext (local.rs:63-72), and the journal is shared with other replicas, so tokens would leave the machine.

Native engine restore is rejected, an inference: WebView2 exposes no sessionStorage namespace per tab. Checking WebView2's API docs would confirm it.

### 4. End-state fit (w1)

| change | lives in | replaces | deletes |
|---|---|---|---|
| `HostJar.tab` | jar.rs:528 | — | — |
| last pull's storage stashed | `apply_done`, jar_pull.rs:373 | the dropped `body.storage` | — |
| `Jar.carries {gen, body}`, hand-written `Debug`; cleared in `clear_site_data`; prune on load | jar.rs:50; lifecycle.rs:290, 330 | `CookieState.storage_stash` | that field, its arm in `forget` (jar.rs:491), `StorageCarry.key.jar` |
| stash, wake, spawn and close go through the tab's jar | jar_pull.rs:251, node_ops.rs:133, tabs.rs:394, node_store.rs:397, sleep.rs:58, view_modes.rs:266/302; tests at jar/tests.rs:523-532 and jar_pull/tests.rs | the map's removals | — |
| jar half of the key check | `seed_storage`, jar_pull.rs:65 | key equality | its jar comparison |

### 5. Gate check

- **Gate:** extend `gate jar` `restore` (gate/src/jar/profiles.rs:177), on both WebView2 and CEF:
    - set a sessionStorage key at `/ss` in one live tab and one slept tab, QUIT, start again, wake both: both keys read back;
    - an ephemeral-jar tab reads empty;
    - the jar file holds no plaintext copy of the value.
- **Unit test:** a `StorageArea` with a lone surrogate round-trips through `Jar` save and load.
- **Cheapest falsifying spike:** no code. Run the app headless on `/ss`, QUIT, and grep the host log for the `pull_log_line` (protocol lib.rs:27; CEF prints it at browser.rs:728) of the `last` pull. If storage is missing or late on either engine within `HOST_EXIT_WAIT` (CEF's storage read waits up to `STORAGE_READ_WAIT`, 500 ms, host_env.rs:65), the "quit = sleep" base is false.

### 6. Open questions

1. **Crash restore:** browsers also restore after a crash. Should every periodic pull stash and save (more disk writes of tokens), or a clean quit only?
2. **Sleep pull:** should the sleep's own pull stop stashing? The reaper's last pull is fresher, and dropping it would delete `stash_pulled`'s sleep branch. It is unproven for a stuck host, which gets no last pull (reaper.rs:68).
3. **Size cap:** is uncapped size acceptable? `local` is stripped, so only sessionStorage is carried; Discord's whole payload was 114.5 KiB with `local` included (devlog.md:663). Or cap each tab's carry?

### Review notes

Verified and correct: every file:line in the draft, within a line or two. The reaper, `exiting`, `apply_done`, `stash` and `seed_storage` behaviour, the CEF and WebView2 last-pull storage reads, remote.rs's Sleeping restore and focused/split wake, the jar file format with no version constant, the lifecycle.rs ephemeral and Clear Site Data behaviour, local.rs plaintext, PARKED.md:258, and devlog.md:663 all match.

Changed:
- **Debug leak (added):** `Jar` derives `Debug`, and `StorageBody` and `StorageArea` have no `Debug` on purpose. A plain `carries` field would not compile, and a derived `Debug` would leak tokens. Added the hand-written `Debug`.
- **Wrong mechanism (cut and replaced):** the draft's "`Jar::save` drops carries older than the current generation" cannot work, because `save` takes only `(dir, id)` and has no generation. Replaced by clearing `carries` in `clear_site_data`, with the `gen` check at seed covering the in-flight and ephemeral cases. This cuts a save-time filter and a signature change.
- **Gap (added a guard):** `apply_done` stashing with `sleeping = true` would overwrite a swap's own carry, which keeps `local`, when an old host's reaper reply lands mid-swap. Added the `swap_in_flight(id).is_none()` guard, the same test `stash_pulled` uses.
- **Clarifications:** dirty-marking made explicit (jar_pull.rs:167 pattern), the 4 s `HOST_EXIT_WAIT` and the stuck-host case folded into Today, citations tightened (jar_cdp.rs:204-222, devlog.md:663 and `pull_log_line`'s real locations), the test files named in the fit table, and `gen`'s reason in Searched made precise. Net length is about the same as the draft: the additions are paid for by the cuts of the `Jar::save` filter, a duplicate line, and trimmed phrasing.

Could not verify:
- That WebView2 or CEF actually answers the last pull with storage within `HOST_EXIT_WAIT` on a real quit. It is code-read only, and the section 5 spike is the check.
- That WebView2 exposes no per-tab sessionStorage namespace. It is an inference from general API knowledge.
- The Firefox and Chromium prior-art claims. They are from general knowledge.
- That the gate's QUIT drives `exiting` on the headless path. I did not read it.
- That orphan pruning under `may_prune` is enough when a tab's jar changes while it sleeps. I did not read the prune code, and the old jar's file keeps the carry until pruned.
