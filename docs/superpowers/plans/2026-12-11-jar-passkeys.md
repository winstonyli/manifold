---
status: done
---

# Jar passkeys Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A jar keeps its passkeys in its protected file, and manifold is the authenticator. On WebView2 and CEF, a page's `navigator.credentials.create`/`get` asks the user in manifold, the app signs, and the page gets a working `PublicKeyCredential`. The Windows Security dialog never appears, and a passkey follows its jar across engines.

**Architecture:**
- **Wrapper.** A document-start script in every frame turns a top-frame call into one post line.
- **Routing.** Code shared by both hosts, in the protocol crate, checks the line against the engine's URL for the posting document and raises `Ask::Passkey`.
- **App.** It asks the user, runs Windows Hello unless the site discourages user verification (f1), signs with ring, saves the jar and answers.
- **Credential.** The wrapper builds it through patched prototypes (w1).
- **Blocker.** An empty CDP virtual authenticator with presence off, in place before any document loads, keeps a native call from reaching Windows Hello (w1).
- **Host state.** Only ask handles, a post rate limit and the blocker's state.

**Tech Stack:**
- Rust workspace; egui; the `gate` crate.
- Workspace dependencies:
  - `ring` 0.17.14 and `base64` 0.23.1: already compiled into `manifold` through `ureq`;
  - `psl`: the public suffix list, new (decided y1, 2026-12-12);
  - `url` 2.5.8: already in the workspace, now also in the protocol crate.
- `windows` 0.62 (`Security_Credentials_UI`, `Win32_System_WinRT`).
- WebView2 (`webview2-com` 0.39.1); CEF (`cef` 152.1.0).

**Spec:** `docs/superpowers/specs/2026-12-04-page-asks-files-permissions-signin-design.md`, "Silent renew and passkeys": d1, decisions o1-v1 (2026-12-12), and the e1, e2 and w1 results. Ask wire and lifecycle: `docs/superpowers/specs/2026-11-15-page-asks-design.md`.

## Global Constraints

- **Keys.** A private key is generated, stored and used in `manifold` only. It is never sent to a host, logged, exported or shown in `EXPORTSTATE`, and `Passkey`'s `Debug` omits it. Its protection at rest is the jar file's (parked, Task 7).
- **Wire format.** New enum variants go at the end of their enums, since postcard encodes by position.
  - `PROTOCOL_VERSION` 18 → 19 (or the next free number if another change took 19 first), with a history line at `lib.rs:59`.
  - Update the `messages/tests.rs` variant counts, samples and fingerprint.
- **Size limits** (`crates/gate/src/limits.rs`):
  - No production file may pass 1,200 lines. `messages.rs` (1,098 lines) gains only enum arms; the passkey wire lives in a new `passkey.rs`.
  - `App` stays at `APP_FIELDS_MAX` (60): no new direct field.
- **Tests.**
  - No test reads or writes the real `%APPDATA%\manifold`; use `store::testutil::temp_dir`.
  - Assertions that the file hides a value are guarded by `cfg!(windows)` (`jar/tests.rs:372-383`).
- **Every commit:**
  - Run `cargo fmt --all` and `cargo lint -j 8 -- -D warnings`; never `--no-verify`.
  - `manifold` is a binary crate, so an item with no caller outside tests fails `dead_code`. Each item lands with its first caller.
  - `lint` and `unit` leave CEF out, so also run `cargo check -p manifold-view-cef`.
- **Certificate errors.** No passkey ask for a document reached past a certificate error: the WebView2 host cancels every certificate error (`ServerCertificateErrorDetected` with action `CANCEL`, Task 4's `register`), so no page is ever reached past one and nothing is remembered across hosts or restarts; CEF's default already cancels such loads, and CEF has no `on_certificate_error` handler (none may be added that proceeds). Both engines then show their error page with no Continue (decided z1, 2026-12-12). Chrome refuses WebAuthn on such pages for the same reason: a MITM could relay the signature.
- **Order.** Tasks 4 and 5 install a wrapper that only Task 6 drives end to end; they must still pass `asks` (the wrapper may not break other pages). Run Task 6 before any merge or tag.
  - After a CEF change, run `target/debug/gate.exe sync-runtime-deps`.
- **Binary fields** cross every boundary as unpadded base64url text (`b64u`). The routing checks each one with a strict decode (`base64::engine::general_purpose::URL_SAFE_NO_PAD`).

## Decisions this plan assumes

The spec decided o1-v1; this plan implements them. The calls below are the plan's own and the user can revisit them.

- **BS is never set:** q1 sets BS=1 only while the jar replicates, and no jar replicates yet. Jar files are device-local (spec Non-goals, "like jar files").
- **Remote ephemeral flag (s1).** It keeps only passkeys. The file's asides and temporary files are deleted as today. The file is then rewritten with the passkeys alone, or deleted when there are none, so the cookies still go. A locked (unreadable) file is never touched. Turning ephemeral off merges the file's passkeys back by id. Session restore takes the same remote path, so the kept passkeys load into the ephemeral jar at every start: `get` can use them and `create` is refused (t1).
- **The rp rule** (`rp_allowed`, checked once, in the routing; the app trusts the host for it, as for every ask's origin):
  - host and rp are lower-case `[a-z0-9.-]`, with no leading or trailing dot;
  - `_` is refused, a narrowing of what URL hosts allow (parked with the other limits);
  - the rp equals the host (allowed even when the host is itself a suffix, since the credential is then scoped to that one host and no other site shares it), or the host ends with `"." + rp` and `psl` does not call the rp a public suffix (its implicit `*` rule included, so an unlisted single label such as `corp` or `localhost` is a suffix);
  - a failure reaches the page as `SecurityError`.
- **The blocker is in place before any document.** The WebView2 host adds it before its first `Navigate` (`main.rs:373`). The CEF host creates its browser with an empty URL (no navigation, no history entry), adds the blocker, and stays in its start-up wait until the blocker is ready: it reports the initial URL as loading (`NavState::hold`, Task 1) and holds `Navigate` (keeping the newest), then loads it, else the initial URL. Reload and history commands have no document to act on then.
- **Excluded credentials.** The user sees the ordinary save ask (never `Replace`), so the ask does not reveal what the jar holds. A hidden passkey counts as held. If the jar then holds a passkey that `excludeCredentials` names for that rp (hidden ones included), the page gets `InvalidStateError` and nothing is written (WebAuthn L3 §6.3.2 step 3).
- **What is answered.**
  - Only the `credProps` extension (`{"rk":true}`); others are ignored.
  - Attestation is always `none`, and `residentKey` is always satisfied.
  - A request for a `cross-platform` authenticator rejects with `NotAllowedError`, as if no such device answered.
  - The UV capability statics report `true`; without Windows Hello a `required` call fails after the press, with a toast.
  - UV is set only when Windows Hello ran and confirmed (f1, 2026-12-13, reversing p1): Hello runs for `required` and `preferred`, never for `discouraged`. A cancelled Hello cancels the call (l1, 2026-12-13; spec f1); Hello that cannot ask cancels a `required` call and answers a `preferred` one with UV=0.
  - `immediate` mediation is unsupported and rejects `NotAllowedError` at once, whatever the jar holds (parked with the limits).
  - Limits stricter than browsers (64 ids, a 3072-byte challenge) refuse with `NotAllowedError`. A `name` over `LABEL_CAP` is truncated by the wrapper, by code point.
- **The input guard** (`guard_open`), timed on frame time (`frame_time::now`, the repo's clock for drawn things; a page cannot move it, and headless frames move it only when the debug commands ask, so the gate uses `SLEEP`):
  - a passkey ask has no Enter default;
  - a button press counts only once the ask has been drawn for 500 ms and the button has been under the pointer, or held keyboard focus, continuously for 500 ms, starting after the first frame, and only once the pointer has been seen off every approving button after `shown` (a frame with no pointer position, `hover_pos` `None`, counts as off; a pointer resting on a button when the ask appears counts only after it leaves and returns; egui's focus, which a page cannot move; no button has focus when the ask opens; the first Tab or arrow press focuses `Cancel`, and Tab never moves focus past Cancel while a passkey ask shows (Cancel is created first in widget order, and the focused button sets `ctx.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, .. }))`, so Tab and arrows stay inside the ask and the ask's own code moves focus), and an approving button is reached only by an arrow press, so a form's Tab-then-Enter lands on Cancel at worst; keyboard focus counts for a button only if it took focus in a frame carrying an arrow-key event, and the count clears when focus leaves it; touch is not supported);
  - every draw that comes more than 300 ms (`const FRAME_GAP_MAX: f64 = 3.0 * crate::event_loop::IDLE_FRAME.as_secs_f64()`, beside `guard_open`) of frame time after the ask's previous draw restarts the guard as if the ask had just appeared (`shown = now`, `off_seen = false`, the rest slots and `arrowed` cleared), so a stall, a hidden tab, a `Leave` pushed in front or a minimized window all leave a redisplayed ask closed, and a click buffered during the gap lands in a restarted guard; while an ask shows, the draw requests a repaint every 50 ms, so ordinary frames stay well under it;
  - the pointer and the keyboard focus each have their own rest slot (`pointed`, `focused`; final fix pass, 2026-12-13): a click counts only by the pointer's slot and Enter or Space only by the focus slot, each after the same 500 ms; any pointer press or key event while neither slot has rested restarts the guard, so a user clicking repeatedly at one spot never arms it;
  - the ask's content is frozen when it is first drawn, so a signal cannot rename or reorder buttons under the pointer;
  - Esc counts after 500 ms.

  So a keystroke or click meant for the page cannot approve it.
- **Timeouts.** A page's `timeout` is clamped to 10 s .. 10 min. With none, the page sets no timer, and the ask stays until the user or the page ends it.
- **Rate limit.** Per host: 8 passkey ask lines a second (burst 16), and 1 signal per 10 s (burst 4), since each changing signal writes the jar; a page sends signals about once per load. Lines past that are dropped, except a `passkey ` line that parses to an ask, which is answered `NotAllowedError` (so the page's call does not hang) under its own reply bucket (32 a second, burst 64); past that it drops unanswered. `passkey-end` lines are never limited.
- **One toast per cause.** The passkey toasts go through a new `queue_toast_once` (`chrome_ui.rs`, beside `queue_toast`), which skips a message equal to one already queued or to the toast on screen. `queue_toast` is unchanged, since undo toasts repeat their text on purpose (`undo.rs:107-111`).
- **Withdrawal settles the page.** A withdrawn passkey handle runs the origin-bound no-reply script, so a page whose navigation never replaced it (a download, a 204) gets `NotAllowedError` and can ask again. Both hosts withdraw at a main-frame navigation start (WebView2 `NavigationStarting`, CEF `on_before_browse`). An ask the old document raises after that start is cancelled unwritten once the tab's origin changes (Task 3's sweep), and its answer is bound to the old origin and the new document holds no token, so nothing reaches a page.
- **Hosts in labels** are cut from the left with a leading `…`, so the registrable end always shows. Every page-chosen name in an ask goes through one helper, `ask_name(s)` is `names::to_plain(&names::display_name(s, ""))` with `"` removed, shown in quotes: `display_name` cleans and shortens to `NAME_CAP` with a trailing `…` (`clean_name` alone cuts silently), and `to_plain` shows a hidden character as `<U+XXXX>`. The stored name keeps up to `LABEL_CAP`.
- **Turning ephemeral on locally** drops the jar's passkeys from memory too, as the confirm says, once the file delete succeeds; a failed delete keeps them in memory (an ephemeral jar never saves) and is toasted, like a failed rewrite.

## Review Focus

1. **A page that lies:** forged posts, foreign or public-suffix rps, subframes, sandboxed same-URL frames, and posts or answers that cross a navigation.
2. **A native call that skips the wrapper** (a frame or document the script misses; the gate drives it with the wrapper switched off): no new `CredentialUIBroker.exe`, ever.
3. **A save that fails, a field that does not decode, a stale Hello result, or a record that changed under the ask:** no key is written that the user did not see named. A withdrawal racing a Save can leave an unused key (parked).
4. **Ending while open** (abort, timeout, navigation, a second call, Cancel during Hello): one settle, no late write.
5. **Floods** of asks, bad lines, oversized lines and signals: bounded per host; jar writes from signals are bounded by the signal bucket.

---

## End-state fit

Nothing is deleted; two seams are renamed or split, as the Replaces column says.

| Change | Owner | Files | Replaces |
|---|---|---|---|
| Passkey wire, origin and rp rules, b64u codec, routing with rate limit and replies, answer script, blocker calls and state, wrapper | new `manifold-view-protocol/src/passkey.rs` (+ tests), `passkey_script.js` | Task 1; `messages.rs`, `ask_table.rs`, `nav_state.rs` | `NavState` gains a hold |
| `Passkey` record, signals, remote-ephemeral keep and merge | `jar.rs`, new `tabs/jar_passkeys.rs`, `jar/defs/lifecycle.rs` | Task 2; `chrome_ui.rs` (`queue_toast_once` added), `label.rs`, `session_sync/remote.rs`, `session_sync/tests.rs`, `tabs.rs`, `event_loop/view_message.rs` | `after_jar_ephemeral_changed` gains `remote`; `Jar::delete_files` splits out `delete_asides` |
| Signer, ask flow, draw, Windows Hello | new `webauthn.rs`, `hello.rs`, `page_asks/passkey.rs`; `tabs/jar_passkeys.rs`, `process_manager/asks.rs` | Task 3; `event_loop/pacing.rs`, `event_loop.rs`, `page_asks.rs`, `debug/export.rs`, `names/tests.rs` | `tab_shows_ask` splits out `tab_in_front`; `sweep_page_asks` gains the passkey origin rule; the engine's virtual authenticator as store (d1); `answer_at` composes the new `take_ask_at` + `answer_host`; `PendingAsk` gains `passkey` |
| WebView2 install, routing, withdrawal (`ask.rs`); blocker (`jar_cdp.rs`, `main.rs`) | `manifold-view-webview2` | Task 4; `jar_cdp.rs` | `register` returns `Result`; `withdraw_all` takes the webview; the select script's post binding (now `Reflect.apply`) |
| CEF install and stamped URL (`render_process_handler.rs`, `client.rs`), asks and withdrawal (`ask.rs`, `nav_handler.rs`), blocker and start-up wait (`jar_cookies.rs`, `browser.rs`) | `manifold-view-cef` | Task 5 | the CEF browser's first navigation; `ViewRequestHandler::new` gains `asks` (`ClientBuilder::build` already has it) |
| Gate stages `passkeys`, `passkeys-cef` | new `gate/src/passkeys.rs` (+ page) | Task 6; `all.rs`, `main.rs`, `README.md` | the reverted e1/w1 probes (run folders); `asks.rs` `Run::start`'s body → `launch_seeded` + `bring_up` |

`Ask::Passkey` is its own variant, not an `Ask::Dialog` kind: manifold writes its title, so a page cannot pass as manifold, and the app builds its choices from the jar.

---

### Task 1: Protocol: passkey wire, routing and wrapper script (protocol 19)

No host installs the script until Tasks 4 and 5, so every commit ships working.

**Files:**
- **Create:** `crates/manifold-view-protocol/src/passkey.rs`, `src/passkey/tests.rs`, `src/passkey_script.js`.
- **Modify:**
  - `nav_state.rs`: `holding`, `hold`, `release` and their inline test.
  - `messages.rs`:
    - `Ask::Passkey(PasskeyAsk)`, `Answer::Passkey(String)` and `ViewToHost::PasskeySignal(PasskeySignal)`;
    - their arms in `default_answer` and `admits`.
  - `ask_table.rs` (also gains a `pub(crate) post_limit: PostLimit` field, which `route_passkey` in the same crate charges):
    - a `Passkey` arm in `ask` (`:31-48`) that cuts nothing (the routing bounds `name` at `LABEL_CAP`, and cutting a challenge or an id breaks a signature);
    - `pub fn queue(&mut self, msg: ViewToHost)`, which pushes onto the outbox.
  - `lib.rs`: version 19, the history line, re-exports.
  - workspace `Cargo.toml`: `[workspace.dependencies]` gains `psl` and `base64 = "0.23.1"`.
  - protocol `Cargo.toml`: `psl`, `base64` and `url`, each `.workspace = true`.
  - `messages/tests.rs`.
  - So the tree builds:
    - `manifold-view-webview2/src/ask.rs:226-233` and `manifold-view-cef/src/ask.rs:54-56`: `Answer::Passkey` acts as `Cancel` until Tasks 4 and 5;
    - `manifold/src/event_loop/view_message.rs`: a no-op `PasskeySignal` arm, filled in by Task 2.

    Servo and WebKit match `Answer` with catch-alls and need nothing.

**Interfaces (produces):**
- **Ask types.**
  - `pub struct PasskeyAsk { pub origin: String, pub rp: String, pub challenge: String, pub uv: Uv, pub op: PasskeyOp }`, with `pub enum Uv { Required, Preferred, Discouraged }` (serde snake_case). `origin` is filled in by the routing from the engine, never read from the line.
  - `pub enum PasskeyOp`:
    - `Create { user_id: String, name: String, exclude: Vec<String>, cred_props: bool }`;
    - `Get { allow: Vec<String> }`.
  - `Ask::Passkey` admits `Answer::Passkey(_)` and `Cancel`; the default is `Cancel`.
- **Signals.** `pub enum PasskeySignal`:
  - `Unknown { rp: String, id: String }`;
  - `Accepted { rp: String, user_id: String, ids: Vec<String> }`;
  - `Details { rp: String, user_id: String, name: String }`.
- All of these are serde and derive `Clone, Debug, PartialEq`.
- **Origins.**
  - `pub fn top_origin(url: &str) -> Option<String>` (the app's sweep uses it too) parses with `url::Url::parse` and builds the result from `scheme()`, the domain and `port()`, never from the input text.
  - It keeps an `https` URL whose `host()` is a domain, or an `http` URL whose domain is `localhost` or ends in `.localhost`. A domain with a trailing dot, an IP host, an empty host, any other scheme or a parse error gives `None`.
  - `pub fn posting_origin(document_url: &str, top_url: &str) -> Option<String>` is `top_origin(document_url)` when it equals `top_origin(top_url)`, else `None`. Origins, not URLs: CEF's renderer stamp and the browser's `frame.url()` can differ by a `pushState` or a fragment. The engine reports the first for the posting document and the second for the tab's current top document. Both hosts use it.
  - `pub fn rp_allowed(host: &str, rp: &str) -> bool`: the rule in Decisions.
- `pub const POST_CAP: usize = 131_072`: bytes in a post line. The other bounds are named too: `CHALLENGE_MAX = 3072`, `USER_ID_MAX = 64`, `ID_MAX = 1023`, `LIST_MAX = 64`.
- `NavState` (`nav_state.rs:14`) gains `holding: Option<String>`: while `Some(u)`, `take_message` builds its message from constants (`answer_get_state` inherits it through `take_message`) (`url: u`, empty title, `loading: true`, back and forward false, `user_started: None`) and ignore whatever the CEF handlers wrote to the fields. `hold(u)` sets it; `release(u)` is `*self = NavState::new(u, true)`, which also resets `label` (the caller then marks it host-started). Used by CEF's start-up wait.
- `pub fn b64u(bytes: &[u8]) -> String` and `pub fn unb64u(text: &str) -> Option<Vec<u8>>`: the one strict codec, used by the routing and by `webauthn.rs`.
- **Post lines.** The token is 16 lower-case hex digits, random per call.
  - `passkey <token> <origin> <json>`: `<origin>` is the page's `location.origin`, and the JSON is the serde JSON of `PasskeyAsk` without `origin` (snake_case variants), parsed into a private struct with `#[serde(deny_unknown_fields)]`, so a line that carries `origin` is refused;
  - `passkey-end <token>`;
  - `passkey-signal <origin> <json>`, `<origin>` being the wrapper's `location.origin`: the serde JSON of `PasskeySignal`, snake_case variants, `deny_unknown_fields`.
- **Line rules.** `pub fn passkey_post(text: &str, origin: Option<&str>) -> Option<PasskeyPost>`, with `pub enum PasskeyPost { Ask { token: u64, ask: PasskeyAsk }, End(u64), Signal(PasskeySignal), Refuse { token: u64, error: &'static str } }`.
  - A token that parses on a line that breaks a rule, JSON that does not parse included, gives `Refuse`; a signal, or a line with no valid token, gives `None` instead.
  - `error` is `"SecurityError"` for an rp-rule failure and `"NotAllowedError"` otherwise.
  - The rules, for asks and signals alike:
    - `origin` is `Some`, and for an ask or a signal equals the line's `<origin>` (a signal that differs is dropped). This catches an honest wrapper's post that WebView2 credits to the next document; a page cannot forge a line at all, since it lacks the per-webview secret (Task 4);
    - `rp_allowed(host of origin, rp)`;
    - every b64u field decodes strictly: `challenge` 0..=3072 bytes, `user_id` 1..=64 bytes, each id 1..=1023 bytes;
    - `allow`, `exclude` and `ids` hold at most 64 entries each;
    - `name` is at most `LABEL_CAP` characters.
- **Routing, one copy for both hosts.**
  - `pub trait PasskeyHandle { fn passkey_token(&self) -> Option<u64>; }`.
  - `pub struct PostLimit`: the buckets in Decisions, `Default`, held as `AskTable`'s `pub(crate) post_limit` (one per host, like the table).
  - `pub fn route_passkey<H: PasskeyHandle>(table: &mut AskTable<H>, now: Instant, origin: Option<&str>, text: &str, make: impl FnOnce(u64, &str) -> H) -> Option<String>`. `make` receives the checked origin. Every script it returns is `passkey_answer_script` output: the token must match 16 lower-case hex digits, and the origin is the engine's or, for a refused line with none, the line's `<origin>` JSON-encoded inside it. Hosts pass `Instant::now()`; tests step `now`.
  - It returns a finished script the host must run in the posting document (`passkey_answer_script` with the error reply below and the line's origin), or `None`. In order:
    1. Buckets are charged by prefix before any parse: `passkey ` the ask bucket, `passkey-signal ` the signal bucket. A line over its bucket, or a `passkey` line over `POST_CAP`, is dropped (`None`) unparsed.
    2. `Ask` → `table.ask(make(token, &ask.origin), Ask::Passkey(ask))`. A forged second ask queues like any other.
    3. `End(token)` → `withdraw_where` for that handle.
    4. `Refuse` → answers `{"error":error}`.
    5. `Signal` → `table.queue(ViewToHost::PasskeySignal(signal))`.
- `pub fn passkey_answer_script(token: u64, reply: Option<&str>, origin: &str) -> String` gives:
  - `location.origin===<origin as a JSON string>&&`;
  - then `window.__mfPasskeyAnswer&&window.__mfPasskeyAnswer("<16 hex>",<reply or null>);`.

  `reply` is JSON written by the app (or `{"error":name}` from the routing), embedded as is. A credential reply always carries its origin, so it cannot reach another document.
- `pub const BLOCKER: [(&str, &str); 2]`, the two CDP calls in order:
  - `("WebAuthn.enable", r#"{"enableUI":false}"#)`;
  - `("WebAuthn.addVirtualAuthenticator", r#"{"options":{"protocol":"ctap2","transport":"internal","hasResidentKey":true,"hasUserVerification":true,"isUserVerified":true,"automaticPresenceSimulation":false}}"#)`.
- **Blocker state**, used by CEF and tested here:
  - `#[derive(Clone, Copy, Debug, PartialEq)] pub enum Blocker { Pending(Instant), Ready }`;
  - `pub const BLOCK_IDS: std::ops::Range<i32> = 1..1 + BLOCKER.len() as i32`: below every pull id, since the blocker is sent first and CEF documents message ids as incremental. `pub const PULL_ID_BASE: i32 = BLOCK_IDS.end` sits beside it, and `message_ids` (`jar_cookies.rs:448`) becomes `(PULL_ID_BASE + 2*seq, PULL_ID_BASE + 2*seq + 1)`, so the order holds by definition and needs no cross-crate test (Task 5 owns the edit);
  - `pub fn block_reply(state: Blocker, id: i32, ok: bool) -> Blocker`: `Ready` when the last id (`BLOCK_IDS.end - 1`) succeeds (one DevTools session answers in order); a failure leaves it `Pending`;
  - `pub fn block_fatal(state: Blocker, now: Instant) -> bool`: `Pending` for more than 5 s.
- `pub const NO_PASSKEY_SCRIPT_ENV: &str = "MANIFOLD_GATE_NO_PASSKEY_SCRIPT"` and `pub fn no_passkey_script() -> bool` (true only under `cfg(debug_assertions)` with the variable `1`; the gate's native-call launch sets it, and the blocker is unaffected).
- `pub const PASSKEY_SCRIPT: &str = include_str!("passkey_script.js")`: a function of `post` and `secret`, installed like `SELECT_SCRIPT` but called with a second argument. When `secret` is non-empty, every line it posts starts `<secret> `; the secret lives only in that closure, never in a function's source text or a reachable property. The script is `'use strict'` (no `fn.caller`), and builds each whole line before calling `post`, so no page code (a getter, `toJSON`, a thenable) runs beneath a function that can reach `secret`.

**Wrapper behaviour** (the one statement of it):
- **Install.**
  - It does nothing where `PublicKeyCredential` is undefined.
  - At install it captures `post`, `JSON.stringify` and `JSON.parse` (functions, not the namespace), `atob`, `btoa`, `crypto.getRandomValues`, `setTimeout`, `clearTimeout`, `Promise`, `Reflect.apply` and `location`.
  - It replaces, as writable, configurable data properties (as native operations are):
    - `CredentialsContainer.prototype.create` and `get`;
    - `PublicKeyCredential.isConditionalMediationAvailable`, `getClientCapabilities` and `isUserVerifyingPlatformAuthenticatorAvailable`;
    - the three `signal*`.

    A page that overwrites one only reaches the blocker. A static or signal the engine lacks is defined new; a credential member it lacks is skipped, so an older runtime never throws mid-install.
  - `window.__mfPasskeyAnswer` is non-writable and non-configurable.
  - The wrapper reads `options.publicKey`, `options.mediation` and `options.signal` exactly once each (`mediation` and `signal` live on the outer options, not on `publicKey`). When `options` is not an object, it returns `Reflect.apply(original, this, arguments)` untouched (so `get()` resolves `null` as natively). Every wrapper rejection is a rejected promise from the captured `Promise`, never a synchronous throw. The engine never gets an object the page can still be read through. When `publicKey` is absent, the wrapper calls the original with a fresh plain object built from one read each of `password`, `federated`, `identity`, `mediation` and `signal`, with `publicKey` left out, so a getter that answers `undefined` once cannot reach WebAuthn.
- **Rejections before any post,** in this order, with the engine's error names:
  0. `userVerification`, `residentKey`, `authenticatorAttachment`, `attestation` and `attestationFormats` are DOMStrings, not enums: an unrecognised value is treated as absent (so `uv` is `preferred`, the WebAuthn default, and the attachment test `=== 'cross-platform'`), never a TypeError.
  1. Shape: when the wrapper cannot read a required member as its IDL type (`challenge`; `rp` and `rp.name`; `user.id` (its 1-64 byte range is checked after step 2 by the wrapper itself), `user.name` and `user.displayName`; `pubKeyCredParams` as a sequence; each descriptor's `id` and `type`, in `allowCredentials` and `excludeCredentials`), strings being read through a template literal `${x}` as WebIDL's ToString converts them (string hint; a Symbol throws), `timeout` being `[EnforceRange]` (a finite number in 0..=2^32-1 after truncation), and `mediation` (a real enum) being one of silent, optional, conditional, required, immediate (`optional` and `required` are an ordinary modal call), it calls the original with the single-read copy, its `signal` replaced by an `AbortSignal.abort()` captured at install, and returns its promise. The engine throws its own `TypeError`, and a call that passes conversion rejects `AbortError` before touching any authenticator. A value counts as a BufferSource only when `ArrayBuffer.isView(x)`, or the captured `ArrayBuffer.prototype.byteLength` getter called on `x` does not throw (a brand check that also accepts another realm's buffer, unlike `instanceof`); a view whose buffer passes the `SharedArrayBuffer` getter is not; anything else takes this path. BufferSources are read through the copy helper below.
  2. An already-aborted signal → its reason. The `user.id` 1-64 byte range is a method check, not IDL conversion, so the wrapper checks it right after this step and rejects with a `TypeError` built from the constructor captured at install, never delegating it to the engine (a 65-byte id with an aborted signal rejects with the signal's reason).
  3. A subframe (`window.top !== window`) → `NotAllowedError` (v1). The same applies to every `signal*` there.
  4. An opaque origin (`self.origin === 'null'` captured once at install, before any page script, e.g. a CSP sandbox; `location.origin` keeps the URL's origin there, so it cannot see this) → `NotAllowedError`: its URL looks normal to the routing, but no answer could reach it. An IP-literal `location.hostname` → `SecurityError`.
  5. An rp that is not the hostname or a dot-suffix of it → `SecurityError`; an empty `rp.id` or `rpId` is such an rp. A public-suffix rp passes here; the routing refuses it with `SecurityError`.
  6. Mediation:
     - `silent` → `NotAllowedError`;
     - `conditional` on `create` → `NotAllowedError`;
     - `conditional` on `get` → after the one-call-in-flight check of step 7, held in the page and never posted (deliberately, though `isConditionalMediationAvailable` resolves `false`: u1). It ignores `timeout` (conditional requests are open-ended), and settles on abort (`AbortError`) or rejects `NotAllowedError` when a modal call starts (a chosen behaviour: L3 leaves it to the client, and the engine's own name was not checked);
     - `immediate` → `NotAllowedError`.
  7. One call in flight: a second modal call, a second conditional `get` while one is held, or a conditional `get` while a modal call is open → `OperationError`, leaving the existing call alone (a modal call while a conditional one is held ends the held one, step 6).
  8. A non-empty `pubKeyCredParams` without `{type:'public-key', alg:-7}` → `NotSupportedError`.
  9. `authenticatorSelection.authenticatorAttachment === 'cross-platform'` → `NotAllowedError`.
  10. Descriptors in `allowCredentials` and `excludeCredentials` whose `type` is not `'public-key'` are skipped; a non-empty `allowCredentials` left empty → `NotAllowedError` (a deliberate narrowing, parked with the limits).
  11. A line over `POST_CAP` → `TypeError`, checked on the unprefixed parts (string `.length`, a property read) before `secret` is joined; this is a coarse guard, and the routing's byte cap is authoritative.

  The routing owns every other count and length limit. The script's copies of `LABEL_CAP`, `POST_CAP` and the id bounds (the challenge bound is the routing's alone) are checked against the Rust consts by `the_script_keeps_its_invariants`.
- **The post.**
  - The rp defaults to the hostname when `rp.id` (or `rpId`) is `undefined`.
  - `uv` is `authenticatorSelection.userVerification` for `create` and `publicKey.userVerification` for `get` when that is `'required'` or `'discouraged'`, else `'preferred'`.
  - Every BufferSource is copied once, at call time, through one helper (`new Uint8Array(x.buffer ?? x, x.byteOffset ?? 0, x.byteLength)`), and the checks and the encoding use that copy.
  - `user.name` is made well-formed (`toWellFormed`), then truncated to `LABEL_CAP` code points (`Array.from`).
  - It posts `passkey <token> <location.origin> <json>`.
- **Ending.** An abort, or the clamped timeout elapsing, posts `passkey-end <token>`. The promise then rejects with `AbortError` (the signal's reason) or `NotAllowedError`. Every path settles the promise exactly once.
- **Answers.** `__mfPasskeyAnswer(token, reply)` ignores a token it does not hold. Otherwise it settles the call and, unless the abort or timeout path already did, posts `passkey-end <token>` (idempotent: after a host answer the table holds no handle), so a page that answers its own token clears its ask and the one-call bound holds:
  - `null` → `NotAllowedError`;
  - `{"error":name}` → a `DOMException` of that name;
  - `{"credential":c}` → resolves with a credential built from `c`.
- **Building credentials (w1).**
  - At install it patches these getters and methods:
    - `Credential.prototype`: `id`, `type`;
    - `PublicKeyCredential.prototype`: `rawId`, `response`, `authenticatorAttachment`, `getClientExtensionResults`, `toJSON`;
    - `AuthenticatorResponse.prototype`: `clientDataJSON`;
    - `AuthenticatorAttestationResponse.prototype`: `attestationObject`, `getTransports`, `getAuthenticatorData`, `getPublicKey`, `getPublicKeyAlgorithm`;
    - `AuthenticatorAssertionResponse.prototype`: `authenticatorData`, `signature`, `userHandle`.
  - Each patched member answers from a private `WeakMap` for a built object, and calls the original otherwise.
  - A built object is `new Proxy(Object.create(<prototype>), {})`, registered in the map. The credential's `response` is built once, so `cred.response === cred.response`, and `rawId` is decoded from `id`. `toJSON` returns `{id, rawId: id, type, authenticatorAttachment, clientExtensionResults, response}`, with `response` holding the b64u fields of its shape (`clientDataJSON`, `attestationObject`, `authenticatorData`, `publicKey`, `publicKeyAlgorithm`, `transports` for create; `clientDataJSON`, `authenticatorData`, `signature`, `userHandle` for get).
  - ArrayBuffer fields are decoded once and the same object is returned each time. `getPublicKey` and `getAuthenticatorData` return copies.
- **Statics.**
  - `isConditionalMediationAvailable` resolves `false`.
  - `isUserVerifyingPlatformAuthenticatorAvailable` resolves `true`.
  - `getClientCapabilities` resolves exactly `{passkeyPlatformAuthenticator, userVerifyingPlatformAuthenticator, "extension:credProps", signalAllAcceptedCredentials, signalCurrentUserDetails, signalUnknownCredential}`, all `true`. A missing key reads as unsupported.
  - The three signals are `signalUnknownCredential({rpId, credentialId})`, `signalAllAcceptedCredentials({rpId, userId, allAcceptedCredentialIds})` and `signalCurrentUserDetails({rpId, userId, name, displayName})`. Each one, in order:
    - rejects `TypeError` when any required member of its dictionary is missing or of the wrong type (all of them are required, `displayName` included), or when an id fails the routing's own b64u and length rules. The wrapper must do this itself, because its promise settles before the routing sees the line;
    - makes `name` well-formed and cuts it as `create` does;
    - checks the rp as `get` does (`SecurityError`). A public-suffix rp resolves and is dropped by the routing (parked);
    - posts one `passkey-signal` line with `location.origin`, mapping `credentialId` → `id`, `userId` → `user_id` and `allAcceptedCredentialIds` → `ids` (`displayName` is not sent);
    - resolves `undefined`.

    With more than 64 accepted ids, it posts nothing and resolves (parked).

- [ ] **Step 1: Write failing tests** in `passkey/tests.rs`:
  - `posting_origin_reads_secure_origins` (both URLs equal):
    - kept: userinfo dropped, `:443` dropped, `:8443` kept, upper case lowered, `http://localhost:5`, `http://a.localhost`;
    - `None`: `http://example.com`, `https://127.0.0.1`, `https://[::1]`, `https://0x7f.1/`, `https://a.com./`, `file:`, `""`, `" "`;
    - the host is the URL's own: `https://evil.com\@good.com/` and `https://good.com:443@evil.com/`.
  - `posting_origin_needs_the_same_origin` (a fragment or path change still matches).
  - `rp_must_be_the_host_or_a_registrable_parent`:
    - true: `a.example.com` from `login.a.example.com`, `a.localhost` from `x.a.localhost`, and `localhost` from `localhost` (rp equals host);
    - false: `my_app.example.com` from itself, `bank.example` from `evil.example`, `co.uk` from `a.co.uk`, `github.io` from `x.github.io`, `corp` from `a.corp`, `localhost` from `a.localhost`, `com.` from `x.com.`, `Example.com` from `a.example.com`.
  - `posts_read_ask_end_and_signal` (an ask's `make` receives the engine origin).
  - `posts_refuse_bad_fields`:
    - `Refuse { error: "NotAllowedError" }`: a `None` origin, a line `<origin>` that differs from the engine's, a JSON `origin` member, non-b64u text, `AAAAA`, a 65-byte `user_id`, 65 ids, a 1,025-character name;
    - `None`: a signal whose line `<origin>` differs from the engine's;
    - `Refuse { error: "SecurityError" }`: a public-suffix rp;
    - `None`: a short token.
  - `a_line_with_every_field_at_its_maximum_fits_the_cap`.
  - `routing_answers_refusals_with_their_error`.
  - `routing_queues_signals_and_withdraws_on_end`.
  - `floods_are_dropped_past_each_bucket_but_ends_still_withdraw`, refusals included.
  - `a_held_nav_state_reports_only_its_url_until_released` (in `nav_state` tests: a handler-style write of `url` and `loading=false` while held never shows, and `release` discards it).
  - `answer_scripts_are_bound_and_take_no_page_text`: a script answers only its own token on its own origin; and lines whose origin is `"};alert(1);//`, holds quotes and spaces, or is 131 KB, and tokens that are not 16 hex digits, give either `None` or a script that is exactly `passkey_answer_script` output.
  - `the_blocker_is_ready_only_after_the_last_reply` and `a_failed_or_late_blocker_is_fatal_after_five_seconds`.
  - `the_script_keeps_its_invariants`: textual checks on `PASSKEY_SCRIPT`, as `the_select_script_guards_each_opening_input` (`messages/tests.rs:911`) does: `__mfPasskeyAnswer` defined non-writable, `'use strict'` first, `secret` used only as the left operand of `+` with primitive strings (never in a method call, an array or an argument other than `post`; the check fails on `.join(`, `.concat(`, `.replace(`, `.padStart(` in the script), the variable holding a built line (which contains the secret) appearing only as the sole argument of `post` (no method call, template placeholder, spread or other argument position), one read of `publicKey`, the captured natives, and each limit literal equal to its Rust const.

  In `messages/tests.rs`: `passkey_asks_admit_their_answers`.
- [ ] **Step 2: Run** `cargo test -p manifold-view-protocol passkey`. Expected: FAIL (missing items).
- [ ] **Step 3: Implement** to the Interfaces and the wrapper behaviour.
- [ ] **Step 4: Run** `cargo test -p manifold-view-protocol`, `cargo unit` and `cargo check -p manifold-view-cef`. Expected: PASS, and CEF builds.
- [ ] **Step 5: Set** this plan's front matter to `status: active`, and PARKED "Passkeys on the jar" to `held for this plan`, naming the Task 1 stopgaps (`Answer::Passkey` acts as `Cancel`, a no-op `PasskeySignal` arm) with the trigger "Tasks 2, 4 and 5 land".
- [ ] **Step 6: Commit** `protocol 19: passkey asks, answers, signals and routing; the credentials wrapper script`.

### Task 2: The jar keeps passkeys: record, signals, ephemeral

**Files:**
- **Create:** `crates/manifold/src/tabs/jar_passkeys.rs` (+ `jar_passkeys/tests.rs`, registered in `tabs.rs`), holding `passkey_signal`. Task 3 adds the ask flow.
- **Modify:**
  - `jar.rs:50`: the field `#[serde(default, skip_serializing_if = "Vec::is_empty")] pub passkeys: Vec<Passkey>`, the `Passkey` struct and the methods below.
  - `jar/defs/lifecycle.rs:130`: `after_jar_ephemeral_changed` gains `remote: bool`. Its local caller passes `false`; `session_sync/remote.rs:118-121` and `:306-310` pass `true`.
  - `chrome_ui.rs`: `queue_toast_once` (Decisions), first called by the failed remote rewrite below, with a unit test that it skips a message already queued or on screen.
  - `jar/defs/label.rs`, `jar_confirm_text`'s Ephemeral and Clear arms:
    - the Ephemeral confirm detail becomes `"Its saved sign-ins and passkeys are deleted from disk now. Tabs keep the sign-ins until Manifold quits; after that this jar starts empty each time."`;
    - the Clear confirm gains `" Passkeys stay in this jar."`.
  - `event_loop/view_message.rs`: the `PasskeySignal` arm calls `passkey_signal`.
  - `session_sync/tests.rs`: `pub(crate) fn passkey_app(dir: &Path) -> (App, NodeId /* jar */, NodeId /* tab */, FakePeer)` and `pub(crate) fn bind_jar(app, tab, jar)` (the `HostJar` setup it uses, so `only_the_keyboard_ask_takes_focus` can bind both `rig()` tabs and show the split pane as `a_split_tabs_ask_shows_and_a_hidden_tabs_waits` does), shared by Tasks 2 and 3. `passkey_app`:
    - creates the jars dir and sets `jars_dir_override`;
    - adds a persistent jar node and calls `ensure_jar_loaded`;
    - inserts a tab with `live_tab` (`session_sync/tests.rs:374`), as `page_asks/tests.rs` does;
    - sets the node's `tab.tab.jar` (`ViewTab::jar: Option<HostJar>`, not the spawn-time `jar` edge) to `Some(HostJar { key: ProfileKey { jar, gen: 0 }, cookies: TabCookies::default(), tab })` and `app.focused = Some(tab)` (the `HostJar` setup of `jar/tests.rs:543`; the focus as `page_asks/tests.rs` `rig()` sets it).
- **Test:** `jar/tests.rs`, `jar/defs/tests.rs`, `session_sync/tests/remote.rs`, `tabs/jar_passkeys/tests.rs`.

**Interfaces:**
- **Consumes:** Task 1's `PasskeySignal`.
- **Produces:**
  - `Passkey` in `jar.rs`: `pub struct Passkey { pub id: String, pub rp: String, pub user_id: String, pub name: String, pub key: String, #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub hidden: bool }`.
    - `id`, `user_id` and `key` (the PKCS#8 bytes) are b64u.
    - It derives `Clone, PartialEq, Serialize, Deserialize`, and has a hand-written `Debug` that prints `key` as `"<n> bytes"`.
  - On `impl Jar`:
    - `pub(crate) fn apply_signal(&mut self, s: &PasskeySignal) -> bool` returns whether anything changed:
      - `Unknown` deletes that id for that rp;
      - `Accepted` hides every passkey of `(rp, user_id)` not in `ids`, and unhides those in it;
      - `Details` sets `name` for `(rp, user_id)`.
    - `pub(crate) fn merge_passkeys(&mut self, from: Vec<Passkey>)` adds those whose `id` is absent.
  - `after_jar_ephemeral_changed(id, on, remote)`:
    - **On, local:** the file goes as today, and the in-memory jar's `passkeys` are cleared.
    - **On, remote:** loads the jar as today (`:138`).
      - A locked jar: nothing is written or deleted.
      - With no passkeys, `Jar::delete_files` (`jar.rs:302`) runs as today.
      - Otherwise `Jar::save` first replaces the file atomically with `Jar { passkeys, ..Jar::default() }`, and only then `Jar::delete_asides` removes the asides and dead temps. `delete_asides` is split out of `delete_files`, which keeps removing the main file and then calls it. A failed save leaves the old file and deletes nothing, `eprintln!`s, and queues one `queue_toast_once` ("Couldn't remove this ephemeral jar's saved sign-ins").
    - **Off:**
      - `ensure_jar_loaded`, then `merge_passkeys` with the file's passkeys read by `Jar::load` (idempotent by id).
      - Then `save_jar`, as today.
  - `pub(crate) fn passkey_signal(&mut self, tab: NodeId, signal: PasskeySignal)` on `App`:
    - Its jar is `tab.tab.jar.as_ref().map(|j| j.key.jar)` (`ViewTab::jar`), the jar the host was spawned with.
    - A missing or ephemeral jar gives nothing.
    - If `apply_signal` changed something, it calls `save_jar`; the signal bucket bounds how often (Decisions).

- [ ] **Step 1: Write failing tests:**
  - `a_jar_with_passkeys_round_trips_and_hides_keys_on_disk`;
  - `debug_hides_the_key`;
  - `an_unknown_signal_deletes`;
  - `an_accepted_signal_hides_and_restores`;
  - `a_details_signal_renames`;
  - `a_signal_for_another_rp_changes_nothing`;
  - `clear_site_data_keeps_passkeys`;
  - `a_local_ephemeral_change_deletes_passkeys_with_the_file`;
  - `a_remote_ephemeral_change_keeps_only_passkeys_on_disk`, which also checks that an earlier aside is gone;
  - `a_failed_remote_rewrite_keeps_the_old_file`;
  - `local_ephemeral_on_then_off_brings_no_passkey_back`;
  - `a_remote_ephemeral_change_leaves_a_locked_file`;
  - `a_remote_ephemeral_change_without_passkeys_deletes_the_file` (new; the existing `a_remote_ephemeral_change_deletes_and_saves_the_jar_file`, `session_sync/tests/remote.rs:652`, stays green);
  - `ephemeral_off_merges_the_kept_passkeys`;
  - `a_signal_saves_its_jar_only_when_it_changes`;
  - `a_signal_for_an_ephemeral_jar_does_nothing`;
- [ ] **Step 2: Run** `cargo test -p manifold jar`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same, `cargo test -p manifold session_sync` and `cargo unit`. Expected: PASS.
- [ ] **Step 5: Commit** `jars: a jar keeps its passkeys; signals; a remote ephemeral flag keeps them`.

### Task 3: The app as authenticator: signing, the ask, Windows Hello

This task is one commit: the signer and the jar helpers below have no caller until the ask flow lands.

**Files:**
- **Create:**
  - `crates/manifold/src/webauthn.rs` (+ `webauthn/tests.rs`), registered in `main.rs`;
  - `crates/manifold/src/hello.rs`, registered in `main.rs`;
  - `crates/manifold/src/page_asks/passkey.rs`, registered in `page_asks.rs`.
- **Modify:**
  - workspace `Cargo.toml`: `ring = "0.17.14"`, and `windows-future` at the 0.3 version already in `Cargo.lock`.
  - `crates/manifold/Cargo.toml`: `ring` (`.workspace = true`); the `windows` features `Security_Credentials_UI` and `Win32_System_WinRT`; and `windows-future` under `[target.'cfg(windows)'.dependencies]`.
  - `jar.rs`: the jar helpers below.
  - `tabs/jar_passkeys.rs`: the flow below.
  - `process_manager/asks.rs`:
    - `PendingAsk` gains one field, `passkey: Option<PasskeyUi>`, `None` for other asks. `PasskeyUi { shown: f64, last_frame: f64, off_seen: bool, arrowed: Option<Choice>, labels: PasskeyLabels, entered: Option<(Choice, f64)>, verifying: Option<Verifying> }` (`entered` is set only once `off_seen`, for the pointer, or `arrowed` naming the focused button (set when it takes focus in an arrow-key frame, cleared when focus leaves), for focus, holds; the draw applies the gap rule from `last_frame` before anything else) is set on the first frame: `labels` is computed then and drawn unchanged after; `entered` is the choice under the pointer or holding focus, and since when. `enum Choice { Save { replaces: Option<String> /* the record id the Replace label names */ }, Pick(String /* passkey id */), Cancel }`, beside `PendingAsk`: never a position. All derive `Debug, Clone, PartialEq` as `PendingAsk` does;
    - `fn guard_press(ui: &mut PasskeyUi, choice: &Choice, now: f64) -> bool` returns `guard_open(..)` and, on refusal, sets `ui.shown = now` and clears `entered`. Every press, Esc and key event while the ask shows goes through it; `armed` reads the same `shown`;
    - `take_ask_at(index) -> Option<PendingAsk>` and `answer_host(id, answer) -> bool` are new; `answer_at` (`:67`) stays, as `take_ask_at` then `answer_host` for `AskOrigin::Host`, returning the origin, so its callers are unchanged.
  - `event_loop/view_message.rs:176-185`: `Ask::Passkey` goes to `passkey_arrived`.
  - `page_asks.rs`: one free `fn passkey_origin_current(tab_url: &str, origin: &str) -> bool` (`top_origin`, Task 1, of `tab_url` equals `origin`; free so the sweep can call it while it holds the tab mutably); `sweep_page_asks` (`:118`) cancels a passkey ask for which it is false, and `passkey_arrived` and `passkey_finish` call it too (one rule for both engines).
  - `page_asks.rs:57`: `Ask::Passkey` dispatches to the new draw before the `page_dialog_labels` fallthrough.
  - `debug/export.rs:118`.
  - `names/tests.rs:460`: `RULE_MARKS` gains `"ask_name("` (it runs `display_name`; `[&str; 8]` → `9`), and `ALLOWED` gains every new file that reads `Passkey.name` (`page_asks/passkey.rs` at least; `[&str; 23]` grows to match), so `Passkey.name` reads through it pass `every_stored_name_reaches_the_screen_through_a_name_rule`.
  - `event_loop/pacing.rs:9`: `UserEvent::Passkey(hello::PasskeyVerified)`, the struct defined in `hello.rs`. `event_loop.rs:250-299`: its arm.

**Interfaces:**
- **Consumes:**
  - Tasks 1 and 2;
  - `queue_toast_once` (Task 2, beside `queue_toast` at `chrome_ui.rs:12`);
  - `theme::dialog_frame` (`theme.rs:312`) and `heading_text` (`:573`);
  - `App::event_proxy`;
  - `page_input.native.owner_hwnd(self.headless)` (`native_host.rs:115`);
  - `is_ephemeral` and `save_jar`.
- **Jar helpers,** on `impl Jar`:
  - `pub(crate) fn passkeys_for<'a>(&'a self, rp: &'a str, allow: &'a [String]) -> impl Iterator<Item = &'a Passkey>`: the same rp; when `allow` is non-empty, those in `allow`, hidden or not (the site named them); otherwise those not hidden. In stored order.
  - `pub(crate) fn holds_any(&self, rp: &str, ids: &[String]) -> bool`, hidden ones included.
  - `pub(crate) fn replaced_by(&self, rp: &str, user_id: &str) -> Option<&Passkey>`: the record a save would replace.
  - `pub(crate) fn put_passkey(&mut self, p: Passkey)`: removes the entry with the same `rp` and `user_id`, then pushes `p`.
- **Signer,** in `webauthn.rs`:
  - `pub(crate) fn create(ask: &PasskeyAsk, uv: bool) -> Option<(Passkey, String)>` gives the new record and the reply JSON.
  - `pub(crate) fn get(ask: &PasskeyAsk, passkey: &Passkey, uv: bool) -> Option<String>` gives the reply JSON.
  - Both give `None` when the op does not fit or a field does not decode.
- **Encoding:**
  - **Keys and ids.** The key comes from `ring::signature::EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &SystemRandom)`. The credential id is 16 random bytes.
  - **Authenticator data.** SHA-256(rp) ‖ flags ‖ counter `0u32` big-endian, plus the attested data for a create.
    - Flags: UP 0x01; UV 0x04 iff `uv`; BE 0x08; AT 0x40 on create.
    - Attested data: AAGUID of 16 zero bytes ‖ id length (u16 BE) ‖ id ‖ COSE key.
    - COSE key: the canonical CBOR map `{1: 2, 3: -7, -1: 1, -2: x, -3: y}`, keys in that order.
  - **Attestation object.** The CBOR map `{"fmt": "none", "attStmt": {}, "authData": <bytes>}`, keys in that order.
  - **clientDataJSON.** Exactly `{"type":"webauthn.create"|"webauthn.get","challenge":<b64u>,"origin":<ask.origin>,"crossOrigin":false}`, with strings through `serde_json::to_string`.
  - **SPKI.** The 26-byte prefix `3059301306072a8648ce3d020106082a8648ce3d030107034200` ‖ the 65-byte uncompressed point.
  - **Signature.** `EcdsaKeyPair::sign` over authData ‖ SHA-256(clientDataJSON), DER-encoded.
  - **Reply JSON:** `{"credential":{...}}`, with every binary field b64u:
    - all replies: `id`, `type:"public-key"`, `authenticatorAttachment:"platform"`, and `clientExtensionResults` (`{"credProps":{"rk":true}}` when `cred_props`, else `{}`);
    - create `response`: `clientDataJSON`, `attestationObject`, `authenticatorData`, `publicKey`, `publicKeyAlgorithm:-7`, `transports:["internal"]`;
    - get `response`: `clientDataJSON`, `authenticatorData`, `signature`, `userHandle` (the record's `user_id`).
- **The flow,** on `App`. The jar is found as in Task 2's `passkey_signal`. A press names its ask by host id, together with its `Choice`.
  - `pub(crate) fn passkey_arrived(&mut self, tab: NodeId, id: u32, ask: PasskeyAsk)`.
    - It answers `Cancel` without drawing when the tab has no jar, or when `tab_in_front(tab)` is false (as Chromium refuses an unfocused frame): the focus-or-split half of `tab_shows_ask` (`page_asks.rs:14-19`), split out so `tab_shows_ask` calls it; or when `passkey_origin_current` is false (a post that crossed a navigation, which CEF's `frame.url()` equality may not catch).
    - It does the same when the op is `Create` in an ephemeral jar, and toasts `"Passkeys aren't saved in an ephemeral jar"` (t1), once per cause (Decisions).
    - Otherwise it reads the jar and URL from `self.nodes` and calls `tab.tab.receive_ask(id, Ask::Passkey(ask), &tab.url)` (on `ViewTab`; both `PendingAsk` literals set `passkey: None`). The queue cap and withdrawal work as for dialogs, and the sweep cancels it only on an origin change.
  - `pub(crate) fn passkey_chosen(&mut self, tab: NodeId, id: u32, choice: Choice)`. The draw calls it only for a press that `guard_press` allows. It does nothing unless `id` is the front ask's id. `Cancel` (and Esc) takes the ask whether or not it is `verifying`; `Save` and `Pick` are ignored while it is.
    - **Unless `uv` is `Discouraged`, or the choice is `Save` and `holds_any(rp, exclude)` (an excluded create ends `InvalidStateError` with no Hello, WebAuthn L3 §6.3.2 step 3):**
      - It sets `verifying = Some(Verifying { nonce, choice })`, where `nonce` comes from a process-wide `AtomicU64` in `hello.rs`.
      - It calls `hello::verify` with the message `"Confirm it's you to {rp}"`.
      - Completion sends `UserEvent::Passkey(PasskeyVerified { nonce, ok })` through a clone of `event_proxy`. With no proxy (tests), the completion is dropped and tests drive `passkey_verified` directly.
    - **Otherwise:** `passkey_finish(tab, id, choice, false)`.
  - `pub(crate) fn passkey_verified(&mut self, v: PasskeyVerified)`.
    - It finds the ask, in any tab, whose `verifying` nonce equals `v.nonce`, and does nothing when there is none. A withdrawal, a navigation, a host restart or Cancel all leave no match.
    - When `ok`: `passkey_finish(.., true)` with the stored `choice`.
    - Otherwise, for `Preferred`: `passkey_finish(.., false)` with the stored `choice` (a missing `hwnd`, as in the headless gate, lands here at once).
    - Otherwise, for `Required`: it takes the ask, answers `Cancel`, and toasts `"Windows Hello isn't set up or didn't confirm it's you, so {rp} got no passkey"`. (Superseded by l1, 2026-12-13: `hello::Hello` splits Refused, which cancels any ask without a toast, from Unavailable, which toasts "Windows Hello isn't available, so {rp} got no passkey" on `required`.)
  - `fn passkey_finish(&mut self, tab, id, choice: Choice, uv: bool)` first takes the ask, then:
    - **The jar is gone:** `Cancel`.
    - **Save, with `holds_any(rp, exclude)` true:** `Answer::Passkey(r#"{"error":"InvalidStateError"}"#)`, and nothing is written.
    - **Save, where `replaced_by(rp, user_id)` no longer matches `replaces`:** `Cancel`, and the toast `"The passkeys for {rp} changed; try again"`.
    - **Save, otherwise:**
      1. `let before = jar.passkeys.clone()`.
      2. `webauthn::create`, `put_passkey`, `save_jar`.
      3. On `None` from `create`, or a failed save (a locked jar, no jars dir, or a write error): restore `before`, answer `Cancel`, and toast `"A passkey for {rp} could not be saved"`.
      4. On success: `Answer::Passkey(reply)`.
    - **Pick(pid):** if `passkeys_for(rp, allow)` holds `pid` and `webauthn::get` gives a reply, answer `Answer::Passkey(reply)`; otherwise `Cancel`.
- **Labels.** `pub(crate) fn passkey_labels(ask: &PasskeyAsk, jar: &Jar) -> PasskeyLabels { title: String, detail: String, buttons: Vec<(Choice, String)> }`. Every page-chosen name goes through `ask_name` (Decisions).
  - The asker is the origin's host, with its port when not the default. Hosts are cut per Decisions, not by `clean_name`'s tail cut. When it differs from `rp`, every title names both, e.g. `"{asker} wants to save a passkey for {rp}"` and `"{asker} wants to sign in to {rp} with a passkey"`.
  - **Create:** title `"Save a passkey for {rp}?"`; detail `"Saved in this tab's jar as \"{name}\"."`; buttons `"Save"` and `"Cancel"`.
  - `passkey_labels` and `PasskeyLabels` live in `page_asks/passkey.rs`.
  - **Create that replaces** (`replaced_by` is `Some`, and `holds_any(rp, exclude)` is false; an excluded create shows the plain Create labels): the detail becomes `"This replaces the passkey \"{old name}\" in this tab's jar."`, and the buttons `"Replace"` and `"Cancel"`.
  - **Get:**
    - title `"Sign in to {rp} with a passkey"`;
    - one button per `passkeys_for(rp, allow)` entry, labelled `Use "{name}"` (else `Use passkey {first 8 characters of its id}`), with the name through `ask_name`; `Cancel` is drawn apart from the choices, in the dialog's secondary style;
    - with none, the detail is `"This jar has no passkey for {rp}."` and only `"Cancel"` shows.
  - Unless `uv` is `Discouraged`, each detail ends with `" Windows Hello will confirm it's you."`.
  - While `verifying`, the draw shows the fixed title `"Waiting for Windows Hello"` and only `"Cancel"`, without calling `passkey_labels`.
- **The guard.** `pub(crate) fn guard_open(shown: f64, entered: Option<f64>, now: f64) -> bool` (frame seconds, compared through `frame_time::since`): the rule in Decisions. Esc passes `Some(shown)`.
- **The draw.** `fn build_passkey_ask(&mut self, ui, tab, pane, keys: bool)` (`keys` is `i == 0` from `build_page_dialogs`, as for dialogs): an ask without the keyboard draws its buttons non-focusable (`Sense::CLICK`, not `Sense::click()`, which includes `FOCUSABLE`), sets no `arrowed` or focus-based `entered`, and its guard ignores Esc and keys; test `only_the_keyboard_ask_takes_focus` (two asks shown, arrows move focus in the first only).
  - It draws a modal centred on the tab's pane.
  - Shown and guarded per Decisions ("The input guard") through `guard_press`. Draw-level tests never sleep: they step `RawInput.time` between frames, at most 0.2 s apart except where a test is about the gap.
  - A press passes the ask id and the passkey's id, never an index.
  - Its buttons appear in the export's `controls` by label, so the gate can `click_control` them.
- **Export.** `EXPORTSTATE` `page_ask` is `{tab, kind: "passkey", op: "create"|"get", items: [choice labels: Save or Replace, or the Use labels; never Cancel], armed, rested}`: `armed` is whether 500 ms have passed since `shown`, and `rested` is the label of the button whose `entered` is 500 ms old, else `null`.
- **Windows Hello.** `hello.rs`: `pub(crate) fn verify(hwnd: Option<u64>, message: String, done: impl FnOnce(bool) + Send + 'static)`.
  - On Windows, a new thread calls, in order:
    1. `RoInitialize(RO_INIT_MULTITHREADED)`;
    2. `windows::core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>()`;
    3. `RequestVerificationForWindowAsync::<windows_future::IAsyncOperation<UserConsentVerificationResult>>(HWND(hwnd as *mut _), &HSTRING::from(message))`;
    4. `join()`.
  - It calls `done(true)` only for `Verified`. A missing `hwnd`, any other result, or any `Err` gives `done(false)`. A missing `hwnd` must never reach the call: x2 showed that `HWND(0)` does not fail but puts an unowned Hello dialog on screen.
  - x2 (runs `2026-12-12-x2-hello-probe`, `-2`): from an unpackaged Win32 window the call works. Availability is `Available`, a verify gives `Verified` (0) in 3-5 s, and Cancel gives `Canceled` (6). Each prompt runs in a `CredentialUIBroker` process, the image name the gate's broker poll watches, so no gate case may reach Hello.
  - Off Windows it calls `done(false)` at once.

- [ ] **Step 1: Write failing tests,** built on Task 2's `passkey_app`, reading answers from its `FakePeer`.

  In `webauthn/tests.rs`, read through a small CBOR reader in the test file:
  - `a_create_reply_carries_a_valid_attestation`:
    - the rpIdHash, flags `0x49` with `uv` false, and counter 0;
    - the credential id is the attested id, and COSE `x`/`y` match the SPKI point;
    - `fmt` is `none`, `attStmt` is empty, and no bytes trail.
  - `a_get_signature_verifies_with_ring`: `ring::signature::UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point)` verifies over authData ‖ SHA-256(clientDataJSON), and a tampered byte fails.
  - `client_data_is_exact`.
  - `uv_sets_its_bit`.
  - `cred_props_only_when_asked`.
  - `bad_fields_give_none`.

  In `tabs/jar_passkeys/tests.rs` and `page_asks/passkey/tests.rs` (`page_asks/passkey.rs` holds `#[cfg(test)] mod tests;`; `page_asks.rs` declares `#[cfg(test)] pub(crate) mod tests;` so both test files reach its `raise`, `answers` and `queued` (made `pub(crate)`) and a new `draw_at(app, frames: &[(f64, Vec<egui::Event>)])` (input per frame) beside the unchanged `draw`, which calls `ctx.enable_accesskit()` once and after each `run_ui` sets `app.debug.controls` from `identity::controls_in` as `identity.rs:455-471` does; tests read button rects from it, one frame late, to place the pointer; a test that presses, chooses or verifies draws one frame first, so `PasskeyUi` exists):
  - `a_jarless_ask_is_refused_unseen`;
  - `an_ephemeral_create_is_refused_with_a_toast`;
  - `save_signs_saves_and_answers`;
  - `save_replaces_the_same_user_and_says_so`;
  - `a_record_that_appears_under_the_ask_is_not_replaced`;
  - `a_failed_save_or_undecodable_field_restores_answers_cancel_and_toasts`;
  - `an_excluded_create_ends_invalid_state_and_writes_nothing`;
  - `pick_answers_with_that_passkey`;
  - `get_pick_must_be_visible_and_allowed`;
  - `a_choice_for_a_withdrawn_ask_does_not_answer_the_next_one`;
  - `discouraged_skips_hello_and_preferred_or_required_sets_verifying_and_a_verified_result_sets_uv`;
  - `a_failed_hello_on_preferred_answers_without_uv`;
  - `a_failed_hello_cancels_with_a_toast`;
  - `cancel_or_withdraw_during_hello_then_verified_leaves_the_jar_unchanged`;
  - `a_hello_result_with_a_stale_nonce_is_ignored`;
  - `focus_counts_only_after_a_tab_press` (no button is focused when the ask opens; Tab focuses Cancel; with frames 0.2 s apart: Tab then 0.6 s then Enter leaves the ask open; Tab, Down, then under 0.5 s then Enter leaves it open; Tab, Down, then 0.6 s then Enter approves, with no pointer at all);
  - `a_press_after_a_frame_gap_is_refused` (frames at 0, 0.05 and 0.7 s with a press at 0.7 s: refused; frames 0.12 s apart up to 1.2 s with a press then: passes);
  - `an_ask_redisplayed_after_a_gap_restarts_its_guard` (drawn with the pointer on Save, no draws for 10 s, redrawn with the pointer still there: presses at +0.1 and +0.4 s refused; after a leave, a return and 0.5 s of hover, a press passes; the same after a `Leave` pushed in front is answered);
  - `a_pointer_already_on_a_button_counts_only_after_leaving` (pointer at Save from the first frame, press at 0.7 s: refused; it leaves, returns, rests 0.5 s: passes);
  - `guard_open_needs_half_a_second_and_a_resting_pointer`: entering at 501 ms and pressing at 520 ms fails; entering at 600 ms and pressing at 1,150 ms passes; presses at 100, 300 and 520 ms at one spot are all refused, and a press 500 ms after the last passes;
  - `a_hundred_ephemeral_creates_queue_one_toast` (`queue_toast_once`; it also sets `app.toasts.save_toast` to the message directly and asserts nothing more queues);
  - `labels_name_a_sibling_asker_and_its_port` and `a_long_host_keeps_its_registrable_end`;
  - `hello_without_a_window_reports_false_once` (in `hello.rs`);
  - `an_excluded_create_shows_save_never_replace_and_skips_hello`;
  - `a_named_hidden_passkey_is_offered`;
  - `an_ask_from_an_unshown_tab_is_refused` and `an_ask_whose_tab_changed_origin_is_cancelled_unwritten`;
  - `labels_are_cleaned`, table-driven over `ask_name`: quotes, a name `Cancel`, control characters; and labels stay as first drawn after a signal mid-ask;
  - `get_with_none_says_so`;
  - `export_shows_a_passkey_ask_its_buttons_armed_and_rested`, and no `key` value anywhere in the export.
- [ ] **Step 2: Run** `cargo test -p manifold -- webauthn jar_passkeys page_asks hello`. Expected: FAIL.
- [ ] **Step 3: Implement.** Check that `cargo tree -p manifold -d -e normal` shows no new duplicate of `ring` or `base64` against `main`.
- [ ] **Step 4: Run** the same and `cargo unit`. Expected: PASS.
- [ ] **Step 5: Commit** `page asks: passkeys signed by the app (ES256, none attestation), Windows Hello unless discouraged`.

### Task 4: WebView2 host

**Files:**
- **Modify:**
  - `crates/manifold-view-webview2/Cargo.toml`: `Win32_Security_Cryptography` in its `windows` feature list (for `BCryptGenRandom`).
  - `jar_cdp.rs`: the new `block`, beside `cdp_call`.
  - `ask.rs`:
    - `register` (`:73`) returns `Result<Asks, webview2_com::Error>`, and `main.rs:334` exits through `or_exit`. It also installs `PASSKEY_SCRIPT` beside the select script (left out when Task 1's `no_passkey_script()` is true), over a post bound with no property lookup a page could hook, `((w, p, a) => m => a(p, w, [m]))(chrome.webview, chrome.webview.postMessage, Reflect.apply)` (today's `p.call(w, m)` reads `Function.prototype.call` at each post, so a page that replaces it would read the secret), with a per-webview secret: 16 bytes from the OS RNG (`BCryptGenRandom` with `BCRYPT_USE_SYSTEM_PREFERRED_RNG`, `windows` feature `Win32_Security_Cryptography`), hex-encoded; a failed call makes `register` return `Err` (never a zeroed buffer), and a unit test on the helper rejects an empty or all-zero result, and awaits that add as `Carry::arm` does (`jar_cdp.rs:141`). It also registers `ServerCertificateErrorDetected` (`ICoreWebView2_14`; a failed cast or add is an `Err`, like the other installs), and sets its action to `COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL` for every event (Global Constraints, "Certificate errors").
    - In the webview handler (`:108-115`), a line starting `<secret> passkey` has its secret stripped and goes to `route_passkey`; any other line starting `passkey` (a page posting directly, a CSP-sandboxed document included) is dropped. CEF's page has no post function, so its renderer needs no secret. Other lines go to `select_posted` unchanged. The routing call is:
      - with `origin = posting_origin(args.Source(), webview.Source())`;
      - with `make = |token, origin| Handle::Passkey { token, origin: origin.into() }`;
      - with `now = Instant::now()`.
    - `Handle::Passkey { token: u64, origin: String }` implements `PasskeyHandle`.
    - `answer` (`:241-258`) runs `passkey_answer_script(token, Some(json), &origin)` for `Answer::Passkey(json)`, and the no-reply script otherwise.
    - The script `route_passkey` returns is run in the top document.
    - `withdraw_all(asks)` becomes `withdraw_all(webview, asks)` and runs the origin-bound no-reply script for each passkey handle it takes (Decisions); its six callers (`ask.rs:100`, `main.rs:398`, `:407`, `:422`, `:431`, `:592`) pass the webview, the `NavigationStarting` closure a clone.
  - `main.rs`: after `ask::register` and before `Navigate` (`:373`), `jar_cdp::block(&webview)` (beside `cdp_call`, `jar_cdp.rs:183`) runs `BLOCKER` through it. Any failure is `exit_fatal(&mut control, "passkey blocker")`.

**Interfaces:**
- **Consumes:** Task 1.
- **Produces:** `pub fn block(webview: &ICoreWebView2) -> bool`, the shape of CEF's `block`.

- [ ] **Step 1: Implement.** The routing is tested in Task 1; this task is wiring.
- [ ] **Step 2: Run** `cargo build -j 8 -p manifold -p manifold-view-webview2 -p manifold-view-pdfium -p gate`, `cargo unit`, then `target/debug/gate.exe asks` with `VIEWS=webview2` (the select script shares the post). Expected: no warnings, `asks: ok`.
- [ ] **Step 3: Commit** `webview2: the passkey wrapper, origin-checked routing and an empty blocking authenticator`.

### Task 5: CEF host

- [ ] **Step 0: Probe** (throwaway, reverted): create a CEF browser with an empty URL, send the blocker calls, then one `DOMStorage.getDOMStorageItems` with the first pull id, and record whether the last blocker id replies OK, whether the pull still answers, how fast, that `browser.main_frame()` is `Some` at that point, and, after the first `load_url`, that `history.length` is 1 and `browser.can_go_back()` is false (the sessionStorage carry and Back rely on it). If not, stop and record it (a fallback such as an `about:blank` start needs its own plan decision): the blocker must be `Ready` before the first document commits, and no later hook (such as `on_load_start`) may stand in.

CEF's own tests need the CEF download, so its logic lives in Task 1's tested functions, and this task is wiring checked by the build and the gate.

**Files:**
- **Modify:**
  - `render_process_handler.rs:255-270`:
    - One eval installs both `SELECT_SCRIPT` and `PASSKEY_SCRIPT` over the one bound post. It leaves `PASSKEY_SCRIPT` out when Task 1's `no_passkey_script()` is true. After the eval, whether it succeeded or not, Rust calls `global.delete_value_bykey(POST_GLOBAL)` and logs an eval failure, since CEF has no secret and a surviving global would let a page post lines itself.
    - The native post handler drops a `passkey` line over `POST_CAP` before `set_string`. Otherwise it sends `[line, frame.url()]`: the renderer's own document URL, which page script cannot set.
    - `SELECT_RESULT` (`:48`) keeps its name; a comment says it now carries every page post.
  - `client.rs:121-126`:
    - A line starting `passkey` goes to `route_passkey` only when `frame.is_main() != 0`:
      - with `origin = posting_origin(stamped url, browser.main_frame().url())` (the tab's primary top document, not the sender frame, so a main-like frame of another tree, such as a prerender, does not vouch for itself; `passkey_origin_current` in `passkey_arrived` stays the backstop);
      - with `make = |token, origin| CefAsk::Passkey { frame: frame.clone(), token, origin: origin.into() }`;
      - with `now = Instant::now()`;
      - the returned script runs in that `frame` (`execute_java_script`).
    - Other lines go to `select_posted`, which reads the line from element 0 of the message's arguments.
  - `ask.rs`:
    - `CefAsk::Passkey { frame: Frame, token: u64, origin: String }` implements `PasskeyHandle`.
    - The answer arm runs the script, bound to `origin`, in that frame when the frame is valid.
    - `withdraw` runs the origin-bound no-reply script for a passkey handle (Decisions).
  - `nav_handler.rs`: `ViewRequestHandler::new` (`:297`, built at `client.rs:194`) takes `asks`, and `on_before_browse` (`:312`) withdraws every passkey handle for a main-frame navigation. A download or a 204 never commits, so `on_load_start` alone would leave the page unsettled.
  - `browser.rs`:
    - `create` (`:431-467`) creates the browser with an empty URL. The start-up wait now lasts until the blocker is `Ready`: while it waits, the shared nav state is held at the initial URL (`NavState::hold`, Task 1), so the display and load handlers need no change, and `handle` keeps the newest `Navigate`, including one from the seed-wait replay. ``handle(Navigate)` holds while the nav state's `holding` is `Some`, which only `tick`'s `release` clears on its first `Ready`, so a `Navigate` drained after the cell turned `Ready` but before that tick is still held. On that tick, before `load_url`, `release` resets the nav state to the URL being loaded.
    - Right after the observer is added (`:471-477`), `jar_cookies::block(&host)` (beside `message_ids` and `StorageObserver`) sends `BLOCKER` as DevTools messages with ids `BLOCK_IDS`. A `None` observer is fatal.
    - `tick` (`:660-704`) checks the blocker first, after its `let Some(browser)` early return and before `self.reports`:
      - while `Pending`, it returns `Tick { next: now + SEED_POLL_INTERVAL }` (the pump does not wake the loop by itself, the comment in `Browser::tick`);
      - on the first `Ready` with `browser.main_frame()` `Some` (a missing frame counts as not ready: poll again after `SEED_POLL_INTERVAL`, no `release` yet), it loads the held `Navigate` URL, else the initial URL, and marks it host-started as `handle(Navigate)` does;
      - on `block_fatal`, it calls `self.control.send(&ViewToHost::Crashed { reason: format!("{HOST_FATAL}passkey blocker") })` and closes the browser.
  - `jar_cookies.rs:448,454`: `message_ids` and `pull_of` build on `PULL_ID_BASE` (Task 1), with `jar_cookies/tests.rs:376-387` updated; the `jar-cef` gate step is their run check, since CEF's tests need the download.
  - `jar_cookies.rs:498-515`: `StorageObserver` gains the shared `Rc<Cell<Blocker>>`, and `on_dev_tools_method_result` applies `block_reply` and returns for ids in `BLOCK_IDS`, never calling `offer`; `pull_of` computes from `id - PULL_ID_BASE` (only pull ids reach it, behind that early return), and `message_ids` keeps wrapping arithmetic (a case in `message_ids_map_back_to_their_pull_and_area`, `jar_cookies/tests.rs:376`).

**Interfaces:**
- **Consumes:** Task 1.
- **Produces:** `pub fn block(host: &BrowserHost) -> bool`.

- [ ] **Step 1: Implement.**
- [ ] **Step 2: Run** `cargo build -j 8 -p manifold -p manifold-view-webview2 -p manifold-view-cef -p gate`, `target/debug/gate.exe sync-runtime-deps`, `cargo unit`, then `target/debug/gate.exe asks` with `VIEWS=cef`, and the `jar-cef` step with the env `all.rs:270-275` gives it (its pulls still carry storage after the blocker's ids). Expected: no warnings, both `ok`.
- [ ] **Step 3: Commit** `cef: the passkey wrapper, stamped-URL routing, and a blocker in place before the first page`.

### Task 6: Gate stage `passkeys`

**Files:**
- **Create:** `crates/gate/src/passkeys.rs` (steps), `crates/gate/src/passkeys/server.rs` (the page server and beacons) and `crates/gate/src/passkeys_page.html` (the JS case table), so no file nears the 1,200-line limit.
  - **The verifier.** The page carries the w1 relying-party verifier: a CBOR reader, an authData parser, WebCrypto ES256 verification, and DER to raw. The source is in the run folder `2026-12-12-w1-o1-spike-webview2-3/probe-src/w1_page.html`.
  - **The server.** The stage's `http::Server` handler serves:
    - `/`: the page;
    - `/frame?case=<name>`: a frame document that runs the named case once and does not poll;
    - `/next`: the next queued case, or empty;
    - `/m`: reports;
  - `/dl`: a download response;
  - `/sandboxed`: the page with a `Content-Security-Policy: sandbox allow-scripts` header.

    The case queue and the report log sit behind a `Mutex`.
  - **Page URLs.** They are built from `Server::port()` as `http://a.localhost:{port}/`, `http://x.a.localhost:{port}/` and the cross-site `http://frame.localhost:{port}/frame`, never from `base()`. An rp cannot be an IP.
  - **Driving the page.** Framed and sandboxed documents take their case from the URL query and report with `new Image().src`, so no fetch needs CORS. The top page polls `/next` every 100 ms and runs the case it gets, from a fixed table of named JS cases. It reports `GET /m?case=<name>&r=<json>`, `{ok: ...}` or `{err: <DOMException name>}`. Every case reports, including one that throws.
  - **Each step:**
    1. `MOUSEMOVE` to a point off the dialog (`OFF_DIALOG = (20.0, CHROME_HEIGHT + 20.0)` in `passkeys.rs`, a pane corner clear of the centred dialog; `asks.rs`'s `BLANK` is near the pane centre), so the next ask's first frame sees the pointer off every button; then push a case.
    2. Wait for the ask with `Instance::export_until(.., |s| s.page_ask()...)`, `rest(inst, 0.6)` (a helper in `passkeys.rs`: `SLEEP 0.2` then `WAITIDLE`, three times, so each frame moves the clock about 0.22 s, under `FRAME_GAP_MAX`; one `SLEEP` over 0.3 s would be a gap frame and restart the guard, and back-to-back `SLEEP`s add into one frame), and wait until it is `armed` (the `shown`/`cleared` pattern, `asks.rs:81-87`).
    3. `hover_control(<label>)`, `rest(inst, 0.6)`, wait until `rested` is that label, then `click_control(<label>)`; or send `ESCAPE` once `armed`.
    4. Wait for the report with `instance::poll` over the report log.
- **Modify:**
  - `main.rs`: `Stage::work("passkeys", ..)` beside `asks`.
  - `all.rs`:
    - `passkeys` (`VIEWS=webview2`) and `Step { stage: "passkeys", env: &[("VIEWS", "cef")], engine: Some("cef"), ..step("passkeys-cef", Mode::Full) }`, both `Mode::Full`, directly after `jar-cef`;
    - `a_mode_runs_the_steps_from_it_and_below` (`:435-437`) expects `["kill-check","kill-check-cef","jar","jar-cef","passkeys","passkeys-cef","shots-aa"]`, and `STEPS.len() - 5` becomes `- 7`.
  - No proxy change: the `jar` stage already loads `*.localhost` under the offline proxy (`jar/profiles.rs:404`).
  - `asks.rs`: `shown`, `cleared`, `kind_of` and `focus` become `pub(crate)`. The body of the private `Run::start` (`asks.rs:116`) becomes two free `pub(crate)` functions: `launch_seeded(exe, work, view, name, tabs: &[(String, Option<&str>) /* url, jar seed id */], extra_nodes: &[Value], envs: &[(&str, &str)]) -> io::Result<(Instance, PathBuf /* profile */)>` (seed once, launch) and `bring_up(&mut Instance, loaded: impl FnMut() -> bool) -> io::Result<()>` (`GRAPHDOWN`/`GRAPHOPEN` until `loaded`, Tab view, RESIZE). `Run::start` calls both with its `Site` hit check; this stage passes its own server's hits.
  - The stage restarts with `Instance::launch` on the returned profile plus `bring_up`, whose `loaded` compares against the hit count taken at restart (no reseed, so the Default jar keeps its id), and finds the Default jar's file as `profile.join("jars").join(format!("{id}.json"))`, with `id` from `probes::default_jar_id(exe, &profile.join("session.mnf"))` (`probes.rs:526`).
  - Repo-root `README.md`:
    - `passkeys` and `passkeys-cef` beside `jar-cef` (`:184`), noting that the swap runs only with `VIEWS=cef`;
    - the `light` sentence at `:182` that lists the `full`-only steps gains `passkeys`;
    - the stage described beside `gate asks`.
- **Positive control (Step 0, attended: ask the user first, since it puts the Windows dialog on screen):** once per Windows build, a throwaway build with the hosts' `block` a no-op runs one native `create`; record that a broker appears, its image name and how soon, in the run folder, and cite it from the stage. The poll always fails the stage; Step 0 is one-time evidence that the sensor fires, kept in the run folder, and is rerun after a Windows feature update. Run 2026-12-14 (`2026-12-14-m2-step0-broker`, 25H2 build 26200.10253, WebView2): `credentialuibroker.exe` appeared 1.275 s after the case was queued, and the call still read pending then `AbortError`; CEF (`2026-12-14-s2-step0-cef-broker-2`, `-focus`): the native `create` rejected `NotAllowedError` in about 20 ms with no broker, focused or not; both recorded in `gate/src/passkeys.rs`.
- **Throughout:** a persistent jar. The stage records the `credentialuibroker.exe` pids at its start, then polls `procs::snapshot()` every 300 ms. A new one created while a case that reaches a native call runs (steps 3 and 5) fails the stage, printing its pid and creation time; the poll runs only during those cases.

- [ ] **Step 1: Write the stage** for the engine in `VIEWS`. The wrapper is the same bytes on both engines, so steps 1 and 5, the wrapped-call frame rows and the direct-post forge of 3 (the `chrome.webview` one), and the wrapper-only cases of 4 (timeout, second call, conditional) run only with `VIEWS=webview2`. The native calls of 3 (top frame, frames, navigation, Back and Forward) and the broker poll run on both, since CEF's blocker is built separately. `extra_nodes` carries `default_jar_node()`, and every tab uses it:
  1. **Capabilities.**
     - `isConditionalMediationAvailable()` → `false`.
     - `isUserVerifyingPlatformAuthenticatorAvailable()` → `true`.
     - `getClientCapabilities()` is exactly Task 1's six keys.
     - Windows Hello runs only in unit tests: the gate is headless, so `owner_hwnd` is `None`, `verify` reports false at once, and a `preferred` ask answers with UV=0 after a brief "Waiting for Windows Hello".
  2. **Create and get.**
     - `create` (`preferred`, `credProps`) → a `page_ask` `{kind: "passkey", op: "create"}`.
       - `ENTER` → the ask is still shown.
       - `Save` → the verifier passes, and the result passes `instanceof PublicKeyCredential`.
     - The same `create` again → the ask says `Replace`.
     - `get` → one item → pick it → the signature verifies with the create's key.
     - `get` with `allowCredentials` naming another id → no items.
     - `get` → `Cancel` → `NotAllowedError`.
  3. **Lies.**
     - A `create` with `excludeCredentials` naming the passkey → a plain Save ask → `Save` → `InvalidStateError`.
     - From `x.a.localhost`, a `create` with rp `a.localhost` → an ask. With rp `localhost` → `SecurityError`, with no ask.
     - **Native calls** (a second launch, `launch_seeded` passing `envs` through to `Instance::launch_env` (`instance.rs:236`), with `NO_PASSKEY_SCRIPT_ENV` set to `1`, so the wrapper is not installed and the blocker stands alone): a top-frame `create` with `authenticatorAttachment: 'cross-platform'`, and a `get` with `hints: ['hybrid','security-key']`. Each native case passes its own `AbortController` signal and aborts it when the case ends, since one pending native call makes the next fail at once with `OperationError` (w1); a case expects pending after 3 s, then `AbortError`, and an early `OperationError` fails the case. The broker poll stays clean throughout. The same launch runs a native `get` with `mediation: 'conditional'` and a focused `autocomplete="username webauthn"` input, then `KEYPAGE ArrowDown` and `KEYPAGE Enter` (page keys, not the app's `ARROWDOWN`/`ENTER`), and one with `mediation: 'immediate'`: each stays pending or rejects, with the poll clean. Run a native `get` alone from a dynamic `about:blank` iframe, a `srcdoc` iframe and the cross-site `/frame` after navigating the top document to `frame.localhost` (a new renderer), and after Back and Forward. Renderer-crash recovery is parked. The wrapped `get` from each of those frames rejects `NotAllowedError` in under 500 ms, with no `page_ask`.
     - A top document served with `Content-Security-Policy: sandbox allow-scripts` (likely not a secure context, so `navigator.credentials` may be undefined; record which) → its `create` rejects or throws, with no `page_ask` and no broker. The wrapper's `'null'`-origin rule stays as defence in depth.
     - Navigate from `x.a.localhost` to `y.a.localhost` (same site) in the tick after a `get` → no ask names `y.a.localhost`.
     - WebView2 only (the direct-post forge needs `chrome.webview`):
       - a direct `passkey` post with a valid rp from the top document, and from a top document served with `Content-Security-Policy: sandbox allow-scripts` → no `page_ask` (no secret).
     - Both engines: the page's first script reads `typeof window.__manifoldPost` → `undefined`.
     - Both engines (CEF has no secret, so only the capture-and-delete of its post function stands between a page and a forged line):
       - a page that first replaces `Function.prototype.{call,apply}`, `Reflect.apply`, `Object.prototype` setters, `Object.prototype.toJSON`, `Error.prepareStackTrace`, `String.prototype.{slice,startsWith,indexOf,charCodeAt,split}`, `TextEncoder.prototype.encode`, `Array.prototype[Symbol.iterator]` and `Blob`, runs a `create`, then posts a line built from anything it captured → no `page_ask` and no jar change.
  4. **Ending.**
     - `SPACEKEY` sent after `rest(inst, 0.6)` from the ask opening, with no button focused → the ask stays open.
     - Abort a `get` while its ask shows → the ask clears and the page gets `AbortError`.
     - A `get` with `timeout: 10000` left open → the ask clears and the page gets `NotAllowedError`.
     - A queued case sets `location` to `x.a.localhost` while an ask shows → the ask clears, and its answer never reaches the new page.
     - Start a download (a `/dl` response with `Content-Disposition: attachment`) while an ask shows → the page's `get` rejects `NotAllowedError`, and the next `get` raises a fresh ask.
     - Set `location.hash`, then `get` → an ask.
     - A second `get` while one is open → `OperationError`.
     - A conditional `get` is still pending after 3 s, with no `page_ask`. Then a modal `get` → the conditional one rejects `NotAllowedError` and the modal ask shows.
     - A conditional `create` → `NotAllowedError`.
  5. **Malformed requests.**
     - A 65-byte `user.id` → `TypeError` (from the wrapper), and no new broker.
     - `residentKey: 'future'` and `userVerification: 'future'` → the ask shows as if absent.
     - An `excludeCredentials` entry of `type: 'x'` naming the existing id → the create still asks.
     - `pubKeyCredParams: [{type:'public-key', alg:-257}]` → `NotSupportedError`.
     - `allowCredentials: [{type: 'x', id}]` → `NotAllowedError`, and a `cross-platform` attachment → `NotAllowedError` (one case row).
     - A challenge that is a `Uint8Array` view at offset 8 → the verifier passes.
     - `signalUnknownCredential` with `AAAAA` → `TypeError`.
  6. **Signals.** No earlier step posts a signal, and step 7's restart starts a fresh bucket. Exactly four signals (the burst), each case run once, waiting on the next `get` between them.
     - `signalCurrentUserDetails` with a new name → the next `get` item shows it.
     - `signalAllAcceptedCredentials` without the id → the next `get` shows none; with the id → it is back.
     - `signalUnknownCredential` → the passkey is gone after a restart.
  7. **Restart and swap.**
     - Make a new passkey, then restart the app.
     - With `VIEWS=cef`, swap to WebView2 (`SWAPTO <id> <kind>`, `WAITTABS`, as `jar/profiles.rs` `swapls` does).
     - `get` signs with the same id.
- [ ] **Step 2: Run** `cargo unit` (the `all.rs` and `limits.rs` tests).
- [ ] **Step 3: Build and run the stage on both engines.**
  1. Build `-p manifold -p manifold-view-webview2 -p manifold-view-cef -p gate`, then run `sync-runtime-deps`.
  2. Run it once per engine through the wrapper, e.g. `powershell -NoProfile -File "$USERPROFILE/.claude/runs/run.ps1" -Kind gate -Name passkeys -Affinity CFF -Command 'set VIEWS=webview2&& target\debug\gate.exe passkeys'`, then with `VIEWS=cef`.

  Expected: `passkeys: ok` on both.
- [ ] **Step 4: Commit** `gate: passkeys stage (create, get, lies, frames, ending, malformed, signals, restart and swap; no OS dialog)`.

### Task 7: Docs and parked items

**Files:**
- `PARKED.md`;
- the spec's "Silent renew and passkeys";
- `docs/superpowers/specs/2026-11-15-page-asks-design.md`: add `Ask::Passkey` to the "can join later as new kinds" sentence (`:16`);
- this plan's front matter.

- [ ] **Step 1:** Delete PARKED "Passkeys on the jar". Add these entries, each with what, why (linking the decision id), trigger, evidence and status:
  - **Real authenticators in a jar tab:** Windows Hello passkeys, security keys, phone sign-in and `cross-platform` requests. Trigger: a user needs one.
  - **Passkey extensions:** PRF, largeBlob and the rest (o1). Trigger: a site that needs one.
  - **Passkey autofill and subframes** (u1, v1). Trigger: a site whose only passkey entry is autofill, or an embedded sign-in frame.
  - **Passkeys across devices:** BS=1 per q1 once a jar replicates. Trigger: jar sync.
  - **Passkey list and single delete:** `decided against` for now (s1).
  - **The jar file is a passkey's only copy.** Jar-card delete and the startup prune take it without naming passkeys, and an unreadable file is set aside. An older build that re-saves the jar drops `passkeys` (serde ignores the field; no new magic, by the no-migration-until-users rule). Trigger: a lost passkey, or the first user.
  - **Passkey keys at rest:** DPAPI with no entropy on Windows (any process of the same user can read them), plain text elsewhere, and not zeroed in memory. Fix candidate: PARKED "Hello-sealed jar keys" (f3). Trigger: a threat model that includes same-user malware, a TPM-backed key store, or a Linux host shipping.
  - **A page can re-ask after each Cancel:** the guard stops capture but not nagging. Trigger: a page seen doing it.
  - **A withdrawal racing a Save leaves an unused passkey:** it shows on the next `get`. Trigger: a user confused by one.
  - **Limits stricter than browsers** (Decisions): a public-suffix rp is refused by the routing after the wrapper's later checks, so `NotSupportedError` or `NotAllowedError` can come where a browser gives `SecurityError`; an `allowCredentials` of only unknown types refuses, 64 ids (more accepted ids are ignored), a 3072-byte challenge, no `_` in an rp, `immediate` always refuses, `silent` rejects `NotAllowedError` rather than resolving `null`, a signal with a public-suffix rp resolves. Trigger: a site past one.
  - **Touch input** (the guard, Decisions). Trigger: a touch user.
  - **A jarless or ephemeral tab refuses at once,** so a page can time it apart from a jar tab. Trigger: a tracker seen doing it.
  - **The blocker's untested environments:** the user's own DevTools WebAuthn panel (may replace the environment) and renderer-crash recovery, a `window.open` popup tab (its own setup, untested), and the certificate-error cancel (no gate case: the gate has no TLS listener). Trigger: any report of a Windows Security dialog, or a crash recovery path added to either host.
- [ ] **Step 2:** In the spec, add a "built" line with the commits and the gate run ids. Set this plan's front matter to `status: done`.
- [ ] **Step 3: Commit** `docs: jar passkeys built; park the cases left out`.
