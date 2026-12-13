# Says to one test window what Windows says at a shutdown, without shutting
# anything down: "may I?" (WM_QUERYENDSESSION), then "now" (WM_ENDSESSION).
# Real Windows ends a program that takes longer than 5 seconds.
#   shutdown-window.ps1 <process id of honryuu-test.exe> [-Freeze] [-CloseFirst]
# -Freeze: the download part is frozen first. -CloseFirst: somebody has just
# closed the window, and it's still saving.
param([Parameter(Mandatory)][int]$Id, [switch]$Freeze, [switch]$CloseFirst)
$p = Get-Process -Id $Id -ErrorAction Stop
if ($p.ProcessName -ne 'honryuu-test') { throw 'only for honryuu-test.exe' }
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class W {
  delegate bool Each(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", SetLastError = true)] public static extern IntPtr SendMessageTimeout(IntPtr h, uint m, IntPtr w, IntPtr l, uint f, uint ms, out IntPtr r);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint a, bool i, int pid);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("ntdll.dll")] static extern int NtSuspendProcess(IntPtr h);
  public static IntPtr Find(int id) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      var s = new StringBuilder(64); GetWindowText(h, s, 64);
      if (pid == id && s.ToString() == "Honryuu") { found = h; return false; }
      return true;
    }, IntPtr.Zero);
    return found;
  }
  public static bool Freeze(int pid) {
    var h = OpenProcess(0x800, false, pid);
    bool ok = h != IntPtr.Zero && NtSuspendProcess(h) == 0;
    CloseHandle(h);
    return ok;
  }
}
'@
$h = [W]::Find($Id)
if ($h -eq [IntPtr]::Zero) { throw 'no window' }
$worker = (Get-CimInstance Win32_Process -Filter "ParentProcessId=$Id AND Name='honryuu-engine.exe'").ProcessId
if (-not $worker) { throw 'no download part' }
if ($Freeze) { "frozen: $([W]::Freeze($worker))" }
$r = [IntPtr]::Zero
if ($CloseFirst) { [void][W]::PostMessage($h, 0x10, 0, 0); Start-Sleep -Milliseconds 100 }
$t = [Diagnostics.Stopwatch]::StartNew()
$ok = [W]::SendMessageTimeout($h, 0x11, 0, 0, 0, 5000, [ref]$r)
"may I? answered=$($ok -ne 0) yes=$($r -ne 0) after $($t.ElapsedMilliseconds) ms"
$t.Restart()
$ok = [W]::SendMessageTimeout($h, 0x16, 1, 0, 0, 10000, [ref]$r)
$ms = $t.ElapsedMilliseconds
# A window that's gone meanwhile is fine too: the program has ended by itself.
"now: answered=$($ok -ne 0) after $ms ms, in time=$($ms -lt 5000)"
Start-Sleep -Milliseconds 200
"download part gone: $(-not (Get-Process -Id $worker -ErrorAction SilentlyContinue))"
# What Windows does next.
if (-not $p.HasExited) { Stop-Process -Id $Id -Force }
