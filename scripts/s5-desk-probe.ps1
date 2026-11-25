# S5 throwaway: does input injection work on a desktop that is not the input desktop?
# Run without -Inner from the user's desktop: it relaunches itself on manifold-gate (CreateDesktop + lpDesktop) and
# prints the inner run's output (written to $env:S5OUT). The inner run makes a form, takes the foreground, and checks
# GetForegroundWindow, WindowFromPoint, SendInput key and click (return values, GetLastError, the form's events) and
# GetAsyncKeyState while Ctrl and the left button are held by injection.
param([switch]$Inner)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class D {
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] public struct SI { public int cb; public string r, desk, title; public int x, y, w, h, xc, yc, fill, flags; public short show, r2; public IntPtr r3, i, o, e; }
  [StructLayout(LayoutKind.Sequential)] public struct PI { public IntPtr hp, ht; public int pid, tid; }
  [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern IntPtr CreateDesktopW(string n, IntPtr a, IntPtr b, int f, uint acc, IntPtr sa);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern bool CreateProcessW(string app, System.Text.StringBuilder cmd, IntPtr pa, IntPtr ta, bool inh, int fl, IntPtr env, string cwd, ref SI si, out PI pi);
  [DllImport("kernel32.dll")] public static extern int WaitForSingleObject(IntPtr h, int ms);
  [DllImport("kernel32.dll")] public static extern bool GetExitCodeProcess(IntPtr h, out int c);
  [DllImport("user32.dll")] public static extern IntPtr GetThreadDesktop(int tid);
  [DllImport("kernel32.dll")] public static extern int GetCurrentThreadId();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool GetUserObjectInformationW(IntPtr h, int i, System.Text.StringBuilder b, int n, out int need);
  [DllImport("user32.dll")] public static extern IntPtr OpenInputDesktop(int f, bool inh, uint acc);
  public static string Desk(IntPtr h) { var b = new System.Text.StringBuilder(256); int n; return GetUserObjectInformationW(h, 2, b, 512, out n) ? b.ToString() : "?"; }
  public static string Mine() { return Desk(GetThreadDesktop(GetCurrentThreadId())); }
  public static string InputDesk() { var h = OpenInputDesktop(0, false, 0x0001); return h == IntPtr.Zero ? "(none: " + Marshal.GetLastWin32Error() + ")" : Desk(h); }
  [StructLayout(LayoutKind.Sequential)] public struct KI { public ushort vk, scan; public uint flags, time; public IntPtr extra; }
  [StructLayout(LayoutKind.Sequential)] public struct MI { public int dx, dy; public uint data, flags, time; public IntPtr extra; }
  [StructLayout(LayoutKind.Explicit)] public struct IN { [FieldOffset(0)] public uint type; [FieldOffset(8)] public KI k; [FieldOffset(8)] public MI m; }
  [DllImport("user32.dll", SetLastError = true)] public static extern uint SendInput(uint n, IN[] i, int size);
  public static string Key(ushort vk, bool up) { var a = new IN[1]; a[0].type = 1; a[0].k.vk = vk; a[0].k.flags = up ? 2u : 0u; uint r = SendInput(1, a, Marshal.SizeOf(typeof(IN))); return r + "/" + Marshal.GetLastWin32Error(); }
  public static string Mouse(uint flags, int x, int y) { var a = new IN[1]; a[0].type = 0; a[0].m.dx = x; a[0].m.dy = y; a[0].m.flags = flags; uint r = SendInput(1, a, Marshal.SizeOf(typeof(IN))); return r + "/" + Marshal.GetLastWin32Error(); }
  [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int vk);
  [DllImport("user32.dll")] public static extern short GetKeyState(int vk);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [StructLayout(LayoutKind.Sequential)] public struct P { public int X, Y; }
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(P p);
  [DllImport("user32.dll", SetLastError = true)] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll", SetLastError = true)] public static extern bool GetCursorPos(out P p);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
}
'@
if (-not $Inner) {
    $out = Join-Path $env:TEMP "s5-desk-probe-$PID.txt"
    $env:S5OUT = $out
    $d = [D]::CreateDesktopW('manifold-gate', [IntPtr]::Zero, [IntPtr]::Zero, 0, 0x10000000, [IntPtr]::Zero)
    if ($d -eq [IntPtr]::Zero) { throw "CreateDesktop failed: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())" }
    $si = New-Object D+SI; $si.cb = [Runtime.InteropServices.Marshal]::SizeOf($si); $si.desk = 'WinSta0\manifold-gate'
    $cmd = New-Object System.Text.StringBuilder -ArgumentList ('powershell -NoProfile -ExecutionPolicy Bypass -File "' + $PSCommandPath + '" -Inner')
    $pi = New-Object D+PI
    if (-not [D]::CreateProcessW([NullString]::Value, $cmd, [IntPtr]::Zero, [IntPtr]::Zero, $false, 0x08000000, [IntPtr]::Zero, $env:TEMP, [ref]$si, [ref]$pi)) { throw "CreateProcess failed: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())" }
    $w = [D]::WaitForSingleObject($pi.hp, 60000); $c = 0; [void][D]::GetExitCodeProcess($pi.hp, [ref]$c)
    "outer: desktop $([D]::Mine()), input desktop $([D]::InputDesk()); inner wait $w exit $c"
    if (Test-Path $out) { Get-Content $out; Remove-Item $out }
    return
}
$log = New-Object System.Collections.Generic.List[string]
function L($s) { $log.Add($s) }
try {
    L "inner: desktop $([D]::Mine()), input desktop $([D]::InputDesk())"
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $f = New-Object System.Windows.Forms.Form
    $f.StartPosition = 'Manual'; $f.Location = New-Object System.Drawing.Point(100, 100); $f.Size = New-Object System.Drawing.Size(400, 300)
    $ev = New-Object System.Collections.Generic.List[string]
    $f.KeyPreview = $true
    $f.Add_KeyDown({ $ev.Add("keydown $($_.KeyCode) ctrl $($_.Control)") })
    $f.Add_MouseDown({ $ev.Add("mousedown $($_.Button) at $($_.X),$($_.Y) modifiers $([System.Windows.Forms.Control]::ModifierKeys)") })
    $f.Show(); [System.Windows.Forms.Application]::DoEvents()
    $pump = { $end = (Get-Date).AddMilliseconds($args[0]); while ((Get-Date) -lt $end) { [System.Windows.Forms.Application]::DoEvents() } }
    $sfw = [D]::SetForegroundWindow($f.Handle); & $pump 200
    L "form $($f.Handle); SetForegroundWindow $sfw; GetForegroundWindow $([D]::GetForegroundWindow()) (form: $([D]::GetForegroundWindow() -eq $f.Handle))"
    $p = New-Object D+P; $p.X = 300; $p.Y = 250
    L "WindowFromPoint(300,250) $([D]::WindowFromPoint($p)) (form: $([D]::WindowFromPoint($p) -eq $f.Handle))"
    $sc = [D]::SetCursorPos(300, 250); $cp = New-Object D+P; $gc = [D]::GetCursorPos([ref]$cp)
    L "SetCursorPos $sc ($([Runtime.InteropServices.Marshal]::GetLastWin32Error())); GetCursorPos $gc $($cp.X),$($cp.Y)"
    # Gate: a harmless F24 first. Ctrl and the click follow only if the form here received it, so input that leaks to
    # the user's (input) desktop can only ever be an F24.
    L "SendInput F24 down $([D]::Key(0x87, $false)) up $([D]::Key(0x87, $true))"; & $pump 200
    $got = @($ev | Where-Object { $_ -match 'keydown F24' }).Count -gt 0
    L "F24 reached the form: $got (events so far: $(if ($ev.Count) { $ev -join ' | ' } else { 'none' }))"
    if (-not $got) { L 'stopped: no Ctrl or click sent'; $f.Close(); return }
    L "SendInput Ctrl down $([D]::Key(0x11, $false))"; & $pump 100
    L "GetAsyncKeyState(Ctrl) 0x$('{0:x4}' -f [D]::GetAsyncKeyState(0x11)); GetKeyState 0x$('{0:x4}' -f [D]::GetKeyState(0x11))"
    L "SendInput A down $([D]::Key(0x41, $false)) up $([D]::Key(0x41, $true))"; & $pump 150
    $ax = [int](300 * 65535 / ([D]::GetSystemMetrics(0) - 1)); $ay = [int](250 * 65535 / ([D]::GetSystemMetrics(1) - 1))
    L "SendInput move+left down $([D]::Mouse(0x8003, $ax, $ay))"; & $pump 100
    L "GetAsyncKeyState(LButton) 0x$('{0:x4}' -f [D]::GetAsyncKeyState(0x01))"
    L "SendInput left up $([D]::Mouse(0x8005, $ax, $ay)); Ctrl up $([D]::Key(0x11, $true))"; & $pump 200
    L "form events: $(if ($ev.Count) { $ev -join ' | ' } else { 'none' })"
    $f.Close()
} catch { L "error: $_" } finally { $log | Out-File -Encoding utf8 $env:S5OUT }
