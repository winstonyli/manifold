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
| s1 hybrid | The host is shown only while nothing covers the pane; otherwise the quad is drawn. | About 1.5 frames, via an ack and a delayed leave (INFERENCE). | 18-19 ms when native; 35 ms during any overlay. | Handoff state machine, cover predicate, focus handback. | Nothing. | Toast or tooltip flap; capture liveness unmeasured. |
| s2 classic | Un-owned page window behind a transparent app window (DxgiFromVisual, `NOREDIRECTIONBITMAP`, region or layered holes). | Zero handoff. | Unmeasured when DWM blends over the page. | Alpha swapchain, hole input routing. | Nothing. | An owned window is always above its owner, so "behind" needs un-owned stacking and risks foreground ping-pong; occlusion may pause the page. |
| s2b owner inversion | The app is owned by the host. | Zero handoff. | Same as s2. | Owner re-pointing per tab. | Nothing. | The app window dies with a host. Rejected. |
| (d) overlay window | A second alpha window above the lifted host holds the overlays. | Zero handoff (INFERENCE). | 19 ms. | Layer split of egui output, owner chain. | Nothing. | Re-owning is undocumented (refuted as "routine"). |
| s3 in-process | WebView2 and egui share one DComp tree. | Zero handoff. | Native. | DComp swapchain app-wide, STA on the winit thread. | The focus, z-order and drag problems of a lifted window. | A second code path beside the host protocol; the capture path stays for cards, splits and transitions. |
| s4 popup windows | One popup window per overlay. | Per-window schedule. | 19 ms. | Multi-window renderer, per-window DPI. | Nothing. | Still needs s1 for transitions and split view; DeferWindowPos is probably per-thread, so moves cannot be atomic (INFERENCE). |
| s5 holes (new) | `SetWindowRgn` on the lifted host removes the covered rects; the quad and egui show through. | About 1 frame if hole and overlay land in the same DWM frame. | 19 ms outside the holes. | Rect list over the protocol, a region applied in the host. | The all-or-nothing cover test; s1 becomes the case where the hole is the whole pane. | Unspiked on a composition-hosted, cross-process, owned window. |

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

**Unknown, and the cheapest falsifier**
- **Capture liveness while the host is shown.** It gates s1, s4 and s5, and nothing has measured it. Probe: log `FrameArrived` count and `SystemRelativeTime` age with the host shown, covered and minimized. This needs a visible window, so it needs the user's ask.
- **s5 itself.** Apply a fixed `SetWindowRgn` hole in the host and check whether the page clips and hit-tests, then make the hole follow a toast. This also needs the user's ask (it takes the foreground).
- **Pointer events.** With the host on top, the app sees no hover or click over the pane, so click-outside (`popup_frame.rs:12-17`) needs host-to-app pointer notifications.
- **The stale quad inside a hole** next to live page pixels.
- **The lifted host's foreground behaviour.** The host has `WS_EX_NOACTIVATE` (`window.rs:52-62,78`) yet became foreground on click (survey spec lines 199-200).
- **Page-owned popups.** WebView2's own popups under a hole are not examined.
- **The swapchain kind is instance-wide** (confirmed: `Dx12SwapchainKind` is an instance setting). A visual-based surface would therefore change the main swapchain too.

**Claim tally (81 checks across five angles):** 48 confirmed, 3 refuted, 30 unverified.

Refuted:
1. Hybrid angle: "all overlays except toast and transition are triggered by an action that already moves focus into the app". Hover tooltips and graph overlays need no focus move.
2. Transparent angle: re-owning `GWLP_HWNDPARENT` per tab as routine. Win32 docs say ownership cannot be transferred after creation; the spike's cross-process swap is undocumented behaviour.
3. In-process angle: "about 4,500 lines" of WebView2 host. It is 3,347.
