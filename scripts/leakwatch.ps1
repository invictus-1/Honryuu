# Independent leak watcher for the step 1 test. Read-only.
# About every two seconds it asks Windows for every socket of every honryuu-engine.exe
# process (the supervisor and the boxed worker) and checks that each one is
# bound to the VPN adapter's address. It never prints addresses: only
# "vpn", "loopback" or "OUTSIDE", with ports.
#
#   pwsh -File leakwatch.ps1 -Log <file> [-Adapter ProtonVPN] [-Hours 24]
param(
    [Parameter(Mandatory)] [string] $Log,
    [string] $Adapter = 'ProtonVPN',
    [double] $Hours = 24
)

$end = (Get-Date).AddHours($Hours)
$known = @{}        # every address the VPN adapter ever had
$last = ''
$lastWrite = Get-Date '2000-01-01'
$outsideTotal = 0
$samples = 0

function Write-Line([string] $s) {
    $l = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $s
    Add-Content -Path $Log -Value $l -Encoding utf8
}

Write-Line "leakwatch started (adapter '$Adapter', every 2 s or so)"
while ((Get-Date) -lt $end) {
    $samples++
    $vpnNow = @(Get-NetIPAddress -InterfaceAlias $Adapter -ErrorAction SilentlyContinue | ForEach-Object { $_.IPAddress })
    foreach ($a in $vpnNow) { $known[$a] = $true }
    $others = @{}
    Get-NetIPAddress -ErrorAction SilentlyContinue | Where-Object { $_.InterfaceAlias -ne $Adapter } | ForEach-Object { $others[$_.IPAddress] = $true }

    $procs = @(Get-Process -Name 'honryuu-engine' -ErrorAction SilentlyContinue)
    $pids = @{}
    foreach ($p in $procs) { $pids[[int]$p.Id] = $true }
    $socks = @()
    if ($pids.Count -gt 0) {
        $socks += Get-NetTCPConnection -ErrorAction SilentlyContinue | Where-Object { $pids.ContainsKey([int]$_.OwningProcess) } |
            ForEach-Object { [pscustomobject]@{ Kind = "tcp-$($_.State)"; Addr = $_.LocalAddress; Port = $_.LocalPort } }
        $socks += Get-NetUDPEndpoint -ErrorAction SilentlyContinue | Where-Object { $pids.ContainsKey([int]$_.OwningProcess) } |
            ForEach-Object { [pscustomobject]@{ Kind = 'udp'; Addr = $_.LocalAddress; Port = $_.LocalPort } }
    }
    $vpn = 0; $loop = 0; $outside = @()
    # libtorrent wakes itself up over one connection inside this PC. Windows also
    # lists that port as "Bound" to any address; only that exact case is excused.
    $inside = @($socks | Where-Object { $_.Kind -eq 'tcp-Established' -and $_.Addr -eq '127.0.0.1' } | ForEach-Object { $_.Port })
    foreach ($s in $socks) {
        $a = $s.Addr
        if ($vpnNow -contains $a -or ($known.ContainsKey($a) -and -not $others.ContainsKey($a))) { $vpn++ }
        elseif ($a -eq '127.0.0.1' -or $a -eq '::1') { $loop++ }
        elseif ($s.Kind -eq 'tcp-Bound' -and $inside -contains $s.Port) { $loop++ }
        else { $outside += ('{0}:{1}' -f $s.Kind, $s.Port) }
    }
    $outsideTotal += $outside.Count
    $vpnState = if ($vpnNow.Count -gt 0) { 'up' } else { 'gone' }
    $state = "vpn=$vpnState processes=$($procs.Count) sockets=$($socks.Count) on_vpn=$vpn loopback=$loop outside=$($outside.Count)"
    if ($outside.Count -gt 0) {
        Write-Line ("ALERT outside the VPN: " + ($outside -join ' ') + " | $state")
    }
    if ($state -ne $last -or ((Get-Date) - $lastWrite).TotalSeconds -ge 300) {
        Write-Line "$state | outside_total=$outsideTotal samples=$samples"
        $last = $state
        $lastWrite = Get-Date
    }
    Start-Sleep -Milliseconds 1000
}
Write-Line "leakwatch finished: outside_total=$outsideTotal samples=$samples"
