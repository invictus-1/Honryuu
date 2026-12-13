# After the short rounds: wake timers back off, then one long sleep without any
# timer. The PC sleeps until somebody wakes it, like on any other night.
$root = Split-Path $PSScriptRoot
$homeDir = "$root\testdata\home"
$log = "$homeDir\overnight.log"
function Say([string] $s) { $l = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $s; Add-Content $log $l -Encoding utf8; $l }

Say 'waiting for the short rounds to end'
while (Get-Process -Name 'honryuu-sleeper' -ErrorAction SilentlyContinue) { Start-Sleep 2 }
Say "short rounds ended: $((Get-Content "$homeDir\cycles.log")[-1])"

# The PC only goes to sleep once Windows confirms that wake timers are off and
# none of our timer programs is left (their timers end with them).
$ok = $false
foreach ($try in 1..5) {
    powercfg /setacvalueindex SCHEME_CURRENT SUB_SLEEP RTCWAKE 0
    powercfg /setactive SCHEME_CURRENT
    Start-Sleep 2
    $now = @(powercfg /q SCHEME_CURRENT SUB_SLEEP RTCWAKE | Select-String ':\s*0x[0-9a-f]{8}\s*$' | ForEach-Object { ($_.Line -split ':')[-1].Trim() })
    $left = @(Get-Process -Name 'honryuu-sleeper', 'honryuu-night' -ErrorAction SilentlyContinue).Count
    Say "check ${try}: wake timers plugged in = $($now[-2]), on battery = $($now[-1]); our timer programs left = $left"
    if ($now[-2] -eq '0x00000000' -and $left -eq 0) { $ok = $true; break }
    Start-Sleep 5
}
if (-not $ok) { Say 'NOT sleeping: wake timers could not be confirmed off'; exit 1 }

if (Test-Path "$log.stop") { Say 'stopped on request, not sleeping'; exit }
Say 'sleeping once nobody has used the PC for a minute'
& "$root\testdata\peer\honryuu-night.exe" cycles "$homeDir\cycles-overnight.log" 120 0
Say "done: $((Get-Content "$homeDir\cycles-overnight.log")[-1])"
