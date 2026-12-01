#!/usr/bin/env bash
# r4 perf: the baseline builds and the jemalloc variant (louise-pc, through tools/remote).
set -u
log=~/sig-out/round-1129/perf/builds; mkdir -p "$log"
for spec in "base full none" "base light none" "je full jemalloc" "je light jemalloc"; do
  set -- $spec
  echo "== $(date +%T) $spec; disk $(df -h ~ | awk 'NR==2 {print $4}') free"
  bench/r4/build.sh "$1" "$2" "$3" > "$log/$1-$2.log" 2>&1 && tail -6 "$log/$1-$2.log" || { echo "FAILED $spec"; tail -30 "$log/$1-$2.log"; }
done
echo "== $(date +%T) done; disk $(df -h ~ | awk 'NR==2 {print $4}') free"; du -sh target/r4/* 2>/dev/null
