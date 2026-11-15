# Changelog

One entry per tagged release, newest first. The annotated tag `vX.Y.Z` carries the same text. Releases before v0.4.0 have no entry: see `git log --first-parent --decorate`.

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
