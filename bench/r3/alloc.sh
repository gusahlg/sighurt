#!/usr/bin/env bash
# glibc malloc against mimalloc and jemalloc, without a code change: the same `sig` with the
# allocator LD_PRELOADed (from the repository's pinned nixpkgs). Terminal cases through
# tui-lat.py (CPU, wakeups, RSS), alternated per repetition:
#   tools/heavy bench/r3/alloc.sh OUT REPS LABEL
set -u
out=$(realpath -m "$1") reps=$2 label=$3
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
bin=${R3_BIN:-$HOME/sig-out/r3-perf/bin}
mi=$(nix-build --no-out-link -E "(import $repo/nix/nixpkgs.nix {}).mimalloc")/lib/libmimalloc.so
je=$(nix-build --no-out-link -E "(import $repo/nix/nixpkgs.nix {}).jemalloc")/lib/libjemalloc.so
mkdir -p "$out"
for r in $(seq "$reps"); do
  for c in ${ALLOC_CASES:-sixel:drag-stream kitty:drag-stream sixel:anim text:text-scroll}; do
    for a in glibc mimalloc jemalloc; do
      case $a in glibc) pre= ;; mimalloc) pre=$mi ;; jemalloc) pre=$je ;; esac
      proto=${c%%:*} scen=${c#*:}
      SIG_PRELOAD=$pre timeout 60 python3 "$here/tui-lat.py" "$bin/$label-light/sig" "$out/$a/${c/:/-}-$r" "$proto" "$scen" > /dev/null 2>&1 \
        || echo "FAILED $a $c $r" >&2
    done
  done
done
