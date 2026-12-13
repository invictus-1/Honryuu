#!/bin/bash
# attack-live-all.sh <seconds> <first seed> <how many at once>
export PYTHONIOENCODING=utf-8
D="$(cygpath -m "$USERPROFILE")/Dev/honryuu-deps"; W="$(cygpath -w "$D/attack-live")"; B="$D/build/attack/attack_live.exe"
for i in $(seq $2 $(($2 + $3 - 1))); do
  nice -n 15 python "$(dirname "$0")/attack-live.py" "$W\\run-$i" "$B" $1 1 $i > "$D/attack-live/result-$i.txt" 2>&1 &
done; wait
cat "$D"/attack-live/result-*.txt
