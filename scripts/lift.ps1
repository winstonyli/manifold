<#
.PARAMETER Verdict
<passes>/<trials>, for example 20/20. With -Check, sets the launch count (-Order cycles) and counts a launch as passing when its check emits a $true and no $false,
then prints `VERDICT pass k/n` and exits 1 when k is below <passes> (or fewer than <trials> trials ran).
#>

# Probe harness for the native hosting spikes (docs/superpowers native hosting plan): a fork of keylat.ps1, grown through
# the overlay and keylat surveys. Every mode launches a real manifold window and takes the foreground, so ask before
# each run and launch it through ~/.claude/runs/run.ps1 (-Kind probe -Priority Normal). Always needs -Build name=exe.
#
# Key-to-screen latency, A/B between builds of the host (Windows only; real window, takes the foreground).
#
#   lift.ps1 -Build a=<exe>,b=<exe> [-Order a,b,b,a] [-Trials 25] [-PresentMon] [-ClientSize WxH] [-HostPixel]
#            [-Check <name>] [-Verdict <passes>/<trials>]
#
# -Check runs one named check per launch (the ValidateSet below; each is a Check-<name> function, in this file or in
# g2checks.ps1, whose page is mapped in $page). With -Verdict each launch is one trial, and <trials> sets the number of
# launches (-Order is cycled to that length). A check's [bool] outputs are its assertions: the trial passes when it
# emitted at least one and none is $false (a throw, such as a Wait-Until timeout, also fails it). Void any other bool. After all
# trials the script prints `VERDICT pass k/n` and exits 1 when k is below <passes>. Without -Verdict a check's
# result is ignored. A check that prints only measurements returns nothing, so it never passes a -Verdict. A throw
# before the first check (page load, foreground, -ClientSize) stops the run with no VERDICT line, exit non-zero.
#
# -HostPixel also times the page in the WebView2 host's own window, in the same trials: it moves the host window that
# shows the page (a launch has one `manifold-webview2-host` window per host process, and only the shown tab's has the
# page, so it takes the one whose probe pixel is black) beside the app's window, topmost, with its probe on the app
# probe's row, and reads both pixels with one screen read per poll, so the poll stays one composition. It prints the
# host's numbers and the per-trial app minus host. One -Build is enough with it; browser builds have no host window.
# Use -ClientSize with it so the host window fits beside the app's on the monitor (the run fails if it does not).
#
# -ClientSize sets every window's client area to WxH physical pixels at its monitor's work-area corner before the
# trials, so builds whose windows open at different sizes compare at one size (the run fails if a window refuses it).
#
# -PresentMon records every present of the builds' processes with PresentMon (scoop `presentmon`, run as the current
# user) into `presentmon.csv` in $RUN_DIR (else the work folder), for PresentMode,
# AllowsTearing and present-to-displayed times. Each launch line names the monitor and adapter the window is on and its
# client size.
#
# A build whose exe is msedge.exe or chrome.exe is run as a browser app window on the same page, for a native baseline.
#
# Each exe is launched with --debug-commands in a visible window (its WebView2 host exe and DLLs must sit beside it,
# as in target/debug, so copy a build's whole set to its own directory). The window loads a page that flips its
# background on every key; the script sends a real key (keybd_event) and polls one screen pixel (GDI) until it
# changes. GDI returns one reading per compositor frame, so each result is quantized to the display's frame time
# (16.7 ms at 60 Hz); a difference between builds is what counts, not the absolute number (the monitor's scanout and
# pixel response are left out). Launches run in -Order (default A B B A over the first two builds) so drift hits both.
#
# Hands off for about 40 s per launch: the window takes the foreground and the script aborts if it loses it. Wait for
# the machine to be quiet first, and record the run through ~/.claude/runs/run.ps1 (-Priority Normal: a lowered
# priority would delay the poll). Prints per-launch medians (a launch can sit in either of two phases, a frame
# apart), then per-build median, mean and p90, and the second build minus the first.
#
# The page is served from 127.0.0.1:8123 (a file:/// address typed in the address bar is searched, not opened).
param(
    [Parameter(Mandatory)][string[]]$Build,
    [string[]]$Order,
    [int]$Trials = 25,
    [switch]$PresentMon,
    [string]$ClientSize,
    [switch]$HostPixel,
    [ValidateSet('trials', 'behave', 'accel', 'gate', 'frame', 'framect', 'ctlat', 'focus', 'placesteal', 's1', 'handover', 'altspace', 'caption', 'hold', 'restore', 'winkeys', 'suspend')][string]$Check = 'trials',
    [ValidatePattern('^\d+/\d+$')][string]$Verdict
)
$ErrorActionPreference = 'Stop'
if ($Verdict) {
    if ($Check -eq 'trials') { throw '-Verdict needs a -Check (a trial passes when its check emits a $true and no $false)' }
    $vPasses = [int]($Verdict -split '/')[0]; $vWant = [int]($Verdict -split '/')[1]
    $vOk = 0; $vRun = 0
}
if ($ClientSize) {
    if ($ClientSize -notmatch '^(\d+)x(\d+)$') { throw "-ClientSize wants WxH, got '$ClientSize'" }
    $cw = [int]$Matches[1]; $ch = [int]$Matches[2]
}
$Build = @($Build -split ',')
$exes = [ordered]@{}
foreach ($b in $Build) {
    $name, $exe = $b -split '=', 2
    if (-not $exe -or -not (Test-Path $exe)) { throw "-Build wants name=<existing exe>, got '$b'" }
    $exes[$name] = (Resolve-Path $exe).Path
}
$names = @($exes.Keys)
if ($false) { throw 'need two builds to compare (or -HostPixel)' }
$Order = if ($Order) { @($Order -split ',') } else { @($names[0], $names[-1], $names[-1], $names[0]) }
foreach ($o in $Order) { if (-not $exes.Contains($o)) { throw "-Order names '$o', which is not a -Build" } }
if ($Verdict -and $Order.Count -lt $vWant) { $Order = @(1..$vWant | ForEach-Object { $Order[($_ - 1) % $Order.Count] }) } # -Verdict n sets the launch count

Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Text; using System.Threading;
public static class K {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] struct GUITHREADINFO { public int cbSize, flags; public IntPtr active, focus, capture, menuOwner, moveSize, caret; public RECT rcCaret; }
  [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint tid, ref GUITHREADINFO gi);
  // GUITHREADINFO.flags of the thread that owns `h` (4 GUI_INMENUMODE, 2 GUI_INMOVESIZE, 0x10 GUI_POPUPMENUMODE), or -1.
  public static int GuiFlags(IntPtr h) { var gi = new GUITHREADINFO(); gi.cbSize = Marshal.SizeOf(gi); return GetGUIThreadInfo(GetWindowThreadProcessId(h, IntPtr.Zero), ref gi) ? gi.flags : -1; }
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder sb, int n);
  [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr h);
  [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int hh, uint flags);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, IntPtr pid);
  [DllImport("user32.dll")] static extern bool AttachThreadInput(uint a, uint b, bool attach);
  [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
  [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr h);
  [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr h, IntPtr dc);
  [DllImport("gdi32.dll")] static extern uint GetPixel(IntPtr dc, int x, int y);
  [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] static extern void mouse_event(uint f, uint dx, uint dy, uint d, UIntPtr e);
  [DllImport("kernel32.dll")] static extern bool QueryPerformanceCounter(out long c);
  [DllImport("kernel32.dll")] static extern bool QueryPerformanceFrequency(out long f);
  static long Q() { long c; QueryPerformanceCounter(out c); return c; }

  public static string Title(IntPtr h) { var sb = new StringBuilder(256); GetWindowText(h, sb, 256); return sb.ToString(); }
  // The visible top-level window of `pid` with the largest area (the process makes small throwaway windows first).
  public static IntPtr FindMain(int pid) {
    IntPtr best = IntPtr.Zero; long bestArea = 0;
    EnumWindows((h, l) => {
      uint wp; GetWindowThreadProcessId(h, out wp);
      if (wp == pid && IsWindowVisible(h)) { RECT r; GetWindowRect(h, out r); long a = (long)(r.R - r.L) * (r.B - r.T); if (a > bestArea) { bestArea = a; best = h; } }
      return true;
    }, IntPtr.Zero);
    return best;
  }
  public static string Fg() { IntPtr f = GetForegroundWindow(); return f + " '" + Title(f) + "'"; }
  [StructLayout(LayoutKind.Sequential)] struct GUI { public int cb, flags; public IntPtr act, foc, cap, menu, move, caret; public RECT rc; }
  [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint tid, ref GUI g);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder sb, int n);
  static string Cls(IntPtr h) { var sb = new StringBuilder(128); GetClassName(h, sb, 128); return sb.ToString(); }
  // The active and focused windows of `h`'s thread, with their classes.
  public static string Focus(IntPtr h) {
    var g = new GUI(); g.cb = Marshal.SizeOf(g);
    if (!GetGUIThreadInfo(GetWindowThreadProcessId(h, IntPtr.Zero), ref g)) return "GetGUIThreadInfo failed";
    return "active " + g.act + " " + Cls(g.act) + ", focus " + g.foc + " " + Cls(g.foc) + " '" + Title(g.foc) + "'";
  }
  public static bool IsForeground(IntPtr h) { return GetForegroundWindow() == h; }
  public static void Topmost(IntPtr h) { SetWindowPos(h, new IntPtr(-1), 0, 0, 0, 0, 0x13); } // on top, not activated
  public static bool Foreground(IntPtr h) {
    IntPtr fg = GetForegroundWindow();
    uint me = GetCurrentThreadId(), them = fg == IntPtr.Zero ? 0 : GetWindowThreadProcessId(fg, IntPtr.Zero);
    keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero); // an Alt tap lets SetForegroundWindow through
    bool att = them != 0 && them != me && AttachThreadInput(me, them, true);
    ShowWindow(h, 5); BringWindowToTop(h); SetForegroundWindow(h);
    if (att) AttachThreadInput(me, them, false);
    return GetForegroundWindow() == h;
  }
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct MONITORINFOEX { public int cbSize; public RECT rcMonitor, rcWork; public uint dwFlags; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string szDevice; }
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct DISPLAY_DEVICE { public int cb; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string DeviceName; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string DeviceString; public uint StateFlags; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string DeviceID, DeviceKey; }
  [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr h, uint flags);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool GetMonitorInfo(IntPtr m, ref MONITORINFOEX mi);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool EnumDisplayDevices(string dev, uint i, ref DISPLAY_DEVICE dd, uint flags);
  // "<monitor device> on <adapter>, <monitor w>x<h>, client <w>x<h>" for the window's monitor (the nearest one).
  public static string Where(IntPtr h) {
    var mi = new MONITORINFOEX { cbSize = Marshal.SizeOf(typeof(MONITORINFOEX)) };
    GetMonitorInfo(MonitorFromWindow(h, 2), ref mi);
    string adapter = "?";
    var dd = new DISPLAY_DEVICE { cb = Marshal.SizeOf(typeof(DISPLAY_DEVICE)) };
    for (uint i = 0; EnumDisplayDevices(null, i, ref dd, 0); i++) { if (dd.DeviceName == mi.szDevice) { adapter = dd.DeviceString; break; } dd.cb = Marshal.SizeOf(typeof(DISPLAY_DEVICE)); }
    RECT c; GetClientRect(h, out c);
    return string.Format("{0} on {1}, {2}x{3}, client {4}x{5}", mi.szDevice, adapter, mi.rcMonitor.R - mi.rcMonitor.L, mi.rcMonitor.B - mi.rcMonitor.T, c.R, c.B);
  }
  // Restores the window and sets its client area to w x hh at its monitor's work-area corner; false if it ends up
  // another size (the app clamped it).
  public static bool Resize(IntPtr h, int w, int hh) {
    ShowWindow(h, 9);
    var mi = new MONITORINFOEX { cbSize = Marshal.SizeOf(typeof(MONITORINFOEX)) };
    GetMonitorInfo(MonitorFromWindow(h, 2), ref mi);
    RECT wr, cr; GetWindowRect(h, out wr); GetClientRect(h, out cr);
    int dx = (wr.R - wr.L) - cr.R, dy = (wr.B - wr.T) - cr.B;
    SetWindowPos(h, IntPtr.Zero, mi.rcWork.L, mi.rcWork.T, w + dx, hh + dy, 0x14); // no z-order change, not activated
    GetClientRect(h, out cr);
    return cr.R == w && cr.B == hh;
  }
  [DllImport("user32.dll")] static extern IntPtr MonitorFromPoint(POINT p, uint flags);
  [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleDC(IntPtr dc);
  [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleBitmap(IntPtr dc, int w, int h);
  [DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr dc, IntPtr o);
  [DllImport("gdi32.dll")] static extern bool DeleteDC(IntPtr dc);
  [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr o);
  [DllImport("gdi32.dll")] static extern bool BitBlt(IntPtr d, int x, int y, int w, int h, IntPtr s, int sx, int sy, uint op);
  // The top-level windows titled `title` that belong to one of `pids`.
  public static IntPtr[] WindowsOf(int[] pids, string title) {
    var l = new System.Collections.Generic.List<IntPtr>();
    EnumWindows((h, x) => { uint wp; GetWindowThreadProcessId(h, out wp); if (Array.IndexOf(pids, (int)wp) >= 0 && Title(h) == title) l.Add(h); return true; }, IntPtr.Zero);
    return l.ToArray();
  }
  // The first visible menu window (class #32768) of process `pid`, or Zero.
  public static IntPtr MenuOf(int pid) {
    IntPtr r = IntPtr.Zero;
    EnumWindows((h, x) => { uint wp; GetWindowThreadProcessId(h, out wp); if ((int)wp == pid && IsWindowVisible(h) && Cls(h) == "#32768") { r = h; return false; } return true; }, IntPtr.Zero);
    return r;
  }
  public static RECT Bounds(IntPtr h) { RECT r; GetWindowRect(h, out r); return r; }
  // Moves the window's corner to x, y, topmost or not, without resizing or activating it.
  public static void Move(IntPtr h, int x, int y, bool topmost) { SetWindowPos(h, new IntPtr(topmost ? -1 : -2), x, y, 0, 0, 0x11); }
  [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h, uint f);
  [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint c);
  public static string At(POINT p) { IntPtr w = GetAncestor(WindowFromPoint(p), 2); return string.Format("{0} '{1}' owner {2}", w, Title(w), GetWindow(w, 4)); }
  public static int Pid(IntPtr h) { uint p; GetWindowThreadProcessId(h, out p); return (int)p; }
  public static bool OnScreen(POINT p) { return MonitorFromPoint(p, 0) != IntPtr.Zero; }
  public static POINT Probe(IntPtr h) { RECT r; GetClientRect(h, out r); POINT p = new POINT { X = r.R / 2, Y = r.B * 3 / 4 }; ClientToScreen(h, ref p); return p; }
  public static uint Pixel(POINT p) { IntPtr dc = GetDC(IntPtr.Zero); uint c = GetPixel(dc, p.X, p.Y); ReleaseDC(IntPtr.Zero, dc); return c; }
  // A 1 px cursor move and back: input for the window under the cursor, so an idle egui app draws a frame.
  public static void Nudge(POINT p) { SetCursorPos(p.X + 1, p.Y); Thread.Sleep(30); SetCursorPos(p.X, p.Y); }
  public static void Click(POINT p) { SetCursorPos(p.X, p.Y); mouse_event(2, 0, 0, 0, UIntPtr.Zero); mouse_event(4, 0, 0, 0, UIntPtr.Zero); }
  // --- f2: who takes the foreground on a page click ---
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern bool ScreenToClient(IntPtr h, ref POINT p);
  public static void Down(POINT p) { SetCursorPos(p.X, p.Y); mouse_event(2, 0, 0, 0, UIntPtr.Zero); }
  public static void Up() { mouse_event(4, 0, 0, 0, UIntPtr.Zero); }
  // The foreground window now, then each change over the next ms milliseconds as "<t>ms-><hwnd>".
  public static string Watch(int ms) {
    long f; QueryPerformanceFrequency(out f); long t0 = Q(); IntPtr last = GetForegroundWindow();
    var sb = new StringBuilder(last.ToString());
    while ((Q() - t0) * 1000 / f < ms) { IntPtr g = GetForegroundWindow(); if (g != last) { sb.AppendFormat(" {0:F1}ms->{1}", (Q() - t0) * 1000.0 / f, g); last = g; } }
    return sb.ToString();
  }
  // A click posted to the window's queue: no real input, so no foreground right from the input system.
  public static void PostClick(IntPtr h, POINT screen) {
    POINT c = screen; ScreenToClient(h, ref c); IntPtr l = (IntPtr)((c.Y << 16) | (c.X & 0xffff));
    PostMessage(h, 0x200, IntPtr.Zero, l); PostMessage(h, 0x201, (IntPtr)1, l); PostMessage(h, 0x202, IntPtr.Zero, l);
  }
  // --- t1 behaviour / t3 accelerator checks ---
  [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint type);
  public static IntPtr AtHwnd(POINT p) { return GetAncestor(WindowFromPoint(p), 2); }
  [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] static extern bool ShowWindowAsync(IntPtr h, int cmd);
  [DllImport("user32.dll")] static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
  public static IntPtr Owner(IntPtr h) { return GetWindow(h, 4); }
  public static long ExStyle(IntPtr h) { return GetWindowLongPtr(h, -20).ToInt64(); }
  public static long Style(IntPtr h) { return GetWindowLongPtr(h, -16).ToInt64(); }
  public static bool Iconic(IntPtr h) { return IsIconic(h); }
  // Visible and its window rect holds p: WindowFromPoint skips a click-through (layered, transparent) window.
  public static void Press(byte vk, bool down) { keybd_event(vk, 0, down ? 0u : 2u, UIntPtr.Zero); }
  public static IntPtr FgHwnd() { return GetForegroundWindow(); }
  public static bool Holds(IntPtr h, POINT p) { RECT r; GetWindowRect(h, out r); return IsWindowVisible(h) && p.X >= r.L && p.X < r.R && p.Y >= r.T && p.Y < r.B; }
  public static bool Visible(IntPtr h) { return IsWindowVisible(h); }
  public static void Show(IntPtr h, int cmd) { ShowWindow(h, cmd); }
  public static void NoTopmost(IntPtr h) { SetWindowPos(h, new IntPtr(-2), 0, 0, 0, 0, 0x13); }
  public static string Rect(IntPtr h) { RECT r; GetWindowRect(h, out r); return string.Format("{0},{1} {2}x{3}", r.L, r.T, r.R - r.L, r.B - r.T); }
  static void Key(byte vk, bool up) {
    uint fl = (vk >= 0x21 && vk <= 0x28 || vk == 0x5B ? 1u : 0u) | (up ? 2u : 0u); // arrows, paging keys and the Windows key are extended
    keybd_event(vk, (byte)MapVirtualKey(vk, 0), fl, UIntPtr.Zero);
  }
  public static void Chord(byte[] mods, byte vk) {
    foreach (var m in mods) Key(m, false);
    Key(vk, false); Key(vk, true);
    for (int i = mods.Length - 1; i >= 0; i--) Key(mods[i], true);
  }
  // --- S3: held keys, caption, restore ---
  public static void KeyDown(byte vk) { Key(vk, false); }
  public static void KeyUp(byte vk) { Key(vk, true); }
  // --- c1: Windows-key chords from the page ---
  [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr h);
  public static bool Zoomed(IntPtr h) { return IsZoomed(h); }
  // LWin down; gapMs later (a spin: the gap is the stimulus's own timing, not a wait for a condition) the second key
  // down and up (none when vk is 0); LWin up. Returns the ms from LWin down to the first read of `app` as the foreground,
  // or -1 when the second key went down before it.
  public static double WinChord(byte vk, int gapMs, IntPtr app) {
    double t0 = NowMs(), hand = -1; Key(0x5B, false);
    do { if (hand < 0 && GetForegroundWindow() == app) hand = NowMs() - t0; } while (NowMs() - t0 < gapMs);
    if (vk != 0) { Key(vk, false); Key(vk, true); }
    Key(0x5B, true);
    return hand;
  }
  // --- S6: a suspended host ---
  [DllImport("ntdll.dll")] static extern int NtSuspendProcess(IntPtr h);
  [DllImport("ntdll.dll")] static extern int NtResumeProcess(IntPtr h);
  [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  // NtSuspendProcess (or NtResumeProcess) on `pid` through PROCESS_SUSPEND_RESUME: the NTSTATUS, or -1 when it cannot be opened.
  public static int Suspend(int pid, bool resume) {
    IntPtr p = OpenProcess(0x0800, false, pid); if (p == IntPtr.Zero) return -1;
    try { return resume ? NtResumeProcess(p) : NtSuspendProcess(p); } finally { CloseHandle(p); }
  }
  // Posted, so the caller never waits on the app: each runs only when the app's thread pumps its queue (a thread
  // blocked in a SendMessage serves sent messages, not posted ones). WM_APP+6 is the spike app's "ping" log line.
  public static void ShowAsync(IntPtr h, int cmd) { ShowWindowAsync(h, cmd); }
  public static bool PostClose(IntPtr h) { return PostMessage(h, 0x10, IntPtr.Zero, IntPtr.Zero); }
  public static bool PostPing(IntPtr h) { return PostMessage(h, 0x8006, IntPtr.Zero, IntPtr.Zero); }
  [DllImport("kernel32.dll")] static extern void GetSystemTimePreciseAsFileTime(out long t);
  [DllImport("kernel32.dll")] static extern uint GetTickCount();
  // Unix milliseconds from the precise system clock (the clock of the app's and the page's timestamps).
  public static double NowMs() { long t; GetSystemTimePreciseAsFileTime(out t); return (t - 116444736000000000L) / 10000.0; }
  public static uint Tick() { return GetTickCount(); }
  [StructLayout(LayoutKind.Sequential)] struct ANIMINFO { public uint cb; public int min; }
  [DllImport("user32.dll", EntryPoint = "SystemParametersInfoW")] static extern bool SpiAnim(uint a, uint b, ref ANIMINFO p, uint c);
  [DllImport("user32.dll", EntryPoint = "SystemParametersInfoW")] static extern bool SpiInt(uint a, uint b, out int p, uint c);
  // SPI_GETANIMATIONINFO (minimize animation) and SPI_GETCLIENTAREAANIMATION.
  public static string Anim() {
    var ai = new ANIMINFO(); ai.cb = 8; bool ok = SpiAnim(0x48, 8, ref ai, 0);
    int ca; bool ok2 = SpiInt(0x1042, 0, out ca, 0);
    return string.Format("minimize-animation {0}, client-area-animation {1}", ok ? ai.min.ToString() : "?", ok2 ? ca.ToString() : "?");
  }
  public class Sample { public double t; public uint chrome, pane; public bool hostVisible, appIconic, appAbove; public IntPtr fg; }
  public static double T0; // the time the last Watch started (the action is taken right after it)
  // True when `below` is not above `app` in the z-order: a walk up from app (GW_HWNDPREV), which sends no messages,
  // unlike WindowFromPoint's WM_NCHITTEST, so a busy app cannot stall the sampler.
  static bool Above(IntPtr app, IntPtr below) {
    for (IntPtr w = GetWindow(app, 3); w != IntPtr.Zero; w = GetWindow(w, 3)) { if (w == below) return false; }
    return true;
  }
  // One screen column holds both points (same x): per composition, one BitBlt of the column plus the host's visibility,
  // the app's iconic state, whether the app is above `below` (the backdrop) and the foreground window, stamped with NowMs. action 6 minimizes
  // and 9 restores and activates the app at t0 (as a taskbar click does; the caller must own the foreground), 8 sends
  // Win+Down; no sleeps.
  public static Sample[] Watch(IntPtr app, IntPtr host, IntPtr below, POINT chrome, POINT pane, int action, int maxMs) {
    if (chrome.X != pane.X) throw new Exception("chrome and pane must share a column");
    int y0 = Math.Min(chrome.Y, pane.Y), hh = Math.Abs(chrome.Y - pane.Y) + 1;
    var list = new System.Collections.Generic.List<Sample>();
    IntPtr dc = GetDC(IntPtr.Zero), mem = CreateCompatibleDC(dc), bmp = CreateCompatibleBitmap(dc, 1, hh), old = SelectObject(mem, bmp);
    var prio = Thread.CurrentThread.Priority; Thread.CurrentThread.Priority = ThreadPriority.AboveNormal;
    try {
      double t0 = NowMs(), t; T0 = t0;
      if (action == 6 || action == 9) ShowWindowAsync(app, action);   // posts: ShowWindow would wait for the app, hiding the early frames
      if (action == 9) SetForegroundWindow(app);                      // a restore from a background process does not activate
      if (action == 8) Chord(new byte[] { 0x5B }, 0x28);              // Win+Down: the shell minimizes the foreground window
      do {
        BitBlt(mem, 0, 0, 1, hh, dc, chrome.X, y0, 0x00CC0020); t = NowMs();
        var s = new Sample(); s.t = t; s.chrome = GetPixel(mem, 0, chrome.Y - y0); s.pane = GetPixel(mem, 0, pane.Y - y0);
        s.hostVisible = IsWindowVisible(host); s.appIconic = IsIconic(app); s.appAbove = Above(app, below); s.fg = GetForegroundWindow(); list.Add(s);
      } while (t - t0 < maxMs);
    } finally { Thread.CurrentThread.Priority = prio; SelectObject(mem, old); DeleteObject(bmp); DeleteDC(mem); ReleaseDC(IntPtr.Zero, dc); }
    return list.ToArray();
  }
  // One screen row [x0,x1] at y, or one column [y0,y1] at x, with one BitBlt.
  public static uint[] Row(int y, int x0, int x1) { return Grab(x0, y, x1 - x0 + 1, 1, true); }
  public static uint[] Col(int x, int y0, int y1) { return Grab(x, y0, 1, y1 - y0 + 1, false); }
  static uint[] Grab(int x, int y, int w, int hh, bool row) {
    IntPtr dc = GetDC(IntPtr.Zero), mem = CreateCompatibleDC(dc), bmp = CreateCompatibleBitmap(dc, w, hh), old = SelectObject(mem, bmp);
    var o = new uint[row ? w : hh];
    try { BitBlt(mem, 0, 0, w, hh, dc, x, y, 0x00CC0020); for (int i = 0; i < o.Length; i++) o[i] = row ? GetPixel(mem, i, 0) : GetPixel(mem, 0, i); }
    finally { SelectObject(mem, old); DeleteObject(bmp); DeleteDC(mem); ReleaseDC(IntPtr.Zero, dc); }
    return o;
  }
  // Steps of moving window h right by dx with SetWindowPos (then back, unmeasured). Rows: [0] ms the call took,
  // [1] ms until the bar row's segment [cx0,cx1] shows its pre-move pixels shifted by dx, [2] the same for the page
  // row's segment [px0,px1] (NaN: not within 1 s; match = at most 2 pixels differ), [3] and [4] each segment's
  // mismatches before the move (a segment with no texture would match at once and prove nothing).
  public static double[][] Drag(IntPtr h, int yBar, int yPage, int cx0, int cx1, int px0, int px1, int dx, int steps) {
    int x0 = Math.Min(cx0, px0), x1 = Math.Max(cx1, px1) + dx, w = x1 - x0 + 1, y0 = Math.Min(yBar, yPage), hh = Math.Abs(yPage - yBar) + 1;
    long f; QueryPerformanceFrequency(out f); var rnd = new Random();
    var res = new double[5][]; for (int k = 0; k < 5; k++) res[k] = new double[steps];
    IntPtr dc = GetDC(IntPtr.Zero), mem = CreateCompatibleDC(dc), bmp = CreateCompatibleBitmap(dc, w, hh), old = SelectObject(mem, bmp);
    var bar0 = new uint[cx1 - cx0 + 1]; var page0 = new uint[px1 - px0 + 1];
    Thread.CurrentThread.Priority = ThreadPriority.AboveNormal;
    try {
      for (int i = 0; i < steps; i++) {
        Thread.Sleep(300 + rnd.Next(400));
        if (GetForegroundWindow() != h) throw new Exception("lost the foreground");
        BitBlt(mem, 0, 0, w, hh, dc, x0, y0, 0x00CC0020);
        for (int x = cx0; x <= cx1; x++) bar0[x - cx0] = GetPixel(mem, x - x0, yBar - y0);
        for (int x = px0; x <= px1; x++) page0[x - px0] = GetPixel(mem, x - x0, yPage - y0);
        res[3][i] = Miss(mem, bar0, cx0, x0, yBar - y0, dx); res[4][i] = Miss(mem, page0, px0, x0, yPage - y0, dx);
        RECT r; GetWindowRect(h, out r);
        res[1][i] = double.NaN; res[2][i] = double.NaN;
        long t0 = Q(); SetWindowPos(h, IntPtr.Zero, r.L + dx, r.T, 0, 0, 0x15); res[0][i] = (Q() - t0) * 1000.0 / f;
        while (true) {
          BitBlt(mem, 0, 0, w, hh, dc, x0, y0, 0x00CC0020); double ms = (Q() - t0) * 1000.0 / f;
          if (double.IsNaN(res[1][i]) && Miss(mem, bar0, cx0, x0, yBar - y0, dx) <= 2) res[1][i] = ms;
          if (double.IsNaN(res[2][i]) && Miss(mem, page0, px0, x0, yPage - y0, dx) <= 2) res[2][i] = ms;
          if ((!double.IsNaN(res[1][i]) && !double.IsNaN(res[2][i])) || ms > 1000) break;
        }
        SetWindowPos(h, IntPtr.Zero, r.L, r.T, 0, 0, 0x15);
        Thread.Sleep(500);
      }
    } finally { SelectObject(mem, old); DeleteObject(bmp); DeleteDC(mem); ReleaseDC(IntPtr.Zero, dc); }
    return res;
  }
  static int Miss(IntPtr mem, uint[] before, int bx0, int x0, int y, int dx) {
    int n = 0; for (int j = 0; j < before.Length; j++) if (GetPixel(mem, bx0 + j + dx - x0, y) != before[j]) n++; return n;
  }
  // Milliseconds from a key press to each probe pixel changing, per probe and trial (NaN: no change within 1 s). The
  // probes share one screen row, and each poll reads the strip spanning them with one BitBlt: a screen read waits
  // about one composition, so reading the pixels one by one would multiply the poll interval. polls[0] gets the mean
  // interval between reads.
  public static double[][] Trials(IntPtr h, POINT[] pts, int n, double[] polls) {
    int x0 = int.MaxValue, x1 = int.MinValue;
    foreach (var q in pts) { if (q.Y != pts[0].Y) throw new Exception("probes must share a screen row"); x0 = Math.Min(x0, q.X); x1 = Math.Max(x1, q.X); }
    int w = x1 - x0 + 1, m = pts.Length;
    long f; QueryPerformanceFrequency(out f); var rnd = new Random(); var res = new double[m][];
    for (int k = 0; k < m; k++) res[k] = new double[n];
    IntPtr dc = GetDC(IntPtr.Zero), mem = CreateCompatibleDC(dc), bmp = CreateCompatibleBitmap(dc, w, 1), old = SelectObject(mem, bmp);
    long pollCount = 0, pollTicks = 0; var c0 = new uint[m];
    Thread.CurrentThread.Priority = ThreadPriority.AboveNormal;
    try {
      for (int i = 0; i < n; i++) {
        Thread.Sleep(300 + rnd.Next(400)); // a random phase against the display's frames
        if (GetForegroundWindow() != h) throw new Exception("lost the foreground");
        BitBlt(mem, 0, 0, w, 1, dc, x0, pts[0].Y, 0x00CC0020); // SRCCOPY
        for (int k = 0; k < m; k++) { c0[k] = GetPixel(mem, pts[k].X - x0, 0); res[k][i] = double.NaN; }
        long t0 = Q(); keybd_event(0x41, 0x1E, 0, UIntPtr.Zero); keybd_event(0x41, 0x1E, 2, UIntPtr.Zero);
        long last = t0; int left = m;
        while (left > 0) {
          BitBlt(mem, 0, 0, w, 1, dc, x0, pts[0].Y, 0x00CC0020); long t = Q(); pollCount++; pollTicks += t - last; last = t;
          double ms = (t - t0) * 1000.0 / f;
          for (int k = 0; k < m; k++) if (double.IsNaN(res[k][i]) && GetPixel(mem, pts[k].X - x0, 0) != c0[k]) { res[k][i] = ms; left--; }
          if (ms > 1000) break;
        }
      }
    } finally { SelectObject(mem, old); DeleteObject(bmp); DeleteDC(mem); ReleaseDC(IntPtr.Zero, dc); }
    polls[0] = pollCount == 0 ? 0 : pollTicks * 1000.0 / f / pollCount;
    return res;
  }
}
'@
[void][K]::SetProcessDPIAware()

$work = Join-Path $env:TEMP 'manifold-keylat'
New-Item -ItemType Directory -Force $work | Out-Null
Set-Content -Encoding ascii "$work\lat2.html" @'
<!doctype html><meta charset=utf-8><body style="margin:0;background:#000;overflow:hidden">
<input id=i style="position:fixed;inset:0;width:100%;height:100%;opacity:0;border:0" autofocus>
<script>let n=0;i.oninput=()=>{i.value='';document.body.style.background=(++n%2)?'#fff':'#000'};i.focus()</script>
'@
# behave: lat2 plus a red-blue-red marker down the page's left edge, so a move shows where the page is.
Set-Content -Encoding ascii "$work\latm.html" @'
<!doctype html><meta charset=utf-8><body style="margin:0;background:#000;overflow:hidden">
<div style="position:fixed;left:0;top:0;bottom:0;width:4px;background:#f00"></div>
<div style="position:fixed;left:4px;top:0;bottom:0;width:4px;background:#00f"></div>
<div style="position:fixed;left:8px;top:0;bottom:0;width:4px;background:#f00"></div>
<input id=i style="position:fixed;inset:0;width:100%;height:100%;opacity:0;border:0" autofocus>
<script>let n=0;i.oninput=()=>{i.value='';document.body.style.background=(++n%2)?'#fff':'#000'};i.focus()</script>
'@
# accel: lat2 plus the last three chords or named keys the page saw, as its title (the app shows it as the window title).
Set-Content -Encoding ascii "$work\lat3.html" @'
<!doctype html><meta charset=utf-8><title>k0</title><body style="margin:0;background:#000;overflow:hidden">
<input id=i style="position:fixed;inset:0;width:100%;height:100%;opacity:0;border:0" autofocus>
<script>let n=0;i.oninput=()=>{i.value='';document.body.style.background=(++n%2)?'#fff':'#000'};i.focus()
let t=[];addEventListener('keydown',e=>{if(['Control','Alt','Shift'].includes(e.key))return;if(!(e.ctrlKey||e.altKey||e.key.length>1))return
t.push((e.ctrlKey?'C-':'')+(e.altKey?'A-':'')+(e.shiftKey?'S-':'')+e.key);document.title=t.slice(-3).join(' ')},true)</script>
'@
# gate (z4): lat2 plus a 40 px square in the top-left corner that changes colour every animation frame, and the page's
# visibility and frame count as its title every 250 ms (the app shows it as the window title).
Set-Content -Encoding ascii "$work\latg.html" @'
<!doctype html><meta charset=utf-8><title>start</title><body style="margin:0;background:#000;overflow:hidden">
<div id=q style="position:fixed;left:0;top:0;width:40px;height:40px"></div>
<input id=i style="position:fixed;inset:0;width:100%;height:100%;opacity:0;border:0" autofocus>
<script>let n=0;i.oninput=()=>{i.value='';document.body.style.background=(++n%2)?'#fff':'#000'};i.focus()
let f=0;(function t(){q.style.background='hsl('+(f++*7%360)+',100%,50%)';requestAnimationFrame(t)})()
setInterval(()=>{document.title=document.visibilityState+' '+f},250)</script>
'@
# d2: lat2 plus the count of mouse presses the page saw, as its title.
Set-Content -Encoding ascii "$work\latc.html" @'
<!doctype html><meta charset=utf-8><title>down 0</title><body style="margin:0;background:#000;overflow:hidden">
<input id=i style="position:fixed;inset:0;width:100%;height:100%;opacity:0;border:0" autofocus>
<script>let n=0;i.oninput=()=>{i.value='';document.body.style.background=(++n%2)?'#fff':'#000'};i.focus()
let d=0;addEventListener('mousedown',()=>{document.title='down '+(++d)},true)</script>
'@
# hold (S3): lat2 plus every keydown, keyup, mousedown, focus and blur as `<D|U|M|F|B> <e.code> c<ctrl> s<shift> a<alt> r<repeat>`,
# sent to the page server (an access-log line in srv.err: GET /empty.txt?e=<Date.now()> <line>) and kept as the title (the last 6).
Set-Content -Encoding ascii "$work\latk.html" @'
<!doctype html><meta charset=utf-8><title>k0</title><body style="margin:0;background:#000;overflow:hidden">
<input id=i style="position:fixed;inset:0;width:100%;height:100%;opacity:0;border:0" autofocus>
<script>let n=0;i.oninput=()=>{i.value='';document.body.style.background=(++n%2)?'#fff':'#000'};i.focus()
let t=[];function L(k,e){const l=k+' '+(e.code||'-')+' c'+(e.ctrlKey?1:0)+' s'+(e.shiftKey?1:0)+' a'+(e.altKey?1:0)+' r'+(e.repeat?1:0)
t.push(l);document.title=t.slice(-6).join('|');fetch('/empty.txt?e='+encodeURIComponent(Date.now()+' '+l)).catch(()=>{})}
addEventListener('keydown',e=>L('D',e),true);addEventListener('keyup',e=>L('U',e),true);addEventListener('mousedown',e=>L('M',e),true)
addEventListener('focus',e=>L('F',e),true);addEventListener('blur',e=>L('B',e),true)</script>
'@
$page = 'http://127.0.0.1:8123/' + @{ trials = 'lat2'; behave = 'latm'; accel = 'lat3'; gate = 'latg'; frame = 'lat2'; framect = 'latc'; ctlat = 'lat2'; focus = 'lat2'; placesteal = 'latm'; s1 = 'latg'; handover = 'lat3'; altspace = 'lat3'; caption = 'latg'; hold = 'latk'; restore = 'latg'; winkeys = 'latk'; suspend = 'latg' }[$Check] + '.html'
# ADDRESSBAR then a pause then ENTER: the typed text must land before the key does.
@('NEWTAB', 'WAITTABS', 'GRAPHOPEN', 'SLEEP 1', 'FOCUSADDRESS', "ADDRESSBAR $page", 'SLEEP 2', 'ENTER', 'SLEEP 600') |
    Set-Content -Encoding ascii "$work\keylat.script"

function Wait-Until([scriptblock]$cond, [int]$sec, [string]$what) {
    $end = (Get-Date).AddSeconds($sec)
    while (-not (& $cond)) { if ((Get-Date) -gt $end) { throw "timed out: $what" }; Start-Sleep -Milliseconds 100 }
}
# A log's mark (its length in bytes) and the lines written after a mark. Polls read only what was appended, so a log
# that grows across launches does not slow them (a whole-file read reached ~145 ms at 7,600 lines and made edge
# detection lag). Shared reads, since the writers hold the file. A mark taken mid-line yields that line's tail first.
function Log-Mark([string]$f) { try { (Get-Item -LiteralPath $f -EA Stop).Length } catch { 0L } }
function Log-Since([string]$f, [long]$mark) {
    try {
        $fs = [IO.File]::Open($f, 'Open', 'Read', 'ReadWrite')
        try { [void]$fs.Seek([math]::Min($mark, $fs.Length), 'Begin'); $txt = (New-Object IO.StreamReader($fs)).ReadToEnd() } finally { $fs.Dispose() }
    } catch { return @() }
    @($txt -split "`r?`n" | Where-Object { $_ })
}
# Like Wait-Until but returns whether $cond held before the deadline instead of throwing.
function Try-Until([scriptblock]$cond, [double]$sec) {
    $end = (Get-Date).AddSeconds($sec)
    while ((Get-Date) -lt $end) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 15 }
    [bool](& $cond)
}
# t1: drag lag, minimize and restore, another window over the page. Runs in the launch loop's scope ($h, $pt, $name).
function Check-behave {
    $over = [K]::AtHwnd($pt); $lifted = [K]::Title($over) -eq 'manifold-webview2-host'
    "${name}: lifted $lifted; app $([K]::Rect($h)); at probe $([K]::Rect($over))"
    # The pane's left edge on the probe row (the marker) and its top on the probe column (the page is black).
    $wr = [K]::Bounds($h)
    $row = [K]::Row($pt.Y, $wr.L, $pt.X); $i = $row.Count - 1
    while ($i -gt 0 -and $row[$i] -eq 0) { $i-- }
    # marker pixels: red, blue or a blend of them at a scaled edge, so no green and not black
    $isMark = { param($p) $p -ne 0 -and ($p -band 0x00FF00) -eq 0 }
    if (-not (& $isMark $row[$i])) { throw "behave: no marker left of the probe (pixel $('{0:X6}' -f $row[$i]) at x $($wr.L + $i))" }
    while ($i -gt 0 -and (& $isMark $row[$i - 1])) { $i-- }
    $L = $wr.L + $i
    $col = [K]::Col($pt.X, $wr.T, $pt.Y); $j = $col.Count - 1
    while ($j -gt 0 -and $col[$j - 1] -eq 0) { $j-- }
    $T = $wr.T + $j; $yBar = $T - 6
    if ($yBar -lt $wr.T + 10) { throw "behave: no bar row above the pane (pane top $T, window top $($wr.T))" }
    $dx = 40
    # Segments stay 10 px inside the window rect (its invisible resize border shows what is behind) and, shifted by the
    # step, inside the moved window.
    $px0 = [math]::Max($L - 20, $wr.L + 10)
    "pane left $L top $T; bar row $yBar [$($wr.L + 10), $($wr.R - $dx - 10)]; page row $($pt.Y) [$px0, $($L + 59)]; step $dx px"
    Wait-Until { [K]::Foreground($h) } 10 "app foreground before drag"  # the click made the host foreground
    $d = [K]::Drag($h, $yBar, $pt.Y, ($wr.L + 10), ($wr.R - $dx - 10), $px0, ($L + 59), $dx, 12)
    $lag = @(foreach ($k in 0..11) { $d[2][$k] - $d[1][$k] })
    foreach ($k in 0..11) { '  step {0,2}: call {1,5:N1} ms, bar {2,6:N1}, page {3,6:N1}, lag {4,6:N1}; before: bar miss {5}, page miss {6}' -f $k, $d[0][$k], $d[1][$k], $d[2][$k], $lag[$k], $d[3][$k], $d[4][$k] }
    Stats "$name bar" $d[1] | Format-Table | Out-String | Write-Output
    Stats "$name page" $d[2] | Format-Table -HideTableHeaders | Out-String | Write-Output
    Stats "$name lag" $lag | Format-Table -HideTableHeaders | Out-String | Write-Output
    '{0} lag over 5 ms in {1} of 12 steps' -f $name, @($lag | Where-Object { $_ -gt 5 }).Count
    # Minimize and restore.
    [K]::NoTopmost($h)
    [K]::Show($h, 6)
    [void](Try-Until { -not [K]::Visible($over) -or -not $lifted } 2)
    "minimized: host visible $([K]::Visible($over)), at $([K]::Rect($over)); at probe now $([K]::At($pt))"
    [K]::Show($h, 9); $t0 = Get-Date
    Wait-Until { [K]::Foreground($h) } 10 'foreground after restore'
    $back = Try-Until { [K]::AtHwnd($pt) -eq $over -and [K]::Pixel($pt) -eq 0 } 5
    "restored: page back $back after $([int]((Get-Date) - $t0).TotalMilliseconds) ms; host visible $([K]::Visible($over)), at $([K]::Rect($over)); at probe $([K]::At($pt))"
    # Another window over the page, then the app activated again.
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $form = New-Object System.Windows.Forms.Form
    $form.FormBorderStyle = 'None'; $form.StartPosition = 'Manual'; $form.ShowInTaskbar = $false
    $form.BackColor = [System.Drawing.Color]::Magenta
    $form.Location = New-Object System.Drawing.Point(($pt.X - 100), ($pt.Y - 100)); $form.Size = New-Object System.Drawing.Size(200, 200)
    try {
        $form.Show(); [System.Windows.Forms.Application]::DoEvents()
        [void][K]::Foreground($form.Handle)
        $covered = Try-Until { [System.Windows.Forms.Application]::DoEvents(); [K]::AtHwnd($pt) -eq $form.Handle -and [K]::Pixel($pt) -eq 0xFF00FF } 3
        "other window active: covers the page $covered; at probe $([K]::At($pt)); pixel $('{0:X6}' -f [K]::Pixel($pt))"
        [void][K]::Foreground($h)
        $above = Try-Until { [System.Windows.Forms.Application]::DoEvents(); [K]::AtHwnd($pt) -eq $over -and [K]::Pixel($pt) -eq 0 } 3
        "app active again: page above the other window $above; at probe $([K]::At($pt)); pixel $('{0:X6}' -f [K]::Pixel($pt))"
    } finally { $form.Close(); $form.Dispose() }
}
# t3: with the lifted host focused by the click, keys typed straight into it (native focus), then chords: which reach
# the host's AcceleratorKeyPressed (its log) and which reach the page (its title, shown in the app's window title).
function Check-accel {
    $hw = [K]::AtHwnd($pt)
    if ([K]::Title($hw) -ne 'manifold-webview2-host') { throw "accel: the probe shows $([K]::At($pt)), not a lifted host" }
    Wait-Until { [K]::IsForeground($hw) } 5 'host foreground after the click'
    $polls = New-Object double[] 1
    $warm = [K]::Trials($hw, @($pt), 3, $polls)
    "host thread: $([K]::Focus($hw))"
    if (@($warm[0] | Where-Object { -not [double]::IsNaN($_) }).Count -eq 0) {
        'accel: warm-up keys into the host changed nothing; skipping the native-focus trials'
    } else {
        $r = [K]::Trials($hw, @($pt), $Trials, $polls)
        '{0} native focus: mean poll {1:N2} ms' -f $name, $polls[0]
        Stats "$name native" $r[0] | Format-Table | Out-String | Write-Output
    }
    $chords = @(
        @{ n = 'Ctrl+K (handled)'; m = 0x11; k = 0x4B }, @{ n = 'Ctrl+L'; m = 0x11; k = 0x4C }, @{ n = 'Ctrl+T'; m = 0x11; k = 0x54 },
        @{ n = 'Ctrl+Tab'; m = 0x11; k = 0x09 }, @{ n = 'Ctrl+Shift+Tab'; m = 0x11, 0x10; k = 0x09 }, @{ n = 'Ctrl+='; m = 0x11; k = 0xBB },
        @{ n = 'Ctrl+0'; m = 0x11; k = 0x30 }, @{ n = 'Ctrl+F'; m = 0x11; k = 0x46 }, @{ n = 'Esc'; m = @(); k = 0x1B },
        @{ n = 'Alt+Left'; m = 0x12; k = 0x25 })
    foreach ($c in $chords) {
        $before = [K]::Title($h)
        [K]::Chord([byte[]]@($c.m), [byte]$c.k)
        $changed = Try-Until { [K]::Title($h) -ne $before } 0.6
        '  {0,-17} page saw it {1,-5}; app title "{2}"; foreground {3}' -f $c.n, $changed, [K]::Title($h), [K]::Fg()
    }
    'host AcceleratorKeyPressed log:'
    Get-Content (Join-Path $env:TEMP 'manifold-accel.log') -EA 0 | ForEach-Object { "  $_" }
}
# z4: are capture frames still made while the host is shown, covered or minimized, and does a SetWindowRgn hole show
# the app's overlay and pass clicks to it? Counts the host's FrameArrived lines (%TEMP%\manifold-frames.log) and the
# page's own animation frames (its title) over 2 s per state, a measuring window rather than a wait.
function Check-gate {
    $hw = [K]::AtHwnd($pt)
    if ([K]::Title($hw) -ne 'manifold-webview2-host') { throw "gate: the probe shows $([K]::At($pt)), not a lifted host" }
    $hpid = [K]::Pid($hw); $flog = Join-Path $env:TEMP 'manifold-frames.log'; $off = Join-Path $env:TEMP 'manifold-lift.off'
    $llog = Join-Path $env:TEMP 'manifold-lift.log'
    $outDir = if ($env:RUN_DIR) { $env:RUN_DIR } else { $work }
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $frames = { @(Get-Content $flog -EA 0 | Where-Object { $_ -like "$hpid *" }).Count }
    $count = { param($t) if ($t -match '(visible|hidden) (\d+)') { @($Matches[1], [int]$Matches[2]) } else { @('?', 0) } }
    $phase = {
        param($label)
        $f0 = & $frames; $a = & $count ([K]::Title($h)); Start-Sleep -Seconds 2; $f1 = & $frames; $b = & $count ([K]::Title($h))
        '  {0,-30} capture frames {1,4}; page frames {2,4} ({3} -> {4})' -f $label, ($f1 - $f0), ($b[1] - $a[1]), $a[0], $b[0]
    }
    $shot = {
        param($file)
        $r = [K]::Bounds($h); $bmp = New-Object System.Drawing.Bitmap(($r.R - $r.L), ($r.B - $r.T))
        $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size); $g.Dispose()
        $bmp.Save((Join-Path $outDir $file)); $bmp.Dispose(); "  screenshot $file"
    }
    "gate: host pid $hpid, hwnd $hw"
    Wait-Until { [K]::Foreground($h) } 10 'app foreground'
    "  app title: $([K]::Title($h))"
    & $phase 'lifted, app active'
    New-Item -ItemType File -Force $off | Out-Null
    Wait-Until { [K]::AtHwnd($pt) -eq $h } 5 'host dropped'
    & $phase 'not lifted (today)'
    Remove-Item $off
    Wait-Until { [K]::AtHwnd($pt) -eq $hw } 5 'host lifted again'
    $form = New-Object System.Windows.Forms.Form
    $form.FormBorderStyle = 'None'; $form.StartPosition = 'Manual'; $form.ShowInTaskbar = $false
    $form.BackColor = [System.Drawing.Color]::Magenta; $form.TopMost = $true; $wr = [K]::Bounds($h); [K]::NoTopmost($h)
    $form.Location = New-Object System.Drawing.Point(($wr.L - 20), ($wr.T - 20)); $form.Size = New-Object System.Drawing.Size(($wr.R - $wr.L + 40), ($wr.B - $wr.T + 40))
    try {
        $form.Show(); [System.Windows.Forms.Application]::DoEvents(); [void][K]::Foreground($form.Handle)
        Wait-Until { [System.Windows.Forms.Application]::DoEvents(); [K]::AtHwnd($pt) -eq $form.Handle } 5 'form over the app'
        & $phase 'lifted, fully covered'
    } finally { $form.Close(); $form.Dispose() }
    Wait-Until { [K]::Foreground($h) } 10 'app foreground after cover'
    [K]::NoTopmost($h); [K]::Show($h, 6)
    Wait-Until { -not [K]::Visible($hw) } 5 'host hidden on minimize'
    & $phase 'app minimized'
    [K]::Show($h, 9)
    Wait-Until { [K]::Foreground($h) } 10 'foreground after restore'
    Wait-Until { [K]::AtHwnd($pt) -eq $hw } 5 'host back after restore'
    & $shot 'gate-no-hole.png'
    $n0 = (Log-Mark $llog)
    [K]::Chord([byte[]]@(0x11), [byte]0x4B); $t0 = Get-Date   # Ctrl+K: the omnibar popup
    $st = @{ line = '' }
    Wait-Until { $st.line = @(Log-Since $llog $n0 | Where-Object { $_ -match 'holes [1-9]' })[0]; [bool]$st.line } 5 'a hole after Ctrl+K'
    "  hole after $([int]((Get-Date) - $t0).TotalMilliseconds) ms: $($st.line -replace '^.*?holes', 'holes')"
    if ($st.line -notmatch 'screen \[\[(-?\d+), (-?\d+), (-?\d+), (-?\d+)\]') { throw "gate: no hole rect in '$($st.line)'" }
    $c = New-Object K+POINT; $c.X = [int](([int]$Matches[1] + [int]$Matches[3]) / 2); $c.Y = [int](([int]$Matches[2] + [int]$Matches[4]) / 2)
    [void](Try-Until { [K]::AtHwnd($c) -eq $h } 2)
    "  hole centre $($c.X),$($c.Y): window $([K]::At($c)) (app is $h), pixel $('{0:X6}' -f [K]::Pixel($c)); probe: window $([K]::At($pt)), pixel $('{0:X6}' -f [K]::Pixel($pt))"
    & $shot 'gate-hole.png'
    & $phase 'lifted with a hole'
    $n1 = (Log-Mark $llog)
    [K]::Chord([byte[]]@(), [byte]0x1B)
    $closed = Try-Until { @(Log-Since $llog $n1 | Where-Object { $_ -match 'holes 0' }).Count -gt 0 } 3
    [void](Try-Until { [K]::AtHwnd($c) -eq $hw } 2)
    "  after Esc: hole closed $closed; hole centre window $([K]::At($c)), pixel $('{0:X6}' -f [K]::Pixel($c))"
    'lift log (this launch):'
    Get-Content $llog -EA 0 | Select-Object -Last 12 | ForEach-Object { "  $_" }
}
# S1 (native hosting plan): the host window is created owned by the app, WS_POPUP, layered and click-through; the app
# moves it over the pane and parks it at -32000 while an egui area meets the pane or %TEMP%\manifold-lift.off exists.
# Click-through hides it from WindowFromPoint, so the host is found by owner and rect. Per state it counts capture
# frames and page frames over 2 s; then times the first capture frame after a restore, and (enumwin) dumps every host
# window's owner, ex-style, visibility and iconic state, the Alt+Tab switcher's items and the taskbar's buttons.
# Emits a bool per pass condition, for -Verdict.
function Check-s1 {
    $kids = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($p.Id)" | ForEach-Object { [int]$_.ProcessId })
    $hosts = @([K]::WindowsOf($kids, 'manifold-webview2-host'))
    $hw = @($hosts | Where-Object { [K]::Holds($_, $pt) })[0]
    if (-not $hw) { throw "s1: no host window holds the probe ($($hosts.Count) hosts: $(($hosts | ForEach-Object { [K]::Rect($_) }) -join '; '))" }
    $hpid = [K]::Pid($hw); $flog = Join-Path $env:TEMP 'manifold-frames.log'; $off = Join-Path $env:TEMP 'manifold-lift.off'
    $llog = Join-Path $env:TEMP 'manifold-lift.log'
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
    $frames = { @(Get-Content $flog -EA 0 | Where-Object { $_ -like "$hpid *" }).Count }
    $count = { param($t) if ($t -match '(visible|hidden) (\d+)') { @($Matches[1], [int]$Matches[2]) } else { @('?', 0) } }
    $phase = {
        param($label)
        $f0 = & $frames; $a = & $count ([K]::Title($h)); Start-Sleep -Seconds 2; $f1 = & $frames; $b = & $count ([K]::Title($h))
        '  {0,-24} capture frames {1,4}; page frames {2,4} ({3} -> {4}); host {5} probe pixel {6:X6}' -f $label, ($f1 - $f0), ($b[1] - $a[1]), $a[0], $b[0], [K]::Rect($hw), [K]::Pixel($pt)
        ($f1 - $f0) -gt 0
    }
    # This process is system-DPI-aware, so -32000 near a monitor of another DPI reads scaled (-26051, 125% over 100%):
    # parked means the host's rect meets no screen, in this process's coordinates.
    $parked = { $r = [K]::Bounds($hw); $wr = New-Object System.Drawing.Rectangle($r.L, $r.T, ($r.R - $r.L), ($r.B - $r.T)); -not @([System.Windows.Forms.Screen]::AllScreens | Where-Object { $_.Bounds.IntersectsWith($wr) }) }
    $dump = {
        param($label)
        "  enumwin, $label (app iconic $([K]::Iconic($h))):"
        foreach ($w in @([K]::WindowsOf($kids, 'manifold-webview2-host'))) {
            $x = [K]::ExStyle($w)
            # Alt+Tab and the taskbar list a visible window that is unowned or WS_EX_APPWINDOW, and not WS_EX_TOOLWINDOW
            # or WS_EX_NOACTIVATE without WS_EX_APPWINDOW.
            $listed = [K]::Visible($w) -and -not ($x -band 0x80) -and (([K]::Owner($w) -eq [IntPtr]::Zero -and -not ($x -band 0x08000000)) -or ($x -band 0x40000))
            '    pid {0} hwnd {1}: owner {2} exstyle {3:X8} visible {4} iconic {5} rect {6}; listed by the rule {7}' -f [K]::Pid($w), $w, [K]::Owner($w), $x, [K]::Visible($w), [K]::Iconic($w), [K]::Rect($w), $listed
            [K]::Owner($w) -eq $h
            -not $listed
            -not [K]::Iconic($w)
        }
        $tray = [System.Windows.Automation.AutomationElement]::RootElement.FindFirst('Children', (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ClassNameProperty, 'Shell_TrayWnd')))
        $names = if ($tray) { @($tray.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name } | Where-Object { $_ }) } else { @() }
        "    taskbar: $($names.Count) named elements; host among them: $(@($names -like '*webview2-host*').Count); manifold: $(@($names -like '*manifold*') -join ' | ')"
        $tray -and @($names -like '*webview2-host*').Count -eq 0
    }
    "s1: host pid $hpid, hwnd $hw, $($hosts.Count) hosts"
    Wait-Until { [K]::Foreground($h) } 10 'app foreground'
    & $phase 'lifted, app active'
    # The off file is no app event, so a nudge gives the idle app the frame that reads it.
    try {
        New-Item -ItemType File -Force $off | Out-Null; [K]::Nudge($pt)
        $pk = Try-Until { & $parked } 5
        "  off file: host parked $pk; host $([K]::Rect($hw)) visible $([K]::Visible($hw)) iconic $([K]::Iconic($hw))"
        $pk
        & $phase 'parked (off file)'
    } finally { Remove-Item $off -EA 0 }
    [K]::Nudge($pt)
    Wait-Until { [K]::Holds($hw, $pt) } 5 'host lifted again'
    $form = New-Object System.Windows.Forms.Form
    $form.FormBorderStyle = 'None'; $form.StartPosition = 'Manual'; $form.ShowInTaskbar = $false
    $form.BackColor = [System.Drawing.Color]::Magenta; $form.TopMost = $true; $wr = [K]::Bounds($h); [K]::NoTopmost($h)
    $form.Location = New-Object System.Drawing.Point(($wr.L - 20), ($wr.T - 20)); $form.Size = New-Object System.Drawing.Size(($wr.R - $wr.L + 40), ($wr.B - $wr.T + 40))
    try {
        $form.Show(); [System.Windows.Forms.Application]::DoEvents(); [void][K]::Foreground($form.Handle)
        Wait-Until { [System.Windows.Forms.Application]::DoEvents(); [K]::Pixel($pt) -eq 0xFF00FF } 5 'form over the app'
        & $phase 'lifted, fully covered'
    } finally { $form.Close(); $form.Dispose() }
    Wait-Until { [K]::Foreground($h) } 10 'app foreground after cover'
    [K]::NoTopmost($h)
    & $dump 'app shown'
    # Alt+Tab held open: the switcher's items by name.
    $sw = @()
    try {
        [K]::Press(0x12, $true); [K]::Press(0x09, $true); [K]::Press(0x09, $false)
        $li = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::ListItem)
        # The Windows 11 switcher is a top-level XamlExplorerHostIslandWindow; it need not be the foreground window.
        $isl = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ClassNameProperty, 'XamlExplorerHostIslandWindow')
        $as = @{ sw = @() }
        [void](Try-Until { $as.sw = @([System.Windows.Automation.AutomationElement]::RootElement.FindAll('Children', $isl) | ForEach-Object { $_.FindAll('Descendants', $li) } | ForEach-Object { $_.Current.Name }); $as.sw.Count -gt 0 } 3)
        $sw = $as.sw
    } finally { [K]::Press(0x1B, $true); [K]::Press(0x1B, $false); [K]::Press(0x12, $false) }
    "  alt+tab: $($sw.Count) items; host among them: $(@($sw -like '*webview2-host*').Count); items: $($sw -join ' | ')"
    # Neither UIA client (managed, or native COM: scratch probe 2026-11-22) usually sees below the switcher's XAML island
    # (InputSite); it read 16 items in 1 launch of 6. An unreadable list asserts nothing; the listing rule and the
    # taskbar scan above carry the verdict.
    if ($sw.Count) { @($sw -like '*webview2-host*').Count -eq 0 } else { '  alt+tab: list unreadable, not asserted' }
    Wait-Until { [K]::Foreground($h) } 10 'app foreground after alt+tab'
    [K]::Show($h, 6)
    Wait-Until { -not [K]::Visible($hw) } 5 'host hidden on minimize'
    [void](& $phase 'app minimized') # the hidden host may draw nothing; the dump below checks it stays non-iconic
    & $dump 'app minimized'
    $f0 = & $frames; $tR = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    [K]::Show($h, 9)
    Wait-Until { [K]::Foreground($h) } 10 'foreground after restore'
    # A hashtable carries the time out of the scriptblock (a plain assignment there is local to the call).
    $rs = @{ tV = $null }; [void](Try-Until { if (-not $rs.tV -and [K]::Holds($hw, $pt)) { $rs.tV = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() }; [bool]$rs.tV } 5)
    $tV = $rs.tV
    if (-not $tV) { "  restore: host not back after 5 s: rect $([K]::Rect($hw)) visible $([K]::Visible($hw)) iconic $([K]::Iconic($hw)); app $([K]::Rect($h)) iconic $([K]::Iconic($h))" }
    Start-Sleep -Milliseconds 500
    $ts = @(Get-Content $flog -EA 0 | Where-Object { $_ -like "$hpid *" } | ForEach-Object { [long]($_ -split ' ')[1] })
    $after = @($ts | Where-Object { $_ -ge $tR }); $gaps = @(for ($i = 1; $i -lt $ts.Count; $i++) { $ts[$i] - $ts[$i - 1] }) | Where-Object { $_ -gt 0 }
    $frameMs = [math]::Max(16.7, [double](Median $gaps))
    $first = if ($after.Count) { $after[0] - $tR } else { -1 }
    '  restore: first capture frame {0} ms after ShowWindow (frame {1:N1} ms); host back over the pane after {2} ms' -f $first, $frameMs, $(if ($tV) { $tV - $tR } else { 'never' })
    $first -ge 0 -and $first -le 2 * $frameMs
    [bool]$tV
    $n0 = @(Get-Content $llog -EA 0).Count
    [K]::Chord([byte[]]@(0x11), [byte]0x4B)   # Ctrl+K: the omnibar popup meets the pane
    $pk = Try-Until { & $parked } 3
    "  ctrl+k: host parked $pk; probe pixel $('{0:X6}' -f [K]::Pixel($pt))"
    $pk
    [K]::Chord([byte[]]@(), [byte]0x1B)
    $back = Try-Until { [K]::Holds($hw, $pt) } 3
    "  esc: host lifted again $back"
    $back
    'lift log (this launch):'
    Get-Content $llog -EA 0 | Select-Object -Skip ([math]::Max(0, $n0 - 12)) | ForEach-Object { "  $_" }
}
# S2 baseline: does Alt+Space open a window menu on today's app (run with a build not named lift*, so no host is
# lifted)? Prints the app window's caption and sysmenu styles and whether a #32768 menu appeared; no bool.
function Check-altspace {
    # The launch click leaves the foreground on the host window even unlifted (f2), so give it to the app first.
    if (-not (Try-Until { [void][K]::Foreground($h); [K]::IsForeground($h) } 3)) { "altspace: app not foreground ($([K]::Fg())), not sent"; return }
    $s = [K]::Style($h)
    "altspace: app style 0x$('{0:x8}' -f $s) caption $(($s -band 0xC00000) -eq 0xC00000) sysmenu $(($s -band 0x80000) -ne 0); foreground $([K]::Fg())"
    [K]::Chord([byte[]]@(0x12), [byte]0x20)
    $m = Try-Until { [K]::MenuOf($p.Id) -ne [IntPtr]::Zero } 1
    "altspace: menu $([bool]$m) ($([K]::MenuOf($p.Id))); foreground $([K]::Fg())"
    [K]::Chord([byte[]]@(), [byte]0x1B)
}
# S2 (native hosting plan): foreground hand-over and the host's keyboard. After the launch click the lifted host is the
# foreground window; each of the 26 chord keys of shortcuts.rs (then Escape) is typed at it. The host's
# AcceleratorKeyPressed (%TEMP%\manifold-accel.log) handles a chord and gives the foreground to the app; the app's
# foreground hook and window-call thread (%TEMP%\manifold-lift.log) then hand it back after 250 ms. Emits a bool only
# for the STOP criterion (host foreground before each step; per chord, the app got the foreground, then the host got it
# back); every other observation prints as `  BRANCH <name> <True|False> <detail>`, never a bool. Last: Alt+Space, then
# the host process killed (odd -Verdict trials, and without -Verdict) or Alt+F4 (even trials).
function Check-handover {
    $kids = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($p.Id)" | ForEach-Object { [int]$_.ProcessId })
    $hosts = @([K]::WindowsOf($kids, 'manifold-webview2-host'))
    $hw = @($hosts | Where-Object { [K]::Holds($_, $pt) })[0]
    if (-not $hw) { throw "handover: no host window holds the probe ($($hosts.Count) hosts: $(($hosts | ForEach-Object { [K]::Rect($_) }) -join '; '))" }
    $hpid = [K]::Pid($hw); $alog = Join-Path $env:TEMP 'manifold-accel.log'; $llog = Join-Path $env:TEMP 'manifold-lift.log'
    $tStart = [DateTimeOffset]::new($p.StartTime).ToUnixTimeMilliseconds()
    $cnt = { param($f) Log-Mark $f }
    $since = { param($f, $n) Log-Since $f $n }
    $hostLines = { param($n) @(& $since $alog $n | Where-Object { $_ -like "$hpid *" }) }
    $thisLaunch = { @(Get-Content $llog -EA 0 | Where-Object { $_ -match '^(\d+) ' -and [long]$Matches[1] -ge $tStart }) }
    $branch = { param($n, $v, $d) "  BRANCH $n $([bool]$v) $d" }
    "handover: host pid $hpid, hwnd $hw, $($hosts.Count) hosts"
    Wait-Until { [K]::IsForeground($hw) } 5 'host foreground after the click'
    '  first hook lines:'
    @(& $thisLaunch | Where-Object { $_ -match ' fg ' }) | Select-Object -First 5 | ForEach-Object { "    $_" }
    $rows = @(
        @{ n = 'Ctrl+Shift+T'; m = @(0x11, 0x10); k = 0x54 }, @{ n = 'Ctrl+T'; m = @(0x11); k = 0x54 },
        @{ n = 'Ctrl+Shift+W'; m = @(0x11, 0x10); k = 0x57 }, @{ n = 'Ctrl+W'; m = @(0x11); k = 0x57 },
        @{ n = 'Ctrl+L'; m = @(0x11); k = 0x4C }, @{ n = 'Ctrl+F'; m = @(0x11); k = 0x46 },
        @{ n = 'Ctrl+='; m = @(0x11); k = 0xBB }, @{ n = 'Ctrl+NumpadAdd'; m = @(0x11); k = 0x6B },
        @{ n = 'Ctrl+-'; m = @(0x11); k = 0xBD }, @{ n = 'Ctrl+NumpadSubtract'; m = @(0x11); k = 0x6D },
        @{ n = 'Ctrl+0'; m = @(0x11); k = 0x30 }, @{ n = 'Ctrl+Numpad0'; m = @(0x11); k = 0x60 },
        @{ n = 'F12'; m = @(); k = 0x7B }, @{ n = 'Ctrl+Shift+Tab'; m = @(0x11, 0x10); k = 0x09 },
        @{ n = 'Ctrl+Tab'; m = @(0x11); k = 0x09 }, @{ n = 'Ctrl+K'; m = @(0x11); k = 0x4B },
        @{ n = 'Ctrl+Shift+G'; m = @(0x11, 0x10); k = 0x47 }, @{ n = 'Ctrl+G'; m = @(0x11); k = 0x47 },
        @{ n = 'Ctrl+P'; m = @(0x11); k = 0x50 }, @{ n = 'Ctrl+R'; m = @(0x11); k = 0x52 },
        @{ n = 'F5'; m = @(); k = 0x74 }, @{ n = 'F2'; m = @(); k = 0x71 },
        @{ n = 'Ctrl+D'; m = @(0x11); k = 0x44 }, @{ n = 'F1'; m = @(); k = 0x70 },
        @{ n = 'Alt+Left'; m = @(0x12); k = 0x25 }, @{ n = 'Alt+Right'; m = @(0x12); k = 0x27 })
    $rows += , @{ n = 'Escape'; m = @(); k = 0x1B; esc = $true }
    foreach ($c in $rows) {
        Try-Until { [K]::IsForeground($hw) } 3   # STOP: the hand-back of the previous step (the click, for the first)
        if (-not [K]::IsForeground($hw)) { "  {0}: not sent, the host is not foreground ({1})" -f $c.n, [K]::Fg(); continue }   # a failed hand-back must not let keys act on the app
        $a0 = & $cnt $alog; $l0 = & $cnt $llog; $t0 = [K]::Title($h)
        [K]::Chord([byte[]]@($c.m), [byte]$c.k)
        $vk = '0x{0:x}' -f $c.k
        $acc = Try-Until { @(& $hostLines $a0 | Where-Object { $_ -match "accel kind (0|2) vk $vk " }).Count -gt 0 } 1.5
        & $branch 'accel' $acc "$($c.n) vk $vk"
        if ($c.esc) {
            $saw = Try-Until { [K]::Title($h) -ne $t0 } 1.5
            $ho = @(& $since $llog $l0 | Where-Object { $_ -match 'handover app->host' }).Count
            & $branch 'esc-not-handed' ($saw -and $ho -eq 0) "page saw Escape $saw; handovers $ho"
        } else {
            Try-Until { @(& $since $llog $l0 | Where-Object { $_ -match ' fg \S+ app ' }).Count -gt 0 } 1.5   # STOP: host to app on keys alone
            Try-Until {   # STOP: the window-call thread's hand-back
                # two threads write these lines, so their order is not fixed: a True handover and a host fg after the app's
                $ls = @(& $since $llog $l0); $ia = -1
                for ($i = 0; $i -lt $ls.Count; $i++) { if ($ls[$i] -match ' fg \S+ app ') { $ia = $i; break } }
                $ia -ge 0 -and @($ls | Where-Object { $_ -match 'handover app->host sfw True' }).Count -gt 0 -and @($ls | Select-Object -Skip ($ia + 1) | Where-Object { $_ -match ' fg \S+ host ' }).Count -gt 0
            } 1.5
            $mf = Try-Until { @(& $hostLines $a0 | Where-Object { $_ -match 'setfocus moveFocus Ok' }).Count -gt 0 } 1
            & $branch 'movefocus' $mf $c.n
        }
        '  {0,-19} page title "{1}"; foreground {2}' -f $c.n, [K]::Title($h), [K]::Fg()
    }
    $hook = @(& $thisLaunch | Where-Object { $_ -match ' fg \S+ host ' }).Count
    & $branch 'hook-host' ($hook -gt 0) "$hook fg host lines"
    $act = @(& $hostLines 0 | Where-Object { $_ -match ' activate ' })
    & $branch 'activate' (@($act | Where-Object { $_ -match 'insend True' }).Count -gt 0) "$($act.Count) activate lines (insend True: SendMouseInput activated the host)"
    $act | Select-Object -First 10 | ForEach-Object { "    $_" }
    # Alt+Space: the system menu is the app's, reached through the host's WM_SYSCOMMAND.
    if (-not (Try-Until { [K]::IsForeground($hw) } 3)) { & $branch 'alt-space' $false 'host not foreground, not sent' } else {
        $a0 = & $cnt $alog
        [K]::Chord([byte[]]@(0x12), [byte]0x20)
        $m = Try-Until { [K]::MenuOf($p.Id) -ne [IntPtr]::Zero } 1
        # The menu must outlive the window-call thread's 250 ms hold (a hand-back to the host would close it).
        $sw = [Diagnostics.Stopwatch]::StartNew()
        $gone = $m -and (Try-Until { [K]::MenuOf($p.Id) -eq [IntPtr]::Zero } 0.75)
        $sc = @(& $hostLines $a0 | Where-Object { $_ -match 'syscommand' })
        & $branch 'alt-space' $m "menu $([K]::MenuOf($p.Id)); host: $($sc -join ' / ')"
        if ($m) { & $branch 'alt-space-held' (-not $gone) "menu $(if ($gone) { "closed within $($sw.ElapsedMilliseconds) ms of appearing" } else { 'still open 750 ms after appearing' }); foreground $([K]::Fg())" }
        else { '  BRANCH alt-space-held - not measured: no menu' }
        # Escape closes the popup but can leave the app in menu-bar mode (GUI_INMENUMODE), which the window-call thread
        # waits out; press Escape until the mode ends (at most 3), then the host should get the foreground back.
        $esc = 0; $fl = @()
        do {
            [K]::Chord([byte[]]@(), [byte]0x1B); $esc++
            [void](Try-Until { [K]::MenuOf($p.Id) -eq [IntPtr]::Zero -and ([K]::GuiFlags($h) -band 4) -eq 0 } 0.5)
            $fl += '0x{0:x}' -f [K]::GuiFlags($h)
        } while ($m -and ([K]::GuiFlags($h) -band 4) -and $esc -lt 3)
        $back = Try-Until { [K]::IsForeground($hw) } 3
        & $branch 'alt-space-exit' $back "$esc Escape(s), app gui flags after each: $($fl -join ' '); foreground $([K]::Fg())"
    }
    [void](Try-Until { [K]::IsForeground($hw) } 3)
    if ($Verdict -and $vRun % 2 -eq 0) {
        if (-not [K]::IsForeground($hw)) { & $branch 'alt-f4' $false 'host not foreground, not sent' } else {
            $a0 = & $cnt $alog
            [K]::Chord([byte[]]@(0x12), [byte]0x73)
            $gone = Try-Until { $p.Refresh(); $p.HasExited } 3
            $hl = @(& $hostLines $a0 | Where-Object { $_ -match 'syscommand 0xf060|close -> owner' })
            & $branch 'alt-f4' $gone "app exited $gone; host: $($hl -join ' / ')"
        }
    } else {
        if (-not [K]::IsForeground($hw)) { & $branch 'host-death' $false 'host not foreground, not killed' } else {
            & taskkill /PID $hpid /F | Out-Null
            $toApp = Try-Until { [K]::IsForeground($h) } 2
            & $branch 'host-death' $toApp "foreground $([K]::Fg())"
        }
    }
    'host accel log (this launch, last 40):'
    @(& $hostLines 0) | Select-Object -Last 40 | ForEach-Object { "  $_" }
    'lift log (this launch, last 40):'
    @(& $thisLaunch) | Select-Object -Last 40 | ForEach-Object { "  $_" }
}
# --- S3 (native hosting plan): caption, held keys, restore. Each check emits [bool]s only to say the trial measured something
# (a state was reached, a log line was seen); every finding prints as `  BRANCH <name> <True|False> <detail>`. A trial that
# cannot measure emits $false. Spike logs: %TEMP%\manifold-lift.log (`<unix ms> text`, the app) and manifold-accel.log.
# A finding. $null means the trial could not measure it: printed as `-` so a False is never a reading of nothing.
function Branch([string]$n, $v, [string]$d) { if ($null -eq $v) { "  BRANCH $n - not measured: $d" } else { "  BRANCH $n $([bool]$v) $d" } }
# The host window of the launch that holds the probe (called from a check, so $p and $pt are the launch's).
function Find-Host([string]$who) {
    $kids = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($p.Id)" | ForEach-Object { [int]$_.ProcessId })
    $hosts = @([K]::WindowsOf($kids, 'manifold-webview2-host'))
    $hw = @($hosts | Where-Object { [K]::Holds($_, $pt) })[0]
    if (-not $hw) { throw "${who}: no host window holds the probe ($($hosts.Count) hosts: $(($hosts | ForEach-Object { [K]::Rect($_) }) -join '; '))" }
    $hw
}
# The page's event log (latk), oldest first: from srv.err (the http.server access lines, read with sharing since python
# holds the file), else from the title's last 6 events (no times). Sets $script:pageSrc to the source used.
function Get-PageEvents {
    $ev = @(); $src = 'srv.err'
    $mk = { param($t, $k, $code, $c, $s, $a, $r) [pscustomobject]@{ t = [double]$t; k = $k; code = $code; c = [int]$c; s = [int]$s; a = [int]$a; r = [int]$r } }
    try {
        $fs = [IO.File]::Open((Join-Path $work 'srv.err'), 'Open', 'Read', 'ReadWrite'); $sr = New-Object IO.StreamReader($fs)
        try { $txt = $sr.ReadToEnd() } finally { $sr.Dispose() }
        foreach ($m in [regex]::Matches($txt, 'GET /empty\.txt\?e=(\d+)%20([DUMFB])%20(\S+?)%20c(\d)%20s(\d)%20a(\d)%20r(\d) HTTP')) {
            $g = $m.Groups; $ev += & $mk $g[1].Value $g[2].Value $g[3].Value $g[4].Value $g[5].Value $g[6].Value $g[7].Value
        }
    } catch { $ev = @() }
    $ev = @($ev | Sort-Object t)   # http.server is threaded: the access lines can land out of order
    if (-not $ev.Count) {
        $src = 'title'
        foreach ($e in (([K]::Title($h) -replace '\s.\smanifold$', '') -split '\|')) {
            if ($e -match '^([DUMFB]) (\S+) c(\d) s(\d) a(\d) r(\d)$') { $ev += & $mk 0 $Matches[1] $Matches[2] $Matches[3] $Matches[4] $Matches[5] $Matches[6] }
        }
    }
    $script:pageSrc = $src
    $ev
}
# Native title bar (S3 part a): is the caption drawn inactive while the lifted host holds the foreground? One 20 px row at
# window top + 4, in the middle of the window (clear of the title text at the left and the caption buttons at the right),
# read in three states, each after two equal reads (the caption colours fade): the app foreground, the host foreground
# (the click on the page), and a control with another window (a magenta form clear of the caption) foreground.
function Check-caption {
    $hw = Find-Host 'caption'
    $llog = Join-Path $env:TEMP 'manifold-lift.log'
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $wr = [K]::Bounds($h); $w = $wr.R - $wr.L
    if ($w -lt 700) { throw "caption: window too narrow for a stretch clear of the title and the buttons ($w px)" }
    if ($wr.T + 4 -lt 0) { throw "caption: window top $($wr.T) puts the caption row off screen (maximized?)" }
    $y = $wr.T + 4; $x0 = $wr.L + [int]($w / 2) - 10; $x1 = $x0 + 19
    "caption: app $h rect $([K]::Rect($h)); row y $y, x $x0..$x1"
    $read = {
        $prev = $null; $end = (Get-Date).AddSeconds(3)
        while ((Get-Date) -lt $end) { $r = [K]::Row($y, $x0, $x1) -join ','; if ($r -eq $prev) { return $r }; $prev = $r; Start-Sleep -Milliseconds 100 }
        $null
    }
    $hex = { param($r) if ($r) { '{0:X6}' -f [uint32](($r -split ',')[0]) } else { '?' } }
    $okA = Try-Until { [void][K]::Foreground($h); [K]::IsForeground($h) } 3
    $ra = if ($okA) { & $read }
    $okA = [bool]($okA -and $null -ne $ra -and [K]::IsForeground($h))   # still the app after the reads (the hand-back to the host comes 250 ms after the edge)
    $l0 = (Log-Mark $llog)
    [K]::Click($pt)
    $okB = Try-Until { [K]::IsForeground($hw) } 3
    $rb = if ($okB) { & $read }
    $okB = [bool]($okB -and $null -ne $rb)
    '  app lines logged during the host-foreground state:'
    @(Log-Since $llog $l0 | Where-Object { $_ -match 'ncactivate|app activate|killfocus|app setfocus|winit Focused' }) | ForEach-Object { "    $_" }
    $form = New-Object System.Windows.Forms.Form
    $form.FormBorderStyle = 'None'; $form.StartPosition = 'Manual'; $form.ShowInTaskbar = $false
    $form.BackColor = [System.Drawing.Color]::Magenta; $form.TopMost = $true; [K]::NoTopmost($h)
    $form.Location = New-Object System.Drawing.Point(($wr.L + 100), ($wr.T + 200)); $form.Size = New-Object System.Drawing.Size(200, 100)
    $okC = $false; $rc = $null
    try {
        $form.Show(); [System.Windows.Forms.Application]::DoEvents()
        $okC = Try-Until { [System.Windows.Forms.Application]::DoEvents(); [void][K]::Foreground($form.Handle); [K]::IsForeground($form.Handle) } 3
        $rc = if ($okC) { & $read }
        $okC = [bool]($okC -and $null -ne $rc)
    } finally { $form.Close(); $form.Dispose() }
    "  rows: app-foreground $(& $hex $ra), host-foreground $(& $hex $rb), other-foreground $(& $hex $rc) (first pixel)"
    $okA; $okB; $okC
    $all = $okA -and $okB -and $okC
    Branch 'caption-inactive' $(if ($all) { $rb -eq $rc -and $rb -ne $ra } else { $null }) 'host-foreground row equals the other-window row and differs from the app-foreground row'
    Branch 'caption-readable' $(if ($all) { $ra -ne $rc } else { $null }) 'app-foreground row differs from the other-window row'
}
# Held keys (S3 part b): Ctrl held across the foreground hand-over of a chord. Per scenario, Ctrl+P (a chord that does not
# reload the page): A) host foreground, Ctrl down, Ctrl+P, the app edge, the hand-back, Ctrl held 1.5 s more, up; B) as A but
# Ctrl up right after the app edge (inside the 250 ms hold); C) app foreground, Ctrl down at once, the hand-back, Ctrl up.
# Then a click on the page probe and the key `a`. held-page: the page believes Ctrl is still down (its last Control event is
# D, or the click or the `a` read c1); held-winit: the app's last `winit mods` line is not `-` with Ctrl up.
function Check-hold {
    $hw = Find-Host 'hold'
    $llog = Join-Path $env:TEMP 'manifold-lift.log'
    $cnt = { Log-Mark $llog }
    $since = { param($n) Log-Since $llog $n }
    $evs = { param($t0) @(Get-PageEvents | Where-Object { $_.t -ge $t0 - 1 -or $script:pageSrc -eq 'title' }) }
    $has = { param($t0, $k, $code) @(& $evs $t0 | Where-Object { $_.k -eq $k -and $_.code -eq $code }).Count -gt 0 }
    $edgeT = { param($n) $m = @(& $since $n | ForEach-Object { if ($_ -match ' fg \S+ app .* t (\d+\.\d+)') { [double]$Matches[1] } }); if ($m.Count) { $m[0] } }
    $ctlCode = 'ControlLeft', 'ControlRight'
    "hold: host hwnd $hw"
    foreach ($sc in 'A', 'B', 'C') {
        $ok = $false; $l0 = 0; $t0 = 0.0
        try {
            if ($sc -eq 'C') {
                $l0 = & $cnt; $t0 = [K]::NowMs()
                $start = Try-Until { [void][K]::Foreground($h); [K]::IsForeground($h) } 2
            } else {
                $start = Try-Until { [K]::IsForeground($hw) } 2
                if (-not $start) { [K]::Click($pt); $start = Try-Until { [K]::IsForeground($hw) } 3 }
                $l0 = & $cnt; $t0 = [K]::NowMs()
            }
            if (-not $start) { "hold ${sc}: start state not reached (foreground $([K]::Fg()))"; $false; continue }
            [K]::KeyDown(0x11); $tCtl = [K]::NowMs()
            if ($sc -eq 'C') {
                $ho = Try-Until { @(& $since $l0 | Where-Object { $_ -match 'handover app->host sfw True' }).Count -gt 0 } 2
                $hb = Try-Until { [K]::IsForeground($hw) } 2
                $eT = & $edgeT $l0
                $lat = if ($eT) { $tCtl - $eT } else { $null }
                "hold ${sc}: ctrl-down $(if ($null -ne $lat) { '{0:N0}' -f $lat } else { '?' }) ms after the app edge (must be < 250)"
                $ok = [bool]($ho -and $hb -and $null -ne $lat -and $lat -lt 250)
            } elseif (-not (Try-Until { & $has $t0 'D' 'ControlLeft' } 2)) {
                "hold ${sc}: the page never saw Control down"
            } else {
                [K]::Chord([byte[]]@(), [byte]0x50)
                $edge = Try-Until { $null -ne (& $edgeT $l0) } 1.5
                $tUp = $null
                if ($sc -eq 'B') { [K]::KeyUp(0x11); $tUp = [K]::NowMs() }
                $ho = Try-Until { @(& $since $l0 | Where-Object { $_ -match 'handover app->host sfw True' }).Count -gt 0 } 2
                if ($sc -eq 'A') { Start-Sleep -Milliseconds 1500 }   # the hold itself, not a wait on a condition
                $ok = [bool]($edge -and $ho)
                if ($sc -eq 'B') {
                    $eT = & $edgeT $l0; $lat = if ($eT -and $tUp) { $tUp - $eT } else { $null }
                    "hold ${sc}: ctrl-up $(if ($null -ne $lat) { '{0:N0}' -f $lat } else { '?' }) ms after the app edge (must be < 250)"
                    $ok = [bool]($ok -and $null -ne $lat -and $lat -lt 250)
                }
            }
        } finally { [K]::KeyUp(0x11) }
        [void](Try-Until { & $has $t0 'U' 'ControlLeft' } 0.6)
        [void](Try-Until { [K]::IsForeground($hw) } 2)
        [K]::Click($pt); [void](Try-Until { @(& $evs $t0 | Where-Object { $_.k -eq 'M' }).Count -gt 0 } 1)
        [K]::Chord([byte[]]@(), [byte]0x41); [void](Try-Until { & $has $t0 'D' 'KeyA' } 1)
        [bool]$ok
        $ev = @(& $evs $t0)
        $wl = @(& $since $l0 | Where-Object { $_ -match ' winit ' })
        "hold ${sc}: hand-over lines seen $ok; page events from $script:pageSrc (Alt taps from Foreground() included, ignored by the branches):"
        foreach ($e in $ev) { '    {0,6:N0} {1} {2} c{3} s{4} a{5} r{6}' -f $(if ($e.t -gt 0) { $e.t - $t0 } else { 0 }), $e.k, $e.code, $e.c, $e.s, $e.a, $e.r }
        '  app winit lines:'; $wl | ForEach-Object { "    $_" }
        $lastCtl = @($ev | Where-Object { $_.code -in $ctlCode })[-1]
        $ci = if ($lastCtl) { [array]::LastIndexOf($ev, $lastCtl) } else { -1 }
        $post = @($ev | Select-Object -Skip ($ci + 1))
        $click = @($post | Where-Object { $_.k -eq 'M' })[0]; $key = @($post | Where-Object { $_.k -eq 'D' -and $_.code -eq 'KeyA' })[0]
        $stuck = ($lastCtl -and $lastCtl.k -eq 'D') -or ($click -and $click.c -eq 1) -or ($key -and $key.c -eq 1)
        # The page reading counts only when it logged the Control events, the click and the `a` (a page that never saw
        # them, as the welcome page, reads as nothing, not as "not held").
        $pageOk = [bool]($ok -and $lastCtl -and $click -and $key)
        $pageOk
        Branch "held-page-$sc" $(if ($pageOk) { $stuck } else { $null }) "last Control event $(if ($lastCtl) { $lastCtl.k } else { 'none' }); click c$(if ($click) { $click.c } else { '?' }); a c$(if ($key) { $key.c } else { '?' }); source $script:pageSrc"
        $mods = @($wl | ForEach-Object { [regex]::Match($_, ' winit mods (\S+)').Groups[1].Value } | Where-Object { $_ })
        $lastMods = if ($mods.Count) { $mods[-1] } else { $null }
        Branch "held-winit-$sc" $(if ($ok -and $null -ne $lastMods) { $lastMods -ne '-' } else { $null }) "last winit mods $(if ($null -ne $lastMods) { $lastMods } else { 'none logged' }) with Ctrl up"
    }
}
# Restore (S3 part c): does the host's page show over the pane before the app's chrome after a restore? A magenta form sits
# under the app (non-topmost); one screen column holds a chrome point (egui, above the pane) and the pane's probe. Learn
# C (chrome) and P (pane) with the app shown and B (the backdrop) with it minimized, then K.Watch samples the column
# once per composition through a minimize (1.5 s) and a restore (1.5 s). Early host: pane == P while chrome != C.
function Check-restore {
    $hw = Find-Host 'restore'
    $llog = Join-Path $env:TEMP 'manifold-lift.log'
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $pump = { [System.Windows.Forms.Application]::DoEvents() }
    Wait-Until { [K]::Foreground($h) } 10 'app foreground'
    $wr = [K]::Bounds($h)
    $col = [K]::Col($pt.X, $wr.T, $pt.Y); $j = $col.Count - 1
    while ($j -gt 0 -and $col[$j - 1] -eq 0) { $j-- }
    $yc = $wr.T + $j - 6
    if ($yc -lt $wr.T + 40) { throw "restore: no chrome row above the pane (pane top $($wr.T + $j), window top $($wr.T))" }
    $chrome = New-Object K+POINT; $chrome.X = $pt.X; $chrome.Y = $yc
    "restore: app $([K]::Rect($h)); chrome point $($chrome.X),$($chrome.Y), pane point $($pt.X),$($pt.Y)"
    $form = New-Object System.Windows.Forms.Form
    $form.FormBorderStyle = 'None'; $form.StartPosition = 'Manual'; $form.ShowInTaskbar = $false
    $form.BackColor = [System.Drawing.Color]::Magenta; $form.TopMost = $false; [K]::NoTopmost($h)
    $form.Location = New-Object System.Drawing.Point(($wr.L - 20), ($wr.T - 20)); $form.Size = New-Object System.Drawing.Size(($wr.R - $wr.L + 40), ($wr.B - $wr.T + 40))
    try {
        $form.Show(); & $pump; $formH = $form.Handle
        Wait-Until { & $pump; [void][K]::Foreground($h); [K]::IsForeground($h) } 5 'app above the form'
        [void](Wait-Still { & $pump; "$([K]::Pixel($chrome)),$([K]::Pixel($pt))" } 0.5 5 'app shown')
        $Cchrome = [K]::Pixel($chrome); $Ppane = [K]::Pixel($pt)
        [K]::Show($h, 6)
        Wait-Until { & $pump; -not [K]::Visible($hw) } 5 'host hidden on minimize'
        [void](Wait-Still { & $pump; [K]::Pixel($pt) } 0.5 5 'backdrop')
        $Bback = [K]::Pixel($pt)
        [K]::Show($h, 9)
        Wait-Until { & $pump; [K]::Foreground($h) } 10 'foreground after restore'
        [K]::NoTopmost($h)
        $back = Try-Until { & $pump; [K]::Pixel($chrome) -eq $Cchrome -and [K]::Pixel($pt) -eq $Ppane } 5
        $readable = [bool]($Bback -ne $Ppane -and $Bback -ne $Cchrome -and $back)
        Branch 'restore-readable' $readable ("C {0:X6} P {1:X6} B {2:X6}; app back to C and P after the learn cycle {3}" -f $Cchrome, $Ppane, $Bback, $back)
        if (-not $readable) { $false; return }
        $true
        $anim = [K]::Anim()
        Branch 'anim-setting' ($anim -notmatch 'minimize-animation 0') $anim
        # Minimize scenarios, one Watch each: `app` minimizes from the app foreground; `host` and `windown` from the
        # host foreground (after a click on the probe), by ShowWindow (as the taskbar does) and by Win+Down; `windown-app` is Win+Down from the app foreground.
        $mins = [System.Collections.Generic.List[object]]::new()
        # Each record: the samples, the action time, the start tick and log mark, the foreground just before the
        # action, and the host's state after the watch (Win+Down from the host acts on the host, not necessarily the app).
        $minimize = {
            param($name, $action)
            $l = Log-Mark $llog; $tk = [K]::Tick(); $f0 = [K]::FgHwnd()
            $s = [K]::Watch($h, $hw, $formH, $chrome, $pt, $action, 1500)
            $mins.Add([pscustomobject]@{ name = $name; s = $s; t0 = [K]::T0; tick = $tk; mark = $l; fg0 = $f0; after = "host visible $([K]::Visible($hw)) iconic $([K]::Iconic($hw)), app iconic $([K]::Iconic($h))" })
        }
        & $minimize 'app' 6
        # Watch(9) activates the app, which needs this process to own the foreground: take it with the backdrop form.
        $fgOk = Try-Until { & $pump; [void][K]::Foreground($formH); [K]::IsForeground($formH) } 3
        $s9 = [K]::Watch($h, $hw, $formH, $chrome, $pt, 9, 1500); $t09 = [K]::T0
        $fgEnd = [K]::Fg()
        foreach ($sc in @(@('host', 6, $true), @('windown', 8, $true), @('windown-app', 8, $false))) {
            # Back to a shown, settled app above the backdrop (a background restore leaves it under the form), then
            # for the host scenarios click the probe so the host holds the foreground.
            [void][K]::Foreground($formH)
            $shown = Try-Until { & $pump; [void][K]::Foreground($h); [K]::IsForeground($h) -and [K]::Visible($hw) } 5
            $settled = $shown -and (Try-Until { & $pump; [K]::Pixel($chrome) -eq $Cchrome -and [K]::Pixel($pt) -eq $Ppane } 3)
            $hostFg = $settled -and $(if ($sc[2]) { & $pump; [K]::Click($pt); Try-Until { & $pump; [K]::IsForeground($hw) } 2 } else { [K]::IsForeground($h) })
            if ($hostFg) { & $minimize $sc[0] $sc[1] }
            else { $mins.Add([pscustomobject]@{ name = $sc[0]; s = $null; fg0 = [K]::FgHwnd(); after = "shown $shown, settled $settled, at the probe $([K]::At($pt))" }) }
            [K]::Show($h, 9)
        }
    } finally { $form.Close(); $form.Dispose(); [K]::Show($h, 9) }
    $s6 = $mins[0].s
    $gap = { param($s) $g = @(for ($i = 1; $i -lt $s.Count; $i++) { $s[$i].t - $s[$i - 1].t }); if ($g.Count) { '{0} samples, gap mean {1:N1} max {2:N1} ms' -f $s.Count, ($g | Measure-Object -Average).Average, ($g | Measure-Object -Maximum).Maximum } else { "$($s.Count) samples" } }
    "  minimize: $(& $gap $s6); restore: $(& $gap $s9)"
    # State changes only (chrome colour, pane colour, host visible, app iconic, app above, foreground), as ms after the action.
    $who = { param($f) if ($f -eq $h) { 'app' } elseif ($f -eq $hw) { 'host' } elseif ($f -eq $formH) { 'form' } elseif ($f -eq [IntPtr]::Zero) { 'none' } else { "other $f '$([K]::Title($f))'" } }
    $pairs = @($mins | Where-Object { $_.s } | ForEach-Object { , @("minimize-$($_.name)", $_.s, $_.t0) }) + @(, @('restore', $s9, $t09))
    foreach ($pair in $pairs) {
        $prev = ''
        foreach ($s in $pair[1]) {
            $d = '{0:X6} {1:X6} host {2} iconic {3} above {4} fg {5}' -f $s.chrome, $s.pane, $s.hostVisible, $s.appIconic, $s.appAbove, (& $who $s.fg)
            if ($d -ne $prev) { '    {0} {1,6:N1} chrome/pane {2}' -f $pair[0], ($s.t - $pair[2]), $d; $prev = $d }
        }
    }
    # Per minimize scenario: did the app minimize, and did the foreground hook run before the host hid? Only a hook
    # line whose event time (`ev`, the GetTickCount clock of the scenario's tick) falls inside the watch counts: its
    # own `t` is when the out-of-context callback ran, which can be seconds late. A null foreground (between
    # activations) is not a move; if the foreground never left the app and host, there is no hook to race.
    foreach ($mn in $mins) {
        $n = $mn.name
        if (-not $mn.s) { Branch "minimized-$n" $null "the scenario's window not foreground before the minimize (foreground $(& $who $mn.fg0); $($mn.after))"; continue }
        $s = $mn.s; $t0 = $mn.t0
        $icon = @($s | Where-Object { $_.appIconic })[0]
        Branch "minimized-$n" ([bool]$icon) $(if ($icon) { 'iconic at +{0:N1} ms; foreground before {1}; after: {2}' -f ($icon.t - $t0), (& $who $mn.fg0), $mn.after } else { "never iconic in 1.5 s; foreground before $(& $who $mn.fg0), at the end $(& $who $s[-1].fg); after: $($mn.after)" })
        $hide = @($s | Where-Object { -not $_.hostVisible })[0]
        $moved = @($s | Where-Object { $_.fg -ne $h -and $_.fg -ne $hw -and $_.fg -ne [IntPtr]::Zero })[0]
        $watchMs = $s[-1].t - $t0
        $hkIn = { @(Log-Since $llog $mn.mark | ForEach-Object { if ($_ -match ' fg \S+ other .* t (\d+\.\d+) ev (\d+)') { [pscustomobject]@{ t = [double]$Matches[1]; ev = [long]$Matches[2]; line = $_ } } } | Where-Object { $_.ev -ge $mn.tick -and $_.ev - $mn.tick -le $watchMs })[0] }
        $hk = & $hkIn
        if ($moved -and -not $hk) { [void](Try-Until { [bool](& $hkIn) } 3); $hk = & $hkIn }
        if (-not $moved) { Branch "hook-before-hide-$n" $null ("moot: the foreground stayed on the app or host (or none) through the watch; {0}" -f $(if ($hide) { 'Windows hid the owned host at +{0:N1} ms' -f ($hide.t - $t0) } else { 'the host never hid' })) }
        elseif ($hk -and $hide) {
            $delta = $hide.t - $hk.t
            $evAfter = $hk.ev - $mn.tick
            if ($delta -gt 0) { Branch "hook-before-hide-$n" $true ('{0:N1} ms (hook t +{1:N1}, first hidden sample +{2:N1}; event time {3} ms after the start tick)' -f $delta, ($hk.t - $t0), ($hide.t - $t0), $evAfter) }
            else { Branch "hook-before-hide-$n" $null ('inconclusive: the out-of-context hook ran {0:N1} ms after the first hidden sample (hook t +{1:N1}, hidden at +{2:N1}; event time {3} ms after the start tick)' -f (-$delta), ($hk.t - $t0), ($hide.t - $t0), $evAfter) }
        } else { Branch "hook-before-hide-$n" $null ("foreground moved to {0} at +{1:N1} ms; hook line inside the watch {2}, hidden sample {3}" -f (& $who $moved.fg), ($moved.t - $t0), [bool]$hk, [bool]$hide) }
    }
    # Restore. The column reads the app only once it is above the backdrop: before that (or if it never gets there,
    # as when the restore did not activate it) every restore finding is unmeasured, not False.
    $raised = @($s9 | Where-Object { $_.appAbove -and -not $_.appIconic })[0]
    "  restore: foreground taken for the activation $fgOk; app above the backdrop $(if ($raised) { 'from +{0:N1} ms' -f ($raised.t - $t09) } else { 'never' }); foreground at the end $fgEnd"
    $m = { param($v) if ($raised) { $v } else { $null } }
    $early = @($s9 | Where-Object { $_.appAbove -and $_.pane -eq $Ppane -and $_.chrome -ne $Cchrome -and $_.hostVisible })
    $earlyNoHost = @($s9 | Where-Object { $_.appAbove -and $_.pane -eq $Ppane -and $_.chrome -ne $Cchrome -and -not $_.hostVisible }).Count
    $firstEarly = if ($early.Count) { '{0:N1}' -f ($early[0].t - $t09) } else { '-' }
    Branch 'restore-host-early' (& $m ($early.Count -gt 0)) "$($early.Count) samples with the host visible, first at +$firstEarly ms; $earlyNoHost more with pane == P, chrome != C and the host hidden (not counted); sample 0 at +$('{0:N1}' -f ($s9[0].t - $t09)) ms"
    $gaps = @(for ($i = 1; $i -lt $s9.Count; $i++) { $s9[$i].t - $s9[$i - 1].t })
    Branch 'restore-gap' ($s9.Count -ge 3) $(if ($gaps.Count) { '{0:N1} ms max over {1} samples' -f ($gaps | Measure-Object -Maximum).Maximum, $s9.Count } else { 'no gaps' })
    # When the chrome first holds C for 3 samples, after the action: how long the restored app shows something else.
    $si = -1
    for ($i = 0; $i + 2 -lt $s9.Count; $i++) { if ($s9[$i].chrome -eq $Cchrome -and $s9[$i + 1].chrome -eq $Cchrome -and $s9[$i + 2].chrome -eq $Cchrome) { $si = $i; break } }
    Branch 'settle-ms' (& $m ($si -ge 0)) $(if ($si -ge 0) { '{0:N1}' -f ($s9[$si].t - $t09) } else { 'chrome never held C for 3 samples' })
    [bool]$raised
    $appBack = [bool]@($s9 | Where-Object { $_.chrome -eq $Cchrome }).Count
    $hostBack = [bool]$s9[-1].hostVisible
    $appBack; $hostBack
}
# Windows-key chords from the page (spike c1): the host hands the foreground to the app on a Win keydown, so the shell's
# Win+arrow lands on the app (b1: from the host it did nothing). The hand-over runs on LWin down, before the second key
# exists, so Down (minimize) and Up (maximize) stand for every arrow. Each scenario starts from the app restored and the
# host foreground (a click on the probe); WinChord sends the second key `gap` ms after LWin down, and the expected window
# state must appear within 1.5 s. `down-hold` (gap 600) outlasts the 250 ms hand-back, which must wait while Win is held.
# `up-app` is the control: the app takes the foreground from the host (a fresh edge, so the chord lands inside the 250 ms
# before the hand-back). `tap` is LWin alone: the Start menu (its own process) opens, Escape closes it, and the foreground
# must come back to the host. Every scenario also checks nothing stays held: the page's last Meta event is not a keydown
# (the host marks it handled) and winit's last mods carry no W once Win is up.
function Check-winkeys {
    $hw = Find-Host 'winkeys'
    $llog = Join-Path $env:TEMP 'manifold-lift.log'; $alog = Join-Path $env:TEMP 'manifold-accel.log'
    $scen = @(
        @('down-0', $true, 0x28, 0, { [K]::Iconic($h) }), @('down-100', $true, 0x28, 100, { [K]::Iconic($h) }),
        @('down-hold', $true, 0x28, 600, { [K]::Iconic($h) }), @('up', $true, 0x26, 100, { [K]::Zoomed($h) }),
        @('up-app', $false, 0x26, 100, { [K]::Zoomed($h) }), @('tap', $true, 0, 100, $null))
    $proc = { param($f) $p = Get-Process -Id ([K]::Pid($f)) -EA 0; if ($p) { $p.ProcessName } else { '?' } }
    $who = { param($f) if ($f -eq $h) { 'app' } elseif ($f -eq $hw) { 'host' } elseif ($f -eq [IntPtr]::Zero) { 'none' } else { "other $(& $proc $f) '$([K]::Title($f))'" } }
    $start = { param($f) $f -ne [IntPtr]::Zero -and (& $proc $f) -in 'StartMenuExperienceHost', 'SearchHost', 'SearchApp' }
    "winkeys: host $hw; app rect $([K]::Rect($h))"
    foreach ($sc in $scen) {
        $n, $fromHost, $vk, $gap, $want = $sc
        # Restored and foreground, the host's page under the probe, then the host foreground by a click.
        [K]::Show($h, 9)
        $ready = Try-Until { [void][K]::Foreground($h); [K]::IsForeground($h) -and [K]::Holds($hw, $pt) -and -not [K]::Iconic($h) -and -not [K]::Zoomed($h) } 5
        if ($ready) { [K]::Click($pt); $ready = Try-Until { [K]::IsForeground($hw) } 2 }
        if ($ready -and -not $fromHost) { $ready = Try-Until { [void][K]::Foreground($h); [K]::IsForeground($h) } 1 }
        if (-not $ready) { "winkeys ${n}: start state not reached (foreground $(& $who ([K]::FgHwnd())))"; $false; continue }
        $l0 = Log-Mark $llog; $a0 = Log-Mark $alog; $t0 = [K]::NowMs()
        $hand = [K]::WinChord([byte]$vk, $gap, $h)
        $fgTap = $null
        if ($want) { $got = Try-Until { & $want } 1.5 }
        else {
            # Start opens on LWin up; Escape goes only to Start, and Start must be gone after it.
            $opened = Try-Until { & $start ([K]::FgHwnd()) } 3; $fgTap = & $who ([K]::FgHwnd())
            if ($opened) { [K]::Chord([byte[]]@(), [byte]0x1B); [void](Try-Until { -not (& $start ([K]::FgHwnd())) } 2) }
            $got = $opened -and (Try-Until { [K]::IsForeground($hw) } 3)
        }
        $state = "iconic $([K]::Iconic($h)) zoomed $([K]::Zoomed($h))"
        # A handover line inside the chord span means the app-foreground control lost the race to the hand-back.
        $early = @(Log-Since $llog $l0 | Where-Object { $_ -match 'handover app->host sfw True' }).Count
        $hostLines = @(Log-Since $alog $a0 | Where-Object { $_ -match 'chord vk 0x5b -> owner' })
        # winit's mods settle after Win up: wait for a W-free last line when any line carried W.
        $mods = { @(Log-Since $llog $l0 | ForEach-Object { [regex]::Match($_, ' winit mods (\S+)').Groups[1].Value } | Where-Object { $_ }) }
        [void](Try-Until { $m = @(& $mods); -not $m.Count -or $m[-1] -notmatch 'W' } 0.5)
        $m = @(& $mods); $lastMods = if ($m.Count) { $m[-1] } else { 'none logged' }
        $meta = @(Get-PageEvents | Where-Object { ($_.t -ge $t0 - 1 -or $script:pageSrc -eq 'title') -and $_.code -in 'MetaLeft', 'MetaRight' })
        $true
        $handTxt = if (-not $fromHost) { 'app foreground before Win down' } elseif ($hand -ge 0) { 'app foreground {0:N1} ms after Win down' -f $hand } else { "app not foreground by the second key (gap $gap ms)" }
        Branch "win-$n" $got "gap $gap ms; $handTxt; host hand-over lines $($hostLines.Count); hand-backs in the span $early; $(if ($fgTap) { "during the tap: $fgTap; " })after: $state, foreground $(& $who ([K]::FgHwnd()))"
        Branch "win-held-$n" (($meta.Count -gt 0 -and $meta[-1].k -eq 'D') -or $lastMods -match 'W') "page Meta events $($meta.Count) (last $(if ($meta.Count) { $meta[-1].k } else { '-' }), source $script:pageSrc); last winit mods $lastMods"
    }
    [K]::Show($h, 9)
}
# S6 (native hosting plan): a suspended host must not freeze the app's minimize, restore or exit (Windows sends to owned
# windows synchronously). From the host foreground, suspends the lifted host's process (NtSuspendProcess; the `liftc`
# control arm, the same exe, leaves it running), then posts minimize, restore and WM_CLOSE to the app, each with a 2 s
# deadline (a first step posts the ping alone: does the suspend by itself stall the app?; build names ending in `e`,
# `lifte` and `liftce`, skip minimize and restore, so exit is tested on its own; names ending in `a`, `lifta` and
# `liftca`, hand the foreground to the app first, so the minimize deactivates the app and only hides the owned host,
# telling the two sends to the host apart). Minimize and restore are done when the
# window state is reached and a WM_APP ping posted after them is logged
# by the app ("ping"): a posted message is dispatched only once the thread is back in its loop, so a thread blocked inside
# the minimize on the host fails its own step even when IsIconic already reads true. Exit is done when the process has
# exited; WM_CLOSE is winit CloseRequested, which calls event_loop.exit() as QUIT does (the --script reader cannot take a
# QUIT mid-run); it must reach CloseRequested within 2 s, and the process must be gone within $exitBound, which allows the
# app's own exit waits (final cookie pull, up to 1 s; 200 ms flush). The host is resumed in a finally. Then the app and
# the host must exit on their own within 5 s (else the trial fails); any process of the launch still there (the app, its
# hosts, their WebView2 processes, tracked by pid and creation time) is then killed, and one left after that fails too.
function Check-suspend {
    $hw = Find-Host 'suspend'; $hpid = [K]::Pid($hw); $llog = Join-Path $env:TEMP 'manifold-lift.log'
    $ctl = $name -like 'liftc*'; $exitOnly = $name -like 'lift*e'; $appFront = $name -like 'lift*a'; $held = $false
    # Exit: CloseRequested within 2 s (the loop is free), then the process gone within the app's own exit waits plus 2 s
    # (QUIT_PULL_WAIT 1 s, SHUTDOWN_FLUSH 0.2 s; the control arm alone took 1.6-2.1 s, run 2026-11-24-s6-suspend-4).
    $exitBound = 3.2
    # CIM reads pid, parent and creation time in one snapshot, so a process exiting mid-read cannot throw.
    $snap = { @(Get-CimInstance Win32_Process | Select-Object @{ n = 'Id'; e = { [int]$_.ProcessId } }, @{ n = 'Parent'; e = { [int]$_.ParentProcessId } }, CreationDate, Name) }
    $since0 = $p.StartTime.AddSeconds(-1); $all = & $snap
    $born = @{ ([int]$p.Id) = @($all | Where-Object Id -eq $p.Id)[0].CreationDate }; $queue = @([int]$p.Id); $i = 0
    while ($i -lt $queue.Count) {
        foreach ($c in @($all | Where-Object { $_.Parent -eq $queue[$i] -and $_.CreationDate -ge $since0 -and -not $born.ContainsKey($_.Id) })) { $born[$c.Id] = $c.CreationDate; $queue += $c.Id }
        $i++
    }
    # Alive: a tracked process with its creation time, or a newer child of one (a WebView2 process started after the snapshot).
    $alive = { @(& $snap | Where-Object { ($born.ContainsKey($_.Id) -and [math]::Abs(($born[$_.Id] - $_.CreationDate).TotalSeconds) -lt 1) -or ($_.CreationDate -ge $since0 -and $born.ContainsKey($_.Parent) -and -not $born.ContainsKey($_.Id)) }) }
    "suspend: $(if ($ctl) { 'control, not suspended' } else { 'suspended' }); host pid $hpid hwnd $hw; tree $($born.Count) processes"
    if (-not (Try-Until { [K]::IsForeground($hw) } 2)) { "suspend: the host is not foreground ($([K]::Fg()))"; $false; return }
    if ($appFront) {
        # The app takes the foreground before the suspend, so the minimize deactivates the app, not the host; the host
        # must stay lifted (its rect holds the probe), so Windows still hides it as an owned window. A left button held
        # on the chrome just above the pane keeps it there: the hand-back waits while a button is held (input_held).
        # SetForegroundWindow (run 2026-11-25-g2-appfront-4) and Ctrl+L (-4b; the host's page took the keydown) were
        # both handed back within 250 ms. The button is released after the steps, in the finally.
        $hr = [K]::Bounds($hw); $cp = New-Object K+POINT; $cp.X = $pt.X; $cp.Y = $hr.T - 6
        [K]::Down($cp); $held = $true
        $fg = Wait-Still { [K]::FgHwnd() } 0.5 5 'foreground settled'
        $at = [K]::Holds($hw, $pt)   # the rect test Find-Host uses (WindowFromPoint read the app here in -4c, cause not checked)
        $front = $fg -eq $h -and $at
        Branch 'app-front' $front "foreground $(if ($fg -eq $h) { 'app' } elseif ($fg -eq $hw) { 'host' } else { "other $fg" }); host lifted at the probe $at"
        $front
        if (-not $front) { [K]::Up(); return }
    }
    $logTime = { param($l) [double]($l -split ' ', 2)[0] }
    try {
        if (-not $ctl) { $st = [K]::Suspend($hpid, $false); Branch 'suspended' ($st -eq 0) ('NtSuspendProcess 0x{0:x}' -f $st); $st -eq 0 }
        $steps = @(
            @('ping', {}, { $true }),
            @('minimize', { [K]::ShowAsync($h, 6) }, { [K]::Iconic($h) }),
            @('restore', { [K]::ShowAsync($h, 9) }, { -not [K]::Iconic($h) }),
            @('exit', { [void][K]::PostClose($h) }, $null))
        if ($exitOnly) { $steps = @($steps[0], $steps[3]) }
        foreach ($s in $steps) {
            $n, $act, $state = $s
            $l0 = Log-Mark $llog; $t0 = [K]::NowMs()
            & $act
            if ($state) {
                # The ping goes only once the state is reached: one posted earlier can be dispatched before the
                # minimize starts blocking on the host, and would pass a thread that is stuck.
                $reached = Try-Until $state 2
                $lp = Log-Mark $llog; [void][K]::PostPing($h)
                $got = $reached -and (Try-Until { @(Log-Since $llog $lp | Where-Object { $_ -match ' ping$' }).Count -gt 0 } (2 - ([K]::NowMs() - $t0) / 1000))
                $pl = @(Log-Since $llog $lp | Where-Object { $_ -match ' ping$' })
                # Log stamps are whole ms, so a delta is taken from floor(t0) and never reads negative.
                $d = "state $([bool](& $state)), ping $(if ($pl.Count) { '{0} ms' -f [int]((& $logTime $pl[0]) - [math]::Floor($t0)) } else { 'not logged' })"
            } else {
                $crOk = Try-Until { @(Log-Since $llog $l0 | Where-Object { $_ -match 'winit CloseRequested' }).Count -gt 0 } 2
                $exited = Try-Until { $p.Refresh(); $p.HasExited } ($exitBound - ([K]::NowMs() - $t0) / 1000)
                $got = $crOk -and $exited
                $cr = @(Log-Since $llog $l0 | Where-Object { $_ -match 'winit CloseRequested' })
                $d = "exited $($p.HasExited) (bound $exitBound s), CloseRequested $(if ($cr.Count) { '{0} ms' -f [int]((& $logTime $cr[0]) - [math]::Floor($t0)) } else { 'not logged' })"
            }
            $got
            Branch "step-$n" $got ("{0} ms; {1}" -f [int]([K]::NowMs() - $t0), $d)
        }
    } finally {
        if (-not $ctl) { [void][K]::Suspend($hpid, $true) }   # -1 when the host already went with the app
        if ($held) { [K]::Up() }
    }
    $own = Try-Until { -not @(& $alive | Where-Object { $_.Id -in @([int]$p.Id, $hpid) }).Count } 5
    $own
    $left = @(& $alive)
    Branch 'exits' $own "app and host $(if ($own) { 'exited' } else { 'still running' }) 5 s after the last step; launch processes left: $(if ($left.Count) { ($left | ForEach-Object { "$($_.Id) $($_.Name)" }) -join ', ' } else { 'none' })"
    foreach ($q in $left) { Stop-Process -Id $q.Id -Force -EA 0 }
    $gone = Try-Until { -not @(& $alive).Count } 5
    $gone
    if (-not $gone) { "suspend: still alive after Stop-Process: $((& $alive | ForEach-Object { "$($_.Id) $($_.Name)" }) -join ', ')" }
}
# a3: does a hole land in the same composed frame as the popup it uncovers? One launch alternates (A B B A) the host
# lifted with holes against not lifted (today's captured quad), opening the Ctrl+K popup $Trials times per arm and
# timing from the key to the first changed pixel at the popup's centre (the page is black). A hole a frame late shows
# as the lifted arm a frame slower. GDI reads one composition per poll, so times are quantized to the display frame.
function Check-frame {
    $hw = [K]::AtHwnd($pt)
    if ([K]::Title($hw) -ne 'manifold-webview2-host') { throw "frame: the probe shows $([K]::At($pt)), not a lifted host" }
    $off = Join-Path $env:TEMP 'manifold-lift.off'; $llog = Join-Path $env:TEMP 'manifold-lift.log'
    Wait-Until { [K]::Foreground($h) } 10 'app foreground'
    # The popup's area: every hole logged while it opens and settles, intersected.
    $n0 = (Log-Mark $llog)
    [K]::Chord([byte[]]@(0x11), [byte]0x4B)
    Wait-Until { @(Log-Since $llog $n0 | Where-Object { $_ -match 'holes [1-9]' }).Count -gt 0 } 5 'a hole after Ctrl+K'
    [void](Wait-Still { (Log-Mark $llog) } 0.7 5 'holes settled')
    $x0 = -1e9; $y0 = -1e9; $x1 = 1e9; $y1 = 1e9
    foreach ($l in @(Log-Since $llog $n0 | Where-Object { $_ -match 'holes 1 ok \d+ screen \[\[(-?\d+), (-?\d+), (-?\d+), (-?\d+)\]' })) {
        [void]($l -match 'screen \[\[(-?\d+), (-?\d+), (-?\d+), (-?\d+)\]')
        $x0 = [math]::Max($x0, [int]$Matches[1]); $y0 = [math]::Max($y0, [int]$Matches[2]); $x1 = [math]::Min($x1, [int]$Matches[3]); $y1 = [math]::Min($y1, [int]$Matches[4])
    }
    if ($x1 -le $x0 -or $y1 -le $y0) { throw "frame: the logged holes do not overlap" }
    $c = New-Object K+POINT; $c.X = [int](($x0 + $x1) / 2); $c.Y = [int](($y0 + $y1) / 2)
    $open = [K]::Pixel($c)
    "popup area $x0,$y0 - $x1,$y1; watching $($c.X),$($c.Y): open $('{0:X6}' -f $open), window $([K]::At($c))"
    if ($open -eq 0) { throw 'frame: the popup centre is black while open' }
    [K]::Chord([byte[]]@(), [byte]0x1B)
    Wait-Until { [K]::Pixel($c) -eq 0 } 3 'popup closed'
    $res = @{ lift = @(); quad = @() }; $miss = @{ lift = 0; quad = 0 }
    $sw = New-Object System.Diagnostics.Stopwatch
    foreach ($k in 0..(2 * $Trials - 1)) {
        $arm = @('lift', 'quad', 'quad', 'lift')[$k % 4]
        if ($arm -eq 'quad') { New-Item -ItemType File -Force $off | Out-Null } else { Remove-Item $off -EA 0 }
        $want = if ($arm -eq 'lift') { $hw } else { $h }
        Wait-Until { [K]::AtHwnd($pt) -eq $want } 5 "$arm state"
        [void](Wait-Still { [K]::Pixel($c) } 0.2 3 'black before the key')
        $sw.Restart(); [K]::Chord([byte[]]@(0x11), [byte]0x4B)
        while ([K]::Pixel($c) -eq 0 -and $sw.ElapsedMilliseconds -lt 1000) { }
        $ms = $sw.Elapsed.TotalMilliseconds
        if ($ms -ge 1000) { $miss[$arm]++ } else { $res[$arm] += $ms }
        [K]::Chord([byte[]]@(), [byte]0x1B)
        Wait-Until { [K]::Pixel($c) -eq 0 } 3 'popup closed'
    }
    Remove-Item $off -EA 0
    "misses (no popup in 1 s): lift $($miss.lift), quad $($miss.quad)"
    Stats 'lift+holes' $res.lift | Format-Table | Out-String | Write-Output
    Stats 'quad (today)' $res.quad | Format-Table -HideTableHeaders | Out-String | Write-Output
    'per-trial lift: ' + (($res.lift | ForEach-Object { '{0:N1}' -f $_ }) -join ' ')
    'per-trial quad: ' + (($res.quad | ForEach-Object { '{0:N1}' -f $_ }) -join ' ')
}
# d2: the lifted host made click-through (WS_EX_LAYERED | WS_EX_TRANSPARENT, switched by a file). Does the page still
# render and capture keep running, and does a click on the page reach the app (which forwards it, so the page's
# mouse-press count rises)? Each state: a key must flip the probe pixel, capture frames are counted over 2 s, then a click.
function Check-ct {
    $hw = [K]::AtHwnd($pt)
    if ([K]::Title($hw) -ne 'manifold-webview2-host') { throw "ct: the probe shows $([K]::At($pt)), not a lifted host" }
    $hpid = [K]::Pid($hw); $flog = Join-Path $env:TEMP 'manifold-frames.log'; $ct = Join-Path $env:TEMP 'manifold-lift.ct'
    $llog = Join-Path $env:TEMP 'manifold-lift.log'
    $frames = { @(Get-Content $flog -EA 0 | Where-Object { $_ -like "$hpid *" }).Count }
    $downs = { if ([K]::Title($h) -match 'down (\d+)') { [int]$Matches[1] } else { -1 } }
    $state = {
        param($label)
        Wait-Until { [K]::Foreground($h) } 10 'app foreground'
        $p0 = [K]::Pixel($pt); $f0 = & $frames
        [K]::Chord([byte[]]@(), [byte]0x41)   # 'a': the page flips black and white
        $flip = Try-Until { [K]::Pixel($pt) -ne $p0 } 1
        Start-Sleep -Seconds 2; $f1 = & $frames
        $d0 = & $downs; [K]::Click($pt); $got = Try-Until { (& $downs) -gt $d0 } 1.5
        '  {0,-24} window at probe {1}; key flips pixel {2}; capture frames in 2 s {3}; click reached page {4} (downs {5} -> {6}); foreground {7}' -f $label, [K]::At($pt), $flip, ($f1 - $f0), $got, $d0, (& $downs), [K]::Fg()
    }
    "ct: host pid $hpid, hwnd $hw; page title $([K]::Title($h))"
    & $state 'lifted'
    $n0 = (Log-Mark $llog)
    New-Item -ItemType File -Force $ct | Out-Null
    try {
        Wait-Until { @(Log-Since $llog $n0 | Where-Object { $_ -match 'ct True' }).Count -gt 0 } 5 'ct on'
        '  ' + (@(Log-Since $llog $n0 | Where-Object { $_ -match 'ct True' })[0] -replace '^.*?ct ', 'ct ')
        & $state 'lifted, click-through'
    } finally { Remove-Item $ct -EA 0 }
    Wait-Until { @(Log-Since $llog $n0 | Where-Object { $_ -match 'ct False' }).Count -gt 0 } 5 'ct off'
    & $state 'click-through off again'
}
# d2b: typing latency at the probe, lifted against lifted and click-through (A B B A, $Trials keys per block). The
# native host flips in about one frame and the captured quad under it in about two, so this tells which one the eye sees.
function Check-ctlat {
    $ct = Join-Path $env:TEMP 'manifold-lift.ct'; $llog = Join-Path $env:TEMP 'manifold-lift.log'
    $res = @{ lifted = @(); ct = @() }; $prev = $null; $polls = New-Object double[] 1
    try {
        foreach ($arm in 'lifted', 'ct', 'ct', 'lifted') {
            $n0 = (Log-Mark $llog)
            if ($arm -eq 'ct') { New-Item -ItemType File -Force $ct | Out-Null } else { Remove-Item $ct -EA 0 }
            if ($arm -ne $prev) { $want = if ($arm -eq 'ct') { 'ct True' } else { 'ct False' }; if ($prev) { Wait-Until { @(Log-Since $llog $n0 | Where-Object { $_ -match $want }).Count -gt 0 } 5 $want } }
            $prev = $arm
            Start-Sleep -Milliseconds 300
            Wait-Until { [K]::Foreground($h) } 10 'app foreground'
            "  $arm block: window at probe $([K]::At($pt))"
            $r = [K]::Trials($h, @($pt), $Trials, $polls)
            $res[$arm] += $r[0]
        }
    } finally { Remove-Item $ct -EA 0 }
    Stats 'lifted' $res.lifted | Format-Table | Out-String | Write-Output
    Stats 'lifted + click-through' $res.ct | Format-Table -HideTableHeaders | Out-String | Write-Output
    'per-trial lifted: ' + (($res.lifted | ForEach-Object { '{0:N1}' -f $_ }) -join ' ')
    'per-trial ct: ' + (($res.ct | ForEach-Object { '{0:N1}' -f $_ }) -join ' ')
}
# f2: after a click on the page, which window holds the foreground, and when (on press or release)? For each host state
# (lifted, lifted + click-through, not lifted), three real clicks and three clicks posted to the app's queue (no real
# input, so the input system grants no foreground right), each from the app in the foreground. Then, from a host in the
# foreground, a real click on the app's tab strip.
function Check-focus {
    $hw = [K]::AtHwnd($pt)
    if ([K]::Title($hw) -ne 'manifold-webview2-host') { throw "focus: the probe shows $([K]::At($pt)), not a lifted host" }
    $ct = Join-Path $env:TEMP 'manifold-lift.ct'; $off = Join-Path $env:TEMP 'manifold-lift.off'
    $nm = { param($w) if ($w -eq $h) { 'app' } elseif ($w -eq $hw) { 'host' } else { "other($w '$([K]::Title($w))')" } }
    $fmt = { param($s) (($s -split ' ') | ForEach-Object { if ($_ -match '^(.*ms->)?(\d+)$') { $Matches[1] + (& $nm ([IntPtr][long]$Matches[2])) } else { $_ } }) -join ' ' }
    $strip = New-Object K+POINT; $r = [K]::Bounds($h); $strip.X = [int](($r.L + $r.R) / 2); $strip.Y = $pt.Y
    "focus: app $h, host $hw"
    try {
        foreach ($state in 'lifted', 'click-through', 'not lifted') {
            if ($state -eq 'click-through') { New-Item -ItemType File -Force $ct | Out-Null } else { Remove-Item $ct -EA 0 }
            if ($state -eq 'not lifted') { New-Item -ItemType File -Force $off | Out-Null }
            $want = if ($state -eq 'click-through' -or $state -eq 'not lifted') { $h } else { $hw }
            Wait-Until { [K]::AtHwnd($pt) -eq $want } 5 "$state state"
            Start-Sleep -Milliseconds 300
            foreach ($k in 1..3) {
                Wait-Until { [K]::Foreground($h) } 10 'app foreground'
                Start-Sleep -Milliseconds 300
                [K]::Down($pt); $a = [K]::Watch(300); [K]::Up(); $b = [K]::Watch(300)
                '  {0,-14} real click {1}: press {2} | release {3}' -f $state, $k, (& $fmt $a), (& $fmt $b)
            }
            foreach ($k in 1..3) {
                Wait-Until { [K]::Foreground($h) } 10 'app foreground'
                Start-Sleep -Milliseconds 300
                [K]::PostClick($h, $pt); $a = [K]::Watch(600)
                '  {0,-14} posted click {1}: {2}' -f $state, $k, (& $fmt $a)
            }
        }
    } finally { Remove-Item $ct, $off -EA 0 }
    Wait-Until { [K]::AtHwnd($pt) -eq $hw } 5 'lifted again'
    foreach ($k in 1..3) {
        Wait-Until { [K]::Foreground($h) } 10 'app foreground'
        Start-Sleep -Milliseconds 300
        [K]::Click($pt); $a = [K]::Watch(300)
        $s2 = New-Object K+POINT; $s2.X = $strip.X; $s2.Y = $r.T + 12
        [K]::Click($s2); $b = [K]::Watch(300)
        '  host then tab strip {0}: page click {1} | strip click at {2},{3} {4}' -f $k, (& $fmt $a), $s2.X, $s2.Y, (& $fmt $b)
    }
}
. (Join-Path $PSScriptRoot g2checks.ps1)
function Check-framect { Check-frame; Check-ct }
function Median($v) { $s = @($v | Sort-Object); if ($s.Count) { $s[[int](($s.Count - 1) / 2)] } }
# Waits until $read returns the same value for $hold seconds in a row; returns that value. (Not $sec: the condition
# runs inside Wait-Until, whose own $sec would shadow it.)
function Wait-Still([scriptblock]$read, [double]$hold, [int]$timeout, [string]$what) {
    $st = @{ prev = $null; since = $null }
    Wait-Until {
        $v = & $read
        if ($null -ne $st.since -and $v -eq $st.prev) { ((Get-Date) - $st.since).TotalSeconds -ge $hold }
        else { $st.since = Get-Date; $st.prev = $v; $false }
    } $timeout $what
    $st.prev
}
function Stats([string]$label, $all) {
    $v = @($all | Where-Object { -not [double]::IsNaN($_) } | Sort-Object)
    [pscustomobject]@{
        build = $label; n = $v.Count; timeouts = @($all).Count - $v.Count
        median = [math]::Round((Median $v), 1); mean = [math]::Round(($v | Measure-Object -Average).Average, 1)
        p90 = [math]::Round($v[[int](($v.Count - 1) * 0.9)], 1)
    }
}

New-Item -ItemType File -Force "$work\empty.txt" | Out-Null
$srv = Start-Process -FilePath python -ArgumentList "-P -m http.server 8123 --bind 127.0.0.1 -d `"$work`"" -WindowStyle Hidden -PassThru `
    -RedirectStandardInput "$work\empty.txt" -RedirectStandardOutput "$work\srv.out" -RedirectStandardError "$work\srv.err"
$results = @{}; $hostResults = @{}; $pollMs = @()
$pmExe = "$env:USERPROFILE\scoop\apps\presentmon\current\PresentMon.exe"; $pm = $null
try {
    if ($PresentMon) {
        $out = if ($env:RUN_DIR) { $env:RUN_DIR } else { $work }
        $pmArgs = @($exes.Values | ForEach-Object { Split-Path -Leaf $_ } | Sort-Object -Unique | ForEach-Object { '--process_name', $_ }) + @('--process_name', 'msedgewebview2.exe', '--process_name', 'manifold-view-webview2.exe')
        # A relative output file and a working directory: no path with a space goes through -ArgumentList.
        $pm = Start-Process -FilePath $pmExe -WorkingDirectory $out -WindowStyle Hidden -PassThru -ArgumentList ($pmArgs + @(
                '--output_file', 'presentmon.csv', '--no_console_stats', '--qpc_time_ms', '--stop_existing_session'))
        Wait-Until { if ($pm.HasExited) { throw "PresentMon exited early with $($pm.ExitCode)" }; logman query PresentMon -ets *> $null; $LASTEXITCODE -eq 0 } 15 'PresentMon session'
        "presentmon: recording to $out\presentmon.csv"
    }
    $cpu = [int](Get-Counter '\Processor(_Total)\% Processor Time' -SampleInterval 2 -MaxSamples 2).CounterSamples[-1].CookedValue
    "machine cpu before: $cpu%"
    foreach ($name in $Order) {
        $prof = Join-Path $work "prof-$name-$([guid]::NewGuid().ToString('N').Substring(0, 6))"
        # A Chromium browser (Edge: `EdgeCore\<version>\msedge.exe`) is the native baseline: it opens the page itself as
        # an app window on a fresh profile; InPrivate with sync off, or Edge signs the profile in to the Windows account,
        # syncs its extensions and opens a dialog that takes the foreground.
        $launchArgs = '--debug-commands', '--profile-dir', "`"$prof`"", '--script', "`"$work\keylat.script`""
        if ((Split-Path -Leaf $exes[$name]) -in 'msedge.exe', 'chrome.exe') {
            $launchArgs = "--user-data-dir=`"$prof`"", '--no-first-run', '--no-default-browser-check', '--inprivate', '--disable-sync', '--disable-extensions', "--app=$page"
        }
        $env:MANIFOLD_LIFT = if ($name -like 'lift*') { '1' } else { '' }
        $env:MANIFOLD_LIFT_ASYNC = if ($name -like 'lifta*') { '1' } else { '' }
        $env:MANIFOLD_LIFT_FOCUS = if ($name -like 'liftf*') { '1' } else { '' }
        $env:MANIFOLD_LIFT_TRANS = if ($name -like 'liftt*') { '1' } else { '' } # the transitions-ON control arm (same exe)
        $p = Start-Process -FilePath $exes[$name] -PassThru -ArgumentList $launchArgs
        try {
            Wait-Until { [K]::FindMain($p.Id) -ne [IntPtr]::Zero } 40 'main window'
            # The scripted ENTER only reaches egui when the window has the OS focus: take it before the script gets there.
            # A hashtable carries state out of the scriptblock, whose plain-variable assignments are local to each call.
            $st = @{ h = [IntPtr]::Zero; prev = -1; since = $null; title = '' }
            Wait-Until {
                $hh = [K]::FindMain($p.Id) # the biggest window, not the throwaway the process makes first
                $st.title = if ($hh -eq [IntPtr]::Zero) { '' } else { [K]::Title($hh) }
                if ($st.title -eq '') { return $false }
                $st.h = $hh
                if (-not [K]::IsForeground($hh)) { [void][K]::Foreground($hh); [K]::Topmost($hh) }
                if ($st.title -like '*welcome*') { return $false } # not navigated yet ('Welcome to Manifold', 'manifold://welcome')
                $px = [K]::Pixel([K]::Probe($hh))
                if ($px -eq $st.prev) { if (-not $st.since) { $st.since = Get-Date }; ((Get-Date) - $st.since).TotalSeconds -ge 1.5 }
                else { $st.since = $null; $st.prev = $px; $false }
            } 90 "page load (window title '$($st.title)')"
            $h = $st.h
            if ($ClientSize) {
                if (-not [K]::Resize($h, $cw, $ch)) { throw "-ClientSize: the window is $([K]::Where($h)), not ${cw}x$ch" }
                # the page re-laid out: the probe pixel holds still for 1 s
                [void](Wait-Still { [K]::Pixel([K]::Probe($h)) } 1 20 'page after resize')
            }
            $pt = [K]::Probe($h)
            $pts = @($pt)
            Start-Sleep -Milliseconds 500
            "at probe: $([K]::At($pt)); app $h" 
            if ($HostPixel -and (Split-Path -Leaf $exes[$name]) -notin 'msedge.exe', 'chrome.exe') {
                $kids = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($p.Id)" | ForEach-Object { [int]$_.ProcessId })
                $ar = [K]::Bounds($h); $hw = [IntPtr]::Zero
                foreach ($w in [K]::WindowsOf($kids, 'manifold-webview2-host')) {
                    $was = [K]::Bounds($w)
                    [K]::Move($w, ($ar.R + 50), $ar.T, $true) # on screen it rescales to the monitor's DPI before it settles
                    $seen = Wait-Still { $q = [K]::Probe($w); "$($q.X),$($q.Y),$([K]::Pixel($q))" } 0.5 10 'host window on screen'
                    if ($hw -eq [IntPtr]::Zero -and $seen.EndsWith(',0')) { $hw = $w } else { [K]::Move($w, $was.L, $was.T, $false) }
                }
                if ($hw -eq [IntPtr]::Zero) { throw '-HostPixel: no host window shows the page (none is black at its probe)' }
                $hb = [K]::Bounds($hw); $hp = [K]::Probe($hw)
                [K]::Move($hw, $hb.L, ($hb.T + $pt.Y - $hp.Y), $true) # the host probe on the app probe's row
                [void](Wait-Still { $q = [K]::Probe($hw); "$($q.X),$($q.Y),$([K]::Pixel($q))" } 0.5 10 'host window aligned')
                $hp = [K]::Probe($hw)
                if ($hp.Y -ne $pt.Y -or -not [K]::OnScreen($hp)) { throw "-HostPixel: the host probe is at $($hp.X),$($hp.Y), not on screen beside the app's at $($pt.X),$($pt.Y) (use -ClientSize)" }
                $pts += $hp
                "host window: probe $($hp.X),$($hp.Y); $([K]::Where($hw))"
            }
            Wait-Until { [K]::Foreground($h) } 10 'foreground'
            [K]::Click($pt) # focuses the page's full-size input
            Start-Sleep -Milliseconds 300; "foreground after click: $([K]::Fg())"
            if ($Check -ne 'trials') {
                if (-not $Verdict) { & "Check-$Check"; continue }
                $vRun++; $vBools = @()
                try { & "Check-$Check" | ForEach-Object { if ($_ -is [bool]) { $vBools += $_ } else { $_ } } }
                catch { "trial $vRun threw: $($_.Exception.Message)"; $vBools = @($false) }
                $vLast = ($vBools.Count -gt 0 -and $vBools -notcontains $false)
                if ($vLast -eq $true) { $vOk++ }
                "trial ${vRun}: $(if ($vLast -eq $true) { 'pass' } else { 'FAIL' })"
                continue
            }
            Wait-Until { [K]::Foreground($h) } 10 'foreground again'
            $polls = New-Object double[] 1
            $warm = [K]::Trials($h, $pts, 3, $polls)
            foreach ($k in 0..($pts.Count - 1)) {
                if (@($warm[$k] | Where-Object { -not [double]::IsNaN($_) }).Count -eq 0) { throw "warm-up keys changed nothing at the $(@('app', 'host')[$k]) probe" }
            }
            $r = [K]::Trials($h, $pts, $Trials, $polls)
            if (-not $results.ContainsKey($name)) { $results[$name] = @() }
            $results[$name] += $r[0]
            if ($pts.Count -gt 1) {
                if (-not $hostResults.ContainsKey($name)) { $hostResults[$name] = @() }
                $hostResults[$name] += $r[1]
            }
            $pollMs += $polls[0]
            $ok = @($r[0] | Where-Object { -not [double]::IsNaN($_) })
            '{0} launch: n={1} ok={2} median {3:N1} ms, mean poll {4:N2} ms; {5}' -f $name, $r[0].Count, $ok.Count, (Median $ok), $polls[0], [K]::Where($h)
        } finally {
            & taskkill /PID $p.Id /T /F | Out-Null
        }
    }
    $cpu2 = [int](Get-Counter '\Processor(_Total)\% Processor Time' -SampleInterval 1 -MaxSamples 2).CounterSamples[-1].CookedValue
    $summary = @(foreach ($name in $names) { if ($results.ContainsKey($name)) { Stats $name $results[$name] } })
    $hostRows = @(foreach ($name in $names) {
            if (-not $hostResults.ContainsKey($name)) { continue }
            Stats "$name host" $hostResults[$name]
            $a = $results[$name]; $b = $hostResults[$name]
            Stats "$name minus host" @(foreach ($i in 0..($a.Count - 1)) { $a[$i] - $b[$i] }) # NaN where either timed out
        })
    $summary + $hostRows | Format-Table | Out-String | Write-Output
    'mean poll interval {0:N2} ms; machine cpu before/after {1}%/{2}%' -f (($pollMs | Measure-Object -Average).Average), $cpu, $cpu2
    if ($summary.Count -ge 2) {
        '{0} minus {1}: median {2:N1} ms, mean {3:N1} ms' -f $summary[1].build, $summary[0].build, ($summary[1].median - $summary[0].median), ($summary[1].mean - $summary[0].mean)
    }
    foreach ($name in @($hostResults.Keys)) { $results["$name host"] = $hostResults[$name] }
    if ($env:RUN_DIR) { $results | ConvertTo-Json | Set-Content -Encoding utf8 "$env:RUN_DIR\samples.json" }
    if ($Verdict) {
        "VERDICT pass $vOk/$vRun"
        if ($vOk -lt $vPasses -or $vRun -lt $vWant) { $vFail = $true }
    }
} finally {
    if ($srv -and -not $srv.HasExited) { Stop-Process -Id $srv.Id -Force }
    if ($pm) {
        # Through Start-Process: PresentMon warns on stderr as it stops, which `&` turns into an error under 'Stop'.
        Start-Process -FilePath $pmExe -ArgumentList '--terminate_existing_session' -WindowStyle Hidden -Wait
        if (-not $pm.WaitForExit(30000)) { Stop-Process -Id $pm.Id -Force }
    }
}
if ($vFail) { exit 1 }
