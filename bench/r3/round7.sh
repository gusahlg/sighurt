#!/usr/bin/env bash
# Last checks: the runtime's lib tests five times in full (the session-lock race), and the two
# cross-checks of CLAUDE.md.
set -u
# The tree's own experience: a SIGHURT_EXPERIENCE from the caller would build another sig
# under the same name in the shared target (docs/rewrite/customization-2026-11-29.md, B).
unset SIGHURT_EXPERIENCE
o=$HOME/sig-out/r3-perf/final
for i in 1 2 3 4 5; do cargo test -p sighurt-runtime --lib 2>&1 | grep '^test result'; done
for t in aarch64-apple-darwin x86_64-pc-windows-msvc; do
  if tools/cross-check $t -p sighurt-browser --no-default-features --features frontend-tui,engine-demo > "$o/cross-$t.log" 2>&1; then echo "PASS cross-check $t"; else echo "FAIL cross-check $t"; fi
done
echo "round7 done"
