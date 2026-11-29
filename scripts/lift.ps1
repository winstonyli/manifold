<#
.PARAMETER Verdict
<passes>/<trials>, for example 20/20. With -Check, sets the launch count (-Order cycles) and counts a launch as passing when its check emits a $true and no $false,
then prints `VERDICT pass k/n` and exits 1 when k is below <passes> (or fewer than <trials> trials ran).
#>

# Probe harness for native hosting (docs/superpowers native hosting plan): a fork of keylat.ps1.
# Every mode launches a real manifold window and takes the foreground, so ask before each run and launch it
# through ~/.claude/runs/run.ps1 (-Kind probe -Priority Normal). Always needs -Build name=exe.
#
# The acceptance checks `placesteal`, `framect` (and their parts `place`, `steal`, `frame`, `ct`) read the production
# build: arms are -Build pairs (`main=<exe>,branch=<exe>`, `main` before and the branch after, run A B B A by -Order),
# one launch per arm, never a toggle file. The app is launched with its stdin held open, and a check reads the app's
# side with `EXPORTSTATE` (Get-State: `native.hwnd`, `native.ppp`, `popups`); the host's place is `GetWindowRect` of
# `native.hwnd`; steals are the script's own foreground poll (K.Watch).
#
# Key-to-screen latency, A/B between builds of the host (Windows only; real window, takes the foreground).
#
#   lift.ps1 -Build a=<exe>,b=<exe> [-Order a,b,b,a] [-Trials 25] [-PresentMon] [-ClientSize WxH]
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
    [ValidateSet('trials', 'frame', 'ct', 'framect', 'place', 'steal', 'placesteal', 'ctrlclick')][string]$Check = 'trials',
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
$Order = if ($Order) { @($Order -split ',') } else { @($names[0], $names[-1], $names[-1], $names[0]) }
foreach ($o in $Order) { if (-not $exes.Contains($o)) { throw "-Order names '$o', which is not a -Build" } }
if ($Verdict -and $Order.Count -lt $vWant) { $Order = @(1..$vWant | ForEach-Object { $Order[($_ - 1) % $Order.Count] }) } # -Verdict n sets the launch count

Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Text; using System.Threading;
public static class K {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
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
  // The app window `h` or a window it owns (GA_ROOTOWNER): the app's own host holds the foreground after a hand-over.
  public static bool Ours(IntPtr h) { IntPtr f = GetForegroundWindow(); return f == h || (f != IntPtr.Zero && GetAncestor(f, 3) == h); }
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
  [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleDC(IntPtr dc);
  [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleBitmap(IntPtr dc, int w, int h);
  [DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr dc, IntPtr o);
  [DllImport("gdi32.dll")] static extern bool DeleteDC(IntPtr dc);
  [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr o);
  [DllImport("gdi32.dll")] static extern bool BitBlt(IntPtr d, int x, int y, int w, int h, IntPtr s, int sx, int sy, uint op);
  public static RECT Bounds(IntPtr h) { RECT r; GetWindowRect(h, out r); return r; }
  [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h, uint f);
  [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint c);
  public static string At(POINT p) { IntPtr w = GetAncestor(WindowFromPoint(p), 2); return string.Format("{0} '{1}' owner {2}", w, Title(w), GetWindow(w, 4)); }
  [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr h);
  // The window's pixels per point at its DPI (the app's own `ppp` is EXPORTSTATE's native.ppp on a build that has it).
  public static double Ppp(IntPtr h) { return GetDpiForWindow(h) / 96.0; }
  public static POINT ClientOrigin(IntPtr h) { POINT p = new POINT(); ClientToScreen(h, ref p); return p; }
  public static POINT Probe(IntPtr h) { RECT r; GetClientRect(h, out r); POINT p = new POINT { X = r.R / 2, Y = r.B * 3 / 4 }; ClientToScreen(h, ref p); return p; }
  public static uint Pixel(POINT p) { IntPtr dc = GetDC(IntPtr.Zero); uint c = GetPixel(dc, p.X, p.Y); ReleaseDC(IntPtr.Zero, dc); return c; }
  public static void Click(POINT p) { SetCursorPos(p.X, p.Y); mouse_event(2, 0, 0, 0, UIntPtr.Zero); mouse_event(4, 0, 0, 0, UIntPtr.Zero); }
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern bool ScreenToClient(IntPtr h, ref POINT p);
  // The foreground window now, then each change over the next ms milliseconds as "<t>ms-><hwnd>".
  public static string Watch(int ms) {
    long f; QueryPerformanceFrequency(out f); long t0 = Q(); IntPtr last = GetForegroundWindow();
    var sb = new StringBuilder(last.ToString());
    while ((Q() - t0) * 1000 / f < ms) { IntPtr g = GetForegroundWindow(); if (g != last) { sb.AppendFormat(" {0:F1}ms->{1}", (Q() - t0) * 1000.0 / f, g); last = g; } }
    return sb.ToString();
  }
  // A real click held for holdMs, watched as Watch does but from the press: the foreground then, each change over
  // the next ms milliseconds, and "up@<t>ms" where the button is released.
  public static string ClickWatch(POINT p, int holdMs, int ms) {
    SetCursorPos(p.X, p.Y);
    long f; QueryPerformanceFrequency(out f); IntPtr last = GetForegroundWindow();
    var sb = new StringBuilder(last.ToString());
    long t0 = Q(); mouse_event(2, 0, 0, 0, UIntPtr.Zero); bool up = false;
    while ((Q() - t0) * 1000 / f < ms) {
      double t = (Q() - t0) * 1000.0 / f;
      if (!up && t >= holdMs) { mouse_event(4, 0, 0, 0, UIntPtr.Zero); up = true; sb.AppendFormat(" up@{0:F1}ms", t); }
      IntPtr g = GetForegroundWindow(); if (g != last) { sb.AppendFormat(" {0:F1}ms->{1}", (Q() - t0) * 1000.0 / f, g); last = g; }
    }
    if (!up) mouse_event(4, 0, 0, 0, UIntPtr.Zero);
    return sb.ToString();
  }
  // A click posted to the window's queue: no real input, so no foreground right from the input system.
  public static void PostClick(IntPtr h, POINT screen) {
    POINT c = screen; ScreenToClient(h, ref c); IntPtr l = (IntPtr)((c.Y << 16) | (c.X & 0xffff));
    PostMessage(h, 0x200, IntPtr.Zero, l); PostMessage(h, 0x201, (IntPtr)1, l); PostMessage(h, 0x202, IntPtr.Zero, l);
  }
  // --- key chords and hit tests ---
  [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint type);
  public static IntPtr AtHwnd(POINT p) { return GetAncestor(WindowFromPoint(p), 2); }
  // Visible and its window rect holds p: WindowFromPoint skips a click-through (layered, transparent) window.
  public static bool Holds(IntPtr h, POINT p) { RECT r; GetWindowRect(h, out r); return IsWindowVisible(h) && p.X >= r.L && p.X < r.R && p.Y >= r.T && p.Y < r.B; }
  public static void NoTopmost(IntPtr h) { SetWindowPos(h, new IntPtr(-2), 0, 0, 0, 0, 0x13); }
  static void Key(byte vk, bool up) {
    uint fl = (vk >= 0x21 && vk <= 0x28 || vk == 0x5B ? 1u : 0u) | (up ? 2u : 0u); // arrows, paging keys and the Windows key are extended
    keybd_event(vk, (byte)MapVirtualKey(vk, 0), fl, UIntPtr.Zero);
  }
  public static void KeyDown(byte vk) { Key(vk, false); }
  public static void KeyUp(byte vk) { Key(vk, true); }
  public static void Chord(byte[] mods, byte vk) {
    foreach (var m in mods) Key(m, false);
    Key(vk, false); Key(vk, true);
    for (int i = mods.Length - 1; i >= 0; i--) Key(mods[i], true);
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
        if (!Ours(h)) throw new Exception("lost the foreground");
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
        if (!Ours(h)) throw new Exception("lost the foreground");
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
# place, steal: lat2 plus a red-blue-red marker down the page's left edge, so a move shows where the page is.
Set-Content -Encoding ascii "$work\latm.html" @'
<!doctype html><meta charset=utf-8><body style="margin:0;background:#000;overflow:hidden">
<div style="position:fixed;left:0;top:0;bottom:0;width:4px;background:#f00"></div>
<div style="position:fixed;left:4px;top:0;bottom:0;width:4px;background:#00f"></div>
<div style="position:fixed;left:8px;top:0;bottom:0;width:4px;background:#f00"></div>
<input id=i style="position:fixed;inset:0;width:100%;height:100%;opacity:0;border:0" autofocus>
<script>let n=0;i.oninput=()=>{i.value='';document.body.style.background=(++n%2)?'#fff':'#000'};i.focus()</script>
'@
# ct: lat2 plus the count of mouse presses the page saw, as its title.
Set-Content -Encoding ascii "$work\latc.html" @'
<!doctype html><meta charset=utf-8><title>down 0</title><body style="margin:0;background:#000;overflow:hidden">
<input id=i style="position:fixed;inset:0;width:100%;height:100%;opacity:0;border:0" autofocus>
<script>let n=0;i.oninput=()=>{i.value='';document.body.style.background=(++n%2)?'#fff':'#000'};i.focus()
let d=0;addEventListener('mousedown',()=>{document.title='down '+(++d)},true)</script>
'@
# ctrlclick: lat2 plus a link in the top-left corner, away from the probe (centre-x at 3/4 height).
Set-Content -Encoding ascii "$work\latk.html" @'
<!doctype html><meta charset=utf-8><body style="margin:0;background:#000;overflow:hidden">
<input id=i style="position:fixed;inset:0;width:100%;height:100%;opacity:0;border:0" autofocus>
<a id=k href="lat2.html" style="position:fixed;left:0;top:0;width:200px;height:60px;background:#0f0;z-index:1">link</a>
<script>let n=0;i.oninput=()=>{i.value='';document.body.style.background=(++n%2)?'#fff':'#000'};i.focus()</script>
'@
$page = 'http://127.0.0.1:8123/' + @{ trials = 'lat2'; frame = 'lat2'; ct = 'latc'; framect = 'latc'; place = 'latm'; steal = 'latm'; placesteal = 'latm'; ctrlclick = 'latk' }[$Check] + '.html'
# ADDRESSBAR then a pause then ENTER: the typed text must land before the key does.
$startup = @('NEWTAB', 'WAITTABS', 'GRAPHOPEN', 'SLEEP 1', 'FOCUSADDRESS', "ADDRESSBAR $page", 'SLEEP 2', 'ENTER')

function Wait-Until([scriptblock]$cond, [int]$sec, [string]$what) {
    $end = (Get-Date).AddSeconds($sec)
    while (-not (& $cond)) { if ((Get-Date) -gt $end) { throw "timed out: $what" }; Start-Sleep -Milliseconds 100 }
}
# Like Wait-Until but returns whether $cond held before the deadline instead of throwing.
function Try-Until([scriptblock]$cond, [double]$sec) {
    $end = (Get-Date).AddSeconds($sec)
    while ((Get-Date) -lt $end) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 15 }
    [bool](& $cond)
}
# --- the production-build checks (frame, ct; g2checks.ps1: place, steal) ---
# The app's side of the state, through the held-open stdin ($cmdIn): EXPORTSTATE into the work folder, then the JSON.
function Get-State {
    $f = Join-Path $work 'state.json'; Remove-Item $f -EA 0
    $cmdIn.WriteLine("EXPORTSTATE $f")
    Wait-Until { Test-Path $f } 5 'EXPORTSTATE'
    Get-Content -Raw $f | ConvertFrom-Json
}
# The focused tab's host window from `native.hwnd`; $null for a build with no `native` key (`main`); throws when the key
# is there and the page is not lifted, so an arm that never lifted fails instead of measuring the wrong thing.
function Get-LiftedHost($s) {
    if (-not $s.native) { return }
    if (-not $s.native.lifted) { throw "$name`: native.lifted is false (the page is not lifted)" }
    [IntPtr][long]$s.native.hwnd
}
# Waits (deadline 20 s) until a build that has `native` reports `native.lifted`; a build without it needs no wait.
function Wait-Lifted { Wait-Until { $s = Get-State; -not $s.native -or [bool]$s.native.lifted } 20 'native.lifted (the page lifting over the pane)' }
# Whether the page is what shows at the probe: the lifted host holds the point (it is click-through, so WindowFromPoint
# reads the app under it), else the app is the window there.
function Test-PageWindow($hw) { if ($hw) { [K]::Holds($hw, $pt) } else { [K]::AtHwnd($pt) -eq $h } }
# Pushes a result series of this launch's build (`<build> <what>`) to $results, where the summary prints its stats.
function Add-Result([string]$what, $values) {
    $k = "$name $what"
    if (-not $results.ContainsKey($k)) { $results[$k] = @() }
    $results[$k] += $values
}
# The palette popup's rect in points (EXPORTSTATE `popups`; the key hint beside a focused card is not a popup), or $null.
function Get-PopupRect($s) {
    $r = @($s.popups | Where-Object { $_.id -notlike '*card_key_hint*' -and $_.rect })
    if ($r.Count) { $r[0].rect | ForEach-Object { [double]$_ } }
}
# Ctrl+K, then the popup's centre as a screen point; Esc closes it. Pixels are rect x ppp, placed from the host's
# GetWindowRect minus `native.origin_px` when lifted (a wrong placement shows as a wrong centre), else from the app's
# client origin and the window's DPI.
function Get-PopupCentre {
    [K]::Chord([byte[]]@(0x11), [byte]0x4B)
    Wait-Until { [bool](Get-PopupRect (Get-State)) } 5 'a popup after Ctrl+K'
    [void](Wait-Still { (Get-PopupRect (Get-State)) -join ',' } 0.7 5 'popup settled')
    $s = Get-State; $r = @(Get-PopupRect $s); $hw = Get-LiftedHost $s
    if ($hw) {
        $ppp = [double]$s.native.ppp; $hr = [K]::Bounds($hw)
        $ox = $hr.L - [int]$s.native.origin_px[0]; $oy = $hr.T - [int]$s.native.origin_px[1]
    } else { $ppp = [K]::Ppp($h); $o = [K]::ClientOrigin($h); $ox = $o.X; $oy = $o.Y }
    $c = New-Object K+POINT
    $c.X = [int]($ox + (($r[0] + $r[2]) / 2) * $ppp); $c.Y = [int]($oy + (($r[1] + $r[3]) / 2) * $ppp)
    if ([K]::Pixel($c) -eq 0) { throw "the popup centre $($c.X),$($c.Y) is black while open" }
    [K]::Chord([byte[]]@(), [byte]0x1B)
    Wait-Until { [K]::Pixel($c) -eq 0 } 3 'popup closed'
    $c
}
# a3: Ctrl+K to the first changed pixel at the popup's centre, $Trials times in this launch's build. The A/B is across
# launches (-Build main=...,branch=..., A B B A); `lifted` says which window shows the page at the probe.
function Check-frame {
    $s = Get-State; $hw = Get-LiftedHost $s
    if (-not (Test-PageWindow $hw)) { throw "frame: the probe shows $([K]::At($pt)), not $(if ($hw) { 'the lifted host' } else { 'the app' })" }
    Wait-Until { [K]::Foreground($h) } 10 'app foreground'
    $c = Get-PopupCentre
    "$name popup centre $($c.X),$($c.Y); lifted $([bool]$hw); window at probe $([K]::At($pt))"
    $res = @(); $miss = 0
    $sw = New-Object System.Diagnostics.Stopwatch
    foreach ($k in 1..$Trials) {
        Wait-Until { Test-PageWindow $hw } 5 'page window'
        [void](Wait-Still { [K]::Pixel($c) } 0.2 3 'black before the key')
        $sw.Restart(); [K]::Chord([byte[]]@(0x11), [byte]0x4B)
        while ([K]::Pixel($c) -eq 0 -and $sw.ElapsedMilliseconds -lt 1000) { }
        $ms = $sw.Elapsed.TotalMilliseconds
        if ($ms -ge 1000) { $miss++ } else { $res += $ms }
        [K]::Chord([byte[]]@(), [byte]0x1B)
        Wait-Until { [K]::Pixel($c) -eq 0 } 3 'popup closed'
    }
    "$name misses (no popup in 1 s): $miss"
    Add-Result 'popup' $res
    Stats "$name popup" $res | Format-Table | Out-String | Write-Output
    "per-trial ${name}: " + (($res | ForEach-Object { '{0:N1}' -f $_ }) -join ' ')
}
# Does the page still take a key and a click? (latc counts the page's mouse presses in its title.) Prints; no verdict.
function Check-ct {
    $downs = { if ([K]::Title($h) -match 'down (\d+)') { [int]$Matches[1] } else { -1 } }
    Wait-Until { [K]::Foreground($h) } 10 'app foreground'
    $p0 = [K]::Pixel($pt)
    [K]::Chord([byte[]]@(), [byte]0x41)   # 'a': the page flips black and white
    $flip = Try-Until { [K]::Pixel($pt) -ne $p0 } 1
    $d0 = & $downs; [K]::Click($pt); $got = Try-Until { (& $downs) -gt $d0 } 1.5
    '  {0}: window at probe {1}; key flips pixel {2}; click reached page {3} (downs {4} -> {5}); foreground {6}' -f $name, [K]::At($pt), $flip, $got, $d0, (& $downs), [K]::Fg()
}
. (Join-Path $PSScriptRoot g2checks.ps1)
function Check-framect { Check-frame; Check-ct }
# Ctrl+click on a link in the lifted page (latk's top-left link) opens a new tab: the foreground over the click (K.Watch,
# from the press), the tab count before and after, then a clean exit (stdin EOF) so MANIFOLD_TRACE flushes, and the
# trace's `foreground` and `caption` events from 1 s before the click on. Prints; no verdict.
function Check-ctrlclick {
    $s = Get-State; $hw = Get-LiftedHost $s
    if (-not $hw) { throw 'ctrlclick: needs a lifted page (a build with native hosting)' }
    # Ours, not Foreground: taking the foreground back from the lifted host would add hand-overs to the trace.
    Wait-Until { [K]::Ours($h) } 10 'app or its host foreground'
    $n0 = @($s.cards).Count
    $ppp = [double]$s.native.ppp; $hr = [K]::Bounds($hw)
    $c = New-Object K+POINT; $c.X = [int]($hr.L + 100 * $ppp); $c.Y = [int]($hr.T + 30 * $ppp)
    "$name cards $n0; host $hw at $($hr.L),$($hr.T) ($($hr.R - $hr.L)x$($hr.B - $hr.T)); link at $($c.X),$($c.Y); app $([K]::Where($h))"
    $cmdIn.WriteLine('MARK ctrlclick')
    Start-Sleep -Milliseconds 300
    [K]::KeyDown(0x11)
    $w = [K]::ClickWatch($c, 40, 1500)
    [K]::KeyUp(0x11)
    "foreground over the click: $w"
    $got = Try-Until { @((Get-State).cards).Count -gt $n0 } 5
    $s2 = Get-State
    "cards after $(@($s2.cards).Count) (grew $got); app $([K]::Where($h)); foreground $([K]::Fg())"
    $cmdIn.Close(); $script:cmdIn = $null
    if (-not $p.WaitForExit(20000)) { throw 'ctrlclick: the app did not exit 20 s after stdin closed' }
    $f = Join-Path $work "trace-$name.json"
    $rows = @(Get-Content $f | Where-Object { $_ -match '"cat":"(foreground|caption|mark)"' } | ForEach-Object { $_.TrimEnd(',') | ConvertFrom-Json })
    $m = @($rows | Where-Object { $_.cat -eq 'mark' -and $_.name -eq 'ctrlclick' })
    $t0 = if ($m.Count) { [double]$m[0].ts } else { 0 }
    if ($env:RUN_DIR) { Copy-Item $f (Join-Path $env:RUN_DIR "trace-$name.json") }
    "trace events from 1 s before the click (ms from the MARK):"
    foreach ($r in $rows) { if ([double]$r.ts -ge $t0 - 1e6) { '  {0,8:N1} {1,-10} {2}' -f (([double]$r.ts - $t0) / 1000), $r.cat, $r.name } }
}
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
        p90 = [math]::Round($v[[int](($v.Count - 1) * 0.9)], 1); max = [math]::Round($v[-1], 1)
    }
}

New-Item -ItemType File -Force "$work\empty.txt" | Out-Null
$srv = Start-Process -FilePath python -ArgumentList "-P -m http.server 8123 --bind 127.0.0.1 -d `"$work`"" -WindowStyle Hidden -PassThru `
    -RedirectStandardInput "$work\empty.txt" -RedirectStandardOutput "$work\srv.out" -RedirectStandardError "$work\srv.err"
$results = @{}; $pollMs = @()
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
        $launchArgs = '--debug-commands', '--profile-dir', "`"$prof`""
        if ((Split-Path -Leaf $exes[$name]) -in 'msedge.exe', 'chrome.exe') {
            $launchArgs = "--user-data-dir=`"$prof`"", '--no-first-run', '--no-default-browser-check', '--inprivate', '--disable-sync', '--disable-extensions', "--app=$page"
        }
        if ((Split-Path -Leaf $exes[$name]) -in 'msedge.exe', 'chrome.exe') {
            $p = Start-Process -FilePath $exes[$name] -PassThru -ArgumentList $launchArgs
            $cmdIn = $null
        } else {
            # The commands go in on stdin, which stays open: Get-State sends EXPORTSTATE later (EOF would quit the app).
            $psi = New-Object System.Diagnostics.ProcessStartInfo
            $psi.FileName = $exes[$name]; $psi.Arguments = $launchArgs -join ' '; $psi.UseShellExecute = $false
            $psi.RedirectStandardInput = $true
            # A ctrlclick launch writes a trace (the child inherits the variable); the check closes stdin so it flushes.
            if ($Check -eq 'ctrlclick') { $psi.EnvironmentVariables['MANIFOLD_TRACE'] = Join-Path $work "trace-$name.json" }
            $p = [System.Diagnostics.Process]::Start($psi)
            # Our own writer over the pipe, UTF-8 without a BOM (the default one follows the console code page).
            $cmdIn = New-Object System.IO.StreamWriter($p.StandardInput.BaseStream, (New-Object System.Text.UTF8Encoding $false))
            $cmdIn.AutoFlush = $true
            foreach ($cmd in $startup) { $cmdIn.WriteLine($cmd) }
        }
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
                if (-not [K]::Ours($hh)) { [void][K]::Foreground($hh); [K]::Topmost($hh) } # not once lifted: the host holds the foreground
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
            if ($cmdIn) { Wait-Lifted }
            "at probe: $([K]::At($pt)); app $h" 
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
            $pollMs += $polls[0]
            $ok = @($r[0] | Where-Object { -not [double]::IsNaN($_) })
            '{0} launch: n={1} ok={2} median {3:N1} ms, mean poll {4:N2} ms; {5}' -f $name, $r[0].Count, $ok.Count, (Median $ok), $polls[0], [K]::Where($h)
        } finally {
            if (-not $p.HasExited) { & taskkill /PID $p.Id /T /F | Out-Null }
        }
    }
    $cpu2 = [int](Get-Counter '\Processor(_Total)\% Processor Time' -SampleInterval 1 -MaxSamples 2).CounterSamples[-1].CookedValue
    $summary = @(foreach ($name in $names) { if ($results.ContainsKey($name)) { Stats $name $results[$name] } })
    $summary | Format-Table | Out-String | Write-Output
    'mean poll interval {0:N2} ms; machine cpu before/after {1}%/{2}%' -f (($pollMs | Measure-Object -Average).Average), $cpu, $cpu2
    if ($summary.Count -ge 2) {
        '{0} minus {1}: median {2:N1} ms, mean {3:N1} ms' -f $summary[1].build, $summary[0].build, ($summary[1].median - $summary[0].median), ($summary[1].mean - $summary[0].mean)
    }
    @(foreach ($k in ($results.Keys | Where-Object { $_ -notin $names } | Sort-Object)) { Stats $k $results[$k] }) |
        Format-Table | Out-String | Write-Output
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
