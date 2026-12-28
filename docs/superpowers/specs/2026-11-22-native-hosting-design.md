---
status: done
---
# Native hosting of the focused WebView2 tab: design (2026-11-22)

Brainstorm r1 for PARKED "Native hosting of the focused tab". Evidence: `2026-11-18-keylat-frame-survey.md`
(experiment 7) and `2026-11-20-overlay-survey.md` (both "Measured" sections). Code map: workflow `wf_146d8678-c84`.

## Intent

Typing into a WebView2 tab should reach the screen in 18-19 ms, close to Edge's 15.5-17.4, against 35 ms today. The lost
frame is the second DWM composition: the host draws, WGC captures, and the app presents the capture one composition
later. No speed-up on either side wins it back (run `2026-11-19-o1-keylat-dwm-stamps`); letting DWM compose the page
directly does: 19.1 ms against 35.3 (run `2026-11-19-t1-lift-ab`), 18.0 ms with native typing
(run `2026-11-20-t3-liftf-accel`).

## Goals, non-goals, anti-goals

- **Goals**
  - The focused WebView2 tab, alone in the pane, is composed by DWM from its own host window.
  - Typing, clicks, scrolling and app shortcuts behave as today, apart from lower latency and what real focus brings
    for free (IME, key repeat; PARKED "Input fidelity gaps").
  - egui overlays (menus, Ctrl+K, find bar, toasts, page asks) still draw over the page.
- **Non-goals**
  - Other engines and the PDF view: CEF, Servo, WebKitGTK and PDFium render off-screen and have no host window.
  - Unfocused panes (v0.16), transitions, graph cards, image view: they keep the captured quad.
  - Removing capture. It stays for all of the above, as the underlay of holes, and for headless gates, with its costs
    (PARKED "Capture runs on the iGPU", "Frames cross the CPU twice").
  - WebView2's own popup windows (PARKED "UI the engine owns has no path into the app").
- **Anti-goals.** Each is a failure even if typing gets faster:
  - a manifold window takes the foreground from another application (the 2026-10-07 incident);
  - the app's own calls into a host window wait on it;
  - an egui overlay is hidden behind the page for more than one frame;
  - headless gates change behaviour or pop windows.

## Approaches

Settled in the brainstorm and its spikes.

| Question | Picked | Rejected, and why |
|---|---|---|
| How the page reaches the screen | **Lift**: the existing host window, owned by the app, placed over the pane (keylat survey exp. 7). | In-process WebView2 in one DComp tree (overlay survey s3: a second code path beside the host protocol; the fallback if a go/no-go spike fails). Un-owned window behind a transparent app window (s2: owned windows always sit above their owner; foreground ping-pong). |
| Keyboard (x1) | **Real Win32 focus in the host.** `MoveFocus` on `WM_SETFOCUS`; app chords caught in `AcceleratorKeyPressed`. | Keep the app foreground and forward keys over CDP: a page click makes the host foreground anyway (run `2026-11-22-f2-focus-after-click`). |
| Overlays (z1) | **Holes**: `SetWindowRgn` removes covered rects; the captured quad and egui show through (s5). | Show the host only when nothing covers the pane (s1, the full-hole case of s5). A second overlay window (d), or one per overlay (s4). |
| Pointer (b1) | **Click-through host** (`WS_EX_LAYERED \| WS_EX_TRANSPARENT`, alpha 255). Pointer input stays with the app, which forwards it as today (d2). Typing is 16.9 ms with and without the flag (run `2026-11-22-e1-ct-latency`). | Native mouse in the host (b2): a second input path and a new message for click-outside. |
| Who places the host and cuts holes (c1) | **The app**, calling the window APIs on the host's HWND. | The host, from a message (c2): drag lag median 14.5 ms against 0, popup p90 48.5 ms against 36 (run `2026-11-22-g2g3-place-steal-2`). |

## Design

**Searched:** removed runtime style changes, a chord reply mode, a capability tag, a second chord table, a host
writer thread (the unbounded channel cuts the same cycle), a "not minimized" condition and a 0x0 write (`app_active`
covers both), and winit `Focused` as the Windows focus-loss trigger. Kept against later cut proposals: the window-call thread, `ForegroundToApp` and `Window` as messages. The chord hold
was cut 2026-11-28 (t1, §3 "Only a rendered frame moves the foreground to a host").

### 1. The host window

`crates/manifold-view-webview2/src/window.rs` creates the window in its final form:
- owner: the app's one window, passed at spawn when the app is not headless. Tabs spawn after the app window exists
  (`event_loop.rs` `resumed`).
- `WS_POPUP`, so outer and inner sizes are equal.
- `WS_EX_NOREDIRECTIONBITMAP`, so what the page has not painted yet is see-through and shows the app's own copy of the
  page, where Windows would otherwise show black (2026-12-27).
- `WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT` for the window's life, with
  `SetLayeredWindowAttributes(255, LWA_ALPHA)` before `ShowWindow` (a layered window draws nothing until then).
  `WS_EX_NOACTIVATE` stays as `window.rs` has it, though it does not stop activation on a forwarded press (§3).
- position -32000, -32000 ("parked").

Every WebView2 host gets this window, focused or not and headless or not, so nothing is re-owned when focus moves
between tabs; only the owner is skipped when headless.

**Scale.** WebView2 takes its page scale from the monitor its window is on, so far the one nearest the parked position.
Lifted onto another monitor, that would shift layout and input mapping under the fixed-pixel `Resize`. So the host sets
`ShouldDetectMonitorScaleChanges(false)` and `RasterizationScale` from `Resize`'s `dpi_scale`, which it ignored before this,
and answers `WM_DPICHANGED` without applying its rect. Both processes are per-monitor-v2 aware (host `main.rs:121`,
winit's default), so positions and regions are
physical pixels. No new message. This changes every WebView2 tab, lifted or not, on a mixed-DPI setup; a tab gets
its `Resize` on focus (`focus_tab`), so a parked tab is current when lifted.

The wndproc (`wndproc` in `window.rs`, `DefWindowProcW` today) gains, through a pointer in `GWLP_USERDATA`:
`WM_SETFOCUS` → `controller.MoveFocus(PROGRAMMATIC)`; `WM_DPICHANGED` → 0; `WM_CLOSE` and `WM_SYSCOMMAND` → posted to the owner (after `SetForegroundWindow(owner)` when the host is the foreground, else Alt+Space opens no window menu: S2), so no key or menu can
destroy the host window. The startup `MoveFocus` (`main.rs:255`) stays: headless and parked hosts never get
`WM_SETFOCUS`, and the control still needs its logical focus. The owner HWND reaches the host as the environment
variable `VIEW_OWNER_HWND` (`host_env.rs`), like the host's other settings.

The host sends a new `ViewToHost::Window { hwnd: u64 }` once its loop runs; no existing message carries a ready
signal.

**No deadlock through the owner.** Once the host is owned, minimizing or destroying the app makes Windows send to
the host synchronously from the UI thread. The code map's cycle: (1) the UI thread waits on the host; (2) the host's
main thread is in a blocking pipe write; (3) the app's reader thread is blocked on the full 256-slot events channel
(`EVENTS_CAP`, `view_io.rs`; frames bypass it); (4) only the UI thread drains it. Two changes cut this cycle, and a
watchdog covers a host that stops pumping on its own:
- the events channel becomes unbounded, so the reader never blocks and a host's pipe write always finishes; this
  gives up `EVENTS_CAP`'s back-pressure (survey E3) for every engine, accepted because `drain_tab_events` takes up to 64
  messages per tab each frame (`VIEW_MESSAGES_PER_DRAIN`) and the queue grows only while the UI thread is stalled
  or an engine floods it;
- `retry_while_busy`'s `thread::sleep` (up to 60 s at startup, after the window exists) becomes a pumping wait on
  `wake.wait` with a deadline.

**Watchdog.** A host whose thread stops pumping (suspended, deadlocked) freezes the app's minimize: Windows hides
owned windows synchronously, and parked hosts are owned too (spike 6). The existing unresponsive signal
(`UNRESPONSIVE_AFTER`, `view_io.rs`) cannot see it, since it reads a blocked pipe write and an idle app writes nothing.
So a watchdog thread of its own (the UI and window-call threads may both be blocked), started when not headless,
probes every window of the WebView2 host class that the app owns and another process runs, with
`SendMessageTimeoutW(WM_NULL, SMTO_ABORTIFHUNG)`, and kills the process of one silent for `UNRESPONSIVE_AFTER`;
the existing crash path then restarts the tab (`AfterCrash::Restart`). A host starved of CPU is as silent as a hung one,
so the first miss raises its process to high priority until it answers, and only time spent probing counts as silence
(the watchdog can be starved too; 2026-12-27, dev log). It enumerates owned windows, so it needs no app
state. It relies on the host pumping from window creation on (§1's pumping retry); page script runs in WebView2's
renderer process, so a busy page does not stall the host's thread.

### 2. Placement and holes (app)

New module `crates/manifold/src/native_host.rs` with `native_host/` (`active`, `calls`, `keyboard`, `watchdog`), built on
every platform: its state is `NativeHost` in `PageInput.native` (App is at `APP_FIELDS_MAX`), plain data everywhere, and
only the Win32 bodies (the foreground hook, the window-call thread, the watchdog) are `cfg(windows)`, so elsewhere
nothing is ever lifted. The per-tab HWND is `ViewTab.hwnd`.

`lift(&App, &egui::Context) -> Option<Lift { hwnd, origin_client_px, size_px, holes_px }>` is pure and returns `Some`
exactly when:
- `focused_view_tab()` holds, and the pane is not `pane_waits_for_frame`;
- `app_active` holds (§3): a background app parks its host, so the host is off-screen exactly as today
  whenever another application is in front; on a desktop with other windows a minimize hands the foreground to the next
  window (`app_active` goes false), and a restore that activates the app (a taskbar click; the gate's restore does the
  same) brings it back; Windows hides the owned host itself, the 0x0 `place_native` from the `Resized` arm is a no-op
  on a hidden window, and the restore's `Resized` re-places it;
- the app is not headless (`--debug-commands` lifts when it holds a real foreground, as keylat's visible runs do);
- the tab's host has reported its HWND (only the WebView2 host does).

`origin_client_px` is the pane's top-left in the app window's client area, `size_px` the pane size, and `holes_px` the
pane-relative cut-outs. The screen origin (`ClientToScreen`) is made by `place_native`, which posts `Lift` with it as a
`Desired` (`origin_screen_px`, and `host_foreground` while the keyboard rule wants a host in front).

Every disturbance (tab switch, crash, a click on another pane, transition) parks the window, with no per-case code.

The origin comes from `content_panes_points` (the source `render_frame` uses for the quad), rounded once and converted
with `ClientToScreen` in `place_native`. The size has one owner, the host, through `HostToView::Resize` (`content_size_px`,
`viewport.rs`); the same rounding rule gives both. The host's window and visual take a new size at once, and
Chromium paints the area they grew by a frame or two later. Until then that area is see-through (§1), and the app's
quad beneath, the last frame stretched over the pane, shows there. The host cuts each captured frame to what is painted
(`capture.rs`, `painted_size`), so the quad has no unpainted edge of its own.

**Window-call thread.** The UI thread never calls into a host's window. It writes the desired state (the latest
`Option<Lift>` and the keyboard owner, §3) to a one-slot mailbox; a window-call thread reconciles the newest value,
moves and regions only on change, the foreground request on every post while it stands (re-reading the foreground
makes the repeat a no-op):
- a move: `SetWindowPos(SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS)`;
- a region: `SetWindowRgn(size_px minus holes)`, never null, so a page whose pane has shrunk stays inside it until its
  host shrinks too;
- a foreground hand-over from the app (§3).

A stalled lifted host stalls this thread, freezing placement and hand-overs until it recovers or the watchdog (§1)
ends it; the UI thread never waits. The app writes the state at the start of `render_frame` (egui's `Memory`
from this frame's `run_egui_frame`), on each `app_active` edge (frames stop while minimized), and in the `Moved`
(outside its `!self.headless` block), `ScaleFactorChanged` and `Resized` arms. Placing on every frame and move lagged the title bar by over 5 ms in 0 of 12 steps (run `2026-11-20-t1-lift-behave3`, async arm).

**Holes.** The area rect of every visible egui layer whose order is not `Background` and which meets the pane, grown by
the positive sides of the popup shadow margin (`popup_shadow.margin()`: the shadow is offset, so some sides are negative,
and a hole never shrinks the rect), in window pixels. A hole lands one composition after the app's frame (a3), so a popup can
appear a frame late with the page in its place; that one frame is accepted. `Background` painting inside the pane
cannot get a hole; `!pane_waits_for_frame` rules out the loading spinner and a shown view the crash card. A page's HTML fullscreen fills the pane, as
today. Native
windows (rfd dialogs, IME candidates, drag images) are top-level and sit above the host.

### 3. Foreground and keyboard

**Invariant.** The foreground moves only between the app and its own hosts, and only from whichever holds it. Both
hand-over paths are asynchronous, so each re-reads the foreground just before acting: the host acts on
`ForegroundToApp` or a Windows key only while the foreground's root owner is the app (the host itself, a popup or
dialog it owns, or the app), and the window-call thread only while the
foreground's root owner is the app; a late request with another application in front does nothing. The
2026-10-07 steal is unproven: `window.rs` blames an in-host activation, which `WS_EX_NOACTIVATE` does not stop on a
forwarded press (f2), and g3's posted clicks did not reproduce it; acceptance covers it (§6).

**Signal.** `app_active`: the foreground window's root owner (`GA_ROOTOWNER`) is the app (`app_owns`), whether or not a host's `Window` has registered it (a Ctrl+click's new host takes the foreground before it registers, run `2026-11-29-ad2-ctrlclick-trace-3`), kept by an out-of-context
`SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` on the UI thread, installed before one `GetForegroundWindow` read at startup and checked against it each frame, so a
missed event heals. The hook posts a `UserEvent`, so its edge acts at once, with no frame needed.
- `on_window_focus(false)` runs on the true-to-false edge of `app_active`, not on winit `Focused(false)`. A page click,
  which makes the host foreground 0.3-2.4 ms later, cancels nothing; leaving for another application still does.
  Headless and off Windows, `app_active` is winit's `Focused` (spike 5: the gate's private desktop has no foreground
  window).
- Every click lands on the app (the host is click-through) and activates it natively; only a press forwarded to the
  page then moves the foreground to the host (f2). A click on an egui text field leaves the app foreground, so the
  field takes the next key. The exception is a click on the visible part of a host that already holds the foreground:
  the frame subclass answers `WM_MOUSEACTIVATE` with `MA_NOACTIVATE` (`click_stays_with_host`, at the click's own
  `WM_NCHITTEST` point), so the foreground never leaves the host. Activating there bounced the foreground to the app
  and back in about 20 ms, and keys typed inside the bounce split between the app and host threads, leaving Ctrl stuck
  down in one (runs `2026-11-30-decorations-j1-ctrll-2`, `-3`). Any split that still happens is healed on focus gain:
  the app sets each modifier key's thread state to the physical keyboard (`SetKeyboardState`) and tells egui
  (`reconcile_modifiers_on_focus`). *(Decided k1, 2026-11-30; runs `-n1-verify`, `-o1-verify`: typed keys 50 of 50,
  no bounce after a page click in 25 runs.)*
- egui's `raw_input.focused` becomes `forced || app_active`, keeping the headless and `--debug-commands` forcing
  (`frame.rs:62-64`), so the app's text fields take keys the frame the foreground comes back. egui's own
  `Focused(false)` handling clears held keys and modifiers, not widget focus (egui 0.36 `input_state`), so widget focus stays.

**Rule**, evaluated each frame in `native_host`:

`owner = host if lift is Some and !app_wants_keyboard, else app`, where
`app_wants_keyboard = shortcuts::text_field_has_keys(ctx) || modal_open() || pending_focus.is_some()` (`modal_open`
already counts asks; `text_field_has_keys` covers Ctrl+K, the address bar, find bar and rename fields; a pending focus
request keeps the keyboard with the app until its field draws). egui's
`egui_wants_keyboard_input` is not used: it is true for any focused widget (egui `context.rs:2986`), so a clicked
button would hold the keyboard. *(Decided m1, 2026-11-22.)*

While `app_active` holds, no mouse button, Windows key or Alt is held and no size/move or menu loop runs
(`GUI_INMOVESIZE | GUI_INMENUMODE`), an owner that differs from the foreground window gets it:
- **app → host:** the window-call thread calls `SetForegroundWindow(host)`;
- **host → app:** the host calls `SetForegroundWindow(app)`. It does so on `HostToView::ForegroundToApp` from the
  app, and on its own on a shell key (below). A move from one host to another (Ctrl+Tab) goes through the app and
  takes a frame.

Only a rendered frame moves the foreground to a host. A foreground edge (the hook's `note_foreground`) places the hosts
and may ask a host for the foreground back, but moves nothing host-ward: an edge the app did not ask for comes from a
click activating the app natively (above: with no host in front, or in a popup's hole) or a shell key, and the frame after it has seen the press or key that
caused it. Alt joins the guard so a host's Alt+Space or Alt+F4 hand-back reaches its menu loop before the rule could
move the foreground back. *(Decided t1, 2026-11-28: replaces a 250 ms hold on unrequested edges, runs
`2026-11-28-o1spike-chord4` and `-chord5`: Alt+Space's menu stays open 4/4 with Alt held 80 ms or released at once;
Ctrl+= and Ctrl+0 cause no foreground change, against two; a page click released at once settles in 2 changes by
31 ms, against 4 ending at the hold's 280 ms; a chord reaches the app 1-4 ms later, 3.7-9.1 ms against 2.6-4.9.)*

The hand-over is proactive: switching to a lifted tab gives its host the keyboard without a click. Before handing to a
host, the app releases its `keys_down` to the page over CDP, as `on_window_focus(false)` does, since the host's native
key-ups cannot match them. The other way, a chord's key-up reaches the app natively once the foreground has moved; Chromium leaves no
modifier held when the host loses the foreground (spike 3), so the host releases nothing. WebView2 activates its host on a forwarded press
(f2); when the owner is the app, the rule returns the foreground to it the next frame. While the host holds the foreground the app sees no key
events, so forwarded pointer events take their modifiers from `GetAsyncKeyState` (Ctrl+wheel, Shift+click). Cursor
shape and drag-and-drop stay with the app window, as today, since the host is click-through.

**Chords.** A new `AcceleratorKeyPressed` handler in the host (new `crates/manifold-view-webview2/src/accel.rs`):
- a chord: `SetHandled(true)` and forwarded; the foreground stays with the host until the app's frame asks for it;
- Escape: forwarded and not handled, so the page and the app both get it, as today;
- a shell key (Alt+Space, Alt+F4): the host's `WM_SYSCOMMAND` goes to the owner with the foreground (`window.rs`);
- a Windows key down: handled, not forwarded, and the foreground goes to the app, since the shell applies Win+arrow
  to the foreground window and the host is no window to snap (spike c1, 2026-11-24: Win+Down was lost from the host
  0/8, and with this 4/4);
- anything else: left to the page.

A forwarded key is `ViewToHost::AppKey { key, modifiers, pressed, repeat }`. The app replays it into the next frame's egui
input as `egui::Event::Key`, so `handle_global_shortcuts` and each Escape handler run unchanged. A chord that opens a
text field or modal (Ctrl+K, Ctrl+L) makes the app want the keyboard in the frame that replays it, so that frame asks
the host for the foreground (`ForegroundToApp`), and keys typed after it arrive at the app natively, with their text,
and reach the field; a key typed before the hand-over completes reaches the page (one letter typed 0 ms after the
chord, none from 10 ms, runs above). A chord that opens nothing (Ctrl+R, Ctrl+=) never moves the foreground. In any
hand-over a key goes to whichever window holds the foreground, so none is lost.

AppKey is a message rather than a posted `WM_KEYDOWN`: winit reads modifiers and text from its thread's keyboard
state, which a post does not carry.

The chord set is today's `claims_chord` set, with the same page-versus-app priority. Its matching moves to
`manifold-view-protocol` as `app_claims_chord(key, modifiers) -> bool` over an `APP_CHORDS` table, the one home of
the chords' keys: each entry holds the protocol `KeyCode`s and a `u8` modifier mask, matched with today's rule that an
extra Shift is ignored when Ctrl or Alt is required. The app's `Chord` rows in `shortcuts.rs` shrink to an entry of
`APP_CHORDS` plus the action, and the app derives the egui key from the `KeyCode` by a function that is total except for the six modifier keys, which have no egui key (`Numpad0` and `Digit0` both give `Num0`),
with a unit test that replaying each `APP_CHORDS` entry fires its action. Both sides read a key as egui reads the
app's own shortcuts, by one function `chord_key(typed, physical)` in `manifold-view-protocol`: the text the key types
on the current layout (all modifiers but Ctrl) when that text names a key, else the physical key, so Ctrl+Z is undo
wherever the layout puts Z and a layout without Latin letters keeps the QWERTY positions. The app passes winit's
`logical_key` text and physical code (`page_key`); `accel.rs` passes `ToUnicodeEx` under the host thread's layout
(`typed_text`) and the event's scan code (`PhysicalKeyStatus`, which keeps Numpad0 apart from Insert), and `AppKey`
carries the result. A test holds `chord_key` to egui-winit's own reading for every one-character text and physical
key (character keys; a named logical key goes by its physical key, PARKED "NumLock-off numpad chords"). (Changed 2026-11-25 from physical-only matching, which closed the tab on Ctrl+Z on AZERTY: final review F1.)
`KeyCode` gains F1, F2, F5, F12, `=`, `-`, and
numpad `+`, `-`, `0`, with `produces_text` handling (they type text, so they count as text keys; decided o1, 2026-11-22) and the WebKit and Servo key tables checked, as the `KeyCode` docs
require.

The host sets `AreBrowserAcceleratorKeysEnabled(false)`: WebView2's own windows (Ctrl+S, O, U, N, H, J) cannot open,
and F5, F12 and zoom act only through the app, as today. The CDP key path (`page_key`) is unchanged.

The app's caption goes inactive while its host is foreground (spike 3); the app now draws its own caption, with
focus taken from `app_active` (see `2026-11-29-custom-decorations-design.md`).

### 4. Protocol

`PROTOCOL_VERSION` 15 → 16, with a version-log line, `RECORDED_FOR_VERSION` and a new `RECORDED_FINGERPRINT`:
`ViewToHost::Window`, `ViewToHost::AppKey`, `HostToView::ForegroundToApp` and the new `KeyCode` variants. The four control-protocol hosts (CEF, Servo, WebKitGTK, WebView2) rebuild; PDFium speaks only the render protocol;
only WebView2 uses the new messages.

### 5. Minimize and restore (h2)

On restore, Windows shows the owned host at its final place while the app window is still animating up from the
taskbar. **No transitions** hides it: `DWMWA_TRANSITIONS_FORCEDISABLED` on the app window, so the app and the host
appear and vanish together, with no constant, no timed state in `lift` and no race. manifold loses the OS minimize and
restore animation. Spike 4 confirmed it: with transitions off no host pixel shows before the app's chrome, and with
them on the host shows over the fading chrome for about 160 ms. With other windows open a minimize hands the foreground
to the next window, so `app_active` goes false; a restore that activates the app (a taskbar click, as the gate's
restore does) brings it back. Windows hides the owned hosts with the app.


### 6. Tests and checks

- A unit test on `lift` per condition. `EXPORTSTATE` gains `native: { lifted, hwnd, origin_px, ppp, keyboard_owner,
  app_hwnd }` and `palette_text` beside `address_bar_text`; their meaning is in `debug/export.rs`'s module doc, and the
  `native` stage and `scripts/lift.ps1` read them.
- **Gate stage `native`**, non-headless behind the foreground-run ask. Spike 5 showed that the gate's private desktop
  has no foreground window and refuses `SendInput`. A desktop the gate switches the screen to does have both (S5
  follow-up, run `2026-11-25-a1-switch-spike`). So a stage marked `on_input_desktop` in the gate's stage table
  relaunches onto that switched desktop (`gate::desktop::switched`, whose module doc covers the watchdog and the
  real-input void) instead of the private one. `native` and `focus-loss` are those stages. Neither is in `gate all`,
  and each runs on request after asking. A page click makes
  the host foreground and the page receives it; Ctrl+K cuts a hole at the popup, hands the foreground to the app, and
  characters typed right after it reach the palette and not the page;
  minimize and restore show no host outside the pane; killing the host leaves nothing placed and the
  foreground on the app; with the host suspended, a minimize completes once the watchdog kills it (inference until
then: a killed host releases the blocked minimize, as resuming it does).
- **Guard.** `layer_painter` and `Painter::new` on a non-`Background` layer draw outside any Area, so a lifted host
  would hide them. A limits-style check in `crates/gate` fails on a new call site; its allowlist holds today's
  graph-only and transition sites and only shrinks.
- **Acceptance**, each on request since it takes the foreground: keylat lifted median at most 19 ms, p90 recorded;
  g2 drag lag 0 and a3 popup median about 34 ms, with p90 and max recorded; no steal with a fullscreen window over the
  app while a new tab loads and its hand-over arrives (the script forms: plan Task 12 Step 3); a mixed-DPI move across monitors; IME candidates at the caret; Ctrl+wheel and Ctrl+click on a
  lifted page; the full gate. A steal blocks the merge; there is no runtime switch.

## End-state fit

| Change | Location | Replaces | Deletes |
|---|---|---|---|
| Final window form, wndproc cases, owner at spawn | `manifold-view-webview2/src/window.rs`, `main.rs` | Off-screen `WS_OVERLAPPEDWINDOW` window | `hide_from_taskbar` and its call (`window.rs:115`, `main.rs:309`) unless spike 1 finds a taskbar button; the "never foreground" comments (`main.rs:245-247`, `window.rs:52-59`); "off-screen" and `WS_OVERLAPPEDWINDOW` wording, re-grepped (`window.rs:1-18,42-49`, `main.rs:184,209,227`, `ask.rs:119`, `download.rs:3`, `popup.rs:6`); `create_hidden_window` renamed |
| No deadlock through the owner | `process_manager.rs`, host `main.rs` | The bounded events channel; the sleep in `retry_while_busy` | `EVENTS_CAP`, its back-pressure comments (`view_io.rs:26-28`, `process_manager.rs:807`); `fake_fed`'s `SyncSender` |
| `app_claims_chord` and `APP_CHORDS` | `manifold-view-protocol` | `claims_chord`'s matching in `shortcuts.rs` | The `mods`, `key` and `codes` columns of `Chord` |
| `app_active` | `native_host`, `event_loop/frame.rs` | winit `Focused` as the Windows focus-loss trigger | The `Focused` arm's `on_window_focus` call on Windows when not headless |
| Watchdog | `native_host/watchdog.rs` | nothing (new) | nothing |
| Stages on the input desktop | `gate/src/main.rs` (`Stage::on_input_desktop`), `gate/src/desktop/switched.rs` (switched desktop, watchdog, real-input void) | `focus-loss`'s relaunch onto the private desktop, and running on the user's own desktop | nothing |
| Docs | PARKED "Native hosting" (status line points here), "Input fidelity gaps" (what remains: F-keys but F1 F2 F5 F12, punctuation but `=` `-`, numpad but `+` `-` `0`, Insert, the repeat flag; evidence `manifold-view-protocol/src/chords.rs` `APP_CHORDS`), `docs/decisions/2026-11-04-taskbar-hiding-window-styles.md`, the `Focused` trigger described in `crates/gate/src/focus.rs`'s header, `on_window_focus`'s doc comment and `2026-10-07-link-gestures-design.md` | Stale lines | Stale lines |

## Spikes before building

The plan's first phase is these spikes, in order, ending in a recorded go/no-go; build tasks cover only the go path; the unbounded channel and the chord
table stand alone and may land first. Items marked **stop** are go/no-go: if one fails, work stops and the design comes
back for the in-process DComp fallback (s3). The rest pick a branch stated above. Outcomes are in "Spike results"
below.
1. **stop:** a host created owned, `WS_POPUP` and layered still captures (frame rate within 10% of today's, correct pixels,
   parked and lifted) and draws natively (the old capture rejected these styles,
   `docs/decisions/2026-11-04-taskbar-hiding-window-styles.md`), and so does the unowned headless form; parked hosts
   of other tabs leave Alt+Tab and minimize alone; after restore the first frame arrives within two frames. Branch: a
   taskbar button keeps `hide_from_taskbar`. The unowned headless form's taskbar check is Task 3's (plan Task 3 Step 4).
2. **stop:** `SetForegroundWindow` works on a `WS_EX_NOACTIVATE` window from the window-call thread, and from the host
   to the app after keyboard-only input. Branches: with browser accelerators off, `AcceleratorKeyPressed` still fires
   for every `APP_CHORDS` entry, Escape and an Alt chord (else accelerators stay on and the handler marks WebView2's
   window-opening ones handled); `MoveFocus` runs on every host foreground edge (else `WM_ACTIVATE`); what activates
   the host on a forwarded press (f2); the foreground hook reports the host; Alt+F4 and Alt+Space reach the owner
   through the wndproc; the app retakes the foreground when its foreground host dies.
3. The app's caption while its host is foreground (own caption, see custom-decorations); no key stays held in the page or
   in winit across a hand-over either way (Ctrl held across the hand-back, then a click).
4. Restore under no transitions shows no host before the app (§5); the foreground hook fires before Windows hides
   the host on minimize.
5. Foreground, `WindowFromPoint`, the foreground hook, `SendInput` reaching the lifted page and `GetAsyncKeyState` seeing injected keys and buttons on the gate desktop
   (else headless keeps winit `Focused`, and the `native` stage runs on the real desktop).
6. A suspended host does not freeze the app's minimize or exit (Windows sends to owned windows synchronously); else a
   watchdog kills a host that stops pumping.

Spikes 2 and 6 pass on 20 of 20 trials; a hang over 2 s fails.

## Spike results

Recorded 2026-11-25; detail and every run in the plan's Tasks S1-S6, rows in `docs/runs.md`.

| Spike | Result | Branch taken |
|---|---|---|
| 1 (stop) | pass | default |
| 2 (stop) | pass, 20/20 | default |
| 3 | answered | caption answer needed; no modifier release |
| 4 | answered | default (§5, transitions off) |
| 5 | fail | real desktop; headless keeps `Focused` |
| 6 | minimize freezes, exit passes | watchdog |

**Verdict: go.** Spikes 2 and 3 added §3's Alt+Space and Windows-key rules; spike 6 added §1's watchdog.
