#!/usr/bin/env bash
# r4 perf: the build-profile variants (louise-pc, through tools/remote). Each variant's target
# directory is removed after its binaries are copied (louise-pc's disk). Peak memory of the
# build is the cgroup's, read from tools/heavy's scope by /usr/bin/time when present.
set -u
log=~/sig-out/round-1129/perf/builds; mkdir -p "$log"
IFS=';' read -ra specs <<< "${R4_BUILDS:-thin full thin;thin light thin;v3 full v3;v3 light v3}"
for spec in "${specs[@]}"; do
  set -- $spec
  echo "== $(date +%T) $spec; disk $(df -h ~ | awk 'NR==2 {print $4}') free"
  # Light after full of the same variant reuses its target directory; clean after the last.
  clean=0; [[ $2 == light ]] && clean=1
  R4_CLEAN=$clean bench/r4/build.sh "$1" "$2" "$3" > "$log/$1-$2.log" 2>&1 && tail -6 "$log/$1-$2.log" || { echo "FAILED $spec"; tail -30 "$log/$1-$2.log"; }
done
echo "== $(date +%T) done; disk $(df -h ~ | awk 'NR==2 {print $4}') free"
