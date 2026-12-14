#!/bin/bash
# Closes our own test programs, builds everything and puts the test window into bin/.
cd "$(dirname "$0")/.." || exit 1
scripts=$(cygpath -w "$PWD/scripts")
node app/dev/drive.mjs "win.close(); 1" >/dev/null 2>&1; sleep 4
taskkill //IM honryuu-testpeer.exe //F >/dev/null 2>&1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w scripts/build-all.ps1)" 2>&1 | grep -E "error|BUILD" | cut -c1-300
cargo() { powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$scripts\\cargo.ps1" "$@"; }
cargo test --release --lib --offline 2>&1 | grep -E "^error|FAILED|test result|panicked" -A3
(cd app && cargo build --release --offline --features testing 2>&1 | grep -E "^(error|warning)|Finished" -A6)
cp app/target/release/honryuu.exe bin/honryuu-test.exe && echo READY
