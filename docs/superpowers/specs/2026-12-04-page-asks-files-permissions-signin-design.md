---
status: draft
---

# Pages ask for files, permissions and sign-in (v0.13 candidate q1)

Draft: decisions taken so far, what the engines do today (probe run `2026-12-04-u1-signin-probe`), and the sign-in survey. Not yet a spec to plan from. It extends the page-asks family (`2026-11-15-page-asks-design.md`, whose Non-goals named these kinds) and closes PARKED "UI the engine owns has no path into the app" once built.

## Decided (2026-12-04)

- **Files come from the canvas or disk (r1).** A file ask lists the current level's file cards filtered by `accept`, plus "Choose from disk…", which opens the system picker owned by the app window. Note and Json cards are written to a temp file before they are handed over.
- **Grants live on the jar (s1).** A permission answer is kept per jar, origin and kind, in the jar file beside its cookies, and shown and revoked on the jar card or Jar page. An ephemeral jar forgets them; switching a tab's jar switches its permissions. Every engine request is answered from the jar, or asked.
- **Goals folded in from u2 and u3:** an in-use badge on a card that is capturing camera, mic or screen; dropping a file card onto the asking tab's card answers its file ask (a new arm of `drop_action`). Both need the ask kinds and engine hooks below first.

## What the engines do today (probe, 2026-12-04)

Gate stage `signin-probe` (temporary; source kept in the run folder as `signin_probe.rs`) clicked each control of a test page on the private gate desktop, in WebView2 and CEF, and recorded page beacons and new top-level windows. Page served from `http://127.0.0.1`.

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
| WebAuthn | `SecurityError: invalid domain` (an IP origin; untested on `localhost`) | same |

So every kind either fails or shows engine UI the app does not own, which is in the wrong place on a canvas. Source reading agrees (engine hooks below); WebView2's popup row rests on source only (`popup.rs` calls `SetHandled` with no `SetNewWindow`).

## Engine hooks for each ask

| Ask | WebView2 | CEF | Servo | WebKitGTK |
|---|---|---|---|---|
| file | none (CDP `Page.setInterceptFileChooserDialog` + `DOM.setFileInputFiles`, unverified) | `DialogHandler::on_file_dialog` (accept, multiple, folder) | `EmbedderControl::FilePicker` (accept, multiple) | `run-file-chooser` |
| permission | `PermissionRequested` (13 kinds; profile-saved states) | `PermissionHandler` (media + prompt kinds) and `RequestContext` content settings | `request_permission` (13 features) | `permission-request` (media, geo, notifications, storage access) |
| in-use state | `ScreenCaptureStarting` only | `on_media_access_change` (video, audio) | none | capture-state properties (feature v2_34; host is on v2_30) |
| HTTP auth | `BasicAuthenticationRequested` (deferral) | `RequestHandler::auth_credentials` (async) | `request_authentication` (user + password only) | `authenticate` signal (Basic, Digest, NTLM, Negotiate) |
| client cert | `ClientCertificateRequested` (OS store list) | `on_select_client_certificate` (OS store list) | none (rustls, no client auth) | `authenticate` with a cert credential (v2_34) |
| opener-linked popup | `NewWindowRequested` + `SetNewWindow` (same host process) | `on_before_popup` returning 0 (same process) | `request_create_new` (same instance) | `create` with `with_related_view` |

## Sign-in survey (t)

Almost every web sign-in ends as a cookie, which the jar already carries for WebView2 and CEF (Servo and WebKit have cookie APIs the hosts do not call yet). What the jar does not hold today, and what it would take:

| Sign-in | Where it lives | To keep it in the jar |
|---|---|---|
| Password form, magic link, OTP, social OAuth by redirect | session cookie | done (WebView2, CEF); wire Servo `SiteDataManager` and WebKit `CookieManager` |
| OAuth / OIDC in a popup (Sign in with Google, Apple, Microsoft) | cookie, but the flow needs `window.opener` / `postMessage` | opener-linked popups: the popup is a second view in the opener's host process, shown as its own card |
| SPA tokens in localStorage / IndexedDB | origin storage, per host process today, lost on swap or sleep | per-jar storage: either a persistent engine profile per jar, or neutral storage records seeded and pulled per origin (CDP `DOMStorage`/`IndexedDB`; Servo and WebKit only list and clear, not read) |
| HTTP Basic / Digest | engine auth cache | an `Ask::SignIn`; the answer kept per jar and origin (session, or saved encrypted like cookies) |
| Windows integrated (NTLM / Kerberos) | OS logon | engine switches (CEF `--auth-server-allowlist`), not jar data |
| TLS client certificate | OS certificate store | the jar remembers which certificate per origin, not the key |
| Passkeys (WebAuthn) | platform authenticator / password manager, outside the engine | not storable as-is; a jar-backed virtual authenticator over CDP `WebAuthn` (WebView2, CEF) would make the jar the passkey store |
| Entra ID / WAM SSO | OS primary refresh token | OS integration; conflicts with InPrivate per-host profiles |
| DBSC-bound sessions | cookie bound to a TPM key | the cookie copies, the binding does not: moving it between engines can fail refresh |

### Where sign-in libraries keep the session (2026-12-04)

Read from each library's current source (and docs or public write-ups for closed sites), each claim re-checked against its cite by a second reader; raw results with cites in `%LOCALAPPDATA%\claude-runs\manifold\2026-12-04-y1-token-storage\survey.json`. Default configuration unless noted.

| Session lives in | Libraries and sites |
|---|---|
| Cookie only (the jar covers it, HttpOnly included) | Auth.js / NextAuth, Better Auth, Lucia, Clerk (HttpOnly `__client` on its API host), Hanko, SimpleWebAuthn's example; GitHub, Notion, Figma, X, Reddit (closed sites: docs or write-ups only) |
| localStorage | Okta Auth JS (`okta-token-storage`), Amplify / Cognito, Supabase (`sb-…-auth-token`), Passage, Kinde (refresh token on `*.kinde.com`); Discord (write-ups), Slack (`localConfig_v2` plus the `d` cookie) |
| sessionStorage (per tab) | MSAL.js (default `cacheLocation`), oidc-client-ts (`oidc.user:…`) |
| Memory only; renewed from the identity provider's cookie | Auth0 SPA JS, keycloak-js, Google Identity Services / gapi |
| IndexedDB | Firebase Auth: `firebaseLocalStorageDb`, one plain-JSON record holding the refresh token. Firebase also reads a localStorage copy of the record and moves it into IndexedDB. |
| Key that can't be exported | Only opt-in DPoP / proof-of-possession (Auth0, Okta, oidc-client-ts, keycloak-js, MSAL), kept in IndexedDB. Plus Google accounts, whose cookies are device-bound (DBSC) by default in Chrome on Windows since May 2026 (Google blog, from search summaries, not fetched). |

What follows for storage, from this table:
- Copying cookies, localStorage and sessionStorage covers every row except Firebase's default and the key rows.
- Firebase's record is plain data, so a page-script copy of IndexedDB can carry it.
- A key that can't be exported survives only on the engine profile that made it. An engine profile per jar keeps it across sleep. No copy carries it to another engine.

Open decision (2026-12-04): how the jar keeps site storage. The candidates are an engine profile per jar plus a storage handoff on engine swap (recommended), a profile only, shared storage records, or cookies only.
