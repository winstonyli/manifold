---
status: draft
---

# Page asks phase 3 (Part B): files, permissions and sign-in Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On WebView2 and CEF, a page's file chooser, permission request and HTTP sign-in reach the app as asks on the tab's card, permission answers can be kept on the tab's jar, and a CEF card shows when its page uses the camera or mic. No engine dialog, bubble or picker appears.

**Architecture:** Task 1 puts every ask kind on one policy row (`Ask::policy()`) and one UI field (`AskUi`), with passkeys moved onto them first. Protocol 21 then adds three asks, two answers and two host messages. Grants live on the jar, keyed by the tab's origin at the time of the ask, and the app applies them when an ask arrives (l1). Each host answers or refuses every new hook itself, so no engine UI shows.

**Tech Stack:** Rust workspace; egui; `rfd` 0.15 and `raw-window-handle` 0.6 (both already dependencies of `manifold`); `webview2-com` 0.39.1; `cef` 152.1.0; the `gate` crate.

**Spec:** `docs/superpowers/specs/2026-12-04-page-asks-files-permissions-signin-design.md`:
- "Phase 3 decisions": k1, l1, m1, n1, o1, p1, r1, s1;
- "Part B hooks": the spike, with runs `2026-12-17-p3-run6`, `-p3-cef-run10` and `-p3-cef-auth-full`;
- "Part B: asks".

Spike source, for reference only (never copy its logging or env switches): `%LOCALAPPDATA%\claude-runs\manifold\2026-12-17-p3-cef-auth-full\probe-src-final\`. It has `crates_manifold-view-webview2_src_p3.rs` (the working CDP chooser chain), `crates_manifold-view-cef_src_p3.rs` and `crates_gate_src_spike_p3.rs` (its 401 server and test page).

## Global Constraints

- **Wire.**
  - New variants go at the end of their enums, since postcard encodes by position.
  - `PROTOCOL_VERSION` goes 20 → 21, with a history line in `lib.rs`.
  - In `messages/tests.rs`, set `RECORDED_FOR_VERSION = 21` and `VIEW_TO_HOST_VARIANTS = 26`, record the new fingerprint, and hand-add one sample per new `Ask` and `Answer` variant.
- **Origins.** Every origin the app compares or keys a grant by is `UrlParts::parse(url).origin()` (`url_parts.rs:44`). Hosts send the engine's URL or origin string as given. `top_origin` (`passkey.rs:84`) stays the passkey rule only: it is `None` for IP hosts and for `http:` outside `localhost`.
- **Secrets.** A sign-in password is never logged, never printed by `Debug` (`Secret`'s `Debug` is `Secret(..)`), never in `EXPORTSTATE` and never kept after the answer. The app keeps no credential (spec t1).
- **Size limits** (`crates/gate/src/limits.rs`; run by `cargo unit`).
  - No production file may pass 1,200 lines.
  - An allowlisted file must equal its entry exactly: growing or shrinking it fails until the entry is set to the new size.
  - `card.rs` is allowlisted at 1,624 lines. Task 6 moves code out and sets the entry to the measured size after its last edit.
  - `App` stays at `APP_FIELDS_MAX` (60), so new state goes in existing groups.
  - Near the limit: `node_menu.rs` 1,053, `gate/src/passkeys.rs` 1,122 (do not grow it) and WebView2 `main.rs` 1,056. New host code goes in new modules, not `main.rs`.
- **Tests.**
  - No test reads or writes the real `%APPDATA%\manifold`; use `store::testutil::temp_dir`.
  - Directories are passed in: no function under test calls `std::env::temp_dir()`.
  - Run several filters as `cargo test -j 4 -p <crate> -- a b`; a filter before `--` takes only one name.
- **Engine UI.** Every new hook answers or refuses in the host. No path may fall through to an engine dialog: return 1 (CEF) or take a deferral (WebView2).
- **Commits.**
  - `cargo fmt --all` and `cargo lint -j 4 -- -D warnings` before each commit; never `--no-verify`.
  - `lint` leaves out CEF, so a task that edits `manifold-view-cef` also runs `cargo check -j 4 -p manifold-view-cef` through the wrapper.
  - Use the attribution trailer the session gives.
- **Runs.**
  - Anything over about a minute runs through `~/.claude/runs/run.ps1` (RUNS.md), with `-j 4`.
  - After rebuilding the CEF host, run `target/debug/gate.exe sync-runtime-deps`.
  - Python only as `python -P file < /dev/null`, from a file written first.
- **Copy** (exact strings).
  - Permission phrases, joined with "and" after "<host> wants to":

    | Kind | Phrase |
    |---|---|
    | `Camera` | "use your camera" |
    | `Microphone` | "use your microphone" |
    | `Geolocation` | "know your location" |
    | `Notifications` | "show notifications" |
    | `ClipboardRead` | "see what you copied" |

  - A frame's ask is titled "An embedded page at <host> wants to", by the same rule as `page_dialog_labels`.
  - Remember checkbox: "Remember for this jar", or "Remember until Manifold quits" on an ephemeral jar.
  - Sign-in:
    - title "Sign in to <host>";
    - detail `The site says: "<realm>"`, plus "Your password will be sent unencrypted." on `http:`;
    - buttons "Cancel" and "Sign in".
  - File:
    - title "<host> asks for a file", "… for files" when `multiple`, or "… for a folder" when `folder`;
    - rows "Choose from disk…" and "Choose folder…";
    - buttons "Upload" (multiple only) and "Cancel".
  - Toasts:
    - `Refusal::Picker`: "This kind of file picker isn't supported in this engine yet";
    - `Refusal::ScreenShare`: "Screen sharing isn't supported yet".
  - The confirm texts in Task 3.

## Review Focus

1. **An engine callback left uncompleted on some exit path:** answer, withdraw, navigation, a crash that takes the page, host shutdown and browser close. On CEF one held file callback makes every later chooser auto-cancel, and on WebView2 a held deferral can stall the page. Pinned by Task 10's `file-nav`, `permission-nav` and `signin-nav` gate rows and the close-with-ask-up steps, plus the no-wildcard `withdraw` matches (Task 9); the hosts' COM and CEF callback objects cannot be built in a unit test.
2. **A password leaking** through `Debug`, `eprintln!`, `EXPORTSTATE` or a panic message. Pinned in Task 2 (`secret_debug_redacts`) and Task 4 (`export_signin_has_no_password`).
3. **A grant under the wrong key or in the wrong jar.** CEF gives a frame's origin for a media ask and WebView2 the top page's. Pinned in Task 4 (`frame_ask_keys_grant_by_top_origin`, `grant_does_not_cross_jars`).
4. **An answer reaching a different site.** The ask arrived for one origin and the user pressed after the tab moved. Pinned in Task 1 (`bound_ask_cancelled_when_tab_moves`) and Task 4 (`answer_after_move_stores_no_grant`).
5. **Grants surviving where cookies do not:** Clear Site Data, Make Ephemeral, or a remote ephemeral toggle that rewrites the file. Pinned in Task 3.

---

### Task 1: One ask policy and one ask UI field; passkeys move onto them (k1)

A generalizing change only: no new ask kind and no wire change.

**Files:**
- Modify:
  - `crates/manifold-view-protocol/src/messages.rs`: `AskPolicy`, `Ask::policy`.
  - `crates/manifold/src/process_manager/asks.rs`: `PendingAsk`, `AskUi`, `Choice::approves`.
  - `crates/manifold/src/page_asks.rs`: `ask_arrived`, `pre_answer`, `same_origin`, the policy sweep and the draw dispatch.
  - `crates/manifold/src/page_asks/passkey.rs`: keeps only what is passkey-specific; fix its doc comments that cite `passkey_arrived` and `passkey_dialog`.
  - `crates/manifold/src/event_loop/view_message.rs`: one `Ask` arm.
  - `crates/manifold/src/tabs/jar_passkeys.rs`: its arrival checks become `pre_answer`'s passkey arm; the jar lookups move out.
  - `crates/manifold/src/jar/defs/lifecycle.rs`: receives `tab_jar_id` and `tab_jar`.
  - `crates/manifold/src/debug/export.rs`: `page_ask_state` reads `AskUi`.
- Create: `crates/manifold/src/page_asks/guard.rs`.
- Test: `messages/tests.rs`, `page_asks/tests.rs`, `page_asks/passkey/tests.rs` and `process_manager/asks/tests.rs` (renames).

**Interfaces:**
- Produces, in the protocol crate:

  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct AskPolicy {
      pub front_only: bool, // refused unseen when its tab is not in front at arrival
      pub transient: bool,  // cancelled unless alone at the front of a shown tab
      pub bound: bool,      // drawn by guarded_dialog, and cancelled when the tab's origin leaves the ask's page origin
  }
  impl Ask { pub fn policy(&self) -> AskPolicy }
  ```

  Rows: `Dialog` none; `Select` `transient`; `Passkey` `front_only` and `bound`.
- In `process_manager/asks.rs`:

  ```rust
  pub(crate) struct PendingAsk { pub(crate) origin: AskOrigin, pub(crate) ask: Ask, pub(crate) page: String, pub(crate) ui: AskUi }
  pub(crate) enum AskUi { Plain, Prompt(String), List(Option<u32>), Passkey(Option<PasskeyUi>) }
  impl AskUi { pub(crate) fn for_ask(ask: &Ask) -> AskUi }
  ```

  - `for_ask` gives `Prompt(default)` for a prompt dialog, `List(selected)` for a select, `Passkey(None)` for a passkey ask and `Plain` otherwise.
  - The old `text`, `row` and `passkey` fields are deleted.
  - `has_engine_dialog` keeps its rule: an `Ask::Dialog` whose origin is the engine. The close's own `Leave` question is a host dialog and must not count.
- In `page_asks/guard.rs`:
  - `Guard` is today's `PasskeyUi` without `labels` and `verifying`.
  - `GuardLabels { title, detail, buttons: Vec<(Choice, String)> }` is today's `PasskeyLabels`, renamed.
  - Functions:

    ```rust
    pub(crate) fn guard_open(shown: f64, entered: Option<f64>, now: f64) -> bool          // moved
    pub(crate) fn guard_press(g: &mut Guard, choice: &Choice, key: bool, now: f64) -> bool // moved
    pub(crate) fn guard_escape(g: &mut Guard, now: f64) -> bool                            // moved
    pub(crate) fn guarded_dialog(ui: &mut egui::Ui, area_id: &str, pane: egui::Rect, g: &mut Guard,
        labels: &GuardLabels, keys: bool, body: impl FnOnce(&mut egui::Ui)) -> Option<Choice>
    ```

  - `guarded_dialog` is today's `passkey_dialog`. It draws `body` between the detail and the buttons (passkeys pass `|_| {}`).
  - Buttons are drawn in `labels` order, with no `rotate_right`. Every `GuardLabels` lists its non-approving choice first, so `passkey_labels` is rebuilt Cancel-first (its tests and the exported `items` follow).
  - Everything that today tests `Choice::Cancel` or index 0 (the accent style, the `off_seen` set, the first Tab target) tests `!choice.approves()` instead. `approves()` is true for `Save` and `Pick`.
  - `guard_enter(g, now) -> bool`: Enter typed in a body field counts once `shown` has rested 500 ms, as `guard_escape` does. Text typed into a body field does not restart the guard.
  - `PasskeyUi { guard: Guard, labels: GuardLabels, verifying: Option<Verifying> }`.
- In `page_asks.rs`:

  ```rust
  impl App {
      pub(crate) fn ask_arrived(&mut self, tab: NodeId, id: u32, ask: Ask);           // the one arrival funnel
      pub(crate) fn pre_answer(&mut self, tab: NodeId, ask: &Ask) -> Option<Answer>; // per kind: ends the ask before it queues
  }
  pub(crate) fn same_origin(a: &str, b: &str) -> bool // UrlParts origins equal; with no origin on either side, the URLs equal
  ```

  `same_origin` replaces `passkey_origin_current`.
- In `jar/defs/lifecycle.rs`: `App::tab_jar_id(&self, tab) -> Option<NodeId>` and `App::tab_jar(&self, tab) -> Option<&Jar>`. These are `passkey_jar_id` and `passkey_jar_of`, moved and renamed, with every caller fixed.

- [ ] **Step 1: Write the failing tests**

```rust
// messages/tests.rs; build the samples from the file's existing helpers
#[test]
fn policy_rows_for_todays_kinds() // Dialog: all false; Select: transient only; Passkey: front_only && bound only.

// page_asks/tests.rs
#[test]
fn bound_ask_cancelled_when_tab_moves()  // a passkey ask raised on https://a.test/x, then the tab url set to https://b.test/,
    // then sweep_page_asks: the host gets Answer::Cancel. With https://a.test/y it stays queued.
#[test]
fn ask_arrived_refuses_front_only_on_hidden_tab() // passkey ask to a tab not in front: Cancel at once, queue empty.
#[test]
fn ask_arrived_queues_dialog_on_hidden_tab()      // an alert to a hidden tab: queued, nothing sent.
#[test]
fn same_origin_rules()  // http://127.0.0.1:8080/a ~ http://127.0.0.1:8080/b; https://a.test !~ http://a.test;
    // about:blank ~ about:blank; file:///a !~ file:///b
```

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test -j 4 -p manifold-view-protocol policy_rows; cargo test -j 4 -p manifold -- bound_ask ask_arrived same_origin`
Expected: compile errors (`policy`, `ask_arrived` and `same_origin` not found).

- [ ] **Step 3: Implement**

- `messages.rs`: the policy table goes beside `admits`.
- `view_message.rs`: one arm, `ViewToHost::Ask { id, ask } => self.ask_arrived(tab_id, id, ask)`.
- `ask_arrived` checks in order:
  1. If `policy.front_only` and the tab is not `tab_in_front`, answer the default.
  2. If `pre_answer` returns `Some`, send it.
  3. Otherwise call `receive_ask`.
- `pre_answer`'s `Passkey` arm holds today's `passkey_arrived` checks: no loaded jar, origin moved since the post, or a create on an ephemeral jar (with its toast). Every other kind returns `None` until Tasks 4 and 5.
- `sweep_page_asks` cancels in two cases: `transient` and not alone in front; or `bound` and `!same_origin(&a.page, url)`.
- `build_page_dialogs` routes by `AskUi` variant (`Passkey` to its draw, `List` to `build_page_list`, the rest to `confirm_dialog`); `bound` drives only the sweep and the guard. A new kind is drawn as `Plain` until its own task adds its variant.
- `page_ask_state` gains `guarded_ask_state(tab, &PendingAsk) -> Value`, from today's `passkey_ask_state`. Its keys `armed` and `rested` stay, so the gate's passkey stage reads it unchanged.

- [ ] **Step 4: Run the crate tests**

Run: `cargo test -j 4 -p manifold-view-protocol; cargo unit -j 4`
Expected: all pass, including every existing `page_asks`, passkey and close-probe test (renamed where a name moved).

- [ ] **Step 5: Commit**

`refactor: one policy per ask kind and an AskUi field; passkeys use the shared guard (k1)`

---

### Task 2: Protocol 21, and the app's capture state and refusal toasts

**Files:**
- Modify:
  - `crates/manifold-view-protocol/src/messages.rs`;
  - `crates/manifold-view-protocol/src/ask_table.rs` (caps);
  - `crates/manifold-view-protocol/src/lib.rs` (version 21 and its history line, re-exports);
  - `crates/manifold/src/node.rs`: `Capture`, `TabPayload::capture`;
  - `crates/manifold/src/event_loop/view_message.rs`: `Capture` and `Refused` arms;
  - every place that writes or resets `audio_playing` (`grep -rn "audio_playing" crates/manifold/src`): `capture` follows it, including every `TabPayload` and `CardView` literal (`bench.rs`, `card.rs`, `event_loop/view_ipc.rs` and the tests);
  - `crates/manifold/src/debug/export.rs`: `cards_state` gives a loaded tab `"capture": {"video", "audio"}`;
  - any exhaustive `Ask` match in the app (`AskUi::for_ask`, `ask_name`, export), which gets the new kinds as `Plain` or no-op until Tasks 4 and 5;
  - the hosts' exhaustive `Answer` matches in `manifold-view-webview2/src/ask.rs` and `manifold-view-cef/src/ask.rs`, where the new answers act as `Cancel` until Tasks 8 and 9.
- Test: `messages/tests.rs`, the `ask_table.rs` tests, and `crates/manifold/src/page_asks/tests.rs`.

**Interfaces:**
- Consumes: `AskPolicy` (Task 1).
- Produces, appended at the ends of their enums:

```rust
// Ask
File { accept: Vec<String>, multiple: bool, folder: bool },  // accept: lower-cased tokens (".png", "image/*")
Permission { origin: String, kinds: Vec<PermissionKind> },   // origin: the asker's, as the engine gives it
SignIn { origin: String, realm: String },
// Answer
Files(Vec<String>),
SignIn { user: String, password: Secret },
// ViewToHost
Capture { video: bool, audio: bool },
Refused(Refusal),

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PermissionKind { Camera, Microphone, Geolocation, Notifications, ClipboardRead }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal { Picker, ScreenShare }
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)] #[serde(transparent)]
pub struct Secret(pub String);   // manual Debug: `Secret(..)`
```

- `admits`:
  - `File`: `Files(v)` with a non-empty `v` and `multiple || v.len() == 1`, or `Cancel`;
  - `Permission`: `Ok` or `Cancel`;
  - `SignIn`: `SignIn{..}` or `Cancel`.
- `default_answer` is `Cancel` for all three.
- `policy`: `File` none (it waits while hidden, and the host withdraws it on navigation, m1); `Permission` and `SignIn` `bound`.
- `AskTable::ask` caps: `accept` to `ITEMS_CAP` tokens of `LABEL_CAP` characters each; `origin` and `realm` to `LABEL_CAP`.
- `lib.rs` re-exports `PermissionKind`, `Refusal` and `Secret`.
- In the app: `#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)] pub(crate) struct Capture { pub(crate) video: bool, pub(crate) audio: bool }` in `node.rs`, and the field `TabPayload::capture: Capture`. The `Capture` arm copies both flags. The `Refused` arm calls `queue_toast_once` with the Copy strings.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn new_asks_admit_their_answers() {
    let file = Ask::File { accept: vec![], multiple: false, folder: false };
    assert!(file.admits(&Answer::Files(vec!["a".into()])) && file.admits(&Answer::Cancel));
    assert!(!file.admits(&Answer::Files(vec!["a".into(), "b".into()])) && !file.admits(&Answer::Files(vec![])));
    let perm = Ask::Permission { origin: "https://a.test".into(), kinds: vec![PermissionKind::Camera] };
    assert!(perm.admits(&Answer::Ok) && perm.admits(&Answer::Cancel) && !perm.admits(&Answer::Files(vec!["a".into()])));
    let sign = Ask::SignIn { origin: "https://a.test".into(), realm: "r".into() };
    assert!(sign.admits(&Answer::SignIn { user: "u".into(), password: Secret("p".into()) }) && !sign.admits(&Answer::Ok));
    assert_eq!([file.default_answer(), perm.default_answer(), sign.default_answer()], [Answer::Cancel, Answer::Cancel, Answer::Cancel]);
    assert!(perm.policy().bound && sign.policy().bound && file.policy() == AskPolicy { front_only: false, transient: false, bound: false });
}
#[test]
fn secret_debug_redacts() {
    let a = Answer::SignIn { user: "u".into(), password: Secret("hunter2".into()) };
    assert!(!format!("{a:?}").contains("hunter2"));
}
// ask_table.rs
#[test]
fn caps_file_and_signin_text() // an accept of ITEMS_CAP + 5 tokens is cut to ITEMS_CAP; a realm of LABEL_CAP + 5 to LABEL_CAP.
// page_asks/tests.rs
#[test]
fn capture_and_refused_messages() // Capture{video:true, audio:false} sets tab.capture.video; Refused(Picker) and
    // Refused(ScreenShare) queue their toasts.
```

Then extend `all_dialogs` and the `admits` tables, append samples to the answers array and the extra ask frames, and add `Capture` and `Refused` to the `ViewToHost` index match and sample list (`messages/tests.rs` near lines 387 and 536).

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test -j 4 -p manifold-view-protocol`
Expected: compile errors on the new variants.

- [ ] **Step 3: Implement.** Add the variants, rows, caps and app arms. Bump the version, run the wire test, and copy the fingerprint it prints into `RECORDED_FINGERPRINT`.

- [ ] **Step 4: Run tests**

Run: `cargo test -j 4 -p manifold-view-protocol; cargo unit -j 4; cargo lint -j 4 -- -D warnings`, and `cargo check -j 4 -p manifold-view-cef` through the wrapper.
Expected: pass.

- [ ] **Step 5: Commit**

`protocol 21: file, permission and sign-in asks; Capture state and Refused toasts`

---

### Task 3: Grants on the jar (n1)

**Files:**
- Modify:
  - `crates/manifold/src/jar.rs`: `Grant`, the `grants` field and its helpers;
  - `crates/manifold/src/jar/defs/lifecycle.rs`: `clear_site_data`, `after_jar_ephemeral_changed`;
  - `crates/manifold/src/jar/defs/label.rs`: the confirm texts.
- Test: `crates/manifold/src/jar/tests.rs` and `crates/manifold/src/jar/defs/tests.rs`, where the existing confirm-text assertions (near lines 315, 759 and 768) are updated.

**Interfaces:**
- Consumes: `PermissionKind` (Task 2).
- Produces:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant { pub origin: String, pub kind: PermissionKind, pub allow: bool }
// Jar: #[serde(default, skip_serializing_if = "Vec::is_empty")] pub grants: Vec<Grant>,
impl Jar {
    pub fn grant_for(&self, origin: &str, kind: PermissionKind) -> Option<bool>;
    pub fn put_grant(&mut self, origin: &str, kind: PermissionKind, allow: bool);   // replaces any for that key
    pub fn forget_grant(&mut self, origin: &str, kind: PermissionKind);
}
```

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn put_grant_replaces_and_forget_removes()
#[test] fn clear_site_data_drops_grants()               // put a grant, clear_site_data: neither the jar nor the reloaded file has one
#[test] fn make_ephemeral_drops_grants_locally_and_remotely() // after_jar_ephemeral_changed(id, true, false) and
    // (.., true, true): no grants in memory, and the rewritten file (remote, with a passkey kept) holds none
```

The confirm texts become:
- Clear: "Sign-ins, cookies, site permissions and the data sites stored are removed. Open tabs restart on the empty jar when next out of sight; anything signed in before then is not kept. Passkeys stay in this jar."
- Ephemeral: "Its saved sign-ins, site permissions and passkeys are deleted from disk now. Tabs keep the sign-ins until Manifold quits; after that this jar starts empty each time."

- [ ] **Step 2:** Run `cargo test -j 4 -p manifold jar::`. Expected: fail.
- [ ] **Step 3: Implement.**
  - `clear_site_data` adds `jar.grants.clear()`.
  - Turning a jar ephemeral clears `grants` in memory for a local and a remote toggle; `drop_cookie_files` already writes only passkeys.
  - Turning it off saves the in-memory jar, grants included, as cookies are saved.
- [ ] **Step 4:** Run `cargo unit -j 4`. Expected: pass.
- [ ] **Step 5: Commit:** `jar: permission grants follow cookies (n1)`

---

### Task 4: App: permission and sign-in asks

**Files:**
- Create:
  - `crates/manifold/src/page_asks/permission.rs`: labels, the dialog, `granted`, `remember_grant` and the answer;
  - `crates/manifold/src/page_asks/signin.rs`: labels, the dialog and the answer;
  - their `tests.rs` beside them.
- Modify:
  - `crates/manifold/src/process_manager/asks.rs`: `AskUi::{Permission, SignIn}`; `Choice` gains `Allow`, `Block` and `SignIn`;
  - `crates/manifold/src/page_asks.rs`: routing, and `pre_answer` for `Permission`;
  - `crates/manifold/src/debug/export.rs`: kinds `"permission"` and `"signin"`.

**Interfaces:**
- Consumes:
  - from Task 1: `Guard`, `guarded_dialog`, `AskUi`, `pre_answer`, `same_origin`, `tab_jar_id` and `tab_jar`;
  - from Task 2: `Ask::Permission`, `Ask::SignIn`, `Answer::SignIn` and `Secret`;
  - from Task 3: the `Jar` grant helpers.
- Produces:

```rust
pub(crate) struct PermissionUi { pub(crate) guard: Guard, pub(crate) labels: GuardLabels, pub(crate) remember: Option<bool> } // None: no jar to keep it in
pub(crate) struct SignInUi { pub(crate) guard: Guard, pub(crate) labels: GuardLabels, pub(crate) user: String, pub(crate) password: Secret }
pub(crate) fn permission_labels(ask_origin: &str, page: &str, kinds: &[PermissionKind]) -> GuardLabels
pub(crate) fn signin_labels(origin: &str, realm: &str) -> GuardLabels
impl App {
    pub(crate) fn granted(&self, tab: NodeId, page: &str, kinds: &[PermissionKind]) -> Option<bool>;
    pub(crate) fn remember_grant(&mut self, tab: NodeId, page: &str, kinds: &[PermissionKind], allow: bool); // saves the jar
}
```

- **Grant rules (l1).**
  - The key is the origin of `page`: the tab URL recorded when the ask arrived (`PendingAsk::page`), never the ask's `origin`.
  - `remember_grant` does nothing when `!same_origin(page, current tab url)`.
  - `granted` gives `Some(false)` if any kind is blocked, `Some(true)` if every kind is allowed, and `None` otherwise. A `Permission` with empty `kinds` is cancelled by `pre_answer`.
  - A page with no origin, a jarless tab, or a jar that is not loaded has no grants and shows no checkbox.
  - The checkbox starts checked. On an ephemeral jar the grant stays in memory only (Task 3).
- **Buttons.**
  - Permission: `[(Block, "Block"), (Allow, "Allow")]`; Escape is `Cancel`.
  - Sign-in: `[(Cancel, "Cancel"), (SignIn, "Sign in")]`.
  - `approves()` is true for `Allow` and `SignIn`.
- **Sign-in Enter.** Enter in either field presses `SignIn` when `guard_enter` passes. Labels are cleaned with `ask_name` and `host_label`.
- **Field state.** When a sign-in ask ends by any path (answer, withdrawal, sweep), both fields' `TextEditState` is removed from egui memory, since its undoer keeps earlier copies of the text.
- **Answers.**
  - `Allow`: remember (if checked) with `allow = true`, then `Ok`.
  - `Block`: remember (if checked) with `allow = false`, then `Cancel`.
  - `Cancel`: `Cancel`, with nothing remembered.
  - `SignIn`: `Answer::SignIn { user, password }`; the UI's password is cleared.
- **Export.**
  - Permission: `{tab, kind: "permission", title, items (button labels), armed, rested, remember}`.
  - Sign-in: `{tab, kind: "signin", title, armed, rested}`, never the password.
  - Field and button rects go in `controls` by name: `"user"`, `"password"`, `"remember"` and the labels.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn grants_answer_without_queuing()             // jar: Camera allow for https://a.test. Permission{[Camera]} to a tab on
    // https://a.test/p sends Ok at once with an empty queue; Camera+Microphone (mic unknown) queues; a blocked kind cancels.
#[test] fn frame_ask_keys_grant_by_top_origin()        // ask origin https://frame.test, tab https://top.test: Allow with remember
    // puts Grant{origin:"https://top.test",..}; the title says "An embedded page at frame.test wants to".
#[test] fn grant_does_not_cross_jars()                 // a grant in jar A does not answer a tab in jar B
#[test] fn answer_after_move_stores_no_grant()         // ask on a.test, tab url set to b.test, Allow pressed before the sweep:
    // no grant for either origin
#[test] fn allow_needs_the_guard()                      // a click on Allow in the first 500 ms sends nothing
#[test] fn block_and_escape()                           // Block with remember stores deny and cancels; Escape cancels, stores nothing
#[test] fn remember_box_by_jar()                        // jarless tab: no box; ephemeral jar: "Remember until Manifold quits",
    // and Allow answers the next ask in the same session with nothing on disk
#[test] fn permission_labels_join_phrases()             // [Camera, Microphone] → "use your camera and use your microphone"
#[test] fn signin_sends_credentials_after_guard()       // type user and password through egui events; Sign in after the 500 ms rest:
    // FakePeer gets Answer::SignIn{user:"u", password:Secret("p")}; Enter in the password field: nothing before the rest, sends after
#[test] fn safe_button_comes_first()                    // Block and Cancel are first-focused; the pointer resting on Allow does not set off_seen
#[test] fn signin_http_warns_unencrypted()
#[test] fn export_signin_has_no_password()
```

Use `page_asks/tests.rs`'s `raise`, `answers`, `rig` and `draw_at` helpers and the passkey tests' rest pattern.

- [ ] **Step 2:** Run `cargo test -j 4 -p manifold -- page_asks::permission page_asks::signin`. Expected: fail.
- [ ] **Step 3: Implement** per the Interfaces above. The body closure draws:
  - Permission: the checkbox, when `remember` is `Some`.
  - Sign-in: two `TextEdit::singleline` fields, the password one with `.password(true)`, with user focused on the first frame.
- [ ] **Step 4:** Run `cargo unit -j 4`. Expected: pass.
- [ ] **Step 5: Commit:** `app: permission and sign-in asks with grants on the jar (l1)`

---

### Task 5: App: file asks

**Files:**
- Create: `crates/manifold/src/page_asks/file.rs` and `file/tests.rs`.
- Modify:
  - `crates/manifold/src/process_manager/asks.rs`: `AskUi::File`;
  - `crates/manifold/src/page_asks.rs`: routing;
  - `crates/manifold/src/debug/export.rs`: kind `"file"`;
  - `crates/manifold/src/process_manager/profiles.rs`: `sweep_ask_files_in(dir, max_age)`, called at startup beside `sweep_frame_files`.

**Interfaces:**
- Consumes: `AskUi` (Task 1); `Ask::File` and `Answer::Files` (Task 2).
- Produces:

```rust
pub(crate) fn accepts(accept: &[String], file_name: &str, mime: &str) -> bool
    // empty accept: true; ".ext": extension, case-insensitive; "type/*": mime prefix; else exact mime
pub(crate) enum FileSource { Path(std::path::PathBuf), Text { node: NodeId, name: String, ext: &'static str } }
pub(crate) struct FileRow { pub(crate) label: String, pub(crate) source: FileSource }
pub(crate) struct FileUi { pub(crate) rows: Vec<FileRow>, pub(crate) picked: Vec<bool>, pub(crate) row: Option<usize> }
pub(crate) fn text_file(dir: &std::path::Path, node: NodeId, name: &str, ext: &str, text: &str) -> std::io::Result<std::path::PathBuf>
    // writes <dir>/<node>/<cleaned name>.<ext>; names cleaned to [A-Za-z0-9 ._-], empty → "untitled"
impl App {
    pub(crate) fn file_candidates(&self, tab: NodeId, accept: &[String]) -> Vec<FileRow>;
    pub(crate) fn answer_file_ask(&mut self, tab: NodeId, rows: &[FileSource], dir: &std::path::Path);
        // writes Text rows to temp files and answers Files; a write error answers Cancel
}
```

- **Callers** pass `std::env::temp_dir().join("manifold-ask-files")`. The startup sweep removes entries older than a day, by age, like the frame-file sweep (a page may upload long after the pick).
- **Candidates.**
  - The cards on the tab's own level (its group's members, or the top level), in level order.
  - Every card with `Runtime::file_path()` (Image, Pdf, Download, file-backed Json), plus Notes (`ext` "md", MIME `text/markdown`) and inline Json (`ext` "json", MIME `application/json`).
  - A file card's MIME is `content::sniff` of its first `SNIFF_BYTES`; a file that cannot be read is skipped.
  - Frozen on the ask's first frame. A `folder` ask has no card rows.
- **Dialog.**
  - A centred modal in the tab's pane; not guarded.
  - Single: a click or Enter on a row answers. Multiple: a click toggles a row and "Upload" answers the picked rows.
  - "Choose from disk…" (or "Choose folder…" for `folder`) is hidden when headless. It opens `rfd::FileDialog` with `pick_file`, `pick_files` or `pick_folder`, parented on the app window. rfd's `set_parent` needs both `HasWindowHandle` and `HasDisplayHandle`, so a small type implements both from `raw-window-handle` 0.6: a `Win32WindowHandle` from `page_input.native.owner_hwnd`, and a `WindowsDisplayHandle`.
  - A cancelled picker leaves the ask up. Escape and "Cancel" answer `Cancel`.
- **Export:** `{tab, kind: "file", multiple, folder, items (row labels), picked}`; rows go in `controls` by label.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn accepts_rules() {
    assert!(accepts(&[], "a.bin", "application/octet-stream"));
    assert!(accepts(&[".png".into()], "A.PNG", "image/png"));
    assert!(accepts(&["image/*".into()], "a.webp", "image/webp"));
    assert!(!accepts(&["application/pdf".into()], "a.png", "image/png"));
    assert!(accepts(&["text/*".into()], "n.md", "text/markdown"));
}
#[test] fn candidates_are_the_tabs_level_filtered()   // a tab in a group with a png, a pdf and a note; accept image/*:
    // only the png; another group's png is not listed; a folder ask lists none
#[test] fn note_answer_writes_a_temp_file()            // answer with a Note row and dir = store::testutil::temp_dir:
    // Files([<dir>/<node>/<name>.md]) holding the note's text
#[test] fn single_click_answers_one_file()
#[test] fn multiple_toggles_then_upload()
#[test] fn escape_cancels_file_ask()
```

- [ ] **Step 2:** Run `cargo test -j 4 -p manifold -- page_asks::file`. Expected: fail.
- [ ] **Step 3: Implement** per the Interfaces above.
- [ ] **Step 4:** Run `cargo unit -j 4`. Expected: pass.
- [ ] **Step 5: Commit:** `app: file asks answered from the level's cards or the app's own picker`

---

### Task 6: Card: drop a file card on an asking tab, and the capture badge

**Files:**
- Create:
  - `crates/manifold/src/card/drop.rs`: `DropTarget`, `DropEffect`, `hint` and `drop_action`, moved unchanged from `card.rs` in a commit of their own;
  - `crates/manifold/src/card/capture.rs`: the badge's drawing.
- Modify:
  - `crates/manifold/src/card.rs`: `CardView::capture`, and the badge call beside the audio control;
  - `crates/gate/src/limits.rs`: the `card.rs` entry;
  - `crates/manifold/src/graph_ui/nav.rs`: `drop_target`, `apply_drop` (it has a `_ =>` arm, so `Give` needs its own) and `drop_message`.
- Test: `crates/manifold/src/card/tests.rs` and the file holding the `drop_target` tests.

**Interfaces:**
- Consumes: `Capture` (Task 2); `accepts`, `file_candidates`, `FileSource` and `answer_file_ask` (Task 5).
- Produces:
  - `DropEffect::Give`, whose `hint(target)` is `"Give to {target}"`.
  - `CardView::capture: Capture`. When `kind.loaded()` and either flag is set, it draws a camera glyph (video) or microphone glyph (audio), from the same icon font as `SPEAKER_X`. It is not clickable.
- `drop_target` returns `(Give, target)` when all of these hold (otherwise the existing rules apply):
  - the target is a loaded tab whose front ask is `Ask::File` with `folder == false`;
  - every card of the drag unit is among `file_candidates(target, accept)`;
  - the unit has one card, or `multiple` is set.
- `apply_drop(Give)` calls `answer_file_ask` with the unit's sources and records no undo step, since no card moves.

- [ ] **Step 1: Move** the drop code to `card/drop.rs`. Run `cargo unit -j 4` (expected: `limits` fails, naming `card.rs`'s new size), set the entry to that size, and run it again (expected: pass). Commit: `refactor: drop rules to card/drop.rs`.
- [ ] **Step 2: Failing tests**

```rust
#[test] fn file_card_onto_tab_with_file_ask_is_give()      // png card dragged onto a tab whose front ask is File{accept:["image/*"]}
#[test] fn two_cards_onto_single_file_ask_is_not_give()
#[test] fn give_answers_the_ask()                           // apply_drop(Give): FakePeer gets Files([png path]); the card stays
#[test] fn capture_badge_drawn_only_when_capturing()        // like the audio cases in card/tests.rs near line 537
```

- [ ] **Step 3:** Run `cargo test -j 4 -p manifold -- give_ capture_badge file_card_onto two_cards_onto`. Expected: fail.
- [ ] **Step 4: Implement.** Run `cargo unit -j 4`, set the `card.rs` entry to the size `limits` reports, and run it again. Expected: pass.
- [ ] **Step 5: Commit:** `card: a file card dropped on an asking tab answers its file ask; capture badge`

---

### Task 7: Jar card menu: Site Permissions (o1)

**Files:**
- Modify:
  - `crates/manifold/src/node_menu.rs`, and the file that holds `node_menu_view` (grep `fn node_menu_view`);
  - `crates/manifold/src/debug/verbs.rs`: `MENUPAGE` accepts `permissions`, and its help text says so.
- Test: `crates/manifold/src/node_menu/tests.rs`, and the `MENUPAGE` parse test in `crates/manifold/src/debug/tests.rs`.

**Interfaces:**
- Consumes: `Jar::grants` and `forget_grant` (Task 3).
- Produces:
  - `MenuPage::SitePermissions`.
  - `NodeMenuConfig.jar_page` becomes `pages: Vec<(MenuPage, Vec<NodeMenuItem>)>`, and the page draw looks up `config.page` in it. The Jar page moves onto this first.
  - `NodeMenuItem::Grants(Vec<GrantRow>)` with `GrantRow { origin: String, kind: PermissionKind, allow: bool }`. A row reads `"<host_label> · <phrase> · Allowed|Blocked"`; a page with no grants shows a weak "No saved permissions".
  - `NodeAction::ForgetGrant(String, PermissionKind)`, which forgets the grant and saves the jar.
  - `TYPE_JAR` items gain `Page("Site Permissions...", MenuPage::SitePermissions)`. Opening the page loads the jar (`ensure_jar_loaded`).

- [ ] **Step 1: Failing test** `jar_menu_lists_grants_and_forget_removes`: a jar with two grants shows two rows on the page; after `ForgetGrant`, one row is left and the saved file has one grant. Extend the `MENUPAGE` parse test with `permissions`.
- [ ] **Step 2:** Run `cargo test -j 4 -p manifold -- jar_menu_lists menupage`. Expected: fail.
- [ ] **Step 3: Implement.** Run `cargo unit -j 4`. Expected: pass, with `node_menu.rs` under 1,200 lines and the existing Jar page tests green.
- [ ] **Step 4: Commit:** `jar menu: Site Permissions lists and forgets grants (o1)`

---

### Task 8: WebView2 host

**Files:**
- Create:
  - `crates/manifold-view-webview2/src/cdp.rs`: the host's DevTools calls in one module. It holds `call_blocking` (moved from `jar_cdp.rs`'s `cdp_call`), `call` (async, replacing `input.rs`'s `call_cdp`) and `on_event`.
  - `crates/manifold-view-webview2/src/ask/file.rs`, `ask/permission.rs` and `ask/signin.rs`. `ask.rs` keeps the table, `Handle`, `register`, `answer` and `withdraw_all`. The split comes first, as its own commit.
- Modify: `ask.rs`, `input.rs`, `jar_cdp.rs` (now calls `cdp::call_blocking`), and `main.rs` (the `deny_engine_permission_saving` call goes).
- Test: the inline tests in `ask/file.rs`, `ask/permission.rs` and `ask/signin.rs`.

**Interfaces:**
- Consumes: the Task 2 wire.
- Produces:

```rust
// cdp.rs
pub fn call_blocking(webview: &ICoreWebView2, method: &str, params: &str) -> windows::core::Result<String>; // moved
pub fn call(webview: &ICoreWebView2, method: &str, params: &str, then: impl FnOnce(Option<String>) + 'static);
pub fn on_event(webview: &ICoreWebView2, name: &str, f: impl Fn(serde_json::Value) + 'static);
// ask.rs Handle gains:
File { node: i64 },                                                   // backendNodeId
Permission(ICoreWebView2PermissionRequestedEventArgs, ICoreWebView2Deferral),
SignIn(ICoreWebView2BasicAuthenticationRequestedEventArgs, ICoreWebView2Deferral),
// ask/permission.rs
pub(crate) fn permission_kind(raw: COREWEBVIEW2_PERMISSION_KIND) -> Option<PermissionKind>;
// ask/file.rs
pub(crate) fn parse_accept(attr: &str) -> Vec<String>;               // split on ',', trim, lower-case, drop empties
// ask/signin.rs
pub(crate) fn realm_of(challenge: &str) -> String;                   // `realm="…"`, else empty
```

- `input.rs`'s two `call_cdp` sites become `cdp::call(.., &value.to_string(), |_| {})`. `jar_cdp`'s `send_step` keeps its own handler: it chains steps and owns the pull's error handling.
- **File.**
  - `register` subscribes `Page.fileChooserOpened`, then makes `Page.enable` and `Page.setInterceptFileChooserDialog {"enabled":true}` with `call_blocking`. Either failing makes `register` return `Err`: a chooser not intercepted would open the native dialog.
  - On the event: `DOM.resolveNode {backendNodeId}`, then `Runtime.callFunctionOn` reading `accept`, `multiple` and `webkitdirectory` (the spike's `READ_NODE`), then raise `Ask::File`.
  - The ask table keeps a navigation generation, bumped by `withdraw_all`. The event handler captures it, and the last continuation drops the ask if it changed.
  - `Files(paths)` → `DOM.setFileInputFiles {files, backendNodeId}`. `Cancel` sends nothing.
- **Permission** (replaces `deny_engine_permission_saving`):
  1. `SetSavesInProfile(false)`.
  2. A kind `permission_kind` maps to `None` → `SetState(DENY)`, unasked.
  3. Otherwise take a deferral and raise `Permission { origin: Uri, kinds: [kind] }`.
  - `Ok` → `SetState(ALLOW)`; `Cancel` → `SetState(DENY)`; then `Complete()`.
  - Camera and mic arrive as two events, so they are two asks.
- **Sign-in.** `BasicAuthenticationRequested`, on the `ICoreWebView2_10` cast (a failed cast is an `Err` from `register`). It takes a deferral and raises `SignIn { origin: Uri, realm: realm_of(Challenge) }`.
  - `SignIn { user, password }` → `Response().SetUserName/SetPassword`, then `Complete()`.
  - `Cancel` → `SetCancel(true)`, then `Complete()`.
- **Screen share.** `ScreenCaptureStarting` on the `ICoreWebView2_27` cast → `SetCancel(true)` and `queue(Refused(ScreenShare))`. A failed cast logs once, and that runtime keeps the engine's own picker (parked in Task 10).
- **`withdraw_all`** completes every new handle with its default: a permission denied, a sign-in cancelled, a file left alone.

- [ ] **Step 1: Failing tests** (inline, pure functions only)
  - `permission_kind_maps_named_kinds`: camera, microphone, geolocation, notifications and clipboard read map; `MULTIPLE_AUTOMATIC_DOWNLOADS` and `MIDI_SYSTEM_EXCLUSIVE_MESSAGES` map to `None`.
  - `parse_accept_splits_and_lowercases`: `" .PNG, image/* ,"` gives `[".png", "image/*"]`.
  - `realm_of_challenge`: `Basic realm="gate"` gives `"gate"`; `""` gives `""`.
- [ ] **Step 2:** Run `cargo test -j 4 -p manifold-view-webview2`. Expected: fail.
- [ ] **Step 3: Implement.** First the split and the `cdp.rs` move (`refactor: webview2 ask module split; one CDP module`), then the hooks.
- [ ] **Step 4:** Run `cargo test -j 4 -p manifold-view-webview2; cargo lint -j 4 -- -D warnings; cargo build -j 4 -p manifold-view-webview2`. Expected: pass.
- [ ] **Step 5: Commit:** `webview2: file, permission and sign-in asks; screen share refused`

---

### Task 9: CEF host

**Files:**
- Create: `crates/manifold-view-cef/src/ask_handlers.rs`, holding `wrap_dialog_handler!` and `wrap_permission_handler!`.
- Modify:
  - `crates/manifold-view-cef/src/ask.rs`: `CefAsk` variants, `answer`, `withdraw`, `callback_args`;
  - `crates/manifold-view-cef/src/client.rs`: the `dialog_handler` and `permission_handler` getters, and the audit note (lines 6-10, and the comment near line 126 that cites `passkey_arrived`);
  - `crates/manifold-view-cef/src/nav_handler.rs`: `auth_credentials` on `ViewRequestHandler`, `on_media_access_change` on `ViewDisplayHandler`, and a main-frame `on_before_browse` that withdraws queued sign-ins;
  - `crates/manifold-view-cef/src/browser.rs`: `tick` drains the queue; `reports` sends `Capture` on change;
  - `crates/manifold-view-cef/src/app.rs`: `disable-chrome-login-prompt`, and `use-fake-device-for-media-stream` when `ENV_FAKE_MEDIA` is `1`;
  - `crates/manifold-view-protocol/src/host_env.rs`: `pub const ENV_FAKE_MEDIA: &str = "VIEW_FAKE_MEDIA";`.
- Test: the inline tests in `ask_handlers.rs`.

**Interfaces:**
- Consumes: the Task 2 wire.
- Produces:

```rust
// CefAsk gains:
File(FileDialogCallback),
Media { callback: MediaAccessCallback, mask: u32 },
Prompt(PermissionPromptCallback),
SignIn(AuthCallback),
pub(crate) fn media_kinds(mask: u32) -> (Vec<PermissionKind>, bool /* screen bits */);
pub(crate) fn prompt_kinds(mask: u32) -> Option<Vec<PermissionKind>>;   // None: a bit outside the named set
// sign-ins cross from CEF's IO thread on a std::sync::mpsc::channel<(AuthCallback, Ask)>
```

- **File.** `on_file_dialog` always returns 1.
  - `OPEN` and `OPEN_MULTIPLE` raise `File { accept: accept_filters lower-cased, multiple, folder: false }`.
  - `OPEN_FOLDER` and `SAVE` → `cancel()` and `queue(Refused(Picker))` (r1).
  - `Files` → `cont(list)`; `Cancel` → `cancel()`.
- **Media.** `on_request_media_access_permission` returns 1.
  - Screen bits (`DESKTOP_AUDIO` 0x4, `DESKTOP_VIDEO` 0x8) → `cancel()` and `Refused(ScreenShare)` (s1).
  - A mask with no named kind → `cancel()`, unasked.
  - Otherwise raise `Permission { origin: requesting_origin, kinds }`. `Ok` → `cont(mask)`; `Cancel` → `cancel()`.
- **Prompt.** `on_show_permission_prompt` returns 1.
  - Unnamed bits → `cont(DENY)`, unasked.
  - Otherwise raise the ask. `Ok` → `cont(ACCEPT)`; `Cancel` → `cont(DENY)`.
- **Sign-in.** `auth_credentials` runs on the IO thread.
  - `is_proxy != 0` → return 0, which cancels as today (parked in Task 10).
  - Otherwise `send((callback, Ask::SignIn{..}))` on the browser's channel. A send error means the receiver is gone: take the item back from the error, call `cancel()` and return 1. On success, wake the loop through the shared `WakeEvent` and return 1.
  - `ViewRequestHandler` holds the `Sender` and an `Arc<WakeEvent>`, the only fields the IO-thread handler touches. The receiver sits in an `Rc<RefCell<Option<Receiver<..>>>>` shared by the handler and the browser, and one `drain_signins` helper serves `on_before_browse` and `close`.
  - `tick` drains the receiver (`try_iter`) into `asks`. Main-frame navigation and browser close drain it and `cancel()` each item; close then sets the `Option` to `None`, dropping the receiver.
  - `SignIn{..}` → `cont(user, password)`; `Cancel` → `cancel()`.
- **Capture.** `on_media_access_change` stores `(video, audio)` in a shared cell. `reports` sends `Capture` when it changes, as `AudioPlayingChanged` is sent.
- **Withdrawals.** `withdraw` covers every variant with no wildcard arm, so a new variant without a default fails to compile: file `cancel()`, media `cancel()`, prompt `cont(DENY)`, sign-in `cancel()`. The WebView2 `withdraw_all` match follows the same rule.

- [ ] **Step 1: Failing tests** (inline)
  - `media_kinds_split_screen`: `0x3` gives `([Camera, Microphone], false)`; `0x8` gives `([], true)`.
  - `prompt_kinds_named_only`: geolocation, notifications and clipboard bits (values from `PermissionRequestTypes`) map; an unnamed bit gives `None`.
- [ ] **Step 2:** Run `cargo test -j 4 -p manifold-view-cef ask_handlers` through the wrapper (it needs the CEF download). Expected: fail.
- [ ] **Step 3: Implement.** The audit note names the three handlers and says that each new callback returns 1 on purpose.
- [ ] **Step 4:** Through the wrapper (`-Kind probe`), run `cargo build -j 4 -p manifold-view-cef && target/debug/gate.exe sync-runtime-deps && cargo test -j 4 -p manifold-view-cef`. Expected: pass.
- [ ] **Step 5: Commit:** `cef: file, permission and sign-in asks; login prompt off; capture state; folder and screen refused`

---

### Task 10: Gate rows, docs and the parked list

**Files:**
- Create:
  - `crates/gate/src/asks/kinds.rs`: the shared server and page, adapted from the spike's server. It uses `HeadHandler`, so it can read `Authorization`.
  - `crates/gate/src/asks/file.rs`, `asks/permission.rs` and `asks/signin.rs`.
- Modify:
  - `crates/gate/src/asks.rs`: register the instances, add `EXPECT` rows, and pass `(host_env::ENV_FAKE_MEDIA, "1")` in the CEF launch `envs` (never the literal name: `limits.rs` rejects `VIEW_` words outside `host_env.rs`);
  - the docs listed in Step 4.

**Interfaces:**
- Consumes:
  - the debug verbs `ADDFILE`, `CLICK`, `ENTER`, `ESCAPE`, `EGUITEXT` and `EXPORTSTATE` (`page_ask`, `controls`, `toast`, and each card's `capture`);
  - `shown`, `cleared`, `launch_seeded` and `bring_up` in `asks.rs`;
  - the passkey stage's guard-rest pattern (`passkeys.rs` `rest`).
- Produces `EXPECT` rows, in `[webview2, cef, servo, webkit]` order:
  - `folder-asks`: `[true, false, false, false]` (CEF refuses, r1);
  - `capture-badge`: `[false, true, false, false]` (p1);
  - `part-b`: `[true, true, false, false]` (the new instances run only where it is true).
- Instances:
  - `file`:
    - a png card made with `ADDFILE` beside the tab; the page's `<input type=file accept="image/*">` raises a file ask listing it; picking it beacons the name and size;
    - a folder input: on WebView2 a folder ask with no rows (Escape); on CEF the `Picker` toast, and the page sees `cancel`;
    - `file-nav`: open a chooser, navigate, open again, and it asks again (Review Focus 1).
  - `permission` (its tab and the capture tab are seeded on a persistent jar, with the jar node in `extra_nodes`, so remember applies):
    - `Notification.requestPermission()` raises an ask; after the guard rest, Allow with remember gives `granted`;
    - a reload and a second request give `granted` with no ask;
    - `getDisplayMedia` gives `NotAllowedError` and the toast (s1);
    - `permission-nav`: raise an ask, navigate, request again, and a fresh ask shows (Review Focus 1).
  - `capture` (CEF): `getUserMedia({video:true})` on the fake device, with the page retrying once on `AbortError` (the spike's first-call abort). Allow sets the card's `capture.video`; `track.stop()` clears it.
  - `signin`:
    - `/auth` answers 401 with `WWW-Authenticate: Basic realm="gate"`; the ask shows the host and realm;
    - the gate types `u` and `p` into the fields and presses Sign in after the rest; the page loads, and the server logged `Authorization` for `u:p`;
    - Cancel shows the 401 body;
    - `signin-nav`: a navigation while the ask is up clears it and the next 401 asks again (Review Focus 1);
    - closing the tab with a sign-in or file ask up: the host exits cleanly, as the `dialogs` instance checks for an alert.

- [ ] **Step 1: Write the instances.** Run the WebView2 stage through the wrapper:
  `powershell -NoProfile -File "$env:USERPROFILE\.claude\runs\run.ps1" -Kind gate -Name p3-asks-webview2 -Command 'cargo build -j 4 -p manifold -p manifold-view-webview2 -p gate && target\debug\gate.exe asks'`
  Expected: `asks: ok`, with every new step logged.
- [ ] **Step 2: Run CEF** as `-Name p3-asks-cef`, with `VIEWS=cef`, after `cargo build -j 4 -p manifold-view-cef` and `gate.exe sync-runtime-deps`. Expected: `asks: ok`. If the capture row fails in 1 of 3 runs, record the runs and park the row, with the trigger "fake-device `getUserMedia` stable on CEF".
- [ ] **Step 3: Run Servo and WebKit** where they build, or confirm their `part-b` rows skip. Expected: the existing rows still pass.
- [ ] **Step 4: Docs.**
  - The spec: `status`, End-state fit as built, and the Gate line.
  - `PARKED.md`:
    - "UI the engine owns has no path into the app": files, permissions and sign-in are done; fullscreen, colour pickers, tooltips and status text remain. Fix its stale `messages.rs:753` cite.
    - "Saved HTTP sign-ins": cite the `signin` gate row as evidence.
    - New entries, each with a trigger:
      - **Permission kinds the app does not name.** Downloads, MIDI, fonts, window management, sensors, storage access and the rest are denied unasked by both hosts. Trigger: a site the user needs asks for one.
      - **Proxy sign-in.** CEF `is_proxy` is cancelled; WebView2 proxy auth is untested. Trigger: a user behind an authenticating proxy.
      - **File System Access pickers.** `showOpenFilePicker`, `showSaveFilePicker` and `showDirectoryPicker` are untested on WebView2 and may open a native dialog; CEF `SAVE` is cancelled. Trigger: a site uses them.
      - **WebView2 asks camera and mic separately.** The engine sends two events. Trigger: a user finds the second ask annoying.
      - **WebView2 runtimes without `ICoreWebView2_27`** keep the engine's screen picker. Trigger: a runtime older than the gate's.
      - The CEF capture row, if Step 2 parked it.
  - `docs/devlog.md`: what shipped, the run ids, and the CEF login-prompt finding with its cause.
  - This plan: `status: done`.
  - Grep the docs for "no plan yet", "phase 3", `deny_engine_permission_saving`, "Clear Cookies" and "unverified", and fix or link the stale lines.
- [ ] **Step 5: Commit** with the run ids in the message: `gate asks: file, permission, capture and sign-in on WebView2 and CEF; docs`

---

## End-state fit

| Change | Lives in | Replaces | Deletes |
|---|---|---|---|
| ask policy (k1) | `messages.rs` `AskPolicy`, `Ask::policy` | per-kind arms in arrival, sweep and export | the passkey `Ask` arm in `view_message.rs`; `passkey_arrived` (its checks become `pre_answer`); `passkey_origin_current` (→ `same_origin`) |
| ask UI state | `process_manager/asks.rs` `AskUi` | `PendingAsk::{text, row, passkey}` | those three fields |
| shared guard | `page_asks/guard.rs` | `passkey_dialog` and the guard functions in `page_asks/passkey.rs` and `process_manager/asks.rs` | `PasskeyLabels` (→ `GuardLabels`) |
| tab → jar lookup | `jar/defs/lifecycle.rs` `tab_jar_id`, `tab_jar` | `passkey_jar_id`, `passkey_jar_of` | the old names |
| wire 21 | `messages.rs`, `ask_table.rs`, `lib.rs` | none | none |
| capture state and refusal toasts | `node.rs` `Capture`, `view_message.rs`, `card/capture.rs` | silent engine refusals; the WebView2 in-page screen picker | none |
| grants | `jar.rs` `Grant`, `page_asks/permission.rs`, `jar/defs/lifecycle.rs` | the engine's own permission store (WebView2 `SavesInProfile` stays off) | none |
| permission and sign-in UI | `page_asks/permission.rs`, `page_asks/signin.rs` | engine bubbles and the in-page sign-in box | none |
| file UI and temp files | `page_asks/file.rs`; sweep in `process_manager/profiles.rs` | the native "Open" dialog from either engine | none |
| drop to answer | `card/drop.rs` (moved), `graph_ui/nav.rs` | none | `card.rs`'s drop code (moved; allowlist entry lowered) |
| menu pages | `node_menu.rs` `pages`, `MenuPage::SitePermissions` | `NodeMenuConfig::jar_page` | `jar_page` |
| WebView2 hooks | `ask.rs` + `ask/{file,permission,signin}.rs`, `cdp.rs` | `deny_engine_permission_saving`; `input.rs` `call_cdp`; `jar_cdp.rs` `cdp_call` (moved) | those |
| CEF hooks | `ask_handlers.rs`, `ask.rs`, `nav_handler.rs`, `browser.rs`, `app.rs` | Chromium's login prompt; CEF's default dialog, deny and ignore | none |
| gate | `gate/src/asks/{kinds,file,permission,signin}.rs` | none | none |

## Decisions this plan makes

Each is open to change at review.

1. **`AskPolicy` has three flags, not k1's four.** `guarded` and `origin_bound` are one flag, `bound`, since no kind sets them apart. "Blocks the page" stays the close probe's existing `Dialog` match. `transient` is added so the sweep's select rule reads the policy too.
2. **Five named permission kinds; the hosts deny the rest unasked** (parked). Rejected: the engine default, which the 2026-12-04 probe saw hang on an invisible bubble; and an `Other` kind, which has nothing meaningful to show.
3. **`Refused(Refusal)` carries r1 and s1 to the app as a toast** (the spec now says toast). One `Picker` refusal covers CEF's folder and save choosers. Rejected: the app refusing folder asks for CEF tabs, which is engine knowledge in the app; and a notice drawn on the card, which needs per-card timed state for a rare event.
4. **The CEF auth callback crosses from the IO thread on an `mpsc` channel**; a send after close returns the item, which is cancelled. `AuthCallback` is `Send`. Rejected: `post_task` to the UI thread, which would need the browser's `Rc` table inside a `Send` task.
