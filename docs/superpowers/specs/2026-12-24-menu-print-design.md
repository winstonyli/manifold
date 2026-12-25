---
status: active
---

# Page menu, print, outside links and CEF scale (v0.15)

## Intent

Four everyday things a page tab cannot do: be right-clicked (except on a link), be printed (today's "Print to PDF" is a screenshot in a PDF), hand a mail, phone or app link to the program that owns it, and, on CEF, be drawn at the display's scale. After v0.15 a page behaves as it would in a browser for all four, and the app owns every piece of UI involved, so WebView2 and CEF look the same.

**Goals.** The ROADMAP line for v0.15 and its "Done when". **Non-goals.** A print window of our own (w2, additive later); printing to paper in one step; menus, print or outside links on Servo and WebKitGTK beyond what "Other engines" says. **Anti-goals.** An engine's own menu, dialog or preview appearing; a page starting a program, or filling the graph with cards, without the user; a gate or test run opening a real program.

**Constraints.** Work on `main`; `PROTOCOL_VERSION` 22 -> 23, no migration; no production file past 1,200 lines (new code goes in new modules); page text is never logged.

## Decided (2026-12-24)

- **The app builds the menu (v1).** The host reports what was clicked and which commands the engine can run; the app draws the menu and sends one command back, as a page ask. Rejected: the host sending finished items as a select list (v2), because the app's own items would have to live in every host.
- **Print makes a PDF card (w1).** The page is saved as a real PDF, shown as a card beside the tab, and a Print button on that card opens it in the default PDF program. Rejected: the engines' dialogs (w3; CEF's freezes the page, WebView2's preview did not take typing). Held for later: our own print window (w2).
- **Ctrl+P prints (x1).** Pinning has no key; it stays in the card menu, Tab actions and the selection bar. The key changes in the commit where printing works. Rejected: moving pin to Ctrl+Shift+P (x2).
- **Outside links are a site permission (y1).** "zoom.us wants to open Zoom" uses the permission box and is remembered per jar. Mail and phone links open directly right after the user clicks or types in that tab, by the app's own record of input. Dangerous schemes are always refused. Rejected: mail and phone only (y2).

## What the engines give

From the two spikes (`docs/devlog.md`, 2026-12-24; one or two headless runs a case).

| | WebView2 | CEF |
|---|---|---|
| Menu event | `ContextMenuRequested`, once `AreDefaultContextMenusEnabled` is on; `Handled` plus a deferral, answered 700 ms late | `run_context_menu`, callback continued late |
| Page cancels `contextmenu` | no event | no event |
| PDF with no window | `PrintToPdf` | `print_to_pdf` |
| Outside link | `LaunchingExternalUriScheme`; its user flag is always true; no event for a scheme nothing handles | `on_before_browse`, frames included |
| Scale | right today | pinned to 1.0; at 1.25 and 1.5 paints up to one extra row |

## Design

### 1. Page menu

- **Protocol.** `Ask::Menu { at, link, image, selection, can }`: `at` is a point in surface pixels, as `InputEvent`'s are; `link` and `image` are optional URLs; `selection` is text; `can` is the list of `PageCommand`s the engine can run now. `AskTable` caps the strings like the other asks'; a URL is never cut: over 10,000 characters a host leaves it out here, and raises no `Launch`. `PageCommand` is a closed enum: Undo, Redo, Cut, Copy, Paste, SelectAll, CopyImage, SaveImage, SaveLink. The answer is `Answer::Do(PageCommand)`, admitted only if it is in `can`, or `Cancel`. Policy: `transient`, like `Select`.
- **App.** `page_asks/menu.rs` turns the ask into rows, each a label and an action, and draws them with the select list's `page_list`, anchored at the point (held inside the pane). That gives placement, scrolling, keys, Escape, click-outside and accessibility without new code; its own `AskUi` state holds the highlight and which list shows. Sections are `page_list`'s group headers, so it needs no separator. An action is `Do(PageCommand)` or something the app does itself, after answering `Cancel`.

| Section, shown when | Rows |
|---|---|
| Link: `link` is set | Open in New Tab, Open in Another Jar..., Copy Link Address, Save Link; for an outside link only Open in \<program\> (section 3) and Copy Link Address |
| Image: `image` is set | Open Image in New Tab, Copy Image, Copy Image Address, Save Image |
| Text: there is a selection, or `can` holds Paste | Undo, Redo, Cut, Copy, Paste, Select All, Search for "..." |
| Page: none of the above | Back, Forward, Reload, Print, Inspect |

  Every section that applies shows, in this order. A `PageCommand` row shows only if it is in `can`; Inspect needs `Tag::DevTools` and opens DevTools as F12 does; Print needs `Tag::Print`, new, on WebView2 and CEF. "Open in Another Jar..." replaces the rows with the list of jars, and the tab is created on the chosen one rather than moved to it. A URL opened in a new tab passes `page_tab_url_allowed`. An open ask holds the page's pointer, so when a right-click lands on the page outside the menu, `menu.rs` answers `Cancel` and then sends the page a right press and release at that point, which opens the new menu. A left click or Escape only closes it.
- **Hosts.** Each gets a `menu.rs`. The held engine handle is finished exactly once on every path (answer, withdrawal, navigation, close), by a guard that cancels when dropped. WebView2 turns its default menus on only once the handler is registered, and sets `Handled` before anything that can fail, so its own menu never shows. CEF's `at` is multiplied by the scale (section 4).
- **Deleted.** `ViewToHost::ContextMenuLink`, `ContextMenuState`, `build_context_menu`, WebView2's `elementFromPoint` script and CEF's `SharedContextMenuLink`.

### 2. Print

- **Start.** Ctrl+P, the menu row, a Print row in Tab actions and headless `PRINT` all call one `App::print_tab`, on the tab Reload would act on, in either view. Anything else focused, a sleeping tab, or an engine without `Tag::Print` gets a toast. A tab already printing ignores it; the pending print lives on the tab's host connection, so a sleep, swap or close ends it, and it lapses after 60 s.
- **Protocol.** `HostToView::Print { path, paper }` and `ViewToHost::Printed { path, error }`. The app allots the card's node id first; `path` is the absolute path of `<id>.pdf` in `profile::content_dir()`, and with no such folder Print toasts. `paper` is A4 or Letter from the system locale. Margins and scale are the engine's defaults, without header or footer.
- **Finish.** The file must pass `content::passes` as a PDF. The app then inserts a PDF card with that id, as the tab's child, named after the page's title, and toasts "Saved as a PDF card". It gets no `source_url`: Refresh would fetch the HTML page. On an error it toasts and removes the file. A reply whose path is not the pending print's is dropped and its file removed.
- **Paper.** `CardControl::Print` on every PDF card that has a file opens it through section 3's launcher. `card.rs` is at its size ceiling, so `CardControl` and its helpers move to `card/controls.rs` first, as their own commit. The path must end in `.pdf`, since Windows picks the program by extension.
- **`window.print()`.** The page script replaces it and posts `ViewToHost::PrintRequested { frame }`. From the top page of the tab in front it calls `print_tab` if the page has its turn (below), so a "print view" that prints on load works and a loop does not. From a frame it toasts that Ctrl+P prints the whole page, because the engines' PDF calls take no frame.
- **A page's turn.** A page may do one thing outside itself, a print or an outside link, for each time the user acts on its tab. The tab's payload holds the turn. This instance's user renews it by a mouse press or a fresh key press (not a held key's repeats) sent to the page, or by loading, reloading or going back or forward; sync, wake and engine swap do not. A tab opened here starts with one; a restored one does not. It is *asked for* if a press or key renewed it within `GESTURE_WINDOW` and the same page is still committed, so clicking a link never lets the next page open a program unasked. The request spends it when judged; the user's own Print does not. Without a turn the request is refused with a toast, shown once.
- **The pin key.** `Shortcut::PinToggle` goes, and with it the "Ctrl+P" label on the Pin row of Tab actions, `gate`'s `TAB_ACTIONS_PIN` and its "Ctrl+P unpins it" check. `pin_shortcut` stays for the selection bar and `TOGGLEPIN`.
- **Deleted.** `start_print_to_pdf`, `pending_print_to_pdf`, `write_image_as_pdf`, the Settings button and `PRINTTOPDF`.

### 3. Outside links

- **Protocol.** `Ask::Launch { url, origin }`, `origin` being the asking frame's, answered `Ok` or `Cancel`. The host has already cancelled the navigation, so it ignores the answer; being an ask gives the queue, caps, withdrawal and box that exist. Policy: `front_only` and `bound`, so a hidden tab can never queue one. A host does not treat the cancelled navigation as a page change, which would withdraw its asks. Hosts raise it from the events above and from a new-window request whose URL is an outside link. A shared `outside_scheme(url)` in the protocol crate says which URLs are, from the parsed, lowercased scheme: any but http, https, file, data, blob, about, javascript, view-source, filesystem, chrome, chrome-error, chrome-extension, devtools, edge and manifold (the welcome page).
- **App's verdict**, one function in `page_asks/launch.rs`, in order:
  1. A refused scheme, or one with no registered URL protocol (`ASSOCF_IS_PROTOCOL`): toast with `queue_toast_once`, `Cancel`. The refused list starts from Chromium's `kDeniedSchemes` (copy it from the source, with a link) plus single letters, `ms-msdt`, `search`, `search-ms`, `ms-cxh` and `ms-cxh-full`.
  2. A remembered Block for this page's origin and scheme, or no turn left: `Cancel`.
  3. The asking frame has the page's own origin, and there is a remembered Allow, or it is `mailto` or `tel` and the turn was asked for: `Ok`.
  4. Otherwise the box: "\<host\> wants to open \<program\>", Block and Allow, and the remember tick, which a frame of another origin does not get.

  The menu's "Open in \<program\>" is the user's own choice and stops only at 1.
- **The engine's own window.** There the app still forwards the mouse but does not see the keys, so Enter on a mail link gets the box, or a toast if the turn is spent.
- **Grants.** `Grant.kind` becomes an enum of `Permission(PermissionKind)` or `Launch(scheme)`, so the jar keeps one list and Site Permissions shows and forgets both. It is serialized untagged: a jar file that fails to parse is set aside whole, cookies included, and this way a saved permission still reads. A launch grant is judged only by the app, so forgetting one tells no host.
- **Launcher.** `outside.rs`, beside `reveal.rs`, is the only code that opens a file or link in the program that owns it (`reveal.rs` still opens folders): `ShellExecuteExW` on Windows, `xdg-open` elsewhere. It percent-escapes quotes, spaces and control characters in a link. The box's program name comes from `AssocQueryStringW`. In tests and with `--headless` it records the target instead, and `EXPORTSTATE` lists the records.

### 4. CEF at the display's scale

The CEF host honours `Resize.dpi_scale`; the app and the other hosts need no change for it. `screen_info` returns the scale; `view_rect` returns the pixel size divided by it, rounded up; `on_paint` crops a frame between the target and the largest size that rounding can give (`ceil(ceil(target / scale) * scale)` an axis) before the input gate and the frame sink see its size. Mouse positions are divided by the scale and the wheel conversion takes it. A change of scale alone also closes the gate and notifies CEF; a stale frame can then open it early, which is accepted, since the size is right. The select script already multiplies by `devicePixelRatio`. A headless `SCALE n` verb overrides `App::ppp` and egui's scale and resizes the tabs again; the direct `scale_factor()` readers, `send_resize_to` among them, move to `App::ppp` first.

### Other engines

Servo and WebKitGTK lose their link menu's message with the rest. Where they report a link today they raise `Ask::Menu` with it and an empty `can`, and nowhere else. They have no `Tag::Print` and raise no `Launch`.

## End-state fit

| Piece | Home | Replaces |
|---|---|---|
| Menu rows and actions | `page_asks/menu.rs`; host `menu.rs` | the link menu, end to end |
| Print | app `print.rs`; host `print.rs` | the screenshot PDF |
| Launch verdict | `page_asks/launch.rs` | the dropped-scheme log line for popups |
| Opening programs | `outside.rs` | nothing; new |
| CEF scale | `render_handler.rs`, `input.rs`, `input_gate.rs` | the pinned 1.0 |

**Guards.** A `limits.rs` check that `ShellExecute` appears only in `outside.rs`. `elementFromPoint` and `ContextMenuLink` need none: the type is gone, and the menu stage fails if a page that cancels `contextmenu` still gets a menu.

## Checks

- **Unit:** rows for each target; `admits` for `Do`; each step of the launch verdict; the turn's renewal and use, a held key included; an old jar file's permission still reads; `outside_scheme` on odd case and spacing; the crop at 1.25, 1.5 and 1.75 (800x562 is two rows over at 1.75); `.pdf` required for paper.
- **`gate asks`, both engines:** pick Select All from a text box's menu and read the box's selection (a gate run must not touch the user's clipboard); a cancelled `contextmenu` shows no menu; a second right-click replaces the first menu; a clicked `mailto:` is recorded as opened, one on load gets the box, one in a hidden tab gets neither; a refused scheme is never recorded; Ctrl+P yields a PDF card whose text holds the page's words.
- **Scale, both engines:** at `SCALE 1.25`, `devicePixelRatio` reads 1.25, the menu opens at the click, a click lands on a small target and a select list opens under its element.
- **By hand, on request (visible window):** the menu over a page shown as the engine's own window; a real mail program; paper from a PDF card.

## Unproven, to probe first

Each has a fallback, so none can block the release.

1. A WebView2 menu left open for a minute: does the page keep running, and does the answer still work? If not, the host finishes the event at once and runs commands through the DevTools protocol.
2. WebView2's Save Image and Save Link may open a system dialog. If so, leave them out of `can`.
3. CEF's Copy Image, through `download_image`. If the site's cookies are not sent, leave it out of `can`.
4. `mailto:` on CEF with a program registered, and a `target=_blank` one on both; whether WebView2 raises `NavigationStarting` for an outside link.
5. What a print does when its page navigates. The 60 s lapse covers no answer.

## Left to the builder

Row wording, module internals, commit order (scale and the launcher stand alone; the pin key goes in the print commit), and the stage's page content.

## Parked with this spec

Add to `PARKED.md` when work starts: our own print window (w2); printing a frame; `window.print()` followed at once by `window.close()`; opening the menu from the keyboard (the Menu key is not in `KeyCode`); spelling suggestions; View Source; menu commands on Servo and WebKitGTK.
