# Runs cargo, so that the finished programs don't contain the folders of this PC, and with them somebody's
# Windows name. Use it like cargo, from the same folders: scripts\cargo.ps1 build --release
# --config adds these flags to the ones in .cargo\config.toml. RUSTFLAGS would take their place.
if ($env:RUSTFLAGS -or $env:CARGO_ENCODED_RUSTFLAGS) { throw 'RUSTFLAGS is set, and that switches off the protections in .cargo\config.toml. Remove it first.' }
$root = Split-Path $PSScriptRoot
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
# If several fit, the last one counts.
$flags = "${env:USERPROFILE}=home", "$cargoHome=cargo", "$root=honryuu" | ForEach-Object { "'''--remap-path-prefix=$_'''" }
& "$cargoHome\bin\cargo.exe" --config "target.x86_64-pc-windows-msvc.rustflags=[$($flags -join ',')]" @args
exit $LASTEXITCODE
