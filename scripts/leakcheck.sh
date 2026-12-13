#!/bin/bash
# leakcheck.sh <recording number> <engine pids> [helper pids] [trap names]
# Turns a recording into readable files, then searches it.
export MSYS_NO_PATHCONV=1
here="$(cd "$(dirname "$0")" && pwd)"; cd "$here/../testdata/leak" || exit 9
n=$1
[ -f events-$n.csv ] || tracerpt.exe events-$n.etl -o events-$n.csv -of CSV -y >/dev/null || exit 9
# every adapter except the VPN's own (WireGuard) counts as cable
iconv -f utf-16 -t utf-8 adapters-$n.txt | tr -d '\r' | grep -E '^ *[0-9]+ ' | grep -v 'WireGuard' | while read -r id rest; do
  [ -f packets-$n-cable$id.pcapng ] || pktmon.exe etl2pcap packets-$n.etl --out packets-$n-cable$id.pcapng --component-id $id >/dev/null
done
tr -d '\0' < events-$n-status.txt | grep -a -i "lost" | head -1
python -I "$(cygpath -w "$here/leakcheck.py")" . "$n" "$2" --helper "$3" --names "$4"
