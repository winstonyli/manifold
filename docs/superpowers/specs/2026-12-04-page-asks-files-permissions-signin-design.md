---
status: done
---

# Pages keep their sign-ins and ask for files, permissions and sign-in (v0.13 candidate q1)

## Intent

A tab on a jar should stay signed in the way it would in a browser: across sleep, restart and engine swap, and for sites that keep their session outside cookies. When a page asks for a file, a permission or a password, the app should answer on the canvas, and the answer should belong to the jar. Today every one of these asks fails or shows engine UI the app does not own (probe below), and the jar keeps only cookies, so a site that keeps its token in localStorage, sessionStorage or IndexedDB is signed out on every sleep, swap and restart.

Two parts, one owner: the jar. Part A gives each jar its own on-disk engine profile per engine and carries the current site's storage across an engine swap. Part B adds the ask kinds and keeps their answers on the jar. Part B extends the page-asks family (`2026-11-15-page-asks-design.md`, whose Non-goals named these kinds) and closes PARKED "UI the engine owns has no path into the app" once built.

## Decided (2026-12-04)

- **Files come from the canvas or disk (r1).** A file ask lists the current level's file cards filtered by `accept`, plus "Choose from disk…", which opens the system picker owned by the app window. Note and Json cards are written to a temp file before they are handed over.
- **Grants live on the jar (s1).** A permission answer is kept per jar, origin and kind, in the jar file beside its cookies, and shown and revoked on the jar card or Jar page. An ephemeral jar forgets them; switching a tab's jar switches its permissions. Every engine request is answered from the jar, or asked.
- **Site storage lives in an engine profile per jar, with a handoff on engine swap (x1).** Rejected: a profile only (storage lost on every engine swap), shared storage records (cannot carry IndexedDB or keys, and Servo and WebKit cannot read storage), cookies only (today; signs out localStorage, sessionStorage and IndexedDB sites).
- **From u2 and u3:**
    - An in-use badge on a card that is capturing camera, mic or screen.
    - A file card dropped onto the asking tab's card answers its file ask. This is a new `DropEffect` variant with its `hint` text (`card.rs:527-558`).
- **WebView2 uses a user-data folder per jar generation (d1).** The same shape as CEF, so one deletion step (remove the folder) serves both engines. Rejected: named profiles in one shared folder (lowest memory, one shared browser process, but a second profile shape, a `DeleteProfiles` message to a live host, and deletion waiting for one; its `ICoreWebView2Profile8::Delete` did work in the c3 spike, run `2026-12-04-c3-profile-delete-spike`: `Deleted` in 57 ms, folder gone in 1.0 s with the next generation live, the name then not re-creatable at once, 0x8007012F), and no generations with Clear Site Data clearing in place (novel; CEF has no all-origins storage clear, and live tabs keep data in memory).
- **Phase 1's deviations** from this spec (WebView2 profiles, the cookie rules, the sweep, graceful exit and Clear Site Data) are recorded in the phase-1 plan's Decisions: `docs/superpowers/plans/2026-12-04-page-asks-phase1.md`.
- **Phase 3 decisions (2026-12-17), from a read-only map of the code (workflow `wf_3320935c-380`):**
    - **k1 one policy per ask kind.** `Ask::policy() -> AskPolicy` (front-only; transient, the select rule; bound: drawn guarded and cancelled when the tab leaves the origin; the plan merged guarded and origin-bound, which no kind sets apart, and left "blocks the page" to the close probe's `Dialog` match) beside `admits`, and one `AskUi` enum on `PendingAsk` in place of its passkey-only field. Arrival, sweep, the 500 ms guard and the debug export read the policy. Passkeys move onto it first, before any new kind lands. Rejected: a trait per kind (four methods where one data row does), and three more copies of the passkey arms.
    - **l1 remember stays in the app.** Permission is answered with `Ok`/`Cancel`; `Ask::Permission { origin, kinds }` carries a set, since CEF asks for video and audio in one callback. The app answers from the jar's grants on arrival, so a revoke applies at the next request. A grant is keyed by the tab's top origin and one kind. Rejected: a host-side grant cache seeded like cookies (a second copy to keep in step), and grants kept by each engine in the jar's profile (lost on every engine swap and every Clear Site Data, and no single list to show).
    - **m1 wait, guard, sweep.** File, Permission and SignIn wait while their tab is hidden, as dialogs do. Permission and SignIn take the passkey guard (500 ms) and are cancelled when the tab's origin changes; File is withdrawn by the host on navigation. (Superseded 2026-12-18 by decision z1: File takes the guard as a two-step choice and is bound too; `docs/devlog.md`, "Every approving ask goes through the guard".)
    - **n1 grants follow cookies.** Clear Site Data and turning a jar ephemeral drop them; an ephemeral jar remembers for the session only, in memory. The confirm texts say so.
    - **o1 grants on the jar card menu.** A "Site permissions" submenu lists each grant (origin, kind, allowed or blocked); clicking a row forgets it.
    - **r1 CEF folder picks are cancelled (2026-12-17, after the hook spike).** On CEF a `webkitdirectory` (`OPEN_FOLDER`) or `SAVE` chooser is cancelled at once with a toast saying that picker is not supported there; WebView2 folder picks are File asks. Rejected: answering `cont([dir])` (Chromium's own "Upload … to this site?" window, an anti-goal), driving that window (fragile, still flashes), and handing the folder's files as a multiple pick (novel; untested, and the page loses `webkitRelativePath`). PARKED "CEF folder upload".
    - **s1 screen share is denied on both engines (2026-12-17, after the hook spike).** Neither engine offers a picker the app controls: WebView2's draws in the page and CEF's `cont` captures a default source with no choice. `getDisplayMedia` is refused, with a toast. Rejected: a Permission ask followed by the engine's default source (the user cannot choose what is shared). PARKED "Screen share".
    - **p1 the capture badge from engine signals only.** CEF video and audio from `on_media_access_change`; WebView2 screen dropped by s1. WebView2 camera and mic in-use are parked, since the engine reports neither. Rejected: a page script around `getUserMedia` (a page could hide its own capture).
- **One CEF host per jar (b1).** Chromium lets one process use a CEF root, so further CEF tabs of a jar open as more browsers in the first tab's host process, each still its own tab with its own frame stream and connection. A crash of that process takes down every CEF tab of the jar; this reverses devlog:355's "one process per tab" for CEF tabs of one jar. Rejected: the first tab owning the root with later tabs throwaway (signs them out of localStorage and IndexedDB sites), profiles on WebView2 only (CEF sleep and restart still sign out), spilling a second tab to WebView2 (novel; overrides the chosen engine).

## What the engines do today

### Asks (probe `2026-12-04-u1-signin-probe`)

Gate stage `signin-probe` (temporary; source in the run folder) clicked each control of a test page on the private gate desktop, in WebView2 and CEF, served from `http://127.0.0.1`.

| Ask | WebView2 | CEF |
|---|---|---|
| `<input type=file>` | native "Open" dialog (`#32770`, 1200×720 at 0,0), unowned by the app window | same, from the CEF host |
| camera + mic | engine permission bubble opens as an offscreen window (x −2256): never visible; page waits forever | denied at once (`NotAllowedError`) |
| clipboard read | same offscreen bubble; waits forever | waits forever (prompt ignored) |
| notifications | `denied` | waits forever (prompt ignored) |
| geolocation | timeout | timeout |
| screen share | engine picker drawn inside the page, modal; it blocked the next click | denied at once |
| popup (`window.open`) | not reached (the screen picker held the page) | returns `null`; the new tab gets no `opener` (it becomes a separate tab card) |
| HTTP Basic (401) | engine's own "Sign in to access this site" box drawn in the page; no app ask | nothing: the 401 page shows, no prompt, no retry |

Three rows rest on more than beacons:
- WebView2's popup row rests on source alone: `popup.rs` calls `SetHandled` with no `SetNewWindow`.
- WebView2's screen-share row rests on the run's screenshots.
- CEF's 401 row rests on the one request the server logged.

### Silent renew and passkeys (probe `2026-12-04-z2z3-signin-probe2`, runs 2b for CEF and 2c for WebView2)

Stage `signin-probe2` (temporary; source in the 2c run folder under `probe-src`). Earlier runs failed for setup reasons: the first because the offline proxy blocked `localhost`; 2b's WebView2 half because it waited 30 s for a slow start. 2c supersedes both. A tab visited `localhost` (setting cookies and localStorage), then `127.0.0.1` embedded a `localhost` iframe. WebAuthn ran on a `localhost` origin: capability checks only (a real platform create could put a Windows Hello dialog on the user's screen), then a CDP virtual authenticator create, export of the credential with its private key, import into a fresh authenticator, and a get.

| Check | WebView2 (InPrivate, today's mode) | CEF |
|---|---|---|
| cross-site iframe gets its own `SameSite=None; Secure` cookie | no: no cookie sent, `hasStorageAccess=false` | yes: sent in the request and in `document.cookie`, `hasStorageAccess=true` |
| iframe localStorage (the top-level visit set `k`) | `null` (partitioned, inferred) | `null` (partitioned, inferred) |
| platform authenticator (`isUserVerifyingPlatformAuthenticatorAvailable`) | `true` (Windows Hello; `getClientCapabilities` lists passkey platform authenticator, hybrid transport, PRF) | never resolves (3 s timeout) |
| CDP virtual authenticator: create, export, import, get | ok, same credential id and user handle | ok, same credential id and user handle |

What follows:
- Memory-only libraries (Auth0 SPA JS, keycloak-js, Google Identity Services) renew from the identity provider's cookie in a hidden iframe. That works on CEF today and fails on WebView2 today. InPrivate blocks third-party cookies by default in Chromium, so the WebView2 result is likely InPrivate's, not the engine's (inference). Part A drops InPrivate for persistent jars, and its gate stage checks the renew on both engines. Ephemeral and throwaway WebView2 tabs stay InPrivate and keep today's result.
- WebView2 passkeys are Windows Hello credentials, kept by the OS outside any engine profile, so they work in every profile. CEF has no working platform authenticator in our host. A jar-backed virtual authenticator could store passkeys on the jar for both engines: the export and import work. That is parked (below), not built.
- *Decided 2026-12-11 (d1): one credential store per jar, passkeys first.* The jar's protected file holds its passkeys (later its passwords and HTTP sign-ins). Each tab runs CDP `WebAuthn.enable` plus one virtual platform authenticator loaded with the jar's passkeys, and saves back on `credentialAdded`/`credentialUpdated`. A document-start wrapper around `navigator.credentials.create`/`get` asks the user first, then calls the original, so the page gets a real `PublicKeyCredential`. Rejected: an external manager only (no passkeys, no answer to the OS dialog), the engines' own password managers (two stores, lost on a swap) and registering as a Windows passkey provider (the OS dialog stays; CEF cannot reach it). Chromium source (checked 2026-12-11, run `wf_94253461-f07`): with the virtual environment on, a frame tree's requests never reach `webauthn.dll`, and CDP has no event before a request is answered, hence the wrapper.
- *e1 spike passed on both engines (runs `2026-12-11-e1-passkey-vauth` WebView2 and `-cef`; probe source in the first run's `probe-src`, reverted):* with a ctap2 internal resident-key UV authenticator, `create`, a modal `get` and a conditional `get` (an `autocomplete="username webauthn"` input focused, `enableUI` false) all resolved with the same credential through the main-world wrapper, `instanceof PublicKeyCredential` true. Each host logged one `credentialAdded` and two `credentialAsserted` events. No `CredentialUIBroker.exe` (the Windows Security dialog) appeared at any point. With `setAutomaticPresenceSimulation(false)` a `get` stays pending, and turning it back on does not resume it (still pending 6 s later), so presence cannot be the approval gate; the wrapper is.
- *Decided 2026-12-12 (survey run `2026-12-11-passkey-decides-survey`, each finding checked by a second agent), refining d1:*
  - **o1 manifold signs.** The app holds each passkey's ES256 key and builds the whole response itself: authenticator data (rpIdHash, flags, a counter of 0, the COSE key), attestation `none`, and clientDataJSON from the engine's top-frame origin, never the page's word. The wrapper hands the page a hand-built `PublicKeyCredential`. The engine's virtual authenticator stays only as a blocker, empty with presence off, so a call that slips past the wrapper never reaches Windows Hello. This replaces d1's loading of keys into the engine and saving back on its events. Lost: engine-handled extensions (PRF, credProps).
  - **f1 UV (2026-12-13, replaces p1).** Windows Hello (`UserConsentVerifier`, tied to manifold's window) runs unless a site asks for `userVerification: 'discouraged'`, and UV=1 is set only if it succeeds. A cancelled Hello (or one out of tries) cancels the call, as Windows' own passkey flow does (l1, 2026-12-13). Hello that cannot ask (not set up, no device, policy, busy) cancels a `required` call and answers a `preferred` one with UV=0. Why: the x4 result below (SimpleWebAuthn rejects UV=0 by default) and the WebAuthn client rule that a UV-capable authenticator verifies on `preferred`, which Chromium on Windows, Safari and Bitwarden follow. Sealing the keys behind Hello instead is parked (PARKED "Hello-sealed jar keys").
  - **q1 backup flags.** BE=1 on every passkey (it can never change once made). BS=1 only while the jar replicates.
  - **s1 deletion.** A remote ephemeral flag keeps the passkey file and merges it by id when ephemeral goes off; a local one still deletes after its confirm. The wrapper handles the three `signal*` calls: unknown credential deletes, an accepted-credentials list hides with restore, and current user details renames. A passkey list with single delete stays parked.
  - **t1 ephemeral.** A create in an ephemeral jar is refused with a notice.
  - **u1 autofill.** Conditional mediation is reported unavailable, and a conditional call stays pending until abort or navigation.
  - **v1 frames.** Top frame only.
- *w1 spike passed on both engines (runs `2026-12-12-w1-o1-spike-webview2-3` and `-cef-3`; probe source in the first run's `probe-src`, reverted).* Three checks:
  - **The blocker holds.** The tab's authenticator was swapped for an empty one with presence off, then native calls were made that skip any wrapper: `create`, a discoverable `get` and a `get` naming an old id in the top frame, plus calls from a dynamic `about:blank` iframe, a `srcdoc` iframe and a cross-site frame (`frame.localhost`). Each one ended `NotAllowedError` at its own `timeout`, a call with no timeout stayed pending until aborted, and no `CredentialUIBroker.exe` appeared. While one native call is pending, any other call in the tab fails at once with `OperationError` ("A request is already pending"). A cross-site `create` without a click fails at once (user activation required).
  - **The document-start script reaches every frame.** The select script ran in the `about:blank`, `srcdoc` and cross-site frames on both engines.
  - **A hand-built response passes.** A page-side stand-in for the app (WebCrypto ES256, CBOR, `fmt: none`, flags UP+BE+AT, counter 0, DER signature) passed the same relying-party checks as the engine's own create and get: clientData type, challenge and origin, rpIdHash, UP, credential id, the signature, and a tampered message rejected. The engine's virtual device counts 1 at create and 2 at the first get. The wrapper made the forged objects by patching the engine's prototypes once, so each accessor answers from a WeakMap for a forged object and calls the original otherwise; each object is an empty-handler Proxy. With that, 18 probes match a genuine credential:
    - `instanceof` (credential and response) and `toString`;
    - `Object.keys`, for-in and own property names;
    - the `toJSON`, `JSON.stringify` and `@simplewebauthn/browser`-style shapes;
    - `credProps`, the attachment and transports, the `rawId` type and the 91-byte SPKI;
    - `structuredClone` throws `DataCloneError`;
    - prototype getters called on the object (brand checks).
  - **Still detectable:** `Function.prototype.toString` of a patched accessor shows script source, not native code.
  - **Not covered:** popups (each is its own tab with its own setup).
- *x4 real SimpleWebAuthn check passed on both engines (2026-12-13; runs `2026-12-13-x4-swa-webview2` and `-cef-2`, page and scripts in the first run's `probe-src`; the probe was reapplied and reverted).* The real `@simplewebauthn/browser` 14.2.0 `startRegistration` and `startAuthentication` ran against the forged objects, and the real `@simplewebauthn/server` 14.2.0 verified their JSON, along with the plan's byte format built in Node (`server_check.out`; a tampered signature fails). The verify passes only with `requireUserVerification: false`: the library's default `true` rejects the UV=0 that p1 gives a `preferred` call, on create and get. On the same page the engine's own virtual authenticator answered `preferred` with UV=1 (flags `0x45`). The first CEF run failed its genuine create with "the page does not have focus" and passed on rerun; that is phase A's real authenticator, not the forged path.
  - **Moot under o1:** `defaultBackupEligibility`, since the app writes the flags.
  - **Probe-only:** CEF reported the setup title twice, which ran setup twice and broke `-cef-2`. A duplicate-title guard fixed it (inference from the page log; the host's stderr was not captured).
- *e2 (Windows Hello in WebView2 on this desktop):* availability holds outside remote desktop (`isUserVerifyingPlatformAuthenticatorAvailable` true, conditional mediation true, `getClientCapabilities` lists the platform authenticator; run `2026-12-11-e1-passkey-vauth`), unlike WebView2Feedback #5663's VDI report. *x2 (2026-12-12, runs `2026-12-12-x2-hello-probe` and `-2`):* p1's `UserConsentVerifier` prompt works from an unpackaged Win32 window parented to its HWND (`Verified` on verify, `Canceled` on Cancel, 3-5 s); an `HWND(0)` call shows an unowned dialog rather than failing; each prompt runs in a `CredentialUIBroker` process. Decided 2026-12-12: y1 (`psl` crate for the rp suffix rule), z1 (WebView2 cancels every certificate error), a1 (keep keyboard approval).
- *Built 2026-12-13 (plan `docs/superpowers/plans/2026-12-11-jar-passkeys.md`, the commits after `1ec23280`):* the gate stage `passkeys` passes on both engines (runs `2026-12-13-pk-j1-webview2` and `2026-12-13-pk-j1-cef-2`); the CEF wrapper installs after a `Window` touch (j1, PARKED "The CEF wrapper relies on a `Window` touch"). What was left out is in PARKED under "Page asks: files, permissions, sign-in".

### Part B hooks (spike 2026-12-17)

Throwaway gate stage `spike-p3` on the private desktop, reverted. Runs: `2026-12-17-p3-run6` (WebView2), `-p3-cef-run10` and `-p3-cef-auth-full` (CEF); sources in their `probe-src` folders, the complete final tree in `-p3-cef-auth-full\probe-src-final`. A second agent checked every answer against the raw logs.

| Question | WebView2 | CEF (Alloy style, windowless) |
|---|---|---|
| file hook | CDP `Page.setInterceptFileChooserDialog` + event `Page.fileChooserOpened` (`mode` single or multiple, `backendNodeId`; the first CDP event subscription in the host). `DOM.resolveNode` + `Runtime.callFunctionOn` read `accept`, `multiple`, `webkitdirectory`; `DOM.setFileInputFiles` fires the page's `change`, a folder path included. No native dialog. An unanswered chooser hangs nothing and the page navigates. | `on_file_dialog` returning 1: modes `OPEN`, `OPEN_MULTIPLE`, `OPEN_FOLDER`; `accept_filters` and `accept_extensions` given, title empty. `cont([file])` fires `change`. **A folder answer `cont([dir])` opens Chromium's "Upload … to this site?" window** (engine UI); no window-free form found. A held callback blocks every later chooser in the browser, even after navigation, until it is answered or dropped (dropping cancels it). |
| permission | `PermissionRequested` at webview level for geolocation (3), notifications (4), clipboard-read (6), camera (1) and mic (2) as two events; an iframe's request carries the **top page's** origin. Allow through a deferral works. Asks again after the tracks stop. | `on_request_media_access_permission` (camera+mic one call, mask `0x3`; screen `0x8`) and `on_show_permission_prompt` (geolocation `0x100`, notifications `0x8000`, clipboard `0x10`); an iframe's media request carries the **frame's** origin; iframe geolocation and clipboard never reach the handler. `on_dismiss_permission_prompt` follows our own `cont`. All on the UI thread. |
| geolocation | denied after Allow (`code=1`), both engines; cause not found (the OS location setting, inferred). | same |
| HTTP sign-in | `BasicAuthenticationRequested` (Uri, challenge); answering sets the credentials, and later requests to the realm carry them with no second event. A new host on the same profile asks again. | **Only with the command-line switch `disable-chrome-login-prompt`**: without it Chromium's own "Sign in" window takes the 401 and `auth_credentials` is never called (6 of 6 runs; with it, 4 of 4). The callback runs on the **IO thread**. Later requests carry the credentials; a restarted host asks again. |
| capture | `ScreenCaptureStarting` for `getDisplayMedia` (no `PermissionRequested`); Cancel gives the page `NotAllowedError`. No camera or mic in-use signal. | `on_media_access_change` on start and stop for camera, mic and screen (screen as video). |

So the engine's auth cache lasts one host's life on both engines, not the profile's: Goal 3's reuse holds within a host, and a restart asks again (saving stays parked, PARKED "Saved HTTP sign-ins"). The fake media device (`--use-fake-device-for-media-stream`) lets `getUserMedia` reach the ask headlessly; CEF's first `getUserMedia` in a host aborts ("Failed due to shutdown"); the cause and the open fix are in PARKED "CEF: a page's first `getUserMedia` fails after Allow".

## Goals

1. A site signed in on a jar stays signed in on WebView2 and CEF:
    - cookies, localStorage and IndexedDB across sleep, restart and an engine swap (what rides and its budget: `2026-12-11-storage-carry-followups-design.md` s5);
    - sessionStorage across sleep and swap.
2. Two tabs of one jar on one engine see the same storage, as two tabs of one browser profile do.
3. On WebView2 and CEF, every file, permission and HTTP sign-in request reaches the app as an ask on the tab's card. Grants are kept on the jar file; an accepted HTTP sign-in is reused through the engine's own auth cache for the host's life (a restarted host asks again: "Part B hooks").
4. A card shows when its page is capturing camera or mic, where the engine reports it (CEF; WebView2 is parked, p1). Screen share is refused on both engines (s1).
5. Deleting a jar, or clearing its site data, removes everything the engines kept for it, at the next sweep that may run (Part A says when one may not).

## Non-goals

- Servo and WebKit storage. They have no jar today and no data directory, so they keep today's behaviour. Their asks are parked; the hook table below is the survey for them.
- Syncing site storage between devices. Engine profiles are device-local, like jar files.
- Two manifold instances sharing profiles. The second one runs throwaway (Part A).

## Anti-goals

- An engine dialog, bubble or picker on screen outside the tab's card.
- Storage crossing jars.
- A jar's cookies and its profile's storage disagreeing about who is signed in, beyond the crash window Part A names.

## Design

### Part A: an engine profile per jar

**A jar's profile is a folder per engine and generation.** A non-ephemeral jar's profile is the folder `site-data/<engine>/<jar id>-<gen>/`.
- `gen` is a per-jar counter that only ever rises. `process_manager/site_data.rs` keeps it in `site-data/gens.json` under a `profile::`-derived helper. That is not the jar's cookie file, because `jar.rs:280` deletes that file when a jar turns ephemeral, and it is written only when a cookie changes. `gens.json` is written at every bump. A jar's entry is removed only after the jar is deleted and its profiles are swept.
- On disk, CEF's profile is the root `site-data/cef/<jar id>-<gen>/` and WebView2's the user-data folder `site-data/webview2/<jar id>-<gen>/` (below).
- A profile is stale when its jar has left the keep set the startup prune uses (`fetched.rs`, `backing_keep`), or when its `gen` is not the jar's current one. A jar in Recently Closed is still in the keep set, so it keeps its profile and a restored jar finds it.
- One sweep deletes stale profiles that no live host uses. It runs after session restore, on a thread, beside `prune_backing_dirs` (`event_loop.rs:161`), and again after a host exits. Restored tabs may already be spawning; that is safe because the sweep touches only profiles that are stale and have no live host, and a spawning host is live from spawn. Only the `site-data/lock` holder runs it, and only when `may_prune()` is true, the guard `prune_backing_dirs` already uses.
    - Any stale profile with no live host is deleted at that sweep: a deleted jar's, as its cookie file is (`release_backing`, `fetched.rs:105`), and an old generation's, which Clear Site Data means. There is no grace period: `PRUNE_GRACE` guards a sibling instance's files (`fetched.rs:92`), and here only the lock holder sweeps and a second instance shares no profile.
    - Deleting is removing the folder, for both engines. An engine's own processes (WebView2's browser process, CEF's renderer and GPU children) can hold files a moment after the host exits, so removal retries while files are busy, as `remove_cache_dir` does (`profiles.rs:29-42`), and a folder still busy waits for the next sweep.
    - Deletion waits when `may_prune()` is false (a read-only or recovered journal).
    - It lists `site-data/cef/*` and `site-data/webview2/*`, keeping only names of the form `<jar id>-<gen>`, never other entries. There is no pending-delete list.
- A missing current profile is created empty.

**Throwaway, as today,** when the jar is ephemeral, when the helper returns `None` (tests, per CLAUDE.md), or when another manifold already holds `site-data/lock`. Throwaway hosts keep today's per-pid folders and pooled names: the per-pid WebView2 user-data folder (`profiles.rs:150`) and the InPrivate slot pool. So a second instance never shares a folder, a slot or a browser process with the first. It says once, in a toast, that it is running throwaway.

**WebView2.** A persistent jar's WebView2 profile is the default profile of its own user-data folder, `site-data/webview2/<jar id>-<gen>/`, not InPrivate: the same shape as CEF. Hosts that use one user-data folder share one browser process, so two tabs of one jar share the profile, and each jar with live WebView2 tabs runs its own browser process (b1 accepts the same for CEF; Risks). The host's `in_private` flag becomes a mode, `InPrivate | Persistent` (`main.rs:339, 450, 456, 807-811, 867, 889-912`): throwaway tabs are `InPrivate` (pooled names in the per-pid folder, as today), persistent jars `Persistent`, and both seed and pull. The fallback to the folder's default profile for a throwaway tab, which tabs would share, is deleted: a runtime without `Environment10` fails a throwaway spawn with that reason on the card. Engine permission saving is off (`SavesInProfile = false`), and the app answers from the jar (Part B). A persistent environment caps the disk cache with `--disk-cache-size` in its additional browser arguments, as CEF does.

**CEF.** A CEF profile is a `root_cache_path`. The CEF host's comment says Chromium lets one process use a given root (`manifold-view-cef/src/main.rs:133-136`), though the repo does not test it. So CEF tabs of one jar share one host process (b1, Decided): the first starts it on the jar's root, later ones attach as more browsers through the host's control link (Wire), a tab's sleep, swap or close closes only its browser, and the process exits after its last browser. Part A's rules read per unit there: liveness and the shared cookie store belong to the process, so `replace: true` goes only to the process's first browser and later browsers are joiners; the last pull runs on each browser's close; `Shutdown` and the exit wait apply to the process's last release, not to a browser's close (superseded: phase 2 plan D2, D8; the wait is 4 s per host, not 2 s). A host on a jar's root sets `cache_path` to that root and caps the disk cache (`--disk-cache-size`).

**Liveness.** A host is live on its profile from spawn until its process has exited, including while a reaper waits for it ("Ending a host"). The app knows this from its `ViewTab`s and reapers, keyed by jar, generation and engine. A spawn on a CEF root whose host is still exiting waits for that exit, up to 4 s (*as built:* `HOST_EXIT_WAIT`, phase 2 plan D8, which also gives the worst case of a deferred spawn).

**Cookies.** The jar file stays the cross-engine copy of cookies, and the profile holds the live ones. `Seed` carries `replace`, fixed at spawn on the UI thread (so of tabs restored together, exactly one is first) and carried to landing:
- **First host on a profile** (none live): the jar's cookies, seeded before its first navigation (`seed_landed_host`, `tabs/jar_pull.rs`). *As built (2026-12-05, h1):* `replace: true` (the host clears the profile's cookies first) only when the folder holds the mark file `manifold-synced`; otherwise `replace: false`, and the host is pulled at once, like a joiner. `App::apply_done` writes the mark once the folder's last host has ended with its last pull merged into the jar and the jar's file written (not for a locked or ephemeral jar or a failed write), and the claim that seats the next first host takes it (`SiteData::claim`, `mark_synced`). So a crash, a kill, an unanswered last pull or an unsaved jar leaves no mark, and the next first host merges: the folder's newer cookies win over the jar's, where `replace: true` would have wiped a login the jar never got. A folder that does not exist yet holds nothing the jar lacks, so it is claimed as `replace: true` without a mark (superseded: phase 2 plan D9; the first swap of a jar into a new engine then carries localStorage). The mark needs every host that ended on the folder in that batch to have answered, since a sibling may have set cookies after the answer's dump. Merging has no timestamps, so on an unmarked folder the folder's copy of a cookie wins even where the jar's is newer (rotated by another engine since the crash), and a cookie logged out elsewhere since the crash comes back from the folder; both need a crash and then a change in another engine before the folder's next host, and are accepted as the price of never wiping a login the jar never got. `gate jar` `synced` checks both legs.
- **A host joining a live profile:** `replace: false`, which adds and clears nothing.
    - Opened fresh, it carries no cookies.
    - Arriving by engine swap, it carries the jar's cookies after the old host's last pull, so a swap into a live profile keeps the sign-in it carried, as today. `replace: false` only adds cookies the profile lacks and never overwrites one. A cookie a sibling rotated stays the sibling's.
    - It is pulled once right after it lands. That first pull merges against the jar like any pull, so nothing set before it is lost.
    - A joiner is not spawned until the profile's first host has applied its seed (it reports its first navigation, which it starts only after seeding), so a joiner never loads before the jar's cookies are in, and the host's own 5 s seed wait (`COOKIE_SEED_WAIT`) never runs against a slow first host. If the first host ends before that, the oldest waiting joiner becomes first, with a seed built from the jar at that moment (`replace: true` only on a marked or new folder, as for any first host: a first that never seeded leaves none). The gate checks it with several tabs at restore. A CEF starter with no `Seating` (a crash restart of a `Join` lease) is covered instead by the control `Seed` of phase 2 plan D2, which every browser of the process loads after; the deferral and promotion above still apply to a starter that has a `Seating`.
- **Crashes:** a crash loses only what had not reached the folder's own cookie store (Chromium commits it about every 30 s): the next first host merges into an unmarked folder (above), so cookies the jar file missed are pulled back from the folder.

**The handoff on engine swap.** Within one jar, an engine swap carries the current top-level origin's localStorage and sessionStorage to the new host. The seed's `replace` bit governs storage as it governs cookies. With `replace: true` (the first host on a folder marked synced, or new: D9) the carry fully replaces that origin's localStorage, so keys the site deleted stay deleted. With `replace: false` (joining a live profile, or the first host on an unmarked folder, whose own data may be newer) no localStorage is applied and the profile's wins. sessionStorage is per tab, so it is always carried. Sleep and wake on one engine carries sessionStorage only: the seed has no `local`, and an absent field leaves that storage as it is. A jar switch carries nothing: the hold for `SleepWhy::JarSwitch` (`tabs.rs:765-775`, which Clear Site Data's switch also uses) and Switch Jar Now's swap (`tabs.rs:780-795`) drop the reply's storage and send a seed without any. sessionStorage does not survive an app restart (parked). *As built (phase 2 plan D4):* the per-path rules above are one comparison: the carry is kept with the replying host's `ProfileKey` (jar, generation) and applied only when the landing host's key is equal, so a jar switch, Switch Jar Now and Clear Site Data drop it, and only a swap or sleep in flight fills it; the hold is no longer where storage is kept, since a sleeping tab's host is gone long before it wakes.

Wire (protocol 16 → 18: 17 was phase 1's, 18 is the control link and the storage fields). The cookie trio is generalized, and a CEF host gets a control link for b1:
- **CEF control link.** A CEF host starts with no browser and one control pipe of its own (named by `ENV_SOCKET_ID`, which is free once the tab pair moves to `OpenBrowser`, not a new env name). Shipped as phase 2 plan D1 and D2, which supersede the rest of this bullet: the link speaks the existing `HostToView`/`ViewToHost` enums plus one variant, `OpenBrowser { socket_id, initial_url }`, with no `await_seed` (a CEF browser always waits for its seed) and no `CloseBrowser` (a tab's own `Shutdown` closes its browser); the control `Shutdown` means "close every browser and exit". Every CEF tab, the first included, opens this way. There is no browser count: each tab holds a `HostRef` to the process, and the last release (`Arc::into_inner` under the root's slot lock) sends the control `Shutdown` and applies "Ending a host".
- `SetCookies(String)` becomes `Seed(String)`, a JSON object `{replace, cookies, storage?}`, where `storage` is `{origin, local: [[k, v]], session: [[k, v]]}`. It is sent once, first, as `SetCookies` is today. The no-`{:?}` rule on credential payloads carries over. Servo and WebKit hosts ignore it, as they ignore `SetCookies` today.
- `GetCookies` becomes `Pull`, answered by `Pulled(String)`, which always carries `cookies` and the top frame's `{origin, local, session}`. Storage is read through DevTools, which a page cannot hide from, and only for a page with an `http` or `https` origin; any other page gives no storage (superseded: phase 2 plan D10, which replaces the earlier "a read that throws, or an opaque origin"). A failed storage read still answers cookies (D6). There is one pull shape: `jar_pulls`, the hosts' supersede (WebView2's one `pending_cookies` slot, CEF's `pull`) and the hold release (`view_message.rs:27-32`) stay, but the hold (`COOKIE_HOLD`) is 3 s, not 2 s, so a cookie-less CEF page's 2 s empty-store answer lands inside it (D6). The app keeps the storage with the replying host's `ProfileKey` until the tab's next landing, not only while a hold waits (D4). The payload was measured in phase 2 (Risks).
    - A host without `Tag::Jars` is never pulled, as today.
    - A reply comes on the old host's own connection, so a late reply dies with that connection.
- The host applies a seed's `storage` with a script gated to the top frame and to the exact origin, before the site's scripts. It is disarmed (superseded: phase 2 plan D5) by the first real top-frame document, not the initial `about:blank`, whichever engine and whatever its origin, and only the host's startup seed applies it (a late `Seed` drops its storage), so if the tab first lands on another origin (an SSO redirect, an error page) nothing is written. On WebView2 that is `AddScriptToExecuteOnDocumentCreated`, removed when disarmed; on CEF it is the renderer's `on_context_created`, with the payload passed through the browser-create `extra_info`.

**Ending a host.** Today's drop sends `Shutdown` and then kills the host at once (`process_manager.rs:409-448`). A host on a persistent profile instead gets 4 s to exit after `Shutdown` (*as built, phase 2 plan D8:* every host, measured for a CEF process from the control `Shutdown`; a reaper's worst case is 9 s, and quit's the same, or up to 20 s more when quit meets D2's crash-restart race), on a reaper thread so the UI never waits, and its frame file is removed there after the exit. That needs a respawn of the same tab to stop reusing the old host's names. So `socket_id`, which names both the frame file and the local pipe pair and today is the tab id unless a stale host holds the pipe (`:1019-1024`, then `fresh_fallback_socket_id`), becomes fresh for every spawn. That deletes the tab-id-first attempt, its retry and the fallback. That removes the reason for `:436-439`'s inline rule. At quit every reaper runs at once (`join_reapers`), each with its own 4 s. Before it ends, every persistent host is pulled before it ends, by whichever path it ends (close, group delete, redirect, failed card, remote removal). The pull lives in the one place they all reach, the `ViewTab` drop: the reaper takes the host's connection and its `jar_tabs` entry, sends `Pull`, waits for `Pulled` (up to 4 s from the reaper's start, D8), then `Shutdown`, and hands the cookies back to the UI thread to merge into the jar. Sleep and swap keep their holds, which need the reply before respawning. That way the next first host's clear-and-seed loses nothing.

**Clear Site Data** replaces "Clear Cookies" (`jar/defs/lifecycle.rs:318-332`). It is today's clear (`lifecycle.rs:318-332`) plus a `gen` bump: the jar's cookies are emptied; every pull carries the generation its host was spawned on, and a pull from an older generation than the jar's is dropped on merge, which covers running hosts, the reaper's last pull and a host closed just before the clear (this replaces `jar_reseed`'s pull filter, `jar_pull.rs:62-67`); its running hosts are marked in `jar_reseed` (`jar.rs:443`) for switching only, and each switches when `sleep::state::jar_switch` allows it, as today, so a busy tab or a dirty form waits. A switched tab lands on the new, empty generation, and the old generation goes in the sweep once its last host ends. The confirm says sign-ins and site data are removed. Turning a jar ephemeral also bumps `gen`, so turning it back never revives the old profile, and pulls from its still-running old-generation hosts are dropped like any older-generation pull. Its running hosts keep the old one until they end.

**Phases.**
1. WebView2 profiles, the cookie rules, the sweep, graceful exit and Clear Site Data.
2. CEF with one host per jar (b1), and the storage handoff. Done (2026-12): see the decisions in `docs/superpowers/plans/2026-12-06-page-asks-phase2.md` (D1-D10), which supersede this spec where they differ.
3. Part B on WebView2 and CEF. The hook spike ran 2026-12-17 ("Part B hooks" above): every hook works on both engines, CEF's HTTP sign-in only with `disable-chrome-login-prompt`, and a CEF folder pick shows engine UI.

Servo and WebKit asks are parked (below).

### Part B: asks

**Ask kinds** (extending `Ask{Dialog, Select, Passkey}` / `Answer{Ok, Cancel, Text, Pick, Passkey}`, one protocol bump, 20 → 21):
- `File { accept, multiple, folder }` → `Answer::Files(Vec<path>)`. The app lists the level's file cards filtered by `accept` plus "Choose from disk…" (r1); a file card dropped on the asking tab's card answers it. CEF never raises `folder` (r1, 2026-12-17).
- `Permission { origin, kinds }` → `Ok` (allow) or `Cancel` (deny), with "remember for this jar" kept app-side (s1, l1). The host asks the app instead of the engine; the app answers from the jar's grants when it has one. Screen share is not a kind: hosts refuse it (s1).
- `SignIn { origin, realm }` (Basic only on both engines, so no scheme) → user and password, or cancel. The app keeps no credential: the engine caches an answered challenge in the profile, which is per jar after Part A. Both engines reuse it for later requests while the host lives and ask again after a restart (spike, "Part B hooks"); that is the finding for the user, not a silent app cache. Saving it is parked.

**Hooks** per engine:

| Ask | WebView2 | CEF | Servo | WebKitGTK |
|---|---|---|---|---|
| file | none (CDP `Page.setInterceptFileChooserDialog` + `DOM.setFileInputFiles`, spiked 2026-12-17) | `DialogHandler::on_file_dialog` (accept, multiple, folder) | `EmbedderControl::FilePicker` (accept, multiple) | `run-file-chooser` |
| permission | `PermissionRequested` (13 kinds); screen share through `ScreenCaptureStarting` (`Cancel`/`Handled`, deferral) | `PermissionHandler` (media + prompt kinds) and `RequestContext` content settings | `request_permission` (13 features) | `permission-request` (media, geo, notifications, storage access) |
| in-use state | `ScreenCaptureStarting` only | `on_media_access_change` (video, audio) | none | capture-state properties (feature v2_34; host is on v2_30) |
| HTTP auth | `BasicAuthenticationRequested` (deferral) | `RequestHandler::auth_credentials` (async) | `request_authentication` (user + password only) | `authenticate` signal (Basic, Digest, NTLM, Negotiate) |
| client cert (parked) | `ClientCertificateRequested` (OS store list) | `on_select_client_certificate` (OS store list) | none (rustls, no client auth) | `authenticate` with a cert credential (v2_34) |
| opener-linked popup | `NewWindowRequested` + `SetNewWindow` (same host process) | `on_before_popup` returning 0 (same process) | `request_create_new` (same instance) | `create` with `with_related_view` |

**In use.** A `Capture { video, audio }` message from the host (on each change) drives a badge on the tab's card. Only CEF sends it (p1, s1).

**Grants on the jar.** A `grants` field on the jar (`{origin, kind, allow}`), serde-default so old jar files read as empty; the jar file has no version field to bump (jars-as-cards precedent). Revoking a grant takes effect at the next request.

## Gate

- `jar` stage rewritten: two WebView2 tabs of one jar share a login (today's stage asserts the opposite); a tab opened while a sibling is still seeding keeps the sibling's cookies; a sleep and wake keeps a localStorage token; a swap to CEF and back keeps localStorage and sessionStorage, and a key deleted on CEF stays deleted; a jar switch carries neither (*as built, phase 2 plan D4:* no end-to-end run; the unit test `a_different_jar_or_generation_drops_the_carry` and the `clear` run stand in, since a jar switch and Clear Site Data reach the same key comparison); a tab closed right after sign-in is signed in when reopened.
- New checks: a hidden-iframe renew against a second local origin works on both engines for a persistent jar; Clear Site Data signs each of the jar's tabs out when it switches, with empty sessionStorage; an old host's last pull does not refill the jar, including a tab closed within 2 s before the clear; and the old generation's folder is gone after its hosts end; tabs of one jar restored together are all signed in; a second instance on the same profile runs throwaway. Every stage runs on the gate's own `--profile-dir`, as today.
- Asks: the page-asks stage gains one page per kind, answered through the app on the private desktop (*as built, phase 3 Task 10:* `gate asks` runs `file`, `file-nav`, `permission`, `permission-nav`, `capture` (parked: `EXPECT` false), `signin` and `signin-nav` on WebView2 and CEF, where `EXPECT`'s `part-b` is true, on `crates/gate/src/asks/kinds.rs`' two-site server; `*-nav` moves the tab to the other site with an ask up, then asks again. Servo and WebKit skip them. The 401 body is shown by Cancel on both engines (its script beacons); the realm is not in `EXPORTSTATE`, so only the server side names it).

## Parked with this spec

The leftovers (passkeys on the jar, opener-linked popups, client certificates, saved HTTP sign-ins, Servo and WebKit asks) are in `PARKED.md`, "Page asks: files, permissions, sign-in (2026-12-04)", each with its trigger. sessionStorage across restart was built 2026-12-11 (`2026-12-11-storage-carry-followups-design.md`, s7).

## Risks and what the first task settles

- **Stale-profile deletion.** First task: bump a jar's generation with one tab live, check the tab lands on the new profile and the old folder goes once the old host ends (folder removal on both engines, including while the engine's own processes are still exiting).
- **Frame file per spawn.** Moving the kill to a reaper thread rests on it; first task: respawn one tab 50 times with the reaper on, and check no host loses its frame file. Phase 1: run `2026-12-05-respawn50` (`gate jar` `respawn50`), 50 of 50 landed live, no frame file left.
- **Graceful exit.** Whether 2 s is enough for LevelDB to flush on a busy machine. First task: write a localStorage key, end the host, start a new one, read it back, 20 times. Phase 1: run `2026-12-05-p1-t8-reopen20` (`gate jar` `reopen`, `ROUNDS=20`), every round and the sibling round read back.
- **CEF singleton behaviour** is a code comment, not a test. No spike was run (phase 2 plan D7): the per-root slot makes a second process on one root unreachable within one manifold, and `twotab`'s crash leg checks the one case it could reach.
- **Disk.** Profiles keep HTTP cache; the cap bounds it per jar, and many jars multiply it. Measure one jar's folder after a day's use.
- **Memory.** Each jar with live tabs runs its own browser process on both engines (b1, d1). Phase 1 measures WebView2's total working set with three jars live against one jar with three tabs: run `2026-12-05-p1-memory` (`gate jar` `memory`; numbers in `docs/devlog.md`).
- **Pull payload.** Every pull carries the top frame's storage. Measured in phase 2 (plan D7, Task 4 Step 5; devlog "Pull payload measured"): the largest payload is 114.5 KiB, under the 256 KiB line, so the flag on `Pull` is not needed.
- **Engine auth cache.** Part B leans on WebView2 and CEF reusing an answered HTTP challenge. The spike ("Part B hooks"): both reuse it within one host's life and ask again after a restart.
- **Liveness** rules are in Part A; a first host that never reports its first navigation keeps joiners unspawned until it ends. The spawn timeout bounds only the wait for it to land: a host that hangs after landing keeps them waiting until the user closes it (PARKED "Post-landing deadline on `Seating.first`").

## End-state fit

| Change | Lives in | Replaces | Deletes |
|---|---|---|---|
| per-jar profile paths, `gens.json`, `site-data/lock`, the stale sweep | `process_manager/site_data.rs` (the sweep in `site_data/sweep.rs`); the dir helpers in `profile.rs` | per-host slots and per-pid folders for persistent jars (throwaway keeps them) | slot claims for persistent jars |
| profile chosen at spawn | `process_manager::spawn_tab` gains the jar id, generation and ephemeral flag (resolved in `tabs::spawn_tab_async`); new host env names in `host_env.rs` | `prepare_cef` / `prepare_webview2` deciding alone | none |
| WebView2 user-data folder per jar generation | `manifold-view-webview2/src/main.rs`, `process_manager/site_data.rs` | InPrivate for every tab; the silent default-profile fallback | `in_private` (becomes the `InPrivate | Persistent` mode); the default-profile fallback |
| per-spawn `socket_id` | `process_manager.rs` spawn and drop | tab-id `socket_id` with stale-pipe fallback | `fresh_fallback_socket_id`, the tab-id attempt and its retry |
| one CEF host per jar (b1) | `manifold-view-cef/src/main.rs` (several browsers), `process_manager` spawn path (attach to a running host; the child owned per host, not per `ViewTab`) | one host process per CEF tab | none |
| `Seed`, `Pull`/`Pulled`, CEF `OpenBrowser` on a control link (as built: plan D1, D4, D5) | `manifold-view-protocol/src/messages.rs`, `host_env.rs` | `SetCookies`, `GetCookies`, `Cookies`; per-tab CEF env names | those three; `ENV_INITIAL_URL`, `ENV_AWAIT_COOKIES` for CEF (`ENV_SOCKET_ID` stays, naming the control pair) |
| `replace` fixed at spawn, joiner spawn deferred until the first host seeds, joiner pull at landing | `tabs/jar_pull.rs`, `tabs.rs` (`spawn_tab_async`) | seed-every-host | none |
| reaper-thread exit with its last pull, frame file per spawn | `process_manager.rs` drop path (owns the connection and the `jar_tabs` entry until `Pulled`), `manifold-view-protocol` frame file naming | inline kill; ending without a pull; the `:436-439` ordering rule | that rule |
| Clear Site Data | `jar/defs/lifecycle.rs` (gen bump added to the clear), `jar/defs/label.rs` (confirm text), `node_menu.rs` (`ClearJarCookies`), their tests | Clear Cookies (the label and confirm) | the "Clear Cookies" wording; `jar_reseed`'s pull filter (replaced by the spawn-generation tag); `jar_reseed` keeps the switch timing |
| ask policy (k1), as built | `messages.rs` `AskPolicy`, `Ask::policy` | per-kind arms in arrival, sweep and export | the passkey `Ask` arm in `view_message.rs`; `passkey_arrived` (its checks became `pre_answer`); `passkey_origin_current` (-> `same_origin`) |
| ask UI state, as built | `process_manager/asks.rs` `AskUi` | `PendingAsk::{text, row, passkey}` | those three fields |
| shared guard, as built | `page_asks/guard.rs` | `passkey_dialog` and the guard functions in `page_asks/passkey.rs` and `process_manager/asks.rs` | `PasskeyLabels` (-> `GuardLabels`) |
| tab -> jar lookup, as built | `jar/defs/lifecycle.rs` `tab_jar_id`, `tab_jar` | `passkey_jar_id`, `passkey_jar_of` | the old names |
| wire 21, as built | `messages.rs`, `ask_table.rs`, `lib.rs` | none | none |
| capture state and refusal toasts, as built | `node.rs` `Capture`, `view_message.rs`, `card/capture.rs` | silent engine refusals; the WebView2 in-page screen picker | none |
| grants, as built | `jar.rs` `Grant`, `page_asks/permission.rs`, `jar/defs/lifecycle.rs` | the engine's own permission store (WebView2 `SavesInProfile` stays off) | none |
| permission and sign-in UI, as built | `page_asks/permission.rs`, `page_asks/signin.rs` | engine bubbles and the in-page sign-in box | none |
| file UI and temp files, as built | `page_asks/file.rs`; sweep in `process_manager/profiles.rs` | the native "Open" dialog from either engine | none |
| drop to answer, as built | `card/drop.rs` (moved), `graph_ui/nav.rs` | none | `card.rs`'s drop code (moved; allowlist entry lowered) |
| menu pages, as built | `node_menu.rs` `pages`, `MenuPage::SitePermissions` | `NodeMenuConfig::jar_page` | `jar_page` |
| WebView2 hooks, as built | `ask.rs` + `ask/{file,permission,signin}.rs`, `cdp.rs` | `deny_engine_permission_saving`; `input.rs` `call_cdp`; `jar_cdp.rs` `cdp_call` (moved) | those |
| CEF hooks, as built | `ask_handlers.rs`, `ask.rs`, `nav_handler.rs`, `browser.rs`, `app.rs` | Chromium's login prompt; CEF's default dialog, deny and ignore | none |
| gate, as built | `gate/src/asks/{kinds,file,permission,signin}.rs`, registered in `asks.rs` (`EXPECT` rows `folder-asks`, `capture-badge`, `part-b`) | none | none |
| docs | `docs/superpowers/specs/2026-10-02-jars-design.md`:13-16, :131-186, :187-188, :193-196; devlog.md:267, :283, :353, :355, :357; README:198; `docs/superpowers/specs/2026-10-02-user-data-survey.md`:15-17 | statements that only cookies persist and storage is lost on swap | those statements, marked superseded by this spec |

## Left to the builder

- The exact JSON of `Seed` and `Pulled`.
- The disk-cache cap value.
- The toast text for a second instance.
- Ask UI layout, following the page-asks cards.

## Sign-in survey (t)

What each kind of sign-in gets under this spec is stated where it is built or parked: cookies and storage in Part A; HTTP auth in Part B; client certificates, popups and passkeys in Parked. Two kinds are out of scope. Windows integrated sign-in (NTLM, Kerberos) is an engine switch (CEF `--auth-server-allowlist`), not jar data. Entra ID / WAM SSO uses the OS refresh token. DBSC-bound cookies stay on the engine that bound them, so a swap can fail their refresh.

Decide t (HTTP sign-in memory), decided 2026-12-05: t1, ask, and remember for the session per jar. An accepted HTTP sign-in is kept by the engine's own auth cache in the jar's profile and asked again after the profile ends (built in Part B, phase 3). t2, saving the credentials in the jar, is parked as PARKED "Saved HTTP sign-ins".

### Where sign-in libraries keep the session (2026-12-04)

Read from each library's current source (and docs or public write-ups for closed sites), each claim re-checked against its cite by a second reader; raw results with cites in `%LOCALAPPDATA%\claude-runs\manifold\2026-12-04-y1-token-storage\survey.json`. Default configuration unless noted.

| Session lives in | Libraries and sites |
|---|---|
| Cookie only (the jar covers it, HttpOnly included) | Auth.js / NextAuth, Better Auth, Lucia, Clerk (HttpOnly `__client` on its API host), Hanko, SimpleWebAuthn's example; GitHub, Notion, Figma, X, Reddit (closed sites: docs or write-ups only) |
| localStorage | Okta Auth JS (`okta-token-storage`), Amplify / Cognito, Supabase (`sb-…-auth-token`), Passage, Kinde (refresh token on `*.kinde.com`); Discord (write-ups), Slack (`localConfig_v2` plus the `d` cookie) |
| sessionStorage (per tab) | MSAL.js (default `cacheLocation`), oidc-client-ts (`oidc.user:…`) |
| Memory only; renewed from the identity provider's cookie | Auth0 SPA JS, keycloak-js, Google Identity Services / gapi |
| IndexedDB | Firebase Auth: `firebaseLocalStorageDb`, one plain-JSON record holding the refresh token. Firebase reads the record from whichever store holds it and moves it into IndexedDB, but by default it writes only to IndexedDB and deletes any localStorage copy (firebase-js-sdk `persistence_user_manager.ts` `create`, checked 2026-12-11, u1), so the localStorage carry alone does not carry a default Firebase sign-in; an engine swap carries the IndexedDB record too (what rides: `2026-12-11-storage-carry-followups-design.md` s5). |
| Key that can't be exported | Only opt-in DPoP / proof-of-possession (Auth0, Okta, oidc-client-ts, keycloak-js, MSAL), kept in IndexedDB. Plus Google accounts, whose cookies are device-bound (DBSC) by default in Chrome on Windows since May 2026 (Google blog, from search summaries, not fetched). |
