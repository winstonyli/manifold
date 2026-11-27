# Watches the OS foreground across one headless launch (Windows only).
#
#   foreground-watch.ps1 [-Engine webview2|cef] [-Seconds 8] [-Permissive] [-Visible] [-Behind] [-Exe <manifold.exe>]
#
# Whether a background process may take the foreground depends on the moment: refused while
# the user is active in another app, allowed when no window has the foreground or the
# foreground lock has timed out. -Permissive makes it the worst case on purpose: an off-screen
# form takes the foreground first (the same Alt-press fallback as foreground.ps1) and calls
# AllowSetForegroundWindow(ASFW_ANY), so any activation by the instance does take it. It
# steals the foreground for the run (don't type meanwhile) and hands it back at the end.
#
# Starts `manifold.exe --headless` on a throwaway profile (its own APPDATA, one tab on
# -Engine) at BelowNormal, polls every 50 ms for -Seconds, sends QUIT, and keeps polling
# 2 s more while it shuts down. Logs:
#   - every change of GetForegroundWindow (hwnd, class, title, owning process);
#   - each window the instance's processes own (manifold.exe and its engine host) when it
#     first appears, with its styles;
#   - every change of each of those GUI threads' own active/focus window (GetGUIThreadInfo),
#     which shows a window activating inside its thread even when Windows refuses it the
#     foreground.
# -Visible launches a normal on-screen window instead (`--debug-commands`, so QUIT still
# works): it should take the foreground and keep it, its engine host never taking it.
# -Behind (with -Visible; native hosting) waits until the page is lifted (EXPORTSTATE native.lifted), puts a borderless
# fullscreen window over the app and takes the foreground with it, then opens a new tab (NEWTAB, WAITTABS, NEXTTAB: a page
# load, the app focusing it and a hand-over arriving while another application is in front) and waits for the new host window and for the new tab
# to be the focused node, loaded, with the page still not lifted (an inactive app cannot lift: native_host.rs), then
# watches 2 s more (still polling: the app must not lift), when the page's focus request would arrive: nothing the instance owns may take the foreground back. Each foreground change is classified when it happens: ours
# when the window, or its root owner (GA_ROOTOWNER), belongs to the instance's process tree. Add -Permissive for the
# worst case. Ends with "VERDICT behind: foreground held" (only after the first lift, the new host window and the
# new tab loaded behind the cover were all seen), "VERDICT behind: FAIL ..." (exit 1; also when the app lifts while
# the cover holds the foreground, or a wait times out, naming what was missing), or "SKIP ..." when the page never lifted or the cover could not take the foreground.
# Ends with "VERDICT foreground unchanged" or "VERDICT foreground taken by <process>" (only
# changes to one of the instance's windows count; a change to some other app is reported but
# not blamed on it). Kills only the processes it started.
param(
    [ValidateSet('webview2', 'cef')][string]$Engine = 'webview2',
    [double]$Seconds = 8,
    [switch]$Permissive,
    [switch]$Visible,
    [switch]$Behind,
    [string]$Exe = (Join-Path $PSScriptRoot '..\target\debug\manifold.exe')
)
$ErrorActionPreference = 'Stop'
if ($Behind -and -not $Visible) { throw '-Behind needs -Visible (the cover goes over the app window)' }

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class Fw {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int l, t, r, b; }
    [StructLayout(LayoutKind.Sequential)] public struct GUITHREADINFO {
        public int cbSize; public int flags; public IntPtr hwndActive, hwndFocus, hwndCapture, hwndMenuOwner,
        hwndMoveSize, hwndCaret; public RECT rcCaret;
    }
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool AllowSetForegroundWindow(int pid);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint tid, ref GUITHREADINFO info);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h, uint f);
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);

    public static uint Pid(IntPtr h) { uint p; GetWindowThreadProcessId(h, out p); return p; }
    public static uint Tid(IntPtr h) { uint p; return GetWindowThreadProcessId(h, out p); }

    public static string Title(IntPtr h) { var t = new StringBuilder(256); GetWindowText(h, t, 256); return t.ToString(); }
    // Whether `h` belongs to one of `pids` by its own process or its root owner's (GA_ROOTOWNER), read now.
    public static bool Belongs(IntPtr h, HashSet<uint> pids) {
        if (h == IntPtr.Zero) return false;
        if (pids.Contains(Pid(h))) return true;
        IntPtr r = GetAncestor(h, 3);
        return r != IntPtr.Zero && pids.Contains(Pid(r));
    }

    public static string Describe(IntPtr h) {
        if (h == IntPtr.Zero) return "0 (none)";
        var t = new StringBuilder(256); var c = new StringBuilder(256);
        GetWindowText(h, t, 256); GetClassName(h, c, 256);
        return "0x" + h.ToInt64().ToString("x") + " [" + c + "] '" + t + "' pid " + Pid(h);
    }

    public static string Styles(IntPtr h) {
        return "style=0x" + GetWindowLongPtr(h, -16).ToInt64().ToString("x8") +
            " exstyle=0x" + GetWindowLongPtr(h, -20).ToInt64().ToString("x8") +
            " visible=" + IsWindowVisible(h) + " owner=0x" + GetWindow(h, 4).ToInt64().ToString("x");
    }

    // Top-level windows owned by any of `pids`.
    public static List<IntPtr> WindowsOf(HashSet<uint> pids) {
        var found = new List<IntPtr>();
        EnumWindows((h, l) => { if (pids.Contains(Pid(h))) found.Add(h); return true; }, IntPtr.Zero);
        return found;
    }

    // "active=<window> focus=<window>" for one GUI thread.
    public static string ThreadState(uint tid) {
        var g = new GUITHREADINFO(); g.cbSize = Marshal.SizeOf(typeof(GUITHREADINFO));
        if (!GetGUIThreadInfo(tid, ref g)) return "(no info)";
        return "active=" + Describe(g.hwndActive) + " focus=0x" + g.hwndFocus.ToInt64().ToString("x");
    }
}
'@

$Exe = (Resolve-Path $Exe).Path
$root = Join-Path ([IO.Path]::GetTempPath()) ("fgwatch-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Force (Join-Path $root 'manifold') | Out-Null
"{`"has_shown_first_launch_demo`": true, `"default_starting_view_kind`": `"$Engine`"}" |
    Out-File -Encoding ascii (Join-Path $root 'manifold\settings.json')

$p = $null; $form = $null; $cover = $null; $orig = [IntPtr]::Zero
# Closes the cover and the -Permissive form; hands the foreground back only if the form still has it and it was not a
# manifold window.
function Restore-Desktop {
    if ($script:cover) {
        $script:coverHeld = [Fw]::GetForegroundWindow() -eq $script:cover.Handle
        $script:cover.Close(); $script:cover.Dispose(); $script:cover = $null
    }
    if ($script:form) {
        $origName = (Get-Process -Id ([Fw]::Pid($orig)) -EA 0).ProcessName
        if ([Fw]::GetForegroundWindow() -eq $script:form.Handle -and $orig -ne [IntPtr]::Zero -and $origName -notlike 'manifold*') {
            [void][Fw]::SetForegroundWindow($orig)
        }
        $script:form.Close(); $script:form.Dispose(); $script:form = $null
    }
}
# From here a failure of any kind (startup included) ends in the finally block: desktop restored, instance stopped,
# profile removed.
try {

$sw = [Diagnostics.Stopwatch]::StartNew()
function Log([string]$s) { Write-Output ("{0,6} ms  {1}" -f $sw.ElapsedMilliseconds, $s) }

$psi = New-Object Diagnostics.ProcessStartInfo
$psi.FileName = $Exe
$psi.Arguments = $(if ($Visible) { '--debug-commands' } else { '--headless' })
$psi.UseShellExecute = $false
$psi.RedirectStandardInput = $true
$psi.RedirectStandardOutput = $true
$psi.RedirectStandardError = $true
$psi.EnvironmentVariables['APPDATA'] = $root

function Take-Foreground($f) {
    if ([Fw]::SetForegroundWindow($f.Handle) -and [Fw]::GetForegroundWindow() -eq $f.Handle) { return $true }
    # Alt down, set, Alt up: the Alt-up lands on the form, so no menu opens elsewhere.
    [Fw]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero)
    [void][Fw]::SetForegroundWindow($f.Handle)
    [Fw]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 100
    return [Fw]::GetForegroundWindow() -eq $f.Handle
}
$fg0 = [Fw]::GetForegroundWindow()
$orig = $fg0
Log "start foreground: $([Fw]::Describe($fg0)) ($((Get-Process -Id ([Fw]::Pid($fg0)) -EA 0).ProcessName))"
$form = $null
if ($Permissive) {
    # The worst case for a background launch: the foreground lock open to every process.
    Add-Type -AssemblyName System.Windows.Forms
    $form = New-Object System.Windows.Forms.Form
    $form.Text = 'foreground-watch'
    $form.FormBorderStyle = 'None'
    $form.ShowInTaskbar = $false
    $form.StartPosition = 'Manual'
    $form.Location = New-Object System.Drawing.Point(-32000, -32000)
    $form.Size = New-Object System.Drawing.Size(64, 64)
    $form.Show()
    [System.Windows.Forms.Application]::DoEvents()
    if (-not (Take-Foreground $form)) {
        # The finally below closes the form (Restore-Desktop) and removes the root.
        Write-Output 'SKIP could not take the foreground for -Permissive'
        exit 0
    }
    [void][Fw]::AllowSetForegroundWindow(-1) # ASFW_ANY
    $fg0 = $form.Handle
    Log "permissive: foreground taken by an off-screen form, AllowSetForegroundWindow(ASFW_ANY)"
}
# Ends the run without a verdict: kills the instance, restores what -Permissive and -Behind changed, removes the profile.
function Skip-Run([string]$why) {
    & taskkill /F /T /PID $p.Id | Out-Null
    Restore-Desktop
    Remove-Item -Recurse -Force $root -EA 0
    Write-Output "SKIP $why"
    exit 0
}
# Whether a process is in the instance's tree (read now: walks ParentProcessId; the 500 ms scan may not have it yet).
function Test-InTree([uint32]$procId) {
    for ($i = 0; $i -lt 6 -and $procId; $i++) {
        if ($pids.Contains($procId)) { return $true }
        $q = Get-CimInstance Win32_Process -Filter "ProcessId=$procId" -EA 0
        $procId = if ($q) { [uint32]$q.ParentProcessId } else { 0 }
    }
    return $false
}
# One EXPORTSTATE outstanding at a time: returns the parsed state once the reply file is there, else $null. Asks again
# 250 ms after a reply (or 3 s after an unanswered ask).
function Get-AppState {
    $now = $sw.ElapsedMilliseconds
    if (Test-Path $stateFile) {
        try {
            $js = Get-Content -Raw $stateFile | ConvertFrom-Json
            Remove-Item $stateFile -EA 0; $script:stateAskedAt = $null; $script:nextAsk = $now + 250
            return $js
        } catch { return $null } # half-written: read it again next tick
    }
    $due = if ($script:stateAskedAt) { $now -ge $script:stateAskedAt + 3000 } else { $now -ge $script:nextAsk }
    if ($due) {
        $script:stateAskedAt = $now
        try { $cmdIn.WriteLine("EXPORTSTATE $stateFile") } catch {}
    }
    return $null
}
$p = [Diagnostics.Process]::Start($psi)
$outTask = $p.StandardOutput.ReadToEndAsync()
$errTask = $p.StandardError.ReadToEndAsync()
try { $p.PriorityClass = 'BelowNormal' } catch {}
Log "launched manifold pid $($p.Id) (engine $Engine, profile $root)"
# Our own writer over the pipe, UTF-8 without a BOM (the default one follows the console code page).
$cmdIn = New-Object System.IO.StreamWriter($p.StandardInput.BaseStream, (New-Object System.Text.UTF8Encoding $false))
$cmdIn.AutoFlush = $true
$cmdIn.WriteLine('WAITTABS')
# The app starts on the graph, and only a framed tab lifts (native_host.rs `lift`), so -Behind opens the first tab.
if ($Behind) { $cmdIn.WriteLine('GRAPHOPEN') }

$pids = New-Object 'System.Collections.Generic.HashSet[uint32]'
[void]$pids.Add([uint32]$p.Id)
$seen = @{}
$threadState = @{}
$fg = $fg0
$takenBy = $null
$quitAt = $Seconds * 1000
$endAt = $quitAt + 2000
$quitSent = $false
$nextScan = 0
$cover = $null
$coverAt = $null
$liftedHost = $null
$newHost = $null
$missing = $null
$hostsAtCover = @{}
$stateFile = Join-Path $root 'state.json'
$stateAskedAt = $null
$nextAsk = 0
$newHostAt = $null
$newBehind = $null
$focusAtCover = $null
$lastSeen = 'no state'
$isNew = $false
$isLoaded = $false
if ($Behind) { $quitAt = 3600000; $endAt = $quitAt + 2000 } # set when the new host is seen (or the wait runs out)
while ($sw.ElapsedMilliseconds -lt $endAt) {
    $now = $sw.ElapsedMilliseconds
    if (-not $quitSent -and $now -ge $quitAt) {
        $atQuit = [Fw]::GetForegroundWindow()
        $atQuitDesc = [Fw]::Describe($atQuit)
        $atQuitOwn = [Fw]::Pid($atQuit) -eq $p.Id
        Log 'sending QUIT'
        try { $cmdIn.WriteLine('QUIT') } catch {}
        $quitSent = $true
    }
    if ($now -ge $nextScan) {
        # Child processes (the engine host and its own children), every 500 ms: CIM is slow.
        foreach ($c in Get-CimInstance Win32_Process -Filter "ParentProcessId=$($p.Id)" -EA 0) {
            if ($pids.Add([uint32]$c.ProcessId)) { Log "child process $($c.ProcessId) $($c.Name)" }
        }
        $nextScan = $now + 500
    }
    if ($Behind -and -not $liftedHost) {
        $js = Get-AppState
        if ($js -and $js.native -and $js.native.lifted) { $focusAtCover = [string]$js.focused; $liftedHost = [IntPtr][long]$js.native.hwnd; Log "behind: lifted, host 0x$($liftedHost.ToInt64().ToString('x'))" }
        if (-not $liftedHost -and $now -ge 30000) { Skip-Run 'the page never lifted (no native.lifted in EXPORTSTATE within 30 s); -Behind has nothing to check' }
    }
    if ($Behind -and $liftedHost -and -not $cover) {
        # Cover the app with a borderless fullscreen window and keep the foreground; then open the new tab.
        Add-Type -AssemblyName System.Windows.Forms
        $cover = New-Object System.Windows.Forms.Form
        $cover.Text = 'foreground-watch cover'
        $cover.FormBorderStyle = 'None'
        $cover.ShowInTaskbar = $false
        $cover.TopMost = $true
        $cover.StartPosition = 'Manual'
        $cover.Bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        $cover.Show()
        [System.Windows.Forms.Application]::DoEvents()
        if (-not (Take-Foreground $cover)) { Skip-Run 'could not take the foreground for -Behind' }
        $fg = $cover.Handle; $coverAt = $now
        foreach ($h in [Fw]::WindowsOf($pids)) { if ([Fw]::Title($h) -eq 'manifold-webview2-host') { $hostsAtCover[$h.ToInt64()] = $true } }
        Log 'behind: a fullscreen window covers the app and holds the foreground'
        Log 'behind: NEWTAB, WAITTABS, NEXTTAB (a page loads, the app focuses it and a hand-over arrives while another application is in front)'
        # NEWTAB leaves the new tab unfocused, and GRAPHOPEN would reopen the focused (old) tab; with two tabs, NEXTTAB
        # (Ctrl+Tab, `cycle_focused_tab`) focuses the new one.
        try { foreach ($c in 'NEWTAB', 'WAITTABS', 'NEXTTAB') { $cmdIn.WriteLine($c) } } catch {}
    }
    if ($newHost -and -not $newBehind -and -not $missing -and -not $quitSent) {
        # The new tab must load behind the cover: a new focused node that is loaded, with the page still not lifted (an
        # inactive app cannot lift). A lift now would mean the app lifted while inactive.
        $js = Get-AppState
        if ($js) {
            $fid = if ($null -ne $js.focused) { [string]$js.focused } else { $null }
            $card = @($js.cards | Where-Object { [string]$_.id -eq $fid }) | Select-Object -First 1
            $isNew = $fid -and $fid -ne $focusAtCover
            $isLoaded = [bool]($card -and $card.loaded)
            $isLifted = [bool]($js.native -and $js.native.lifted)
            $lastSeen = "focused $fid (at cover: $focusAtCover), loaded $isLoaded, lifted $isLifted"
            if ($isNew -and $isLoaded -and $isLifted) {
                $missing = "the app lifted while the cover held the foreground (native.hwnd 0x$(([long]$js.native.hwnd).ToString('x')))"
                $quitAt = $now; $endAt = $quitAt + 2000
            } elseif ($isNew -and $isLoaded) {
                $newBehind = $fid; $quitAt = $now + 2000; $endAt = $quitAt + 2000
                Log "behind: new tab $fid loaded behind the cover, not lifted; watching 2 s more"
            }
        }
        if (-not $newBehind -and -not $missing -and $now -ge $newHostAt + 30000) {
            $need = @()
            if (-not $isNew) { $need += 'a new focused node' }
            if (-not $isLoaded) { $need += 'the new node loaded' }
            $missing = "within 30 s of the new host window, missing: $($need -join ', ') (last state: $lastSeen)"
            $quitAt = $now; $endAt = $quitAt + 2000
        }
    }
    if ($newBehind -and -not $missing -and -not $quitSent) {
        # Through the watch window too: the page's focus request arrives now, and must not lift an inactive app.
        $js = Get-AppState
        if ($js -and $js.native -and $js.native.lifted -and [string]$js.focused -eq $newBehind) {
            $missing = "the app lifted while the cover held the foreground (native.hwnd 0x$(([long]$js.native.hwnd).ToString('x')))"
            $quitAt = $now; $endAt = $quitAt + 2000
        }
    }
    if ($Behind -and $cover -and -not $newHost -and -not $missing -and -not $quitSent -and $now -ge $coverAt + 30000) {
        $missing = 'no new host window appeared within 30 s of NEWTAB'; $quitAt = $now; $endAt = $quitAt + 2000
    }
    foreach ($h in [Fw]::WindowsOf($pids)) {
        $k = $h.ToInt64()
        if (-not $seen.ContainsKey($k)) {
            $seen[$k] = $true
            Log "window appeared: $([Fw]::Describe($h)) $([Fw]::Styles($h))"
        }
        if ($cover -and -not $newHost -and [Fw]::Title($h) -eq 'manifold-webview2-host' -and -not $hostsAtCover.ContainsKey($k)) {
            $newHost = $h; $newHostAt = $now
            Log "behind: the new tab's host window appeared (0x$($k.ToString('x'))); waiting for it to lift"
        }
        $tid = [Fw]::Tid($h)
        if ($tid -ne 0) {
            $st = [Fw]::ThreadState($tid)
            if ($threadState[$tid] -ne $st) { $threadState[$tid] = $st; Log "thread $tid of pid $([Fw]::Pid($h)): $st" }
        }
    }
    $cur = [Fw]::GetForegroundWindow()
    if ($cur -ne $fg) {
        $owner = [Fw]::Pid($cur)
        $mine = [Fw]::Belongs($cur, $pids) -or ($owner -ne 0 -and (Test-InTree ([uint32]$owner)))
        Log ("foreground -> $([Fw]::Describe($cur)) ($((Get-Process -Id $owner -EA 0).ProcessName))" + $(if ($mine) { '  <== INSTANCE' } else { '' }))
        if ($mine -and -not $takenBy -and (-not $Behind -or $cover) -and $cur -ne $cover.Handle) { $takenBy = "$([Fw]::Describe($cur))" }
        $fg = $cur
    }
    if ($form -or $cover) { [System.Windows.Forms.Application]::DoEvents() }
    Start-Sleep -Milliseconds 50
}
Restore-Desktop

if (-not $p.WaitForExit(10000)) {
    Log 'still running 10 s after QUIT: killing its tree'
    & taskkill /F /T /PID $p.Id | Out-Null
}
$log = $outTask.Result + $errTask.Result
foreach ($line in ($log -split "`r?`n" | Where-Object { $_ } | Select-Object -Last 5)) { Log "app: $line" }
} finally {
    # Whatever ended the run (a throw, exit, Skip-Run): restore the desktop, stop the instance, remove the profile.
    Restore-Desktop
    if ($p -and -not $p.HasExited) { & taskkill /F /T /PID $p.Id | Out-Null }
    Remove-Item -Recurse -Force $root -EA 0
}
if ($Behind) {
    if ($takenBy) { Write-Output "VERDICT behind: FAIL foreground taken by $takenBy"; exit 1 }
    elseif ($missing) { Write-Output "VERDICT behind: FAIL $missing"; exit 1 }
    else { Write-Output ("VERDICT behind: foreground held: the new tab $newBehind loaded behind the cover (host 0x$($newHost.ToInt64().ToString('x'))) and the foreground stayed" + $(if ($coverHeld) { '' } else { ' (the cover had lost the foreground by the end)' })) }
} elseif ($Visible) {
    Write-Output ("VERDICT visible: foreground at QUIT was $atQuitDesc" + $(if ($atQuitOwn) { ' (its own window: OK)' } else { ' (NOT its own window)' }))
} elseif ($takenBy) { Write-Output "VERDICT foreground taken by $takenBy" } else { Write-Output 'VERDICT foreground unchanged' }
