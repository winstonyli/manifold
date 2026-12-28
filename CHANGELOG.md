# Changelog

One entry per tagged release, newest first. The annotated tag `vX.Y.Z` carries the same text. Releases before v0.4.0 have no entry: see `git log --first-parent --decorate`.

## 0.16.0 - 2026-12-28

*View protocol (23) and session store format (journal 4) unchanged; a split view saved by 0.15 is dropped, and its tabs stay as cards.*

### Changed

- Ask where a split goes (right or below) and then what it holds, in the Ctrl+K box: an open tab, an address, a search, or this page in another engine, which was the only choice before ([8fe94dbf](https://github.com/winstonyli/manifold/commit/8fe94dbf)).
- Keep a tab whose page is starting or failed in Tab view, with its toolbar and a button that tries again, instead of dropping to the graph ([7307bc06](https://github.com/winstonyli/manifold/commit/7307bc06)).

### Added

- Split any pane again, right or down, into nested layouts that stay with their tabs: opening any tab of a layout shows all of it, also after a restart ([d20a8030](https://github.com/winstonyli/manifold/commit/d20a8030), [8fe94dbf](https://github.com/winstonyli/manifold/commit/8fe94dbf)).
- Use every pane with the mouse, wheel and keyboard: a click focuses its pane and reaches the page, and the wheel goes to the pane under the pointer ([377605de](https://github.com/winstonyli/manifold/commit/377605de)).
- Resize panes by dragging the gap between them, and take the focused one out of the layout with Close pane; its tab stays a card ([8fe94dbf](https://github.com/winstonyli/manifold/commit/8fe94dbf), [c4fe2c03](https://github.com/winstonyli/manifold/commit/c4fe2c03)).

### Fixed

- Show a stretched copy of a WebView2 page instead of black at its edge while it grows ([a8e35da2](https://github.com/winstonyli/manifold/commit/a8e35da2), [51cbeb6e](https://github.com/winstonyli/manifold/commit/51cbeb6e)).
- Stop restarting WebView2 pages that are only short of CPU on a busy machine; a hung one is still restarted ([59995bc5](https://github.com/winstonyli/manifold/commit/59995bc5)).

### Internal

- Check nested panes on WebView2 and CEF in the gate's `panes` stage: clicks, typing, wheel, a dragged gap, a closed pane and a restart ([7ed90acd](https://github.com/winstonyli/manifold/commit/7ed90acd)).
- Add `panes` and `gap-drag` cases to `gate native`, and run on-screen stages at normal priority ([7ed90acd](https://github.com/winstonyli/manifold/commit/7ed90acd), [a8e35da2](https://github.com/winstonyli/manifold/commit/a8e35da2), [394cd027](https://github.com/winstonyli/manifold/commit/394cd027)).

## 0.15.0 - 2026-12-26

*View protocol 22 -> 23: a 0.14 host does not start with this build (the app names which side to rebuild), and the hosts in the release match; session store format unchanged (journal 4).*

### Changed

- **Breaking:** View protocol 22 -> 23: page menus, print requests and links to other programs are asked of the app ([541cecf1](https://github.com/winstonyli/manifold/commit/541cecf1), [3b949521](https://github.com/winstonyli/manifold/commit/3b949521), [832f3a7b](https://github.com/winstonyli/manifold/commit/832f3a7b)).
- Save the page as a paginated A4 or Letter PDF card on Ctrl+P, on WebView2 and CEF; Ctrl+P no longer pins a card ([541cecf1](https://github.com/winstonyli/manifold/commit/541cecf1)).
- Draw CEF pages at the display's scale instead of enlarging a 100% picture ([ce76c483](https://github.com/winstonyli/manifold/commit/ce76c483)).
- Run a tab opened from a page in that page's engine instead of the default one, so it keeps the sign-ins it was opened with ([42ae039f](https://github.com/winstonyli/manifold/commit/42ae039f)).
- Ask once, not twice, when a WebView2 page wants the camera and the microphone together ([8ca781ca](https://github.com/winstonyli/manifold/commit/8ca781ca)).

### Added

- Right-click a page on WebView2 or CEF for a menu of what is under the pointer (a link, an image, selected text, a text box); Save Image and Save Link are on CEF only ([3b949521](https://github.com/winstonyli/manifold/commit/3b949521), [3eaa706d](https://github.com/winstonyli/manifold/commit/3eaa706d), [832f3a7b](https://github.com/winstonyli/manifold/commit/832f3a7b)).
- Print from a page's own button on WebView2 and CEF, once per user action, as a PDF card ([93d5d90e](https://github.com/winstonyli/manifold/commit/93d5d90e), [90ce7823](https://github.com/winstonyli/manifold/commit/90ce7823)).
- Open a PDF card in its program with its Print button, to print it on paper ([d236466a](https://github.com/winstonyli/manifold/commit/d236466a), [7157eda2](https://github.com/winstonyli/manifold/commit/7157eda2)).
- Open mail, phone and app links from WebView2 and CEF pages in their programs: a clicked mail or phone link opens at once, any other asks first, and Allow and Block are remembered per site in Site Permissions ([86028adb](https://github.com/winstonyli/manifold/commit/86028adb), [61a1f920](https://github.com/winstonyli/manifold/commit/61a1f920), [2f8a625d](https://github.com/winstonyli/manifold/commit/2f8a625d)).

### Removed

- Remove the screenshot-in-a-PDF Print to PDF button from Settings, which Ctrl+P replaces ([541cecf1](https://github.com/winstonyli/manifold/commit/541cecf1)).

### Fixed

- Keep a page's localStorage and IndexedDB when its tab swaps engines beside other tabs of its jar, or while a routine cookie read is under way ([39913da8](https://github.com/winstonyli/manifold/commit/39913da8), [68f83b40](https://github.com/winstonyli/manifold/commit/68f83b40)).
- Say in a toast when a swap could not read the page's saved data and left it on the old engine ([ef3c84ca](https://github.com/winstonyli/manifold/commit/ef3c84ca)).
- Scroll the tab and image toolbars in a narrow window, where the trailing buttons covered the leading ones ([b178f365](https://github.com/winstonyli/manifold/commit/b178f365)).
- Open about:blank for a stored url that does not parse on every engine, not only WebView2 ([2ba7c5ce](https://github.com/winstonyli/manifold/commit/2ba7c5ce)).
- Use less CPU after a new window opens, by drawing its first 300 frames at full rate so AMD's driver stops spinning sooner ([d993d8d0](https://github.com/winstonyli/manifold/commit/d993d8d0)).

### Internal

- Wait instead of polling in a headless run's event loop ([c2374da8](https://github.com/winstonyli/manifold/commit/c2374da8)).
- Run the gate's `layout`, `shots-aa` and `chrome-shots-sizes` work in parallel ([5b3bc004](https://github.com/winstonyli/manifold/commit/5b3bc004), [86d8ef37](https://github.com/winstonyli/manifold/commit/86d8ef37)).
- Check page menus, printing, outside links and CEF's scale in the gate's `asks` stage on WebView2 and CEF ([3eaa706d](https://github.com/winstonyli/manifold/commit/3eaa706d), [61a1f920](https://github.com/winstonyli/manifold/commit/61a1f920), [2b608fcb](https://github.com/winstonyli/manifold/commit/2b608fcb)).
- Wait in `asks` for a page ask to be drawn, and for the last toast to go, so a loaded machine no longer fails it ([5fc32188](https://github.com/winstonyli/manifold/commit/5fc32188)).

## 0.14.0 - 2026-12-20

*View protocol 20 -> 22: a 0.13 host does not start with this build (the app names which side to rebuild), and the hosts in the release match; session store format unchanged (journal 4).*

### Changed

- **Breaking:** View protocol 20 -> 22: file, permission and sign-in asks with their answers, a tab's capture state and a Refused toast (21); `Revoke`, which takes back a forgotten or blocked camera or microphone grant from a live CEF host (22) ([14f69e5d](https://github.com/winstonyli/manifold/commit/14f69e5d), [56dc3f29](https://github.com/winstonyli/manifold/commit/56dc3f29)).
- Judge, answer and remember every page ask (passkeys included) by the page that is showing, not the address bar, so a page still running after a typed url is answered as itself ([c07511ac](https://github.com/winstonyli/manifold/commit/c07511ac)).

### Added

- Ask in the tab's card when a WebView2 or CEF page wants files, a permission (camera, microphone, location, notifications or clipboard read) or an HTTP sign-in, on the guarded dialog the passkey asks use, which ignores input for its first 500 ms; a page that goes away, leaves its origin or is navigated by the app ends its ask ([86a6d63a](https://github.com/winstonyli/manifold/commit/86a6d63a), [51089538](https://github.com/winstonyli/manifold/commit/51089538), [87c2baa2](https://github.com/winstonyli/manifold/commit/87c2baa2), [f4abe8f5](https://github.com/winstonyli/manifold/commit/f4abe8f5), [802dffd1](https://github.com/winstonyli/manifold/commit/802dffd1), [55f90719](https://github.com/winstonyli/manifold/commit/55f90719), [1e606841](https://github.com/winstonyli/manifold/commit/1e606841)).
- Answer a file ask from the level's file and note cards or from the system picker: a row selects and Upload answers, and dropping a file card on the asking tab answers it too ([b1be76ba](https://github.com/winstonyli/manifold/commit/b1be76ba), [3ae7a42f](https://github.com/winstonyli/manifold/commit/3ae7a42f), [b54b269e](https://github.com/winstonyli/manifold/commit/b54b269e)).
- Remember an Allow or Block on the jar, keyed by the top page's origin (in memory only for an ephemeral jar), carried with the jar's cookies, and listed and forgotten from the jar menu's Site Permissions; forgetting a camera or microphone grant ends a live capture ([87c2baa2](https://github.com/winstonyli/manifold/commit/87c2baa2), [50ed8e37](https://github.com/winstonyli/manifold/commit/50ed8e37), [04562cce](https://github.com/winstonyli/manifold/commit/04562cce), [3a15c6fa](https://github.com/winstonyli/manifold/commit/3a15c6fa)).
- Show a badge on a tab's card while its page captures the camera or microphone ([3ae7a42f](https://github.com/winstonyli/manifold/commit/3ae7a42f)).
- Refuse screen sharing, and on CEF folder picks, with a toast saying so ([86a6d63a](https://github.com/winstonyli/manifold/commit/86a6d63a), [51089538](https://github.com/winstonyli/manifold/commit/51089538)).

### Fixed

- Stop CEF cancelling a page's first camera or microphone capture right after Allow, and continue a grant whose engine reply has not come after 2 s ([56dc3f29](https://github.com/winstonyli/manifold/commit/56dc3f29), [26980b58](https://github.com/winstonyli/manifold/commit/26980b58), [1e30e591](https://github.com/winstonyli/manifold/commit/1e30e591)).
- Put dragged cards back where the drag began after a Give drop ([47f517da](https://github.com/winstonyli/manifold/commit/47f517da)).
- Stop Back or Forward with no history ending a page's asks on WebView2, WebKit and Servo ([c3fd83e9](https://github.com/winstonyli/manifold/commit/c3fd83e9)).

### Internal

- Delete note text written for file asks once it is a day old, at startup and on each note answer ([e4d5f6f3](https://github.com/winstonyli/manifold/commit/e4d5f6f3)).
- Run the gate's `asks` stage on WebView2 and CEF with one page per kind, a fake camera on both engines and a check that a capture's stream starts ([f6c92855](https://github.com/winstonyli/manifold/commit/f6c92855), [49d29349](https://github.com/winstonyli/manifold/commit/49d29349), [56dc3f29](https://github.com/winstonyli/manifold/commit/56dc3f29)).

## 0.13.0 - 2026-12-17

*View protocol 16 -> 20: a 0.12 host does not start with this build (the app names which side to rebuild), and the hosts in the release match; session store format unchanged (journal 4).*

### Changed

- **Breaking:** View protocol 16 -> 20: seed, pull and pulled carry JSON bodies with a `Seeded` ack (17); a pull answer carries the top frame's storage, a seed writes it, and `OpenBrowser` opens a browser on a CEF host's shared process (18); passkey asks, answers and signals (19); IndexedDB rides a pull's storage (20) ([e3782f8c](https://github.com/winstonyli/manifold/commit/e3782f8c), [d3aae500](https://github.com/winstonyli/manifold/commit/d3aae500), [94b2fd7b](https://github.com/winstonyli/manifold/commit/94b2fd7b), [438d152a](https://github.com/winstonyli/manifold/commit/438d152a)).
- Rename a jar's Clear Cookies to Clear Site Data, with new confirm text: it also wipes the jar's engine storage and any storage carried for its tabs, and keeps its passkeys; Make Ephemeral starts a fresh profile generation so old storage cannot come back ([23a2b6b5](https://github.com/winstonyli/manifold/commit/23a2b6b5), [6fdbbd98](https://github.com/winstonyli/manifold/commit/6fdbbd98)).
- Wait up to 3 s (was 2 s) for a host's last pull before a sleep or an engine or jar swap goes ahead, so a slow answer's storage still lands ([3b1daeab](https://github.com/winstonyli/manifold/commit/3b1daeab)).

### Added

- Keep a WebView2 page's site data (localStorage, sign-ins, cache up to 64 MB) in a persistent profile per saved jar, shared by the jar's tabs, so it survives closing and reopening a tab, a restart, a crash or a kill; permission requests are not saved, and an ephemeral jar stays private ([d03186c8](https://github.com/winstonyli/manifold/commit/d03186c8), [216b61f4](https://github.com/winstonyli/manifold/commit/216b61f4), [b4a9649f](https://github.com/winstonyli/manifold/commit/b4a9649f), [d2f3932b](https://github.com/winstonyli/manifold/commit/d2f3932b), [d0e485d2](https://github.com/winstonyli/manifold/commit/d0e485d2), [e3782f8c](https://github.com/winstonyli/manifold/commit/e3782f8c)).
- Say once in a toast when another Manifold already holds the site data, whose tabs then run private ([23a2b6b5](https://github.com/winstonyli/manifold/commit/23a2b6b5)).
- Give each saved jar one CEF host process on its own folder (`site-data/cef/<jar>-<gen>`), shared by every CEF tab on the jar, so a CEF tab's browsing data persists with its jar instead of living in memory; the last tab's close ends the process, and a crash restarts it without opening the folder twice ([1331f1db](https://github.com/winstonyli/manifold/commit/1331f1db), [439d14c6](https://github.com/winstonyli/manifold/commit/439d14c6), [b4d31b68](https://github.com/winstonyli/manifold/commit/b4d31b68), [7bda0ce6](https://github.com/winstonyli/manifold/commit/7bda0ce6)).
- Carry a tab's localStorage and sessionStorage with its jar's cookies when it swaps engines, and its sessionStorage across a sleep and a quit, within the same jar and sign-in generation (kept in the jar's protected file, never for an ephemeral jar), so a page that keeps its sign-in in storage, such as Discord, stays signed in: WebView2 and CEF read the top frame's storage in an isolated world the page cannot hide it from, write it before the site's scripts in the first real document only, and answer with cookies alone if the read takes over 500 ms (2 s for a swap's, which also reads IndexedDB) ([4223655f](https://github.com/winstonyli/manifold/commit/4223655f), [de12b2af](https://github.com/winstonyli/manifold/commit/de12b2af), [ea0a906e](https://github.com/winstonyli/manifold/commit/ea0a906e), [86b9529e](https://github.com/winstonyli/manifold/commit/86b9529e), [b8a962e3](https://github.com/winstonyli/manifold/commit/b8a962e3), [6caa0ea0](https://github.com/winstonyli/manifold/commit/6caa0ea0), [86e6c86e](https://github.com/winstonyli/manifold/commit/86e6c86e), [8f449783](https://github.com/winstonyli/manifold/commit/8f449783), [6fdbbd98](https://github.com/winstonyli/manifold/commit/6fdbbd98)).
- Carry a tab's IndexedDB databases too when it swaps engines, kept through a host restart mid-swap, and name in a toast at the swap's landing any database that stayed behind ([fe2daee0](https://github.com/winstonyli/manifold/commit/fe2daee0), [438d152a](https://github.com/winstonyli/manifold/commit/438d152a), [ce968267](https://github.com/winstonyli/manifold/commit/ce968267), [443b59af](https://github.com/winstonyli/manifold/commit/443b59af), [62776635](https://github.com/winstonyli/manifold/commit/62776635), [dd6ef7cc](https://github.com/winstonyli/manifold/commit/dd6ef7cc), [1ba3f87d](https://github.com/winstonyli/manifold/commit/1ba3f87d), [51d79b1b](https://github.com/winstonyli/manifold/commit/51d79b1b), [c00b4df3](https://github.com/winstonyli/manifold/commit/c00b4df3), [f54edbd8](https://github.com/winstonyli/manifold/commit/f54edbd8)).
- Create and use passkeys in pages on WebView2 and CEF, kept per jar: the app answers a page's WebAuthn create and get with its own ES256 passkeys (no attestation) in place of the engine's authenticator, confirms each in a modal that ignores input for its first 500 ms, asks Windows Hello unless the page discourages user verification (a cancelled Hello refuses the request), refuses an opaque-origin document or hostile frame with `NotAllowedError`, and lets pages update or hide passkeys through the WebAuthn signal APIs; a jar keeps its passkeys through Clear Site Data, an ephemeral jar forgets them, and a failed delete or rewrite shows a toast ([94b2fd7b](https://github.com/winstonyli/manifold/commit/94b2fd7b), [36fc7bad](https://github.com/winstonyli/manifold/commit/36fc7bad), [2dbfaa18](https://github.com/winstonyli/manifold/commit/2dbfaa18), [52e305eb](https://github.com/winstonyli/manifold/commit/52e305eb), [3dec3e13](https://github.com/winstonyli/manifold/commit/3dec3e13), [ad936499](https://github.com/winstonyli/manifold/commit/ad936499), [8af89ef1](https://github.com/winstonyli/manifold/commit/8af89ef1), [80f96d01](https://github.com/winstonyli/manifold/commit/80f96d01), [d1d5aaff](https://github.com/winstonyli/manifold/commit/d1d5aaff), [d50ebbb2](https://github.com/winstonyli/manifold/commit/d50ebbb2), [7bf35be3](https://github.com/winstonyli/manifold/commit/7bf35be3), [f8f44ca7](https://github.com/winstonyli/manifold/commit/f8f44ca7), [8df02e07](https://github.com/winstonyli/manifold/commit/8df02e07)).

### Fixed

- Stop closing one private WebView2 tab from ending its sibling private tabs' pages, and stop a private tab falling back to the shared profile when the runtime cannot open it privately ([391ee5a3](https://github.com/winstonyli/manifold/commit/391ee5a3), [89b443c0](https://github.com/winstonyli/manifold/commit/89b443c0)).
- Fix a CEF tab ignoring clicks, such as on a `<select>`, after a resize, by asking CEF for the paint the input gate waits for ([c958d847](https://github.com/winstonyli/manifold/commit/c958d847)).
- Fix a CEF tab holding an iframe that reloads never showing its first frame ([f8919798](https://github.com/winstonyli/manifold/commit/f8919798)).
- Fire keypress and `<select>` type-ahead when typing on a WebView2 page that is not lifted (split view, before the first frame, an inactive app) ([f69a3be8](https://github.com/winstonyli/manifold/commit/f69a3be8)).
- Fetch the page on a WebView2 Reload made before the tab's first load has committed, instead of fetching nothing new ([7862d65c](https://github.com/winstonyli/manifold/commit/7862d65c)).
- Show about:blank as a WebView2 tab's url when a typed url is rejected, instead of leaving the tab on "not a url" ([9166e6e8](https://github.com/winstonyli/manifold/commit/9166e6e8)).
- Close an open `<select>` list when the element is clicked again, as a browser does ([8b37d73e](https://github.com/winstonyli/manifold/commit/8b37d73e)).
- Keep a Space typed within a second of a character in a `<select>`'s type-ahead search as part of the search instead of opening the list ([ac8b73d9](https://github.com/winstonyli/manifold/commit/ac8b73d9)).
- Stop a WebView2 page's own `postMessage` from opening a `<select>` list without a user gesture ([ac8b73d9](https://github.com/winstonyli/manifold/commit/ac8b73d9)).
- Withdraw an open `<select>` list or page dialog when the WebView2 browser or the page's or a frame's renderer process exits, instead of leaving it over a dead page ([ccf0537d](https://github.com/winstonyli/manifold/commit/ccf0537d)).
- Keep a long card note inside its card: a shown note is clipped to the card and an edited one scrolls with the caret ([7f7996d3](https://github.com/winstonyli/manifold/commit/7f7996d3)).
- Open the folder a failed download's tooltip names when its card is clicked, or say in a toast that the folder is gone, instead of trying to reveal a file that never landed ([e384f2b2](https://github.com/winstonyli/manifold/commit/e384f2b2)).

### Internal

- End every host on a reaper thread that takes a last cookie pull, which quit waits for ([6382d0ba](https://github.com/winstonyli/manifold/commit/6382d0ba)).
- Log each tab's host to its own file per Manifold process (`manifold-<tab>-<pid>.log`), so two Manifolds on one document no longer read each other's host log ([f62ae5fb](https://github.com/winstonyli/manifold/commit/f62ae5fb)).

## 0.12.1 - 2026-12-03

*The first release of 0.12: v0.12.0 has no release because its build failed on the CI runner; this build has the same app and formats (view protocol 16, journal 4).*

### Internal

- Build releases and CI on the `windows-2022` runner (Visual Studio 2022) instead of `windows-latest`, whose Visual Studio 2026 headers need Clang 22 and broke the Servo host's build ([12a6b82e](https://github.com/winstonyli/manifold/commit/12a6b82e)).

## 0.12.0 - 2026-12-03

*View protocol 13 -> 16: a 0.11.0 host does not start with this build (the app names which side to rebuild); the hosts in the release match. Session store format unchanged (journal 4).*

### Changed

- **Breaking:** View protocol 13 -> 16: a host reports a page's dialogs and `<select>` lists as asks the app answers, and the page-state query carries a `beforeunload` guard (14); a page dialog carries the origin of the frame that raised it (15); nine more `KeyCode`s (F1, F2, F5, F12, `=`, `-`, numpad `+`, `-`, `0`), a shared table of the app's key chords, and `Window`, `AppKey` and `ForegroundToApp` (16) ([c5c74255](https://github.com/winstonyli/manifold/commit/c5c74255), [38386e9d](https://github.com/winstonyli/manifold/commit/38386e9d), [045cd928](https://github.com/winstonyli/manifold/commit/045cd928), [b9c3c799](https://github.com/winstonyli/manifold/commit/b9c3c799), [e1c340f7](https://github.com/winstonyli/manifold/commit/e1c340f7), [b9718427](https://github.com/winstonyli/manifold/commit/b9718427)).
- Host each WebView2 tab on Windows in a window the app owns and lifts over the focused tab's pane (no taskbar button, click-through where the app draws menus and popups over the page, parked off-screen otherwise); input-method candidates stay on the page, and the page's scale follows the app's display scale ([86fabfc1](https://github.com/winstonyli/manifold/commit/86fabfc1), [1d3f9066](https://github.com/winstonyli/manifold/commit/1d3f9066), [dd41ac5a](https://github.com/winstonyli/manifold/commit/dd41ac5a), [2996f79d](https://github.com/winstonyli/manifold/commit/2996f79d), [11ec6c9f](https://github.com/winstonyli/manifold/commit/11ec6c9f), [4dddd586](https://github.com/winstonyli/manifold/commit/4dddd586), [181c14b6](https://github.com/winstonyli/manifold/commit/181c14b6)).
- Hand the keyboard between the app and a WebView2 page by one rule: the page hands the foreground back only while it or a window the app owns is in front, so Alt+Tab is not interrupted; an open Ctrl+K palette keeps the keyboard with the app; the app never hands the foreground to the page while the Windows key or Alt is held, and a Windows key pressed in the page hands it to the app; and no modifier key stays held after the foreground moves ([7fa2068a](https://github.com/winstonyli/manifold/commit/7fa2068a), [b8f74e7f](https://github.com/winstonyli/manifold/commit/b8f74e7f), [7d8e4e6c](https://github.com/winstonyli/manifold/commit/7d8e4e6c), [2582804c](https://github.com/winstonyli/manifold/commit/2582804c), [0e89a02a](https://github.com/winstonyli/manifold/commit/0e89a02a), [3483e1ca](https://github.com/winstonyli/manifold/commit/3483e1ca), [689b6d83](https://github.com/winstonyli/manifold/commit/689b6d83), [a164e338](https://github.com/winstonyli/manifold/commit/a164e338)).
- Keep the app's shortcuts (F1, F2, F5, F12, Ctrl+=, Ctrl+-, the numpad zoom keys and the rest) with the app while a WebView2 page has the keyboard, with the browser's own accelerators off: a chord never reaches the page or leaves a key-up behind, the app takes the keyboard back only when the chord opens a field or dialog, and a chord follows the keyboard layout's character (Ctrl+Z on AZERTY is undo) ([8ea563eb](https://github.com/winstonyli/manifold/commit/8ea563eb), [faf296f9](https://github.com/winstonyli/manifold/commit/faf296f9), [821b347c](https://github.com/winstonyli/manifold/commit/821b347c), [22526f7e](https://github.com/winstonyli/manifold/commit/22526f7e), [b9c3c799](https://github.com/winstonyli/manifold/commit/b9c3c799), [b9718427](https://github.com/winstonyli/manifold/commit/b9718427)).
- Take the app's active state from the Windows foreground window, so a click on a page or a Ctrl+click's new tab leaves the app active instead of flickering its title bar ([4af530c9](https://github.com/winstonyli/manifold/commit/4af530c9), [1d77ece1](https://github.com/winstonyli/manifold/commit/1d77ece1), [ca6b2d68](https://github.com/winstonyli/manifold/commit/ca6b2d68), [7e77fdf1](https://github.com/winstonyli/manifold/commit/7e77fdf1), [91d8162c](https://github.com/winstonyli/manifold/commit/91d8162c)).
- Replace the OS title bar with minimize, maximize and close buttons at the right end of the toolbar row: drag the empty toolbar, double-click it to maximize, and resize from any edge, with Aero Snap and the Windows 11 snap-layouts flyout on Windows (no system border there on Windows 11) and drag, double-click and edge resize on Linux; a press on the frame closes open menus and popups ([0ed46bb9](https://github.com/winstonyli/manifold/commit/0ed46bb9), [ec5ba6f3](https://github.com/winstonyli/manifold/commit/ec5ba6f3), [195fc41b](https://github.com/winstonyli/manifold/commit/195fc41b), [951e821c](https://github.com/winstonyli/manifold/commit/951e821c), [901adb77](https://github.com/winstonyli/manifold/commit/901adb77), [3a1c9462](https://github.com/winstonyli/manifold/commit/3a1c9462), [637c353a](https://github.com/winstonyli/manifold/commit/637c353a), [8ac69c7e](https://github.com/winstonyli/manifold/commit/8ac69c7e), [779015aa](https://github.com/winstonyli/manifold/commit/779015aa), [11f2264c](https://github.com/winstonyli/manifold/commit/11f2264c), [944484c0](https://github.com/winstonyli/manifold/commit/944484c0), [cce592c0](https://github.com/winstonyli/manifold/commit/cce592c0)).

### Added

- Draw a page's alert, confirm, prompt and leave-page dialogs in the app over the tab's pane on WebView2, CEF, Servo and WebKitGTK, answered with Enter or a click: a long message scrolls inside the pane, clicks and typing don't reach the page behind a dialog, a dialog on a hidden tab waits until the tab is shown, and navigating or closing the tab ends it with its default answer ([a382fe8b](https://github.com/winstonyli/manifold/commit/a382fe8b), [ffa5dcbb](https://github.com/winstonyli/manifold/commit/ffa5dcbb), [4f62c703](https://github.com/winstonyli/manifold/commit/4f62c703), [f3709621](https://github.com/winstonyli/manifold/commit/f3709621), [1d5e2b2e](https://github.com/winstonyli/manifold/commit/1d5e2b2e), [70a3adca](https://github.com/winstonyli/manifold/commit/70a3adca), [29c79b79](https://github.com/winstonyli/manifold/commit/29c79b79), [2aceb9ef](https://github.com/winstonyli/manifold/commit/2aceb9ef), [d034e8a7](https://github.com/winstonyli/manifold/commit/d034e8a7), [95a6b33d](https://github.com/winstonyli/manifold/commit/95a6b33d), [9547840a](https://github.com/winstonyli/manifold/commit/9547840a), [e6fec47d](https://github.com/winstonyli/manifold/commit/e6fec47d), [ae85eea2](https://github.com/winstonyli/manifold/commit/ae85eea2), [78c367d4](https://github.com/winstonyli/manifold/commit/78c367d4)).
- Title a dialog from another origin's frame "An embedded page at <host> says" on WebView2 and CEF (Servo and WebKitGTK name the tab's page) ([045cd928](https://github.com/winstonyli/manifold/commit/045cd928), [1d30c621](https://github.com/winstonyli/manifold/commit/1d30c621)).
- Draw a page's `<select>` list in the app and apply the pick to the page on WebView2, CEF, Servo and WebKitGTK, including inside frames on WebView2 and CEF; a list for an element outside the pane is cancelled, and a pick that arrives after the page navigated is ignored ([152dab64](https://github.com/winstonyli/manifold/commit/152dab64), [6ae287bc](https://github.com/winstonyli/manifold/commit/6ae287bc), [2aceb9ef](https://github.com/winstonyli/manifold/commit/2aceb9ef), [ee6f3e80](https://github.com/winstonyli/manifold/commit/ee6f3e80), [9d2e8de1](https://github.com/winstonyli/manifold/commit/9d2e8de1), [83e2788d](https://github.com/winstonyli/manifold/commit/83e2788d), [29c79b79](https://github.com/winstonyli/manifold/commit/29c79b79), [1d5e2b2e](https://github.com/winstonyli/manifold/commit/1d5e2b2e), [70a3adca](https://github.com/winstonyli/manifold/commit/70a3adca), [ae85eea2](https://github.com/winstonyli/manifold/commit/ae85eea2), [78c367d4](https://github.com/winstonyli/manifold/commit/78c367d4)).
- Ask Leave or Stay before closing a tab, or a group or selection holding one, whose page has a `beforeunload` guard: guarded tabs are asked one at a time, and Stay abandons the whole close ([38386e9d](https://github.com/winstonyli/manifold/commit/38386e9d), [a382fe8b](https://github.com/winstonyli/manifold/commit/a382fe8b), [ba3b1489](https://github.com/winstonyli/manifold/commit/ba3b1489), [c36da1ea](https://github.com/winstonyli/manifold/commit/c36da1ea)).
- Kill a WebView2 host that stops answering its window and restart its tab, so a hung host cannot freeze the app's minimize ([860a146f](https://github.com/winstonyli/manifold/commit/860a146f)).

### Fixed

- Select the address bar's text when Ctrl+L focuses it, so typing replaces the url instead of appending to it ([da70f1c5](https://github.com/winstonyli/manifold/commit/da70f1c5)).
- Show a reason instead of a panic when the WebView2 host cannot create its window, composition target or page settings at startup, for example because the WebView2 runtime is damaged ([5e9599fc](https://github.com/winstonyli/manifold/commit/5e9599fc)).

### Internal

- Add gate stages `asks` (page dialogs, `beforeunload`, `<select>` and frame dialogs on all four engines) and `frame` (the Windows window frame's hit tests, maximize and restore, border, and popups a maximize press closes), both in `gate all` ([f3709621](https://github.com/winstonyli/manifold/commit/f3709621), [ee6f3e80](https://github.com/winstonyli/manifold/commit/ee6f3e80), [80c2070c](https://github.com/winstonyli/manifold/commit/80c2070c), [88236555](https://github.com/winstonyli/manifold/commit/88236555), [7b3470b8](https://github.com/winstonyli/manifold/commit/7b3470b8), [e7cccf1e](https://github.com/winstonyli/manifold/commit/e7cccf1e), [f20f4391](https://github.com/winstonyli/manifold/commit/f20f4391), [3a1c9462](https://github.com/winstonyli/manifold/commit/3a1c9462), [a0ebf6af](https://github.com/winstonyli/manifold/commit/a0ebf6af), [978d1bc4](https://github.com/winstonyli/manifold/commit/978d1bc4)).
- Add a gate `native` stage, outside `gate all`, that drives the real desktop with real input (window frame, and keyboard and pointer hand-over to a lifted page) on a desktop switched to the screen with a watchdog, voided by any real key or mouse move; a stage with skipped cases ends as skipped (exit 3) ([0e4be313](https://github.com/winstonyli/manifold/commit/0e4be313), [587fd959](https://github.com/winstonyli/manifold/commit/587fd959), [dcec9f23](https://github.com/winstonyli/manifold/commit/dcec9f23), [96d0129d](https://github.com/winstonyli/manifold/commit/96d0129d), [f1f8d870](https://github.com/winstonyli/manifold/commit/f1f8d870), [49c8a529](https://github.com/winstonyli/manifold/commit/49c8a529), [b1878a26](https://github.com/winstonyli/manifold/commit/b1878a26), [7a0c2af1](https://github.com/winstonyli/manifold/commit/7a0c2af1), [403851c0](https://github.com/winstonyli/manifold/commit/403851c0), [9876eb0b](https://github.com/winstonyli/manifold/commit/9876eb0b), [988812a9](https://github.com/winstonyli/manifold/commit/988812a9), [13dd685e](https://github.com/winstonyli/manifold/commit/13dd685e), [a58578a3](https://github.com/winstonyli/manifold/commit/a58578a3), [ef015db2](https://github.com/winstonyli/manifold/commit/ef015db2), [45aa4642](https://github.com/winstonyli/manifold/commit/45aa4642), [ce35f45a](https://github.com/winstonyli/manifold/commit/ce35f45a), [a3c93296](https://github.com/winstonyli/manifold/commit/a3c93296), [b48324d9](https://github.com/winstonyli/manifold/commit/b48324d9), [84347394](https://github.com/winstonyli/manifold/commit/84347394), [b7247c4e](https://github.com/winstonyli/manifold/commit/b7247c4e), [fa6439bd](https://github.com/winstonyli/manifold/commit/fa6439bd), [43bf60e2](https://github.com/winstonyli/manifold/commit/43bf60e2), [46c8c811](https://github.com/winstonyli/manifold/commit/46c8c811), [9f015622](https://github.com/winstonyli/manifold/commit/9f015622), [af0131b9](https://github.com/winstonyli/manifold/commit/af0131b9)).
- Share one ask table between the four hosts, keep each tab's page asks in the app, and let a host's messages queue without limit so an engine's pipe write never waits ([b761103a](https://github.com/winstonyli/manifold/commit/b761103a), [c5c74255](https://github.com/winstonyli/manifold/commit/c5c74255), [e4d3ff56](https://github.com/winstonyli/manifold/commit/e4d3ff56)).
- Fail `cargo unit` on a drawing call outside an egui area (a lifted page would cover it) and on a window call made off the native host's call thread; test the window-call mailbox and the hand-over guard ([0e4be313](https://github.com/winstonyli/manifold/commit/0e4be313), [587fd959](https://github.com/winstonyli/manifold/commit/587fd959), [8b602294](https://github.com/winstonyli/manifold/commit/8b602294), [97d9162e](https://github.com/winstonyli/manifold/commit/97d9162e)).
- Add native-hosting probe scripts (`lift.ps1`, `g2checks.ps1`), `keylat.ps1` options `-PresentMon`, `-ClientSize` and `-HostPixel`, and trace foreground, keyboard, modifier and input-method events under `MANIFOLD_TRACE` ([9826c584](https://github.com/winstonyli/manifold/commit/9826c584), [f1285cd2](https://github.com/winstonyli/manifold/commit/f1285cd2), [2f1fbe19](https://github.com/winstonyli/manifold/commit/2f1fbe19), [913faedf](https://github.com/winstonyli/manifold/commit/913faedf), [f8663e2d](https://github.com/winstonyli/manifold/commit/f8663e2d), [93a9ef70](https://github.com/winstonyli/manifold/commit/93a9ef70), [8345713a](https://github.com/winstonyli/manifold/commit/8345713a), [69b7d7a1](https://github.com/winstonyli/manifold/commit/69b7d7a1), [b8f7ab88](https://github.com/winstonyli/manifold/commit/b8f7ab88), [5fe0fafa](https://github.com/winstonyli/manifold/commit/5fe0fafa), [fbac7f5f](https://github.com/winstonyli/manifold/commit/fbac7f5f), [79137ddd](https://github.com/winstonyli/manifold/commit/79137ddd), [78358cc9](https://github.com/winstonyli/manifold/commit/78358cc9), [46432694](https://github.com/winstonyli/manifold/commit/46432694), [fe7957a6](https://github.com/winstonyli/manifold/commit/fe7957a6), [71efdd84](https://github.com/winstonyli/manifold/commit/71efdd84), [4b60d429](https://github.com/winstonyli/manifold/commit/4b60d429), [7f3692b8](https://github.com/winstonyli/manifold/commit/7f3692b8), [bec41793](https://github.com/winstonyli/manifold/commit/bec41793), [2eacb214](https://github.com/winstonyli/manifold/commit/2eacb214), [97fba3c0](https://github.com/winstonyli/manifold/commit/97fba3c0), [5183ed4b](https://github.com/winstonyli/manifold/commit/5183ed4b), [330030cb](https://github.com/winstonyli/manifold/commit/330030cb)).

## 0.11.0 - 2026-11-15

*View protocol 8 -> 13: a 0.10.0 host does not start with this build (the app names which side to rebuild); the hosts in the release match. Session store format unchanged (journal 4); a session saved by 0.10.0 loses its pins once, and its camera and Collapse Groups toggle reset once.*

### Changed

- **Breaking:** View protocol 8 -> 13: `StateSnapshot` carries nothing and `TabState` is gone (9), wheel input is a `ScrollDelta` in notches or touchpad pixels instead of the app's pre-scaled lines (10), `MouseMove` carries the held buttons (11), a host reports the page's cursor and takes a `PointerCancel` (12), and a `ReenterMove` (13) ([3d9dbe46](https://github.com/winstonyli/manifold/commit/3d9dbe46), [f32ba0bb](https://github.com/winstonyli/manifold/commit/f32ba0bb), [a5c13672](https://github.com/winstonyli/manifold/commit/a5c13672), [00847119](https://github.com/winstonyli/manifold/commit/00847119), [156092ab](https://github.com/winstonyli/manifold/commit/156092ab)).
- Update the Servo host from Servo 0.5 to 0.8 ([52c899fc](https://github.com/winstonyli/manifold/commit/52c899fc)).
- Send a typed url, Back or Forward on Servo to the view already shown unless a load may still be pending there, and otherwise to a new hidden view that replaces it once it commits, so a dropped load no longer leaves the tab on the old page ([b3c25eca](https://github.com/winstonyli/manifold/commit/b3c25eca), [69bdd82b](https://github.com/winstonyli/manifold/commit/69bdd82b), [c7f4e4b1](https://github.com/winstonyli/manifold/commit/c7f4e4b1), [879f6fdc](https://github.com/winstonyli/manifold/commit/879f6fdc)).
- Scroll 100 CSS px for one wheel notch on WebView2, CEF and Servo, as in Edge (it was 16-20 px), and scroll WebView2 sideways in the right direction ([f32ba0bb](https://github.com/winstonyli/manifold/commit/f32ba0bb), [147dc51e](https://github.com/winstonyli/manifold/commit/147dc51e)).
- Wake the WebView2, CEF and Servo hosts when there is work instead of polling on a timer, so an idle host stops polling and a message is answered at once (WebKitGTK still polls) ([c9e49982](https://github.com/winstonyli/manifold/commit/c9e49982), [b8bc160f](https://github.com/winstonyli/manifold/commit/b8bc160f), [560b4c47](https://github.com/winstonyli/manifold/commit/560b4c47), [d0e1ce9b](https://github.com/winstonyli/manifold/commit/d0e1ce9b)).
- Stop rendering a hidden WebView2 or Servo tab and send no frames from any hidden host ([2afa4402](https://github.com/winstonyli/manifold/commit/2afa4402), [3584b6e2](https://github.com/winstonyli/manifold/commit/3584b6e2), [a9c6018d](https://github.com/winstonyli/manifold/commit/a9c6018d)).
- Send the held buttons with every move to a page, so a drag with any button selects or drags on WebView2, CEF, Servo and WebKitGTK; a press stays with its page until its buttons come up, wherever they are released ([a5c13672](https://github.com/winstonyli/manifold/commit/a5c13672), [98bc2967](https://github.com/winstonyli/manifold/commit/98bc2967), [828f3c26](https://github.com/winstonyli/manifold/commit/828f3c26), [a9d607ca](https://github.com/winstonyli/manifold/commit/a9d607ca)).
- Hold a card where you drop or pin it: a stored anchor replaces the pinned flag, so the card stays put when the graph re-settles; moving a card to another group releases its drop, and undo restores anchors ([a524e109](https://github.com/winstonyli/manifold/commit/a524e109), [5a1f4e21](https://github.com/winstonyli/manifold/commit/5a1f4e21), [c67c9b4f](https://github.com/winstonyli/manifold/commit/c67c9b4f), [25dfe1ff](https://github.com/winstonyli/manifold/commit/25dfe1ff)).
- Keep a camera and a Collapse Groups toggle for each group, and return to them when you switch levels ([6c0706ac](https://github.com/winstonyli/manifold/commit/6c0706ac), [3b8d03ea](https://github.com/winstonyli/manifold/commit/3b8d03ea), [c3061a64](https://github.com/winstonyli/manifold/commit/c3061a64)).
- Run each WebView2 manifold in its own user-data folder under the profile, so two instances no longer clash and the data stays in the profile ([c20fa7af](https://github.com/winstonyli/manifold/commit/c20fa7af)).

### Added

- Show the page's cursor over a web tab on all four engines, and update the page's hover and cursor when the pointer comes back to it after a focus change, a navigation or a hidden tab ([00847119](https://github.com/winstonyli/manifold/commit/00847119), [79778319](https://github.com/winstonyli/manifold/commit/79778319), [e4099d7a](https://github.com/winstonyli/manifold/commit/e4099d7a), [33519eeb](https://github.com/winstonyli/manifold/commit/33519eeb), [1a8e1143](https://github.com/winstonyli/manifold/commit/1a8e1143), [86d975b1](https://github.com/winstonyli/manifold/commit/86d975b1), [926591b1](https://github.com/winstonyli/manifold/commit/926591b1), [0d88d0a9](https://github.com/winstonyli/manifold/commit/0d88d0a9), [960d6d3f](https://github.com/winstonyli/manifold/commit/960d6d3f)).
- Add Tidy (toolbar and omnibar): it lets dropped cards move again, and pins stay (one undo step) ([189abdbd](https://github.com/winstonyli/manifold/commit/189abdbd), [b0bee97a](https://github.com/winstonyli/manifold/commit/b0bee97a)).
- Pull the camera to a new card, tab or imported group, and place a card with no position at the centre of the view ([f51e5a2e](https://github.com/winstonyli/manifold/commit/f51e5a2e), [cd0c1d6c](https://github.com/winstonyli/manifold/commit/cd0c1d6c), [b82fb44c](https://github.com/winstonyli/manifold/commit/b82fb44c)).
- Cancel a download that receives no byte for 60 s and show it as failed, on WebView2, CEF and WebKit ([b80a815b](https://github.com/winstonyli/manifold/commit/b80a815b)).

### Removed

- Remove Arrange by topic (toolbar button and omnibar command); Suggest groups stays ([b0bee97a](https://github.com/winstonyli/manifold/commit/b0bee97a)).

### Fixed

- End a page's press or drag when the window loses focus, the app takes the pointer or the tab goes, instead of leaving a button held, and keep a page drag from hanging a WebView2 tab ([2954b697](https://github.com/winstonyli/manifold/commit/2954b697), [98bc2967](https://github.com/winstonyli/manifold/commit/98bc2967), [81eeca91](https://github.com/winstonyli/manifold/commit/81eeca91), [d8366331](https://github.com/winstonyli/manifold/commit/d8366331)).
- Keep a zoom made while the camera glides, instead of losing it or jumping back for a frame ([d37b98de](https://github.com/winstonyli/manifold/commit/d37b98de), [1b5eefc6](https://github.com/winstonyli/manifold/commit/1b5eefc6)).
- Keep the trail and history right when a page redirects, a download or 204 answers a move, a page navigates itself or an engine is replaced: no row for a page a tab never reached, a row for a typed first page, and no fork on a slow first report ([86d94894](https://github.com/winstonyli/manifold/commit/86d94894), [c365415c](https://github.com/winstonyli/manifold/commit/c365415c), [4bba1765](https://github.com/winstonyli/manifold/commit/4bba1765), [fcde1f23](https://github.com/winstonyli/manifold/commit/fcde1f23), [cb8663b0](https://github.com/winstonyli/manifold/commit/cb8663b0)).
- Show and share the page a tab is still on when a move gets no report (a download or a 204), and treat a typed url as a pending move like Back and Forward, so a page still loading is no longer rewritten into the typed one ([58517304](https://github.com/winstonyli/manifold/commit/58517304), [77898981](https://github.com/winstonyli/manifold/commit/77898981)).
- Keep a late report of an old page from moving the trail after a Back, Forward or typed url, including on Servo ([2b8525f4](https://github.com/winstonyli/manifold/commit/2b8525f4), [d3a13531](https://github.com/winstonyli/manifold/commit/d3a13531), [0dd8f6c6](https://github.com/winstonyli/manifold/commit/0dd8f6c6), [e029e441](https://github.com/winstonyli/manifold/commit/e029e441)).
- Read a new browser's first report as loading, so a redirected page restarted by a swap rewrites its entry instead of forking ([ed765fb7](https://github.com/winstonyli/manifold/commit/ed765fb7)).
- Restart an engine swap at the page the tab is on, and send a pending navigation report before the state the swap restarts from, so a swap no longer restarts a tab one page behind or ahead ([1080e55d](https://github.com/winstonyli/manifold/commit/1080e55d), [3f0ee0ca](https://github.com/winstonyli/manifold/commit/3f0ee0ca)).
- Fix WebView2 navigation: report a url when a document commits, reload the first url, stop before Back only while a navigation is loading, and drop a cancelled first load's `about:blank` ([3b2932f6](https://github.com/winstonyli/manifold/commit/3b2932f6), [c22043b3](https://github.com/winstonyli/manifold/commit/c22043b3), [65293d3c](https://github.com/winstonyli/manifold/commit/65293d3c)).
- Wait up to 60 s for a WebView2 profile that is still closing, instead of failing to start the host ([4a2dd392](https://github.com/winstonyli/manifold/commit/4a2dd392)).
- Keep Ctrl+L or the address-bar action from being lost during the open-card transition ([5e8792c3](https://github.com/winstonyli/manifold/commit/5e8792c3)).
- Open a new note that lands out of view, with the keyboard and the camera on it, instead of losing it; end the edit of a drawn note box that has no keyboard ([c9caa40e](https://github.com/winstonyli/manifold/commit/c9caa40e), [9f8515b0](https://github.com/winstonyli/manifold/commit/9f8515b0)).
- Stop a tab whose loaded page never paints (CEF after a first load that answers 204) from rendering in the background and spinning for good: it settles 3 s after its load ends ([04dc2ae8](https://github.com/winstonyli/manifold/commit/04dc2ae8)).
- Let Tab leave the cards for the toolbar even when a card is raised ([8e2e762d](https://github.com/winstonyli/manifold/commit/8e2e762d)).
- Land Ctrl+T's tab in the level being viewed, and a duplicated tab beside its original ([9c75c957](https://github.com/winstonyli/manifold/commit/9c75c957), [f811c23a](https://github.com/winstonyli/manifold/commit/f811c23a)).

### Internal

- Add `loads` (18 cases of typed, Back and Forward loads), `hostrate` (frame rate, polls and CPU per phase), `key` order and Servo key checks, and a stale-host stop to the gate; run gate and shot instances offline, each with its own proxy; and make shots wait on what they show ([33421690](https://github.com/winstonyli/manifold/commit/33421690), [cd968660](https://github.com/winstonyli/manifold/commit/cd968660), [bbf5be39](https://github.com/winstonyli/manifold/commit/bbf5be39), [384b2b7f](https://github.com/winstonyli/manifold/commit/384b2b7f), [eac3d9a5](https://github.com/winstonyli/manifold/commit/eac3d9a5), [eb90e522](https://github.com/winstonyli/manifold/commit/eb90e522), [d21922bd](https://github.com/winstonyli/manifold/commit/d21922bd), [3f4876e7](https://github.com/winstonyli/manifold/commit/3f4876e7)).
- Add layout limits that fail on an oversized file, test block or `App` field count, and on a host loop that sleeps, with allowlists that only shrink ([d4c0950b](https://github.com/winstonyli/manifold/commit/d4c0950b), [a0c03601](https://github.com/winstonyli/manifold/commit/a0c03601), [2f5f9181](https://github.com/winstonyli/manifold/commit/2f5f9181)).
- Restructure the app into modules by responsibility (trail, debug, json, view install, settings, sleep, graph UI, links), split the large test blocks into `tests.rs` files, and check per-node `App` state at compile time ([042c3ff2](https://github.com/winstonyli/manifold/commit/042c3ff2), [9c7e80d6](https://github.com/winstonyli/manifold/commit/9c7e80d6), [5946efe0](https://github.com/winstonyli/manifold/commit/5946efe0), [3fa1e301](https://github.com/winstonyli/manifold/commit/3fa1e301)).
- Run the favicon, redirect, PDF and image workers on one self-draining `worker::Pool` with one cancel per node, and keep CEF's pins and tables in `manifold-hosts` ([b52deef0](https://github.com/winstonyli/manifold/commit/b52deef0), [fdd5c8c8](https://github.com/winstonyli/manifold/commit/fdd5c8c8), [ddfd302b](https://github.com/winstonyli/manifold/commit/ddfd302b), [d9486e44](https://github.com/winstonyli/manifold/commit/d9486e44)).
- Name every host environment variable once for the app and its host, and move the view delegate of the Servo host to `views.rs` ([848daa66](https://github.com/winstonyli/manifold/commit/848daa66), [04981745](https://github.com/winstonyli/manifold/commit/04981745)).
- Install Servo's logger, so its errors reach the tab log, and keep a host's exit code (a panic's 101) when its process ends ([a24d0136](https://github.com/winstonyli/manifold/commit/a24d0136), [628f9664](https://github.com/winstonyli/manifold/commit/628f9664)).
- Draw everything on one frame clock that a headless run steps a frame at a time, add the gate's `cursor` stage, have each shot put back the session it changed, and have a timed-out `WAITIDLE` name what it waits on ([28b5a72e](https://github.com/winstonyli/manifold/commit/28b5a72e), [467b335f](https://github.com/winstonyli/manifold/commit/467b335f), [a9312b6d](https://github.com/winstonyli/manifold/commit/a9312b6d), [7d544127](https://github.com/winstonyli/manifold/commit/7d544127), [1519d2ef](https://github.com/winstonyli/manifold/commit/1519d2ef), [bc1c42f8](https://github.com/winstonyli/manifold/commit/bc1c42f8)); log WebView2 process failures, real modifier keys held at a press and new-window requests ([541b925a](https://github.com/winstonyli/manifold/commit/541b925a), [002795bb](https://github.com/winstonyli/manifold/commit/002795bb)).
- Run the gate's stages that launch manifold on their own desktop, so a key held in another app no longer reaches their clicks ([2cbfb4b8](https://github.com/winstonyli/manifold/commit/2cbfb4b8)).

## 0.10.0 - 2026-10-31

*View protocol 6 -> 8: a 0.9.0 host does not start with this build (the app names which side to rebuild); the hosts in the release match. Session store format unchanged (journal 4).*

### Changed

- **Breaking:** View protocol 6 -> 8: every host takes one `HostSettings` (theme and download folder) at spawn and live, and `DownloadFailed` carries a `DownloadFailure` ([947a1c8f](https://github.com/winstonyli/manifold/commit/947a1c8f), [15a6761e](https://github.com/winstonyli/manifold/commit/15a6761e)).
- Stamp every host exe with its protocol number; a host speaking another protocol is Unavailable and names the side to rebuild ([73ca6dea](https://github.com/winstonyli/manifold/commit/73ca6dea), [dc0e5481](https://github.com/winstonyli/manifold/commit/dc0e5481), [436c4253](https://github.com/winstonyli/manifold/commit/436c4253)).
- Move labels into a card pane, one right panel shared with the JSON outline (name, place, jar, links, text); the Label popup and its bar button are gone ([b3bee239](https://github.com/winstonyli/manifold/commit/b3bee239), [bd7dd204](https://github.com/winstonyli/manifold/commit/bd7dd204), [7b866a44](https://github.com/winstonyli/manifold/commit/7b866a44)).
- Describe every engine host by one row in a zero-dependency table, read by the app, the gate and the release ([31651fef](https://github.com/winstonyli/manifold/commit/31651fef), [330d89ee](https://github.com/winstonyli/manifold/commit/330d89ee)).
- Never run a host from a dev build folder in a release ([b649ed23](https://github.com/winstonyli/manifold/commit/b649ed23)).
- Lay the graph out from the document positions and card sizes alone, so it repeats between runs ([4969b539](https://github.com/winstonyli/manifold/commit/4969b539), [dc20e365](https://github.com/winstonyli/manifold/commit/dc20e365)).

### Added

- Inline JSON cards: New JSON, Detach to inline (one undo step), Export JSON, and `Ref` chips that jump to a card ([85f18e80](https://github.com/winstonyli/manifold/commit/85f18e80), [188fec76](https://github.com/winstonyli/manifold/commit/188fec76), [42f0a59f](https://github.com/winstonyli/manifold/commit/42f0a59f), [08b5b2f8](https://github.com/winstonyli/manifold/commit/08b5b2f8)).
- Edit an inline JSON card's values, keys and structure in place, with undo, and search its scalar text ([0d0a6781](https://github.com/winstonyli/manifold/commit/0d0a6781), [7110385b](https://github.com/winstonyli/manifold/commit/7110385b), [bd946910](https://github.com/winstonyli/manifold/commit/bd946910)).
- Add rows for notes, groups, downloads, images, PDFs and JSON cards to the omnibar ([5897e4e6](https://github.com/winstonyli/manifold/commit/5897e4e6)).
- Set the Download folder in Settings (default: your Downloads folder); WebView2, CEF and WebKit save there under one naming rule, and a folder that can't be made says so ([44456fbe](https://github.com/winstonyli/manifold/commit/44456fbe), [deaa73ba](https://github.com/winstonyli/manifold/commit/deaa73ba), [5a134e1c](https://github.com/winstonyli/manifold/commit/5a134e1c), [b64deb11](https://github.com/winstonyli/manifold/commit/b64deb11)).
- Say why a download failed (network, server, folder unusable, disk full, blocked) on the card and in its tooltip, on every engine ([15375d2a](https://github.com/winstonyli/manifold/commit/15375d2a), [773daa55](https://github.com/winstonyli/manifold/commit/773daa55), [8f546254](https://github.com/winstonyli/manifold/commit/8f546254), [e1d38e0e](https://github.com/winstonyli/manifold/commit/e1d38e0e)).
- Carry labels through a group export and Import Group, read same-name labels as one, and undo a label delete in one step ([e92ae801](https://github.com/winstonyli/manifold/commit/e92ae801), [25dbf242](https://github.com/winstonyli/manifold/commit/25dbf242), [f211e760](https://github.com/winstonyli/manifold/commit/f211e760)).
- Keep a pin on every card kind, so a pinned note or group stays pinned after a restart and on other devices ([35edc1c7](https://github.com/winstonyli/manifold/commit/35edc1c7)).

### Fixed

- Show a background tab's card once its page has loaded, instead of spinning forever (a tab opened in the background was hidden before it painted) ([24b9d7e2](https://github.com/winstonyli/manifold/commit/24b9d7e2), [aa526e4f](https://github.com/winstonyli/manifold/commit/aa526e4f)).
- Keep the jar menu's width after a page change at small window sizes ([50950ee7](https://github.com/winstonyli/manifold/commit/50950ee7)).
- Report a WebView2 download whose transfer broke as failed, keep a retry's path, and restart the tab's card instead of adding a second ([e1b52c73](https://github.com/winstonyli/manifold/commit/e1b52c73), [925949de](https://github.com/winstonyli/manifold/commit/925949de)).
- Cancel a refused CEF download instead of saving it in your Downloads folder ([ae6bf81d](https://github.com/winstonyli/manifold/commit/ae6bf81d)).
- Fail a WebKit download that ends short of its promised length, and keep a CEF download's path when Chromium restarts it, so a cut-off transfer shows as failed ([37b55b6e](https://github.com/winstonyli/manifold/commit/37b55b6e)).
- Keep a card at the origin where it is, and re-settle a level when a card changes size ([41ae0a6b](https://github.com/winstonyli/manifold/commit/41ae0a6b), [dc20e365](https://github.com/winstonyli/manifold/commit/dc20e365)).
- Arm the page-text timer on any settled state with no text, so a missed loading edge no longer loses a page's text ([9985cc88](https://github.com/winstonyli/manifold/commit/9985cc88)).
- Read `NETWORK_INVALID_REQUEST` as a failed download, not a network error ([8f3f0727](https://github.com/winstonyli/manifold/commit/8f3f0727)).

### Internal

- Run `download` on WebView2, CEF and WebKit (saved, refused and broken cases), add `shots-aa` (chrome shots repeat pixel for pixel), `layout` width checks and a card-pane `labels` stage to `gate all`, and refactor `App`, the graph, the store and the gate into smaller named parts ([6c95f1e9](https://github.com/winstonyli/manifold/commit/6c95f1e9), [58ed660b](https://github.com/winstonyli/manifold/commit/58ed660b), [fb3fa157](https://github.com/winstonyli/manifold/commit/fb3fa157), [7747af19](https://github.com/winstonyli/manifold/commit/7747af19), [5114d51f](https://github.com/winstonyli/manifold/commit/5114d51f)).
- Share one kill-on-close job module and one `NavState` across the view hosts and the gate, replacing four job copies and three `NavState` copies ([75a12d25](https://github.com/winstonyli/manifold/commit/75a12d25), [f1aedd1c](https://github.com/winstonyli/manifold/commit/f1aedd1c)).
- Frame the gate's work stages in one `run_stage` (logs registered at launch and tailed on failure, failed runs keep their dir) and add `gate kill-check`, which proves a killed manifold or host leaves no process behind ([d3af37ae](https://github.com/winstonyli/manifold/commit/d3af37ae), [b0d6982f](https://github.com/winstonyli/manifold/commit/b0d6982f)).
- Drop dead code (`listen_remote`, `VIEW_TAB_ID`, unused debug rows) and six redundant tests ([8491a372](https://github.com/winstonyli/manifold/commit/8491a372), [c6f6b983](https://github.com/winstonyli/manifold/commit/c6f6b983)).

## 0.9.0 - 2026-10-25

*Session store format 3 -> 4 (journal), view protocol 5 -> 6: older sessions may not load. Export a 0.8.0 session with that build first; `--import-json` brings it back.*

### Changed

- **Breaking:** Journal format 3 -> 4: every field is a path-keyed register, so a card can carry a nested property tree that merges per key ([353113d](https://github.com/winstonyli/manifold/commit/353113d), [a9768fc](https://github.com/winstonyli/manifold/commit/a9768fc)).
- **Breaking:** View protocol 5 -> 6: hosts answer `QueryPageText`, and the app asks for a page's text after load and before sleep ([1290094](https://github.com/winstonyli/manifold/commit/1290094)).
- **Breaking:** Remove the per-card colour and its swatch; a card takes its border colour from its first label, and a jar keeps its own ([2bc810a](https://github.com/winstonyli/manifold/commit/2bc810a)).
- Merge the Graph, Item and Settings search fields into one omnibar, also on Ctrl+K ([67704dd](https://github.com/winstonyli/manifold/commit/67704dd)).
- Ease the camera to a reopened card the layout put out of view ([6035413](https://github.com/winstonyli/manifold/commit/6035413)).
- Start the WebKit host natively on Linux, and describe each engine host by an OS, a runtime and a link ([954773f](https://github.com/winstonyli/manifold/commit/954773f), [1d7959c](https://github.com/winstonyli/manifold/commit/1d7959c)).
- Rename the web view host binaries from `manifold-engine-*` to `manifold-view-*` ([d626db8](https://github.com/winstonyli/manifold/commit/d626db8)).

### Added

- Label cards: create, rename, recolour and delete labels from the selection bar, see up to two chips and "+N" on a card's bottom edge, and undo a label edit in one step ([069ab32](https://github.com/winstonyli/manifold/commit/069ab32), [eeba81d](https://github.com/winstonyli/manifold/commit/eeba81d), [83002d0](https://github.com/winstonyli/manifold/commit/83002d0)).
- Find cards by label name, and with `#label` in the omnibar ([e8727b3](https://github.com/winstonyli/manifold/commit/e8727b3)).
- Search the text of the pages you visit from the omnibar, with a local BM25 index ([bb18709](https://github.com/winstonyli/manifold/commit/bb18709), [4658939](https://github.com/winstonyli/manifold/commit/4658939)).
- Suggest groups from page text, and accept a suggestion as a group or as a label ([eccb3ed](https://github.com/winstonyli/manifold/commit/eccb3ed), [9d97f9e](https://github.com/winstonyli/manifold/commit/9d97f9e)).
- Arrange the graph by topic ([bc07f7d](https://github.com/winstonyli/manifold/commit/bc07f7d)).
- Carry property trees through Duplicate, session export and import ([04294c4](https://github.com/winstonyli/manifold/commit/04294c4)).

### Fixed

- Make WAITIDLE wait for camera motion and an in-flight suggestion, so headless runs stop stalling after NEWTAB ([29d1f78](https://github.com/winstonyli/manifold/commit/29d1f78), [2d24baa](https://github.com/winstonyli/manifold/commit/2d24baa)).

### Internal

- Add the `labels`, `search`, `page-text`, `suggest-groups` and `arrange` gate stages to `gate all`, drive the gate by control name, and table-drive its steps ([9d97f9e](https://github.com/winstonyli/manifold/commit/9d97f9e), [e0e3e07](https://github.com/winstonyli/manifold/commit/e0e3e07), [1fd5493](https://github.com/winstonyli/manifold/commit/1fd5493)).

## 0.8.0 - 2026-10-23

*Session store format 2 -> 3 (journal), view protocol 4 -> 5: older sessions may not load.*

### Changed

- **Breaking:** Journal format 2 -> 3: `held` is a typed field, and a fold records its destination and members as ids ([9db8124](https://github.com/winstonyli/manifold/commit/9db8124)).
- **Breaking:** View protocol 4 -> 5: `SetTheme` reaches the engine hosts, and a host gets the theme at spawn ([1319fa4](https://github.com/winstonyli/manifold/commit/1319fa4), [7a4bbd3](https://github.com/winstonyli/manifold/commit/7a4bbd3)).
- Pick the theme in Settings (System, Light or Dark); the chrome, the title bar and the `manifold://` pages follow ([ae59d01](https://github.com/winstonyli/manifold/commit/ae59d01)).
- Restyle the chrome: Heptabase-style light and dark palettes, Familjen Grotesk as the only font, one raised look and one height for every text field ([1717c63](https://github.com/winstonyli/manifold/commit/1717c63), [a90f8c3](https://github.com/winstonyli/manifold/commit/a90f8c3), [82fe93d](https://github.com/winstonyli/manifold/commit/82fe93d)).
- Select a card with a click and open it with a double-click ([db814ae](https://github.com/winstonyli/manifold/commit/db814ae)).
- Use DX12 as the default graphics backend on Windows: 15-30% shorter frames at 400 cards ([0adaf44](https://github.com/winstonyli/manifold/commit/0adaf44)).
- Move Pin, Group and Close for the selected cards into a floating selection bar with an outline around two or more cards; the toolbar buttons and the card's pin control are gone ([9d982a9](https://github.com/winstonyli/manifold/commit/9d982a9), [7632132](https://github.com/winstonyli/manifold/commit/7632132)).
- Show a pinned card with a pin mark inset on a backing circle, or an accent dot in dense views ([004c5f2](https://github.com/winstonyli/manifold/commit/004c5f2), [cc28087](https://github.com/winstonyli/manifold/commit/cc28087)).

### Added

- Undo and redo (Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y) for drops, folds, Dissolve Group and group merges ([01c29b7](https://github.com/winstonyli/manifold/commit/01c29b7), [4b31e7d](https://github.com/winstonyli/manifold/commit/4b31e7d)).
- Add `manifold://` start, welcome and tips pages on every engine, with the start page as the default new tab and a Help section in Settings ([4d658d0](https://github.com/winstonyli/manifold/commit/4d658d0), [829ed0d](https://github.com/winstonyli/manifold/commit/829ed0d)).
- Ship the Servo engine host in the release, with its ANGLE DLLs ([d5cdc45](https://github.com/winstonyli/manifold/commit/d5cdc45)).
- Name what differs between look-alike rows in the quick switcher, the address dropdown and the trail, and show the selected row's address ([cc9e756](https://github.com/winstonyli/manifold/commit/cc9e756), [fac6a27](https://github.com/winstonyli/manifold/commit/fac6a27)).

### Fixed

- Make Escape on a confirm dialog no longer close Settings ([0cc1e16](https://github.com/winstonyli/manifold/commit/0cc1e16)).

### Internal

- Key cards by `CardId` and stores by `NodeId`, and split the large UI files into modules ([c7b2b85](https://github.com/winstonyli/manifold/commit/c7b2b85), [794d478](https://github.com/winstonyli/manifold/commit/794d478)).
- Add timing traces, `gate profile` scenarios and `gate ab`; the gate gains a dense pinned shot ([6c384e8](https://github.com/winstonyli/manifold/commit/6c384e8), [6434c17](https://github.com/winstonyli/manifold/commit/6434c17)).

## 0.7.1 - 2026-10-18

*v0.7.0 was tagged but never released (its release workflow failed, see Fixed); v0.7.1 is the first release with its changes.*

### Changed

- Ship the downloadable engine hosts in the release itself: `release.yml` builds them, writes a manifest of their sizes and SHA-256 hashes, builds `manifold.exe` with that manifest compiled in, and attaches each host as `<file>-<platform>` to the same release; the exe fetches `releases/download/v<its version>/<file>-<platform>` on demand and still checks the hash ([75811fb](https://github.com/winstonyli/manifold/commit/75811fb), [4e90905](https://github.com/winstonyli/manifold/commit/4e90905)). The CEF host is the only one built so far.

### Removed

- Remove the `hosts-KIND-FP` host releases, `hosts.yml`, the committed host pin table and `gate host-pin` / `gate host-fingerprint`; a stale host pin can no longer block a tag ([75811fb](https://github.com/winstonyli/manifold/commit/75811fb)).

### Fixed

- Make `gate release-check` and `gate release-notes` find a CHANGELOG entry headed `## X.Y.Z - DATE`; they only read `## vX.Y.Z (DATE)`, so v0.7.0's release workflow failed ([3602ca3](https://github.com/winstonyli/manifold/commit/3602ca3)).

### Internal

- Read the host pins from a manifest (`MANIFOLD_HOST_PINS`, embedded by `build.rs`; a debug build also reads `MANIFOLD_HOST_PINS_FILE`), so the gate's download-state shots pin a made-up host instead of a real one ([75811fb](https://github.com/winstonyli/manifold/commit/75811fb)).

## 0.7.0 - 2026-10-18

*v0.6.0 and v0.7.0 were tagged but never released (v0.7.0's release workflow failed); 0.7.1 is the first release with their changes.*

### Changed

- Use `Immediate` present mode with a Fifo fallback, a present queue depth of 1, a frame cap, and a redraw when a page frame lands in an empty slot: median key-to-screen latency is 34.0 ms against 100.1 ms on Fifo (run `keylat-final`), and idle page-initiated frames take 0.5-1.5 ms instead of 62-97 ms.
- Open every list popup, the node menu and the view picker through one shared shell (`menu_popup`) with one just-opened rule: the popup opens on its first row, and so does a node-menu page after a page swap.
- Enter a list popup with Up or Down when nothing is focused (the node menu's Color page): Down lands on the first row, Up on the last.
- Count every arrow press that lands in one frame in list popups, the quick switcher, the address-bar suggestions and graph focus; a slow frame or key repeat no longer drops steps.
- Lead each row of the quick switcher, address-bar suggestions, History, bookmarks and Recently Closed with the page's favicon or its engine-coloured host tile; the quick switcher's selected row highlights its full width.
- Let a typed navigation ask for the new origin's favicon.
- Centre the address bar's text vertically, and centre a tile's letter on its ink.

### Added

- Add the **trail strip**: the focused tab's page tree hangs under its card; click a page to navigate, drag one out to open it as a card, right-click for its menu.
- Add the **trail popup**: a pannable, zoomable miniature graph of the same pages, recentred on every open, with Tab stepping through pages and Escape leaving the popup while a menu is open.
- Label trail pages by their short URL, or by what differs when only the query or fragment does, with an ellipsis and a full-URL tooltip.
- Add mouse buttons 4 and 5 as Back and Forward on the focused tab.
- Spin the header icon of a waking tab, a decoding image, a rendering PDF and a tab awaiting its first frame.

### Fixed

- Drop every machine path from a foreign import, so restore never opens a UNC share the file names; restore tests the URL before the file.
- Drop onto the topmost of overlapping cards, and say so when an engine pick arrives during a swap.
- Claim a conflict path with `create_new`, and hash the host-pin fingerprint recipe with sorted keys so it no longer depends on what else was built.
- Bound the token read as a whole, zero non-finite positions instead of dropping them, and treat a NaN camera as no change.

### Internal

- Release from GitHub Actions: pushing a `vX.Y.Z` tag runs `release.yml`, which checks the tag (`gate release-check`), builds the embedded WebView2 host and PDF view and `manifold.exe`, runs `gate package` and `gate release-verify`, and leaves a draft release; `scripts/release.sh` is gone.
- Name engine hosts by a source fingerprint: `hosts.yml` builds a host when its sources change and publishes it as `hosts-KIND-FINGERPRINT`, the pin table points at that release, and `gate host-pin --check` (run in CI) fails on a stale pin. `PIN_VERSION` is removed: host and app agree through `PROTOCOL_VERSION`.
- Build only CEF in CI so far; Servo and WebKit read Unavailable in this release until their workflows land.
- Rename the `ipc-protocol` crate to `manifold-view-protocol`.
- Add virtual cards (a `VirtualSource` and per-kind `Caps`) under the trail strip, one `Identity` painter and favicon lookup, one URL splitter, one tree layout shared by the JSON level and the trail, and shared graph camera pieces.
- Add gate checks for the trail's favicon and dropdown, filter typing in the History popup (`popup-history`) and the node menu walked by keyboard (`graph-menu-key`); the debug command `GRAPHZOOM`, and `recentlyclosed` and `back|forward` for `TOGGLEPOPUP`; and `EXPORTSTATE` rows that carry `selected`.
- Keep `PARKED.md`, `docs/runs.md` and spec front matter, and measure latency with `scripts/keylat.ps1`.

## v0.6.0 (2026-10-16)

### Features

- **Back and Forward are one traversal over a tab's pages.** The trail is a tree of the pages a tab visited, kept by the app and saved in `tab-history.json`, so it survives sleep, a crash restart, an engine swap and an app restart. Back at a tab's first page goes to the card it was opened from, and Forward there returns. The Back and Forward chips show a branch marker, and a branch list opens a sibling page or opens it as a card. Alt+Left and Alt+Right are Back and Forward. A page's own `history.back()` reads as a Back. A closed tab keeps its trail across reopen and restart. Checked on WebView2, CEF, Servo and WebKit by `gate trail`.
- **Jars are cards.** The Default jar is a card; tabs and groups name their jar through one edge, resolved by walking up. A jar card's menu has Clear Cookies and Ephemeral; Settings no longer lists named jars. Right-click on a jar chip opens the card menu on its Jar page. Jar cookies and fetched content share one backing-file keep set and prune.
- **Closed is a field.** Closing a card sets `closed` and reopening clears it; eviction starts past 20. History is derived from the document, and sync has a three-state remote change with a hide path.
- **A node of a type this build doesn't know is a live card:** generic fields, copies and links, and it sits in groups. Every stored node carries its type string.
- **Rename and Duplicate work on any node,** as do Pin and selection. Ctrl+P pins the whole selection, or the focused card when none is selected. Close Selected names the cards inside selected groups that close with them, and a group's close control closes it. The card context menu is shorter: Jar and Color open pages in the same popup.
- **PDFs render in their own process,** `manifold-view-pdfium`, embedded in the release exe like the WebView2 host.
- Image nodes decode on two worker threads instead of the UI thread, and a panic in one decode becomes that image's error.

### Internal

- The `manifold-engine-*` crates are `manifold-view-*` (exe names unchanged); code, stored keys, environment variables and debug commands say view instead of engine.
- Engine hosts no longer inherit manifold's stdin. The WebKit host reports the history's current item as the url.
- The gate is one Rust program: the remaining shell and python probes (jar, sleep, focus-loss, unresponsive, scale, package, chrome-shots, json-pan, tier, pins, release-verify and others) are native `gate` stages, and `gate all` and `gate fresh` orchestrate them. Waits are on state and requests, not fixed sleeps. New stages: `closed`, `unknown-type`, `trail`, `sleep-history`. `SITE_HOST` addresses the page server for an engine in WSL; `WEBKIT_SITE_HOST` and `WITH_SERVO=1` add opt-in WebKit and Servo stages to `gate all`.
- `gate layout` takes one launch per window size and page kind (422 s to 308 s).
- Two racy writer tests and the `gate link` placement flake are fixed.

## v0.5.1 (2026-10-12)

### Internal

- A racy unit test (`a_stall_is_reported_once_until_a_write_completes`) failed on the v0.5.0 tag's CI; it now waits for the old write to complete. No app change.
- `gate package` expects "Unavailable: this build has no Servo download" when the pin table has no Servo row (a release made without `--with-servo`).

## v0.5.0 (2026-10-12)

### Features

- **The release is one exe.** CEF, Servo and WebKit hosts download on demand (WebKit's is the Linux ELF, run from the Windows data folder by WSL; its WSL prerequisites, a distro named Ubuntu with xvfb-run and the WebKitGTK libraries, stay yours to install and the download dialog says so), each file pinned by SHA-256 in the exe; the WebView2 host is embedded and extracted on first use. The engine picker, failed cards and Settings, Engines show each engine's size, Download/Update/Retry/Remove and "Clear leftovers" from the same component model. Hosts must be reinstalled after an update: a downloaded host belongs to the release that pinned it and reads Update needed until reinstalled. `ENGINESTATE` and `EXPORTSTATE` report what the disk holds per engine.
- **A stuck engine no longer freezes the app.** Sends to an engine go through a per-tab writer thread, so an engine that stops reading cannot block the window, closing its tab, or quitting. While an engine is behind, pointer moves and resizes merge (latest wins) and wheel steps add up; nothing else merges or reorders.
- **Not responding.** A tab whose send queue is full and whose write is blocked for 50 ms, or whose write is stuck for 2 s, shows a warning badge on its card and a "Not responding" toast. Its right-click menu leads with Restart Engine (a new engine at the tab's URL) and End Engine (leaves a failed card). Nothing is killed automatically. Headless: `RESTARTENGINE id`, `ENDENGINE id`, and `unresponsive` on `EXPORTSTATE` cards.
- Engine messages wake the event loop instead of waiting for the next poll, and one frame applies at most 64 messages per tab.
- **Less work per frame.** An engine copies a frame once, straight into the shared frame file, and reports which rows changed; the app uploads only that band to the GPU (a whole 1080p upload cost 8.5 ms of CPU, a 64-row band 0.6 ms), and tab thumbnails are redrawn only when drawn. CEF stops painting hidden tabs. Frame files are named by generation and the app keeps one mapping per engine instead of reopening it every frame (about 2.9 ms down to 0.1 ms per frame at 1080p). CEF reads only the rows it says it painted, so a small animated spot costs about 0.2 ms a paint instead of 2.8 ms. WebView2 and CEF already sent nothing for a static page, so the gain is on pages that animate. Details and measurements: `docs/superpowers/plans/2026-10-11-frame-path.md`.
- F12 and Ctrl+F on an engine that can't (DevTools: Servo, WebKit; find: Servo) now say so in a toast instead of doing nothing.
- **Popups fit the window.** The shortcuts dialog narrows and wraps in a narrow window, and a list popup (a card's menu, Recently Closed, Bookmarks, History, Downloads) scrolls when it is taller than the window. The empty-canvas menu is drawn above the cards, at a constant size at any zoom. Menu separators and key-hint spacing are one value each.

### Internal

- `EngineDesc::jar` replaces five engine lists; per-engine wildcard arms are exhaustive (`engine_runtime_dir`, `platform_unavailable_reason`, one `on_disk_reader` shared by the engine lists and spawn).
- `main.rs` split into modules by concern (3,895 to 710 lines) and `App`'s fields grouped into 14 sub-structs; no behaviour change. `tabs.rs`, `process_manager.rs` and `gpu.rs` were split the same way (pure moves, same 1,124 tests).
- `gate layout` opens every menu and dialog at three window sizes and checks each lies inside the window and that no card shows through it (`EXPORTSTATE` gained `window` and `popups`); `gate chrome-shots-sizes` shoots the chrome at several sizes.
- The gate's headless flows are one Rust program, `crates/gate` (`gate link|smoke|two`), replacing `link-probe.sh`, `headless-smoke-test.sh` and `two-instance-test.sh` and their python helpers. Checks are closures over the exported state, `two` now prints a `PASS:` line per check, and a full gate takes about 5.5 min instead of about 11 (measured under 38-45% load from other sessions). `gate-timing.sh` also reads a Windows-path CPU log correctly now. CI lints and tests `gate` on Windows.
- The engine's own inbox is bounded (`ENGINE_INBOX`, 256), so a stuck engine main loop backs the app up instead of growing the engine's memory. `ipc_protocol` writes each message in one `write`.

### Known

- WebKit's resize keeps the old picture size, as before.
- **Rebuild every engine host after pulling: `PROTOCOL_VERSION` is 4** (`FrameReady` carries `generation` and drops `frame_id`; frame files are named by generation). A host built before is refused with the protocol-mismatch message and its tab shows a failed card.
- **Rebuild every engine host after pulling.** A host built before the bounded inbox has an unbounded one. CEF, Servo and WebKit were not built or run with the bound (WebView2 was).
- A WebKit tab force-closed while its writer is stuck leaves that thread until the Linux host exits.
- A Restart affordance in Tab view is not done: the badge and menu rows are on the Graph card.

## v0.4.1 (2026-10-09)

20 commits since v0.4.0.

### Features

- **Link gesture polish.** Connect handles are 28 by 16 pills, show on hover even when the card has nothing to link to, and show on every card while you drag. A release within 24 points of a card links it, so a near miss counts. Links and opened-from lines are now one curved style between the facing sides of the two cards, and clicking a link means clicking its curve.
- **Drag a link to retarget it.** Drag a link's curve and the end nearer your grab comes off its card and follows the pointer; drop it on another card to move that end there (the link keeps its identity and direction). Dropping on empty canvas, or on a card already linked to the other end's card, deletes the link; dropping on the old card or pressing Esc leaves it as it was, and any other card that refuses the pair shows the usual toast. While you drag, the line shows what letting go would do: red with an "x" where the link would be deleted, blue with a slashed circle where the drop is refused, and the card under the pointer is ringed in the same colour. A click on the curve still deletes the link.
- **Deselect by clicking.** A left-click on empty graph canvas clears the tab selection, and Ctrl-click on a tab card toggles it in or out of the selection without opening it.

### Integrity

- The engine installer stops a download at the pinned size and deletes its `.part` if the stream runs past it, instead of reading to the end of the stream.
- Redirect fetches run at most four at once; the rest wait. Favicon fetches share the same limit (`net::Throttle`).
- The WebKit engine's command line carries the start URL as hex (`ENGINE_INITIAL_URL_HEX`), so page-controlled text no longer passes through the WSL shell. `ENGINE_TAB_ID` is dropped.

### Known

- The WebKit host (`manifold-engine-webkit`) must be rebuilt in WSL after pulling: an old host ignores `ENGINE_INITIAL_URL_HEX` and opens its default page instead of the tab's URL.
- Not done: owner-only local engine pipes with a peer PID check (held for a cross-user manual check).

## v0.4.0 (2026-10-08)

101 commits since v0.3.0.

### Features

- **Links between cards.** Any two cards at one level can be linked. A link is a stored node, so it syncs, survives close and reopen, import and export, and goes when either end is deleted. Links draw as dashed lines and never move cards. The node menu gains "Link to...", "Opened from..." and "Disconnect", with a pick-target mode. Merging groups retargets their links.
- **Link gestures.** Click a link line to delete it. Hover a card to show a handle on each edge; drag a handle onto another card to connect. Esc cancels, and a right-press during a drag opens no menu.
- **Large JSON cards.** A far reveal moves a card's window ("+ N earlier"), and only the rows on screen paint.
- **Jar menu.** The current jar is the selected row, the colour dot sits in a fixed slot, and menu sections share one layout grid.
- **Failed startup cards.** A failed spawn is retried at the next launch. A crashed tab beside a failed card leaves one card. Toasts are counted by intent and a crash toast coalesces.
- **Bad initial URL.** It opens `about:blank` instead of panicking.
- **Focus.** Headless mode and the WebView2 host no longer take the OS foreground. A card drag ends in place when the window loses focus.

### Performance

Timings were taken on a shared machine, often at 40-90% CPU, so read them as upper bounds. Details are in the wave 2 plan's Outcome.

- Layout settle uses a size index: top level 904 to 131 ms.
- Revealing deep in a large JSON file: `reveal-numbers` 1079 to 49 ms per command, `reveal-objects` about 540-780 to about 23.
- JSON search: 29.5 to 4.5 ms.
- Link target lookup at 100 links: 3.3 to 0.50 ms.
- A burst of cookie changes saves the jar once instead of once per tab (15 to 1). A crash can now lose up to about 2.1 s of jar changes, on top of the existing 30 s pull interval.

### Integrity

- Session exports (`EXPORTSTATE`, Export Session, Export Group) are written atomically.
- An unknown command-line flag, or one missing its value, is refused with exit code 2.
- A test fails if the wire shape changes without a `PROTOCOL_VERSION` bump.

### Development

- The toolchain is pinned to `nightly-2026-09-23`, and every `#[allow]` gives a reason.
- CI runs fmt, clippy and tests on Windows, and tests on Linux, on every push.
- `scripts/gate.sh` is the pre-merge gate (`full` and `light`). It waits on `WAITIDLE` rather than fixed sleeps, and also runs `launch-forms-probe.sh`; `gate two`, `gate smoke` and `gate link` are the Rust stages (`crates/gate`). The smoke test clicks the JSON "+ N earlier" row.
- `main` is the only long-lived branch; releases are tags.

### Known

- `two-instance-test.sh` scenario 7 failed once under heavy load; it now retypes the URL once and dumps the server log on failure. See the wave 2 plan's Outcome.
- Not measured: the feel of link gestures (drag smoothness, hover affordances) beyond the scripted clicks.
