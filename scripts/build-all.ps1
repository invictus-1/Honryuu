# Builds everything that is ours (the wall and the Rust programs) and updates
# the copies the tests use. Stop the engine and the test helper first.
# -Testing: honryuu-engine can run without the window and writes its log.
param([switch]$Testing)
$root = Split-Path $PSScriptRoot
$log = "$env:USERPROFILE\Dev\honryuu-deps\engine-build-last.log"
$old = $env:Path
$env:Path = 'C:\Windows\system32;C:\Windows'
& cmd.exe /c "`"$PSScriptRoot\build-engine.cmd`"" *> $log
$env:Path = $old
if (-not (Select-String -Path $log -Pattern 'ENGINE-OK' -Quiet)) { Select-String -Path $log -Pattern 'error' | Select-Object -First 10; throw 'the C++ part did not build' }
Push-Location $root
try {
    $more = @(if ($Testing) { '--features', 'testing' })
    & "$PSScriptRoot\cargo.ps1" build --release --offline @more
    if ($LASTEXITCODE) { throw 'the Rust part did not build' }
    Copy-Item target\release\honryuu-engine.exe bin\ -ErrorAction Stop
    Copy-Item target\release\honryuu-testpeer.exe testdata\peer\ -ErrorAction Stop
    'BUILD-OK'
}
finally { Pop-Location }
