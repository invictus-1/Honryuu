# The rounds with the VPN off. A person only switches the VPN; this does the rest:
#   wait until the VPN is off -> sleep 60 s and wake -> wait until the VPN is
#   back on and the engine has written its result -> next round.
# It never touches the VPN itself.
param([int] $Rounds = 3, [string] $Adapter = 'ProtonVPN', [int] $SleepSeconds = 60)
$root = Split-Path $PSScriptRoot
$homeDir = "$root\testdata\home"
$log = "$homeDir\vpn-off.log"
function Say([string] $s) { $l = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $s; Add-Content $log $l -Encoding utf8; $l }
function VpnUp { $a = Get-NetAdapter -Name $Adapter -ErrorAction SilentlyContinue; [bool]($a -and $a.Status -eq 'Up') }
function Results { if (Test-Path "$homeDir\wakes.log") { @(Get-Content "$homeDir\wakes.log").Count } else { 0 } }

for ($n = 1; $n -le $Rounds; $n++) {
    Say "round ${n}: waiting for the VPN to be switched off"
    $off = 0
    while ($off -lt 5) { if (VpnUp) { $off = 0 } else { $off++ }; Start-Sleep 1; if (Test-Path "$log.stop") { Say 'stopped on request'; exit } }
    Say "round ${n}: VPN is off; sleeping once nobody has used the PC for a minute"
    $before = Results
    & "$root\testdata\peer\honryuu-sleeper.exe" cycles "$homeDir\cycles.log" 15 $SleepSeconds | Out-Null
    Say "round ${n}: awake, VPN up: $(VpnUp); engine says: $((Get-Content "$homeDir\status.txt")[1] -replace ' incoming.*','')"
    while (-not (VpnUp)) { Start-Sleep 1 }
    Say "round ${n}: VPN is on again"
    $t = Get-Date
    while ((Results) -le $before -and ((Get-Date) - $t).TotalSeconds -lt 300) { Start-Sleep 1 }
    if ((Results) -gt $before) { Say "round ${n}: engine result: $((@(Get-Content "$homeDir\wakes.log"))[-1] -replace '^\S+ \S+ ','')" }
    else { Say "round ${n}: FAILED, no result 5 minutes after the VPN came back" }
}
Say 'all VPN-off rounds done'
