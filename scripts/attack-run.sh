#!/bin/bash
# attack-run.sh <seconds>: all attackers side by side, low priority.
B="$(cygpath -u "$USERPROFILE")/Dev/honryuu-deps/build/attack"
cd "$(dirname "$0")/../testdata/attack" || exit 9
run() { # target, number of copies, longest input
  for i in $(seq 1 $2); do
    mkdir -p found/$1 grown/$1
    nice -n 19 $B/attack_$1.exe -max_total_time=$SECS -rss_limit_mb=4096 -malloc_limit_mb=2048 -timeout=20 -max_len=$3 -reload=30 -dict=words.txt -print_final_stats=1 -artifact_prefix=found/$1/ grown/$1 $1 > log-$1-$i.txt 2>&1 &
  done
}
SECS=$1
run torrent 5 65536; run magnet 2 4096; run tracker 2 16384; run http 2 16384; run resume 1 65536
wait
for f in log-*.txt; do echo "$f: $(grep -E 'number_of_executed_units' $f | grep -o '[0-9]*') inputs; $(grep -hE 'SUMMARY|ESCAPE' $f | head -1 | cut -c1-250)"; done
find found -type f | wc -l
