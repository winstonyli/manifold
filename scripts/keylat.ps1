# Key-to-screen latency, A/B between builds of the host (Windows only; real window, takes the foreground).
#
#   keylat.ps1 -Build a=<exe>,b=<exe> [-Order a,b,b,a] [-Trials 25] [-PresentMon] [-ClientSize WxH] [-HostPixel|-Split]
#
# -Split opens a second WebView2 pane beside the page and clicks back into the first, so the timing is a lifted page's
# with another live pane on screen (only the focused pane's page is lifted); the probe moves to the left pane's centre.
# It fails if no visible host window covers the probe after that click. A build before v0.16 has another `SPLIT` and
# never opens the pane. A browser build gets no split; its probe moves too (its page is full-size).
#
# -HostPixel is for a lifted page (native hosting): the WebView2 host's window is shown over the app's pane, so the one
# probe pixel at the pane reads the host's page and the timing is the lifted path's. It moves nothing; it fails if no
# visible `manifold-webview2-host` window covers the probe (the page is not lifted: a tab not focused, or a build
# without native hosting). One -Build is enough with it; browser builds have no host window.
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
    [switch]$Split
)
$ErrorActionPreference = 'Stop'
if ($HostPixel -and $Split) { throw '-HostPixel reads one lifted page, -Split a lifted one beside a second pane: pass one' }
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
if ($names.Count -lt 2 -and -not $HostPixel) { throw 'need two builds to compare (or -HostPixel)' }
$Order = if ($Order) { @($Order -split ',') } else { @($names[0], $names[-1], $names[-1], $names[0]) }
foreach ($o in $Order) { if (-not $exes.Contains($o)) { throw "-Order names '$o', which is not a -Build" } }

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
  public static bool IsVisible(IntPtr h) { return IsWindowVisible(h); }
  [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h, uint f);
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
  // The top-level windows titled `title` that belong to one of `pids`.
  public static IntPtr[] WindowsOf(int[] pids, string title) {
    var l = new System.Collections.Generic.List<IntPtr>();
    EnumWindows((h, x) => { uint wp; GetWindowThreadProcessId(h, out wp); if (Array.IndexOf(pids, (int)wp) >= 0 && Title(h) == title) l.Add(h); return true; }, IntPtr.Zero);
    return l.ToArray();
  }
  public static RECT Bounds(IntPtr h) { RECT r; GetWindowRect(h, out r); return r; }
  public static double ProbeX = 0.5; // across the client area: 0.25 is the left pane's centre with a split open
  public static POINT Probe(IntPtr h) { RECT r; GetClientRect(h, out r); POINT p = new POINT { X = (int)(r.R * ProbeX), Y = r.B * 3 / 4 }; ClientToScreen(h, ref p); return p; }
  public static uint Pixel(POINT p) { IntPtr dc = GetDC(IntPtr.Zero); uint c = GetPixel(dc, p.X, p.Y); ReleaseDC(IntPtr.Zero, dc); return c; }
  public static void Click(POINT p) { SetCursorPos(p.X, p.Y); mouse_event(2, 0, 0, 0, UIntPtr.Zero); mouse_event(4, 0, 0, 0, UIntPtr.Zero); }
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
$page = 'http://127.0.0.1:8123/lat2.html'
# ADDRESSBAR then a pause then ENTER: the typed text must land before the key does.
$splitSteps = if ($Split) { [K]::ProbeX = 0.25; @('SLEEP 2', 'SPLIT right webview2') } else { @() }
@(@('NEWTAB', 'WAITTABS', 'GRAPHOPEN', 'SLEEP 1', 'FOCUSADDRESS', "ADDRESSBAR $page", 'SLEEP 2', 'ENTER') + $splitSteps + 'SLEEP 600') |
    Set-Content -Encoding ascii "$work\keylat.script"

function Wait-Until([scriptblock]$cond, [int]$sec, [string]$what) {
    $end = (Get-Date).AddSeconds($sec)
    while (-not (& $cond)) { if ((Get-Date) -gt $end) { throw "timed out: $what" }; Start-Sleep -Milliseconds 100 }
}
# A visible WebView2 host window of process $p's children covering screen point $pt, else zero.
function Get-HostOver($p, $pt) {
    $kids = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($p.Id)" | ForEach-Object { [int]$_.ProcessId })
    foreach ($w in [K]::WindowsOf($kids, 'manifold-webview2-host')) {
        $wb = [K]::Bounds($w)
        if ([K]::IsVisible($w) -and $pt.X -ge $wb.L -and $pt.X -lt $wb.R -and $pt.Y -ge $wb.T -and $pt.Y -lt $wb.B) { return $w }
    }
    [IntPtr]::Zero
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
        p90 = [math]::Round($v[[int](($v.Count - 1) * 0.9)], 1)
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
        $pmArgs = @($exes.Values | ForEach-Object { Split-Path -Leaf $_ } | Sort-Object -Unique | ForEach-Object { '--process_name', $_ })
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
                if (-not [K]::Ours($hh)) { [void][K]::Foreground($hh); [K]::Topmost($hh) } # not once lifted: the host holds the foreground
                if ($st.title -like 'Welcome*') { return $false } # not navigated yet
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
            if ($HostPixel -and (Split-Path -Leaf $exes[$name]) -notin 'msedge.exe', 'chrome.exe') {
                # Native hosting: the host window is lifted over the app's pane (its owned window, shown in place), so the
                # app's probe at the pane reads the host's page; nothing moves. Check that a host window covers the probe.
                # The page lifts a moment after it loads: wait for a visible host window over the probe, with a deadline.
                $st = @{ hw = [IntPtr]::Zero }
                Wait-Until { $st.hw = Get-HostOver $p $pt; $st.hw -ne [IntPtr]::Zero } 20 `
                    '-HostPixel: a visible host window over the app probe (the page is not lifted over the pane)'
                "host window lifted over the pane: probe $($pt.X),$($pt.Y); $([K]::Where($st.hw))"
            }
            if ($Split -and (Split-Path -Leaf $exes[$name]) -notin 'msedge.exe', 'chrome.exe') {
                # The split focuses the new right pane, whose page is then the lifted one: wait for its host (a second
                # host window) and for none over the probe, then for the left pane to hold still. The click below
                # focuses the left pane and lifts its page.
                Wait-Until {
                    $kids = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($p.Id)" | ForEach-Object { [int]$_.ProcessId })
                    @([K]::WindowsOf($kids, 'manifold-webview2-host')).Count -ge 2 -and (Get-HostOver $p $pt) -eq [IntPtr]::Zero
                } 30 '-Split: a second host window and none over the probe (the split never opened)'
                [void](Wait-Still { [K]::Pixel([K]::Probe($h)) } 1 20 'page after the split opened')
            }
            Wait-Until { [K]::Foreground($h) } 10 'foreground'
            [K]::Click($pt) # focuses the page's full-size input
            if ($Split -and (Split-Path -Leaf $exes[$name]) -notin 'msedge.exe', 'chrome.exe') {
                Wait-Until { (Get-HostOver $p $pt) -ne [IntPtr]::Zero } 20 '-Split: the clicked pane''s page lifted over the probe'
                "page lifted beside a second pane: probe $($pt.X),$($pt.Y)"
            }
            $polls = New-Object double[] 1
            $warm = [K]::Trials($h, $pts, 3, $polls)
            foreach ($k in 0..($pts.Count - 1)) {
                if (@($warm[$k] | Where-Object { -not [double]::IsNaN($_) }).Count -eq 0) { throw 'warm-up keys changed nothing at the probe' }
            }
            $r = [K]::Trials($h, $pts, $Trials, $polls)
            if (-not $results.ContainsKey($name)) { $results[$name] = @() }
            $results[$name] += $r[0]
            $pollMs += $polls[0]
            $ok = @($r[0] | Where-Object { -not [double]::IsNaN($_) })
            '{0} launch: n={1} ok={2} median {3:N1} ms, mean poll {4:N2} ms; {5}' -f $name, $r[0].Count, $ok.Count, (Median $ok), $polls[0], [K]::Where($h)
        } finally {
            & taskkill /PID $p.Id /T /F | Out-Null
        }
    }
    $cpu2 = [int](Get-Counter '\Processor(_Total)\% Processor Time' -SampleInterval 1 -MaxSamples 2).CounterSamples[-1].CookedValue
    $summary = @(foreach ($name in $names) { if ($results.ContainsKey($name)) { Stats $name $results[$name] } })
    $summary | Format-Table | Out-String | Write-Output
    'mean poll interval {0:N2} ms; machine cpu before/after {1}%/{2}%' -f (($pollMs | Measure-Object -Average).Average), $cpu, $cpu2
    if ($summary.Count -ge 2) {
        '{0} minus {1}: median {2:N1} ms, mean {3:N1} ms' -f $summary[1].build, $summary[0].build, ($summary[1].median - $summary[0].median), ($summary[1].mean - $summary[0].mean)
    }
    if ($env:RUN_DIR) { $results | ConvertTo-Json | Set-Content -Encoding utf8 "$env:RUN_DIR\samples.json" }
} finally {
    if ($srv -and -not $srv.HasExited) { Stop-Process -Id $srv.Id -Force }
    if ($pm) {
        # Through Start-Process: PresentMon warns on stderr as it stops, which `&` turns into an error under 'Stop'.
        Start-Process -FilePath $pmExe -ArgumentList '--terminate_existing_session' -WindowStyle Hidden -Wait
        if (-not $pm.WaitForExit(30000)) { Stop-Process -Id $pm.Id -Force }
    }
}
