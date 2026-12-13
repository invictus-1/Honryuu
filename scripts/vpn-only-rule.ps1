# Adds (or with -Remove takes away) Windows firewall rules for Honryuu's box:
# it may not use the network cable or Wi-Fi, so only the VPN is left. Needs
# administrator rights. Touches only rules of the group "Honryuu box".
param([switch] $Remove, [Parameter(Mandatory)] [string] $Log)
$ErrorActionPreference = 'Stop'
try {
    Get-NetFirewallRule -Group 'Honryuu box' -ErrorAction SilentlyContinue | Remove-NetFirewallRule
    if ($Remove) { 'removed' | Set-Content $Log; exit 0 }
    $map = 'HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppContainer\Mappings'
    $sid = @(Get-ChildItem $map | Where-Object { $_.GetValue('Moniker') -eq 'Honryuu.Engine' } | ForEach-Object PSChildName)
    if ($sid.Count -ne 1 -or $sid[0] -notlike 'S-1-15-2-*') { throw "found $($sid.Count) boxes called Honryuu.Engine" }
    foreach ($type in 'Wired', 'Wireless') {
        foreach ($dir in 'Outbound', 'Inbound') {
            New-NetFirewallRule -DisplayName "Honryuu box: VPN only ($type, $dir)" -Group 'Honryuu box' -Direction $dir -Action Block `
                -Package $sid[0] -InterfaceType $type -Profile Any | Out-Null
        }
    }
    $n = @(Get-NetFirewallRule -Group 'Honryuu box').Count
    "added $n rules" | Set-Content $Log
}
catch { "failed: $($_.Exception.Message)" | Set-Content $Log; exit 1 }
