#!/bin/bash
# Step 2: sleep rounds with the recorder running. Switches wake timers on (on
# mains power only) and always puts the old value back, also when it's ended early.
export MSYS_NO_PATHCONV=1
cd "$(dirname "$0")/.." || exit 9
now() { powercfg.exe /query SCHEME_CURRENT SUB_SLEEP RTCWAKE | grep -i "Current AC" | grep -o '0x[0-9a-f]*'; }
old=$(now); [ -n "$old" ] || exit 9
back() { powercfg.exe /setacvalueindex SCHEME_CURRENT SUB_SLEEP RTCWAKE $((old)); powercfg.exe /setactive SCHEME_CURRENT; echo "$(date '+%F %T') wake timers back to $(now) (was $old before)"; }
trap back EXIT
powercfg.exe /setacvalueindex SCHEME_CURRENT SUB_SLEEP RTCWAKE 1 && powercfg.exe /setactive SCHEME_CURRENT
echo "$(date '+%F %T') wake timers now $(now)"
./testdata/peer/honryuu-testpeer.exe cycles "$(cygpath -w "$PWD/testdata/leak/cycles.log")" 120 "$@"
sleep 60
