# Hiding the view host's window from the taskbar (recorded 2026-11-04)

**Superseded 2026-11-25 (native hosting, spike 1 in `docs/superpowers/plans/2026-11-22-native-hosting.md`).** The host
window is now created in its final form by `create_host_window` in `crates/manifold-view-webview2/src/window.rs`: owned
by the app window, `WS_POPUP`, `WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT`. Spike 1 found no taskbar button
for it, so `hide_from_taskbar` and its `DeleteTab` call were deleted. The record below is why `DeleteTab` was chosen.

Code (as of 2026-11-04): `hide_from_taskbar`, which used `ITaskbarList::DeleteTab`.

Three window-style approaches broke the old `Windows.Graphics.Capture` `CreateForWindow` capture. That capture no
longer exists (capture reads the Composition visual and ignores the window), so none was a problem by 2026-11-25:
spike 1 re-verified owner and `WS_POPUP` at creation against the current capture. The three, as found:

- `WS_EX_TOOLWINDOW` or `WS_POPUP` at creation: `CreateForWindow` rejected both with `E_INVALIDARG` (why
  `create_hidden_window` then used plain `WS_OVERLAPPEDWINDOW`).
- An owner window, even an invisible purpose-built one: the same `E_INVALIDARG`.
- `WS_EX_TOOLWINDOW` added with `SetWindowLongPtrW` after capture started: the running capture came back blank white
  with a garbage-colored seam at the old caption boundary (with `SWP_FRAMECHANGED`), blank with no seam (bare style
  bit), or solid black with no frames (an explicit hide/show cycle).

`DeleteTab` touches no style bits, visibility or non-client area, so it shares none of these failures.
