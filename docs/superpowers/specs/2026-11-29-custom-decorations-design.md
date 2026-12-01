---
status: done
---

# Custom window decorations (y2, approach ac1)

## Intent

The OS caption goes. Minimize, maximize and close sit at the right end of the existing 38 pt toolbar row, so the window is one row of chrome instead of two. The user's reason: "mainly for aesthetic reasons/clutter". A side effect is that the caption's focus colour, which went stale under native hosting (PARKED "The caption stays inactive after Alt+Tab"), stops being drawn from the system's non-client state.

## Goals

- One top row: the toolbar row of whichever view is showing, with the three caption buttons at its right end. No title text.
- Native window behaviour stays native on Windows: drag from empty toolbar space, double-click to maximize, resize from every edge and corner, Aero Snap (drag to an edge), Win+arrow keys, the Windows 11 snap-layouts flyout on hovering maximize, Alt+Space and right-click system menu, the drop shadow, and no minimize/maximize animation (`DWMWA_TRANSITIONS_FORCEDISABLED`, unchanged).
- The window edge never shows a stale focus colour (see The border).
- Linux (WebKit build) gets drag, double-click maximize and edge resize through winit's own calls, from the same hit test.

## Non-goals

- No in-app "window inactive" tint of the toolbar.
- No title text, app icon or menu in the row.
- No macOS work (not a target).
- No border fix on Windows 10: `DWMWA_BORDER_COLOR` needs Windows 11, so there the system border stays as it is.

## Anti-goals

- Reimplementing drag, resize or snap in app code on Windows. The system does them; the app only answers which part of the window a point is (`WM_NCHITTEST`).
- Per-view caption code: no view draws or registers its own caption buttons or drag area.
- A drag region that eats clicks meant for a toolbar widget, or a widget that blocks dragging the rest of the row.

## Constraints (checked in code, 2026-11-29)

- winit 0.30.13 with `with_decorations(false)` keeps `WS_CAPTION | WS_SIZEBOX | WS_SYSMENU | WS_MAXIMIZEBOX | WS_MINIMIZEBOX` (`platform_impl/windows/window_state.rs` `to_window_styles`, "required ... like aero snap") and answers `WM_NCCALCSIZE` so the client covers the whole window. Maximized, it sets the client to the monitor's work area (`event_loop.rs` `WM_NCCALCSIZE`), which is why the ad1 spike's maximized frame equalled the work area and the taskbar stayed uncovered; so maximized, the client starts at the work area's top and there is no hidden inset to skip. Not maximized, with `with_undecorated_shadow(true)` it shifts the client down 1 px for the shadow.
- winit answers no `WM_NCHITTEST`, so an undecorated window is `HTCLIENT` everywhere: no edge resize and no drag.
- winit's `WM_SETCURSOR` sets the app's cursor only on `HTCLIENT`; on any other hit code `DefWindowProc` sets the system cursor (resize arrows, the arrow on the caption).
- winit's `WM_NCACTIVATE` arm drives its own `Focused` events from the `wParam` it receives. On Windows `on_focused` ignores `Focused` (the foreground hook owns `app_active`, `native_host/active.rs`), so the `wParam` passed on no longer matters to the app once no caption is drawn. egui does see `Focused` unfiltered (`event_loop.rs:279-280`), but winit's focus is active *and* keyboard-focused, and a host taking the foreground already sends the app `WM_KILLFOCUS`, so the `WM_NCACTIVATE` answer probably doesn't keep egui focused today (inference). The builder confirms it before deleting, with the `input` trace of winit's `Focused` over a page click, old and new build; if egui's focus changes, the new subclass keeps the one-line `wParam` answer.
- The ad1 spike: the DWM 1 px border stays with decorations off and follows the non-client active state, so it goes stale after Alt+Tab exactly as the caption did (run `2026-11-29-ad1-border-spike`). `DWMWA_BORDER_COLOR` exists from Windows 11 (build 22000); on Windows 10 the call fails and the system border stays as it is.
- egui 0.36.2 exposes last pass's widget rects: `ctx.viewport(|v| v.prev_pass.widgets)`, `WidgetRects::layers()`, each `WidgetRect` with its `rect` and `sense`.
- Every view's top row goes through `theme::toolbar_panel` (callers: `tab_view.rs` item toolbar and respawn row, `graph_ui/toolbar.rs`, `settings/page.rs`). Its content sits in a horizontal `ScrollArea`, whose drag-to-scroll is `ScrollSource::drag`, default `DragScroll::OnTouch` (`egui/src/containers/scroll_area.rs:147-230`): off with a mouse, on once egui sees touch.
- Lifted WebView2 hosts are `WS_EX_TRANSPARENT` (`manifold-view-webview2/src/window.rs:144`), so hit tests over them reach the app window.

## Approaches

- **ac1 egui bar plus native hit-test** (picked): winit undecorated with shadow; egui draws the buttons; one subclass answer to `WM_NCHITTEST`, from a small pure function, so every native behaviour above comes from the system. Pro: snap layouts, Aero Snap and resize are the system's own. Con: the maximize button's hover and click arrive as non-client messages, which the subclass turns into button state (below).
- **winit calls only** (`drag_window`, `drag_resize_window`, no hook): what Linux gets. Rejected for Windows: no snap-layouts flyout (it needs `HTMAXBUTTON`), and resize starts only on press, with app-set edge cursors.
- **Keep the caption, recolour it** (`DWMWA_CAPTION_COLOR`): keeps the second row, which is what the user wants gone.

## Design

Searched: the deletion pass tried (1) no stored map, asking egui at hit-test time: impossible, `WM_NCHITTEST` has no `&App`; (2) toolbar-registered drag rects: removed, the stored part is derived from egui's own widget rects; (3) band, button rects, scale and maximized in the stored map: removed, each is derived at hit time from the window's size, DPI and state, which also keeps them right through a resize or DPI change between frames (review cut 1); (4) non-client minimize and close: removed, they are plain egui buttons and only maximize is non-client, for the flyout (cut 2); (5) a new edge enum: removed, `winit::window::ResizeDirection` is the payload; (6) a Linux-only path: removed, both platforms call one `hit`.

### Home

`crates/manifold/src/window_frame.rs` (the buttons, the stored rects and `hit`, all platforms) and `window_frame/win32.rs` (the subclass). The app window's subclass, with its install and the `DWMWA_TRANSITIONS_FORCEDISABLED` call beside it, moves here from `native_host/active.rs`'s `hook::install`; the foreground hook stays where it is.

### What is stored

One list, `interactive: Vec<Rect>` in physical pixels: the `interact_rect` (clipped, so a widget scrolled out of the row's `ScrollArea` frees its part of the band) of each of last pass's widgets that senses click or drag and touches the band, mapped through its layer's transform, from every layer. Hover-only widgets don't count, so a hover tooltip in the band is lost over `Caption`: accepted, since counting them would make every label `Client`. Written once per frame after the egui pass. On Windows it lives in a `static Mutex<Vec<Rect>>` (the subclass has no `&App`, as `APP_ACTIVE` today); on Linux the app reads it directly. The shell sets the toolbar `ScrollArea`'s `scroll_source` drag to `DragScroll::Never` (overflow scrolls by wheel and its bar), so the scroll area never covers the band, and sets `interaction.selectable_labels = false` (egui labels are selectable by default and then sense click and drag, `egui/src/widgets/label.rs:141-168`), so text in the row drags. A text field is `Client` by design. It lags one frame, which is accepted: widgets in the band move only on a resize, a DPI change or a view switch, and the next frame corrects it.

A modal's scrim, if it senses clicks over the band, makes the band `Client`: the window doesn't drag while a modal is up. The buttons stay live: their `Area` is at `Order::Tooltip`, above every modal (all are `Order::Foreground`: `popups/confirm.rs:44`, `chrome_ui.rs:90`, `find_bar.rs:100`, `dropdowns.rs:742`), and rule 2 runs before rule 3.

### The hit test

`fn hit(size: Vec2, scale: f32, maximized: bool, interactive: &[Rect], point: Pos2) -> Hit` with `Hit` one of `Client`, `Caption`, `Maximize`, `Edge(ResizeDirection)`. The band is the top `CHROME_HEIGHT_POINTS * scale` px, full width; `button_rects(size, scale)` is the one layout of the three buttons, used both by `hit` and by the drawing. In order:

1. Not maximized and within the resize border of an edge (`SM_CXSIZEFRAME + SM_CXPADDEDBORDER` at the window's DPI on Windows, a fixed 6 pt on Linux): `Edge`, corners where two meet. The top edge's border overlaps the band, as on a native caption, but the top edge alone gives way to any `interactive` rect (the buttons are egui widgets, so they are among them): close's top is close, and a toolbar widget's top 3 px (the row's margin is 5 px, `theme.rs:618`) is the widget, not resize.
2. In the maximize button: `Maximize`. In minimize or close: `Client`.
3. In the band and in no `interactive` rect: `Caption`.
4. Else `Client`.

The subclass reads `size` from `GetClientRect` (maximized, the window rect overhangs the work area that is the client, so it would misplace the buttons), `scale` from `GetDpiForWindow` and `maximized` from `IsZoomed` at hit time, and maps to `HTCLIENT`, `HTCAPTION`, `HTMAXBUTTON` or `HTTOP` and the other edges. `HTCAPTION` gives drag, double-click maximize, Aero Snap and the right-click system menu; `HTMAXBUTTON` gives the snap-layouts flyout. Not maximized, winit's shadow shift puts the window's top pixel row at client y = -1 and the client 1 px past the window's bottom, so the subclass converts the point with `ScreenToClient`, and counts y < 0 as the top edge (the client rect, extended up to y = -1, is the whole test area); the band itself is client y 0 to its height. The bottom and right borders, measured from the client size, sit 1 px off the window's edge there: accepted. Maximized, the window rect overhangs the monitor by the frame (8 px at 100%) while `hit` still answers `Caption` across the band's width there; Windows clips a maximized window to its monitor, so no input reaches the overhang, even where it lies over a neighbouring monitor, and no "nowhere" answer is needed (decided against v4, 2026-12-01: `WindowFromPoint` at the overhang finds no window on either monitor of a two-monitor desktop, runs `2026-12-01-v4-overhang-probe` and `-d1`).

### The caption buttons

Drawn by the frame, not by any view: an `egui::Area` at the band's top-right, `Order::Tooltip`, three icon buttons the band's height at `button_rects` (Phosphor glyphs; close turns red on hover, as Windows'). `toolbar_panel` reserves their width at its right end so no toolbar content runs under them. A frame with no toolbar row (empty graph, respawn) still has the band and the buttons.

Minimize and close are ordinary egui buttons (`Window::set_minimized`, the app's own close path). Maximize is non-client because of `HTMAXBUTTON`:

- `WM_NCMOUSEMOVE` over it sets a `static` hover flag (with `TrackMouseEvent(TME_NONCLIENT | TME_LEAVE)`; `WM_NCMOUSELEAVE` clears it) and wakes the event loop; the button draws hovered from the flag.
- `WM_NCLBUTTONDOWN` on `HTMAXBUTTON` is answered 0, so `DefWindowProc` doesn't draw the classic button, and sets a `static` pressed flag; `WM_NCLBUTTONUP` on it toggles maximized only if the flag is set, and clears it (as `WM_NCMOUSELEAVE` does), so a press elsewhere released over it does nothing.

On Linux all three are ordinary egui buttons, and `Maximize` is treated as `Client`.

### The border

Removed (decided ai1): `window_frame::win32::install` sets `DWMWA_BORDER_COLOR` = `DWMWA_COLOR_NONE` before the window is first shown, once and never again (decided w1: the app makes the call itself, not winit's `with_border_color(None)`, which drops the result; EXPORTSTATE reports it as `native.border_none` and `gate frame` checks it); the shadow alone outlines the window. The ai1 spike (runs `2026-11-29-ai1-border-a`, `-b`, `-c`, `2026-11-29-ai1-shadow-a`, `-c`) found with it no accent or grey line focused, after Alt+Tab away and back, or after a Ctrl+click; the same 12 px shadow as with the default border (sampled with the window shown, then minimized); and clean maximized edges. The window's top pixel row (above the client, from the shadow shift) then shows the shadow through it, not a line. If the border is missed, both alternatives held in the spike: an explicit colour stays through Alt+Tab, and `WM_NCACTIVATE(TRUE)` on the rise of `app_active` restores the accent. On Windows 10 the call fails, and `border_none` is false.

### Keys

Alt+Space opens the system menu through `DefWindowProc` (the window keeps `WS_SYSMENU`). Win+arrow keys need `WS_SIZEBOX` and `WS_MAXIMIZEBOX`, which winit keeps.

### Linux

On a primary press: `Caption` calls `drag_window`; a double-click on `Caption` toggles maximized; `Edge(dir)` calls `drag_resize_window(dir)`. Edge cursors are set from `hit` on pointer move.

### Presses the frame takes

A press the frame takes never reaches egui, so open menus would stay open, where a native frame's press closes them (decided u1, 2026-12-01). Every such press sets one flag (`window_frame::note_frame_press`): on Windows every non-client button-down or double-click the subclass sees, before the system's move or size loop starts, with a repaint asked for; on Linux every press `linux_press` takes. The next frame adds one primary click at a point far outside the window, past egui's hit-test radius, then a pointer-gone (`outside_click`). No widget is there (not the maximize button, not a view under an edge), so nothing is clicked twice, and every click-outside check (`clicked_outside_popup`, egui's own popups) closes its popup while the drag or resize still goes ahead. That pass runs with egui's click-elsewhere focus loss off (`hold_focus`), so keyboard focus stays where it was, as on a native title bar.

### What it deletes

- `nc_active`, `refresh_caption` (and its call in `observe_foreground`), `APP_ACTIVE` (and its store in `App::set_active`) and the `WM_NCACTIVATE` answer in `native_host/active.rs`, the `nc_active` test (`native_host/tests.rs`) and its import (`native_host.rs`).
- The deferral sentence in `theme::window_theme`'s doc ("A full custom-drawn title bar was considered and deferred"). `window_theme` itself stays: it also feeds `window.theme()` to egui (`event_loop.rs:96,103`, `event_loop/frame.rs:344`).
- The headless branch's separate `with_decorations(false)`: both branches set it.
- PARKED "The caption stays inactive after Alt+Tab" once this ships, and the caption part of "A Ctrl+click's new host takes the foreground".

## End-state fit

| Change | Target | Replaces | Deletes |
|---|---|---|---|
| Buttons, stored rects, `hit`, `button_rects` | `window_frame.rs` | the OS caption | — |
| App-window subclass | `window_frame/win32.rs` | `caption_proc` in `native_host/active.rs` | `nc_active`, `refresh_caption`, `APP_ACTIVE` |
| Button width reserve plus a 48 pt drag gap (`window_frame::CAPTION_GAP_POINTS`), no drag-to-scroll | `theme::toolbar_panel` | — | — |
| Undecorated plus shadow | `event_loop.rs` `resumed` | the decorated window | the headless-only `with_decorations(false)` |

## Checks

- Unit (`window_frame`): each edge and corner; no edges when maximized; the top edge over the band; maximize is `Maximize`, minimize and close `Client`; band minus an interactive rect is `Caption` and the rect is `Client`; outside the band is `Client`; a band-wide scrim rect leaves the buttons as they are; a toolbar label and the toolbar's `ScrollArea` (in a row that doesn't overflow; an overflowing row's scroll bar senses, by design) add no click or drag rect to the band; a point in close's (or a toolbar widget's) top resize strip is not `Edge`; maximized, `size` is the client's, so the buttons sit at the work area's right edge; a `Foreground` Area over the band leaves the buttons on top; a widget clipped out of the row leaves its part `Caption`; a frame press is a click outside a popup for one pass that clicks no widget, even a full-window one, and leaves no pointer position; a held pass keeps a field's focus and restores the focus option, an unheld one drops focus.
- Gate (`gate frame`): a posted press and a posted double click on the maximize button each close the shortcuts popup opened before them.
- By hand (the user, Windows): drag, double-click, every edge, Aero Snap, Win+arrows, the snap-layouts flyout and the maximize hover, Alt+Space, the border after Alt+Tab and Ctrl+click.
- A `lift.ps1` frame check (foreground run, on request): a drag on the band moves the window; a drag on the right edge widens it.

## Left to the builder

- The resize border width per DPI on Linux, the button glyphs and hover fills within `theme`'s palette.
