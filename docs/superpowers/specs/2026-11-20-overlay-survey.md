---
status: active
---
# Overlays over a natively hosted page: survey (2026-11-20)

Input to the native-hosting design (PARKED "Native hosting of the focused tab"; evidence in
`2026-11-18-keylat-frame-survey.md` experiment 7). Workflow `wf_aaf78f20-f76`: five Sonnet researchers (codebase, hybrid,
transparent window, in-process WebView2, prior art and popup windows), each checked by an adversarial Sonnet fact-checker, then a
synthesis. Read-only; nothing was run. Raw per-agent results: the workflow journal under `.claude/projects/.../wf_aaf78f20-f76`.

**Searched:** s1: dropped the per-overlay trigger list (the hole rule subsumes it). s2: dropped the alpha swapchain and `NOREDIRECTIONBITMAP` by putting the page above, not below. s2b and (d): dropped per-tab re-owning and the second overlay window. s3: dropped the second protocol path; it cannot be removed (see its row). s4: dropped the multi-window renderer; what remains is s5. Removed: s2b, s2-region and s3b rejected; s4 demoted.

| Option | How it works | Overlay latency | Typing in page | New concepts | Deletes | Top risk |
|---|---|---|---|---|---|---|
| s1 hybrid | The host is shown only while nothing covers the pane; otherwise the quad is drawn. | About 1.5 frames, via an ack and a delayed leave (INFERENCE). | 18-19 ms when native; 35 ms during any overlay. | Handoff state machine, cover predicate, focus handback. | Nothing. | Toast or tooltip flap. |
| s2 classic | Un-owned page window behind a transparent app window (DxgiFromVisual, `NOREDIRECTIONBITMAP`, region or layered holes). | Zero handoff. | Unmeasured when DWM blends over the page. | Alpha swapchain, hole input routing. | Nothing. | An owned window is always above its owner, so "behind" needs un-owned stacking and risks foreground ping-pong; occlusion may pause the page. |
| s2b owner inversion | The app is owned by the host. | Zero handoff. | Same as s2. | Owner re-pointing per tab. | Nothing. | The app window dies with a host. Rejected. |
| (d) overlay window | A second alpha window above the lifted host holds the overlays. | Zero handoff (INFERENCE). | 19 ms. | Layer split of egui output, owner chain. | Nothing. | Re-owning is undocumented (refuted as "routine"). |
| s3 in-process | WebView2 and egui share one DComp tree. | Zero handoff. | Native. | DComp swapchain app-wide, STA on the winit thread. | The focus, z-order and drag problems of a lifted window. | A second code path beside the host protocol; the capture path stays for cards, splits and transitions. |
| s4 popup windows | One popup window per overlay. | Per-window schedule. | 19 ms. | Multi-window renderer, per-window DPI. | Nothing. | Still needs s1 for transitions and split view; DeferWindowPos is probably per-thread, so moves cannot be atomic (INFERENCE). |
| s5 holes (new) | `SetWindowRgn` on the lifted host removes the covered rects; the quad and egui show through. | About 1 frame if hole and overlay land in the same DWM frame. | 19 ms outside the holes. | Rect list over the protocol, a region applied in the host. | The all-or-nothing cover test; s1 becomes the case where the hole is the whole pane. | Spiked 2026-11-21 (z4, below): clips, hit-tests and follows the popup. |

The earlier rejections were re-tested against the new facts:
- s2: the ownership rule blocks it; the real-focus decision (x1) conflicts with a NOACTIVATE host.
- s3: it is still cleanest for overlays and the only documented single tree. It stays the long-term option.
- s2 as stated is not recommended; (d) is its best variant.

**Recommendation, by end-state design**
1. **s5, with s1 as its degenerate case.** It is one mechanism driven by one signal (covering rects) that also covers the whole-pane fallbacks. It adds no windows, no alpha swapchain and no owner chain, and it keeps the per-tab host process.
   - Natively handled (INFERENCE until spiked): toast, tooltips, menus, dropdowns and the find bar's pixels. Page dialogs and `<select>` lists are also handled (egui lists).
   - Not handled: transitions, split view, graph cards and scrims; these use a full hole. Text-taking overlays (find bar, Ctrl+K, address bar) need focus returned to the app, which s5 does not remove. Since the user is not typing in the page then, a full hole (s1 behaviour) is acceptable (INFERENCE).
2. **s1 first as an additive stepping stone.** The rect-valued detector and focus handback are reused by s5, so there is no rework.
3. **s3** only if s5 or s1 prove brittle; it is the cleanest but needs the DComp/WinRT split resolved and a second path.
4. **(d), then s4 and s2.**

The detector must evaluate before layout, since a one-frame-late handoff paints the host over a new overlay. The existing `popups_state` signal (`debug/export.rs:446-465`) is available only after egui runs. It also misses `layer_painter` drawing and the Background layer (divider, spinner).

**Measured 2026-11-21 (z4 spike, run `2026-11-21-z4-gate3`, untimed counts, spike reverted)**
The lifted host stays owned by the app, which keeps focus, and the region is set from the app process. Counts are over 2 s on a page that animates a corner square every frame.

| State | Capture frames | Page frames |
|---|---|---|
| Lifted, app active | 96 | 121 |
| Not lifted (today) | 96 | 120 |
| Lifted, fully covered by another window | 84 | 120 |
| App minimized (host hidden with it) | 2 | 0 |

- **Capture stays live while the host is shown or covered.** Chromium did not throttle the covered page, which stayed `visible`. Minimized, the page stops drawing.
- **A hole works.** `SetWindowRgn` (pane minus the area rects of every visible non-Background egui layer that meets the pane) succeeded when called from the app process on the host's window. At the Ctrl+K popup's centre, `WindowFromPoint` gave the app window and the pixel was the popup. Outside the hole it gave the host, showing the page. Esc removed the hole. The screenshot (`gate-hole.png` in the run folder) shows the popup over the live page. The hole followed the popup when it moved on its second frame.
- **Restore glitch:** on restore from minimize, the host shows at its final place while the app window is still animating up from the taskbar (`gate-no-hole.png`).
- **The hole lands a frame late** (a3, run `2026-11-21-a3-d2-frame-ct-2`, 20 Ctrl+K opens per arm, A B B A in one launch). The first changed pixel at the popup's centre came at a median of 34.1 ms with the host lifted and the region set from the app just before its present. All 20 of those took about two display frames. With the host not lifted, the median was 31 ms: half the opens took 13-17 ms and half took 30-35 ms. So the region took effect one composition after the app's own frame whenever the app made the earlier one. The popup appears up to a frame late, and the page shows in its place for that frame; no wrong frame was seen.
- **A click-through host passes clicks to the app** (d2, same run). The spike added `WS_EX_LAYERED | WS_EX_TRANSPARENT` and `SetLayeredWindowAttributes(255, LWA_ALPHA)` from the app process, and both succeeded. `WindowFromPoint` at the page then gave the app. A real click there reached the page through the app's own forwarding: the page counted the mousedown. Without the flag, the same click went to the host, and the page saw nothing. **The layered host still draws natively** (e1, run `2026-11-22-e1-ct-latency`, 30 keys per arm, A B B A): typing at the page measured 16.9 ms median with click-through and 16.9 ms without. The captured frame under the host takes about two frames, so what shows is the host.
- **The app should place the host and cut its holes, not the host** (g2, run `2026-11-22-g2g3-place-steal-2`, A B B A). The spike sent the place and the hole rects to the host over the pipe, and the host made the same `SetWindowPos` and `SetWindowRgn` calls. Window drags, 16 steps per arm: the page lagged the title bar by 0 ms in all 16 when the app placed it, and by a median of 14.5 ms (p90 17.3) when the host did. Ctrl+K opens, 20 per arm: median 33.5 ms (p90 36) when the app cut the hole, 34.4 ms (p90 48.5, three near 49) when the host did. The pipe hop costs a frame on moves and widens the tail on holes.
- **Not tested:** a popup's shadow outside its area rect (the page covers it), and hover tooltips.

**Unknown, and the cheapest falsifier**
- **Pointer events.** Answered by d2 above: a click-through host leaves hover and clicks with the app.
- **The stale quad inside a hole** next to live page pixels.
- **The lifted host's foreground behaviour.** Answered: see the keylat survey, experiment 7 (f2 and g3).
- **Page-owned popups.** WebView2's own popups under a hole are not examined.
- **The swapchain kind is instance-wide** (confirmed: `Dx12SwapchainKind` is an instance setting). A visual-based surface would therefore change the main swapchain too.

**Claim tally (81 checks across five angles):** 48 confirmed, 3 refuted, 30 unverified.

Refuted:
1. Hybrid angle: "all overlays except toast and transition are triggered by an action that already moves focus into the app". Hover tooltips and graph overlays need no focus move.
2. Transparent angle: re-owning `GWLP_HWNDPARENT` per tab as routine. Win32 docs say ownership cannot be transferred after creation; the spike's cross-process swap is undocumented behaviour.
3. In-process angle: "about 4,500 lines" of WebView2 host. It is 3,347.
