# Step 2, the leak test: records the network with Windows' own tools. The only
# part that needs administrator rights, so it does nothing else.
#   pktmon  - the first 256 bytes of every packet on the real network adapters
#   logman  - which program (process number) sent what from which address, and
#             which names Windows was asked to look up
# Everything stays in testdata\leak on this PC. Recording N is cut by creating
# the file "next", and everything ends with the file "stop" or after 5 hours.
param([Parameter(Mandatory)] [string] $Dir)
$ErrorActionPreference = 'Continue'
$sys = "$env:SystemRoot\System32"
$flagNext = Join-Path $Dir 'next'; $flagStop = Join-Path $Dir 'stop'
$log = Join-Path $Dir 'record.log'
function Say([string] $s) { Add-Content $log ('{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $s) -Encoding utf8 }
$ses = 'HonryuuLeakTest'
$end = (Get-Date).AddHours(5)
$n = 0
$running = $true
try {
    while ($running) {
        $n++
        $p = Join-Path $Dir "packets-$n.etl"; $e = Join-Path $Dir "events-$n.etl"
        & "$sys\pktmon.exe" start --capture --comp nics --pkt-size 256 --file-name $p --file-size 4096 --log-mode circular 2>&1 | Out-File (Join-Path $Dir "pktmon-$n.txt")
        Say "recording ${n}: packets exit $LASTEXITCODE"
        & "$sys\logman.exe" start $ses -p 'Microsoft-Windows-Kernel-Network' 0x30 5 -o $e -bs 1024 -nb 64 256 -f bincirc -max 2048 -ets | Out-Null
        $a = $LASTEXITCODE
        & "$sys\logman.exe" update $ses -p 'Microsoft-Windows-DNS-Client' 0xffffffffffffffff 5 -ets | Out-Null
        Say "recording ${n}: events exit $a, names exit $LASTEXITCODE"
        & "$sys\pktmon.exe" comp list 2>&1 | Out-File (Join-Path $Dir "adapters-$n.txt")
        while ($true) {
            Start-Sleep -Milliseconds 500
            if ((Test-Path $flagStop) -or (Get-Date) -gt $end) { $running = $false; break }
            if (Test-Path $flagNext) { Remove-Item $flagNext; break }
        }
        & "$sys\logman.exe" query $ses -ets 2>&1 | Out-File (Join-Path $Dir "events-$n-status.txt")
        & "$sys\logman.exe" stop $ses -ets | Out-Null
        & "$sys\pktmon.exe" counters 2>&1 | Out-File (Join-Path $Dir "counters-$n.txt")
        & "$sys\pktmon.exe" stop 2>&1 | Out-File (Join-Path $Dir "pktmon-$n.txt") -Append
        Say "recording ${n}: finished"
    }
}
finally {
    & "$sys\logman.exe" stop $ses -ets 2>&1 | Out-Null
    & "$sys\pktmon.exe" stop 2>&1 | Out-Null
    Say 'recorder ended'
}
