---
status: done
---

# Where manifold's extra frame goes (keylat, WebView2 tab vs Edge)

A read-only survey, not a design (2026-11-18, at d1be9baa; `file:line` cites are as of that commit). Nothing was decided.

Measured: median 34.1 ms in manifold against 15.5 ms in Edge, a gap of 18.6 ms (run 2026-11-18-keylat-edge-e439, quiet machine at 6% CPU, docs/runs.md:1255).

**Answer.** The gap is real and is one whole compositor pass. The most likely cause (inferred, but consistent with every measurement) is that DWM composes the page twice:
- **C1:** Chromium's frame is composed into the WGC capture of the off-screen host window. This is the pass in which Edge's change reaches the screen.
- **C2:** the app's present of that capture is composed one pass later.

No host or app step adds a timed or vblank-aligned wait. This agrees with PARKED.md:203 and :228. Confirmed 2026-11-19 against DWM's vblank times in all 56 trials (experiment 3's result), and in the same trials against the host's own window, which matches Edge (experiment 4's result).

**How far this reaches.** The surveys:
- read scripts/keylat.ps1 in full and opened the raw folders of runs 2026-11-18-keylat-edge-e439 and 2026-11-11-keylat-capture-split;
- read capture.rs, composition.rs, window.rs, input.rs, flush.rs and main.rs:520-615 in the WebView2 host, plus wake.rs, frame_sink.rs and transport.rs in the protocol crate;
- read gpu.rs:1-1158, event_loop.rs, pacing.rs, view_ipc.rs and parts of process_manager.rs and view_io.rs in the app, and wgpu-hal 30.0.1's dx12 code;
- grepped the host for `FRAME_INTERVAL|sleep(`, which found only startup retries at main.rs:660 and window.rs:135;
- grepped the host for `FreeThreaded|DO_NOT_WAIT|MinUpdateInterval|DirtyRegion`, which found nothing.

Nothing was built or run.

## 1. The path

Times are measured from t0, the key. The marks mean: [V] waits for a vblank or a composition; [V, shared] does so on both arms; [V, extra] is the step only manifold has.

1. **Harness t0.** keylat.ps1:104-105 reads `c0 = GetPixel` (a blocking read), then takes the QPC stamp, then sends `keybd_event 'A'`. Verified by reading.
   - Because the stamp follows a blocking read, t0 lands just after a readback returns. The random 300-700 ms sleep before it (:102) therefore does not randomise the key's phase against the display. The code order is verified; the phase-locking effect is inferred.
   - This explains why Edge's results are nearly constant (14.6-17.4 ms), where a random phase would spread them over about 16.7 ms.
2. **Key to app to host pipe.** The app sends the key inside the winit event, 0.9 ms after the OS has it, and the writer thread puts it on the pipe 0.2 ms later.
   - Code verified by reading: event_loop.rs:304, :427-458 and view_io.rs:239-251, :353-367. Keys are never coalesced (view_io.rs:104-110).
   - The timings come from run 2026-11-08-keylat-stamps-2 (PARKED.md:203). That run is at 147dc51e-dirty, at 34% CPU, from the old poll-loop era.
3. **Host wakes.** The reader thread calls SetEvent, and MsgWaitForMultipleObjectsEx returns.
   - Code verified by reading: transport.rs:64-71, main.rs:177-182, :611-613 and wake.rs:97-141.
   - The host has been event-driven since 2026-11-09 (PARKED.md:205); 2026-11-11 is only when it was re-measured.
   - The old 8 ms poll loop cost 5.7 ms here. Removing it moved the median only from 35 to 34 ms (runs 2026-11-08-keylat-edge-2 and 2026-11-11-keylat-edge-hostloop, docs/runs.md:899). The current cost has never been stamped.
4. **CDP Input.insertText.** The call is async, its completion is ignored (input.rs:101-107, :301-310), and it completes about 1.0 ms after the call (capture-split run). Verified by reading. The page flips on `input` (keylat.ps1:124-127).
5. **[V, shared] Chromium paints, then DWM composition C1.**
   - Edge's change shows on the first GDI read, median 15.5 ms. 46 of 50 Edge trials land on poll 1, 3 on poll 2, and 1 reads 5.5 ms (samples.json). Verified by reading.
   - For manifold, C1 composes the host window: shown, but parked at -32000,-32000 (window.rs:77-91), hosting a DesktopWindowTarget (composition.rs:27-32). WGC captures it with CreateFromVisual and a dispatcher-bound pool of 2 buffers (capture.rs:48-56). Code verified by reading.
6. **WGC frame arrives at the host.** Median 15.9 ms after insertText. Recomputed from host-15036.tsv and host-22624.tsv (56 rows) of the capture-split run.
   - About 41 of 56 frames arrive at 14.2-17.7 ms. 15 of 56 arrive a whole frame late, at 29.2-33.3 ms.
   - Each frame's SystemRelativeTime lies 11.2-15.0 ms after arrival (median about 12.8). Taken modulo 16.667 ms it sits at 10.92-11.04 in every row, so it is locked to the vblank grid.
   - Verified by reading the raw rows. Reading this as "the capture is C1's output, stamped for the vblank C1 targets" is inferred.
   - Rough timeline (inferred): the capture arrives at about key + 1.3 + 15.9 ≈ 17.2 ms, roughly 1.7 ms after GDI has already seen C1.
7. **Host copies the frame and hands it over.**
   - The FrameArrived handler only stores the frame (capture.rs:61-79).
   - On the next loop turn, after dispatch_queued and after any pending blocking `control.send` calls (main.rs:511-578), the host runs CopyResource, then a blocking Map (capture.rs:137-141), then `sink.offer`. offer passes no damage hint, so it scans every row (frame_sink.rs:105-139). Then it sends FrameReady (main.rs:582-598). Verified by reading.
   - Arrival to hand-over is 1.2 ms median (stamps-2, old era).
   - The capture device is created on the default adapter (capture.rs:188-198) and measured on the 780M, while the app runs on the RX 9060 XT (frame-path plan :249; PARKED.md:173).
8. **App wakes, uploads and redraws at once.** No vblank wait.
   - The reader wakes the loop only when the frame slot was empty (process_manager.rs:840-859). on_view_wake drains and uploads, then calls request_redraw unless the mode is Fifo (pacing.rs:133-144). The refresh-rate cap applies only to the loop's own redraws (event_loop.rs:187-197).
   - Code verified by reading. Stamps: upload 0.5 ms, present 1.1 ms (stamps-2). These are CPU call returns, not GPU completion or display times.
9. **Present.** DX12 (gpu.rs:183-184), Immediate (gpu.rs:6, :365-369), frame latency 1 (gpu.rs:392). wgpu-hal turns that into a FLIP_DISCARD swapchain with 2 buffers and calls `Present(0, ALLOW_TEARING)` (dx12/mod.rs:1501, :1536-1538, :1834-1841). Verified by reading.
   - PresentMon reported "Composed: Flip, AllowsTearing=0" (devlog.md:592, 2026-10-17). That predated the DX12 default (runs 2026-10-22-ab3-*); re-checked on DX12 on 2026-11-19 with the same result (experiment 1's result below).
10. **[V, extra] DWM composition C2 picks up the app's flip, and GetPixel sees it.** Detection comes 11.6 ms after the present (stamps-2).
    - 45 of 50 manifold trials land on poll 2 (32.5-37.6 ms) and 5 on poll 3 (48-50 ms). None landed on poll 1 (samples.json, verified by reading).
    - That this is a second composition is inferred.

**Arithmetic caveat.** Steps 2, 7 and 8 come from a 2026-11-08 build, step 6 from a 2026-11-11 run at 45% CPU, and the medians from the quiet 2026-11-18 run. How today's 34.1 ms splits across the stages is unmeasured.

## 2. Ranked suspects for the extra ~18.6 ms

1. **A second DWM composition. Confidence: high that it is the mechanism, but inferred.**
   - For: the capture is phase-locked and stamped for a future vblank (step 6). It arrives just after GDI has seen C1. The work after capture is a few ms of CPU time. The gap has stayed at 17-19 ms while the host loop and app pacing changed (2026-11-08, -11, -15 and -18 runs). PARKED.md:203 and :228 reach the same conclusion.
   - Against or missing: no DWM frame counter or PresentMon displayed-frame figure ties the capture's pass to the app's present.
2. **A difference in present path or adapter (part of the gap, or a competing account). Confidence: low to medium.**
   - Manifold's present may be a composed flip, and possibly cross-adapter: rendered on the eGPU, captured on the iGPU, and the adapter driving the monitor is not recorded. Edge may get an independent flip or a hardware overlay (MPO).
   - Neither PresentMode on DX12, nor the display's adapter, nor Edge's GPU adapter has been observed.
   - Cross-adapter copies and GPU completion happen after the CPU present stamp, so they are not in the 2.8 ms.
3. **The harness. It does not create the frame, but it limits resolution. Confidence: high that the separation is real.**
   - The separation is complete: manifold never landed on poll 1, and Edge reached poll 2 in only 3 of 50 trials.
   - Results come in whole polls because t0 is phase-locked to the c0 read (step 1). That narrows the uncertainty rather than leaving it at (0, 33] ms.
   - Two survey claims were dropped as wrong. The 17.0 vs 15.5 ms "mean poll" difference does not mean the arms run on different clocks; it is an averaging artifact (keylat.ps1:108, :115 average different numbers of reads per trial). And the random sleep does not randomise the phase.
4. **Host and app work after capture. Confidence: low for the median, possible for the tail.**
   - The stamps say about 2.8 ms. But the keylat page repaints the whole viewport, so each key pays a whole-frame row scan in the host and a whole-frame upload in the app. A whole 1080p upload measured 8.5 ms (frame-path plan :233-238). Window size is not recorded for either arm (keylat.ps1:148-154; event_loop.rs:83-88).
   - Even about 13 ms of work would still miss C1 and land in C2, so this cannot remove the frame. It may feed the poll-3 tail.
5. **Late captures. Confidence: low for the median, likely for the tail.**
   - 15 of 56 captures arrived a frame late but still phase-locked (capture-split run, at 45% CPU), so the delay happens before WGC delivers the frame: in Chromium or DWM.
   - One possible cause is how Chromium picks its vsync or BeginFrame source, or applies its occlusion logic, for a window at -32000,-32000. Nothing in window.rs, composition.rs or main.rs:135-200 sets either (grepped).
6. **The DXGI frame-latency wait blocking acquire. Confidence: low, tail only.**
   - The mechanism is real code: Dx12UseFrameLatencyWaitableObject defaults to Wait (wgpu-types backend.rs:867-868; dx12/mod.rs:1734-1738), and the active loop presents about 58 times a second while typing (devlog.md:592; event_loop.rs:187-196, :270-273). A page-frame acquire right after a loop present could block for up to a vblank.
   - The 1.1 ms stamp suggests it is rare. A survey claim that "the previous present was 539 ms earlier" was dropped as wrong: that figure is the host's frame send.
7. **The WebView2 runtime itself being slower than Edge. Confidence: low.**
   - insertText to capture (15.9 ms) about equals Edge's whole key-to-screen time.
   - But there is no plain-WebView2 control arm, and the runtime version is not recorded. The Edge baseline also changed builds between runs, from 157.0.4341.46 to .60 (docs/runs.md:899, :1180, :1255).

## 3. Cheapest experiments, ranked by information per effort

1. **PresentMon on the current build during keylat. About 15 min, no code change, untimed.**
   - Capture PresentMode, AllowsTearing and displayed latency for manifold.exe and for Edge's GPU process. Log the monitor's adapter (DXGI outputs or EnumDisplayDevices).
   - Supports suspect 1: manifold is a composed flip, Edge is the same or an independent flip, and both run on the display's adapter.
   - Supports suspect 2: manifold is cross-adapter or composed while Edge is an independent flip or MPO.
   - This also re-checks the stale 2026-10-17 observation on DX12.
   - **Result (2026-11-19, run `2026-11-19-n1-presentmon-keylat`, release build at fb7f8f4c, quiet: 10.6% total, CPUs 8
     and 9 under 4%).** keylat: manifold median 34.7 ms, Edge 17.7 ms (n=50 each), the same gap as before.
     - manifold on DX12: every one of 2068 presents over two launches is `Composed: Flip`, `AllowsTearing=0`,
       `SyncInterval` 0, `PresentFlags` 512 (`ALLOW_TEARING`, refused because the window is composed). No independent
       flip. While typing it presents every 18.6 ms (median, p90 19.2); present to displayed 26.0 ms median, p90
       33.6; GPU time 2.0 ms.
     - Edge: PresentMon saw only two `msedge.exe` swapchains with 58 presents each and no displayed time, so the page's
       frames reach DWM some other way, presumably DirectComposition (inferred, not checked). Edge's present mode stays
       unobserved, so this run cannot tell suspect 1 from an Edge-side independent flip or MPO.
     - The display's adapter (2026-11-19, run `2026-11-19-o2-o3-keylat-check`, `keylat.ps1` now logs it per launch):
       both windows sat on `\\.\DISPLAY24`, 2560x1440, which GDI (`EnumDisplayDevices`) and DXGI (`EnumOutputs`)
       both put on the 780M; DXGI lists no output on the RX 9060 XT. WMI's `Win32_VideoController` had shown
       2560x1440 on the RX 9060 XT (`display.txt`), which DXGI contradicts. So the app renders on the eGPU (gpu.rs
       picks it) and presents to a display the iGPU scans out: a cross-adapter present (suspect 2's case). It
       does not change experiment 3's result, which counts in vblanks.
     - Window sizes differ between the arms: manifold's client area was 800x600, Edge's 1249x1364 (same run), so
       experiment 6 has its first data point.
     - The run's exit 1 was the script's teardown (`--terminate_existing_session` printing a warning to stderr under
       `$ErrorActionPreference = 'Stop'`), after keylat and the capture had finished; `keylat.ps1 -PresentMon` now
       stops PresentMon without it (exit 0, same run).
2. **Harness instrumentation (script only, about 30-60 min).** Stamp each trial's phase with DwmGetCompositionTimingInfo (qpcVBlank, period, cFrame), log every poll's QPC, and move t0 to a random offset after the c0 read.
   - Yields interval-censored per-trial latency and latency plotted against phase.
   - A clean step of one composition at every phase supports suspect 1. A gap that varies with phase shrinks it toward an artifact.
   - Optionally replace GetPixel with Desktop Duplication (AcquireNextFrame's LastPresentTime) for exact composition times.
3. **DWM frame-counter stamp build (throwaway, about 20 lines plus about 1 min of keylat, untimed).**
   - The app logs DwmGetCompositionTimingInfo cFrame and the swapchain's frame statistics at each present. The host logs each capture's SystemRelativeTime and arrival, which also re-measures today's stage split for the event-driven host.
   - Confirms suspect 1 if the present is displayed at the capture's frame + 1 in nearly every trial. Kills it if they land in the same frame.
   - **Result (2026-11-19, run `2026-11-19-o1-keylat-dwm-stamps`, release build at f224de19 plus throwaway stamps,
     reverted; CPU 13-21%; 56 trials over two launches).** keylat median 35.2 ms. Each process stamped QPC and
     `DwmGetCompositionTimingInfo` (`qpcVBlank`, the next vblank; its `cFrame` counted calls, not frames, so the
     vblank times stand in for frame numbers); the host also stamped each capture's `SystemRelativeTime`, keylat each
     trial's key and detection. QPC is 10 MHz, the period 16.67 ms. Medians from the key:
     | step | ms |
     |---|---|
     | capture arrives in the host | 18.0 |
     | host sends FrameReady | 19.1 |
     | app presents | 20.1 |
     | the vblank the capture is stamped for (S) | 29.2 |
     | GDI sees the change | 35.2 |
     - The capture's `SystemRelativeTime` is exactly the next vblank (S), and it arrives 11.5 ms before S: it is the
       output of the composition DWM has just made for S (C1).
     - In all 56 trials the app presents before S (9.5 ms before, median), so the next vblank after the present is S
       itself; but C1 is already composed, so the present waits for the composition after S (C2). PresentMon's 26 ms
       present-to-displayed (experiment 1) is that 9.5 ms plus one period.
     - GDI saw the change 0.22-0.48 frames after S in every trial, never before it: once C2 is composed. Edge's 17.7 ms
       lands about 0.7 frames before S, at C1.
     - So suspect 1 holds, in every trial and with no slack: the frame is structural. Anything drawn from a capture of
       composition N can show at N+1 at the earliest, and the host and app steps (2.1 ms from arrival to present) are
       not what costs it. Making them faster cannot help; only not capturing (PARKED "Native hosting of the focused
       tab") removes the frame.
4. **Same-trial two-pixel test (throwaway host change plus keylat variant, about 1-2 h; takes the foreground about 40 s per launch).**
   - Move the host window on screen and poll one pixel in it and one in manifold.
   - Expected under suspect 1: host about 16 ms (like Edge), manifold about 34 ms, exactly one composition apart in the same trial, with no launch or phase confound.
   - **Result (2026-11-19, throwaway reverted): confirmed, one frame apart in 49 of 50 trials.** keylat lifted the
     host window that shows the page (no host change: it composes its own visual like any window) beside manifold's,
     probe rows aligned, and read both pixels with one BitBlt of a one-row strip per poll (poll 17.0 ms, as with one
     GetPixel). Run 2026-11-19-p2b-host-vs-app, 2 launches x 25 trials, client 800x600, quiet machine (15% CPU):

     | | median | mean | p90 |
     |---|---|---|---|
     | host window (the page, uncaptured) | 17.1 ms | 18.1 ms | 19.2 ms |
     | manifold (same trials) | 33.9 ms | 35.4 ms | 36.7 ms |
     | manifold minus host, per trial | 16.7 ms | 17.2 ms | 17.9 ms |

     The host's own window matches Edge (16.8 ms in experiment 6), so the WebView2 runtime and the input path cost
     nothing (suspect 7 is dead; experiment 5 is moot) and native hosting would win the whole frame.
   - The variant is now `keylat.ps1 -HostPixel` (2026-11-19; every poll is one strip read, with one probe or two),
     so a native-hosting prototype can be measured the same way. Check run 2026-11-19-hostpixel-check-2 (n=10):
     host 17.8 ms, manifold 34.9, per-trial difference 16.8, poll 17.2.
   - A first attempt read "the host window shows only white" (runs 2026-11-19-p2-host-diag2 to -diag4). That was the
     wrong window: a keylat launch has four `manifold-webview2-host` windows (one per WebView2 host process, all with
     that title), and only the shown tab's has the page; the probe matched by title and got a hidden one. Its
     1008x729 client was the DPI rescale on moving from -32000 to the monitor, not a missing resize. A red sprite and
     a magenta class brush showed every host's visual composed into its window (run 2026-11-19-q1-host-lift). Also
     learned: one screen GetPixel waits about one composition, so two of them per poll doubled the interval to 33 ms
     (run 2026-11-19-p2-host-onscreen, which is also void for load: 97-100% CPU from another session).
5. **Plain WebView2 control arm (a few hours).** A minimal windowed WebView2 host as a third `-Build` arm, run Edge, plain WebView2, manifold in A B C C B A order, recording the runtime version.
   - Plain WebView2 equal to Edge points to capture and re-composition. Equal to manifold points to the runtime or input path (suspect 7).
6. **Window size control (about 30 min).** Fix the same client size for both arms (Edge `--window-size`, manifold via settings), log GetClientRect, and repeat A B B A at a small size and at 1080p.
   - A tail that moves with size supports suspect 4. Unchanged kills it.
   - **Result (2026-11-19): size moves nothing; suspect 4 is dead for both median and tail.** keylat.ps1
     `-ClientSize WxH` sets both windows to the same client size. A B B A, 25 trials per launch, quiet machine
     (runs 2026-11-19-p3-keylat-size-800x600 and -1240x1300):

     | client size | manifold median / mean / p90 | Edge median / mean / p90 | gap (median) |
     |---|---|---|---|
     | 800x600 | 35.5 / 37.6 / 47.1 ms | 16.8 / 18.9 / 32.9 ms | 18.7 ms |
     | 1240x1300 | 34.6 / 36.8 / 48.7 ms | 16.7 / 17.4 / 18.4 ms | 17.9 ms |

     A window 3.4 times the area costs manifold nothing measurable, so the per-key whole-frame scan and upload sit
     inside the frame. Edge's p90 at 800x600 is a few late trials in one run, not a size effect (its 1240x1300 tail
     is tight).
7. **Native-hosting spike: composition hosting or a DWM thumbnail (half a day, throwaway worktree).** A median of about 16 ms confirms suspect 1 and previews the remedy.
   - Not known: whether a DesktopWindowTarget visual on an off-monitor window shows up in a DWM thumbnail.
   - **Result (2026-11-19, throwaway on f8663e2d, to be reverted): confirmed by lifting, not thumbnailing.** The
     focused tab's existing host window was made owned by the app window (`GWLP_HWNDPARENT`), stripped of its frame
     and moved over the pane on every frame and every app move, falling back to -32000 (and so to the captured quad,
     still drawn underneath) whenever a transition, split, non-tab view or any egui layer covers the pane. Keys still
     went to the app and on through CDP. Run `2026-11-19-t1-lift-ab` (timed, quiet, 26 trials per arm, alternating
     launches): capture 35.3 ms median (p90 50.3), lift 19.1 (p90 19.8), lift with `SWP_ASYNCWINDOWPOS` 18.7 (p90
     20.7). Lifting wins 16 ms, the whole frame, and removes the capture tail; async moves change nothing at rest.
     A click on the lifted page makes the host window the foreground window (run `2026-11-19-t1-lift-smoke`), so a
     design must choose between real focus in the host and keeping the app foreground. PresentMon in the same run:
     manifold, the host and msedgewebview2 are all "Composed: Flip" in both modes. The thumbnail question above is
     moot for this design.
   - **Window behavior (2026-11-20, run `2026-11-20-t1-lift-behave3`, untimed): fine.** Moving the app 40 px at a
     time, the page reached its new place in the same screen read as the title bar in 24 of 24 steps (with and
     without `SWP_ASYNCWINDOWPOS`); the owned host hides on minimize and the page is back 37-44 ms after restore;
     another window covers it, and activating the app puts it back on top.
   - **Focus in the host (run `2026-11-20-t1-lift-accel2`): no keys reach the page.** After the click the host is
     the foreground window, but its thread's focus is the host's own top-level window (`ManifoldWebView2Host`):
     typing and all 10 chords tried (Ctrl+K/L/T/Tab/Shift+Tab/=/0/F, Esc, Alt+Left) were dropped and
     AcceleratorKeyPressed never fired.
   - **MoveFocus on `WM_SETFOCUS` fixes it (run `2026-11-20-t3-liftf-accel`, untimed, CPU 5%).** With the host
     calling `controller.MoveFocus(PROGRAMMATIC)` whenever its window gets Win32 focus, focus lands in WebView2's
     `Chrome_WidgetWin_0` and native typing shows the key in 18.0 ms median (p90 19.9, 25 of 25), level with the
     lifted CDP path. AcceleratorKeyPressed reports every chord, and `SetHandled` keeps one (Ctrl+K) from the page,
     so app shortcuts can be taken there. Ctrl+L/T/Tab/Shift+Tab/=/0 and Alt+Left reached the page; Ctrl+F opened
     WebView2's own find window, which took the foreground and the following Esc, so the app's chords (find among
     them) must be handled there.
   - **An owned host takes the foreground on any page press, lifted or not (run `2026-11-22-f2-focus-after-click`,
     untimed, CPU 12-17%).** With the app in the foreground, the host became the foreground window 0.3-2.4 ms after
     every page press. That held lifted, lifted and click-through (the click went to the app, which forwarded it),
     and off-screen while still owned. A click posted to the app's queue had the same effect, though it is not real
     input and so gives the app no foreground right. The press is enough; the release changes nothing. A click on
     the app's own window took the foreground back in 0.2-1.2 ms. Unowned hosts in earlier runs left the app in
     the foreground (`2026-11-19` baselines), so ownership is what allows it. Consequences: the app loses focus on
     every page click (`on_window_focus(false)`), and focus reaches the host with no handover code.
     **Traced** (g3, run `2026-11-22-g2g3-place-steal-2`, the host logging activation with stacks): on a forwarded
     press the host got `WM_ACTIVATE` and `WM_SETFOCUS` inside `SendMouseInput`, from
     `EmbeddedBrowserWebView.dll`, so WebView2 activates its own window. With another window in the foreground,
     three clicks posted to the app activated the host only locally: the other window kept the foreground all
     three times, so a background app's host does not steal it (the 2026-10-07 game incident needs another cause).
     A real page click on a lifted host without click-through goes to the host itself (`WM_MOUSEACTIVATE`, then
     click-activate from its own message loop).
8. **CEF arm (needs the CEF runtime and a way to open a CEF tab; keylat.ps1:20-24 has no engine switch).**
   - CEF uses software OnPaint (cef main.rs:203, :206) with no DWM pass in between. A median between Edge's and WebView2's would support suspect 1.
9. **Acquire span during a fast typing burst (untimed span comparison).** Compare the `acquire` tracing span (gpu.rs:1119) at frame latency 1 against 2. Tests suspect 6, tail only.
10. **Capture device on the app's adapter, chosen by LUID (throwaway A/B).** Expected: no change in the median, possibly a better tail. Do it only if experiment 1 shows cross-adapter paths.

## 4. Open questions

- Is manifold's DX12 present still a composed flip, and which adapter drives the monitor (answered 2026-11-19: the 780M; the monitor is cabled to the laptop, PARKED "Capture runs on the iGPU")? Which present mode does Edge get?
- When does a GDI GetPixel on the screen DC update: at composition or at scanout? Does WGC's SystemRelativeTime mark the target vblank of the pass that produced the frame? The whole "C1 then C2" reading depends on both.
- What causes the 27% of late captures? Does the window parked at -32000,-32000 affect Chromium's vsync or occlusion handling? Do they explain manifold's poll-3 trials?
- How does today's 34.1 ms split across stages with the event-driven host? No stamp run has been made since 2026-11-11.
- What are the window sizes, the WebView2 runtime version and the display configuration in the keylat runs? Sizes, monitor and adapter are logged per launch since 2f1fbe19 (experiments 1 and 6); the runtime version still is not.
- Is the Edge 157.0.4341.46 to .60 change between baselines material? Inferred not, since the medians held.
- Doc issues found in passing, all fixed in the commit that added this file: PARKED's host-loop entry called the
  8.5 ms figure WebView2's "stage-and-diff" (the frame-path plan measured it as the app's upload; the host's copy is
  about 1.7 ms); "Frames cross the CPU twice" pointed at a capture-adapter entry that did not exist, and the plan's
  "Go" on the capture-adapter fix had none (now PARKED "Capture runs on the iGPU"); the backend comment in `gpu.rs`
  called the default `PRIMARY`, which is DX12 on Windows.
