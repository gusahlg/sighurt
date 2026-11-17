#!/usr/bin/env bash
# The r3 perf lane's fourth hold (in the synced copy, under tools/heavy with perf on PATH):
# new3 = this tree; lto = this tree's light build with fat LTO and one codegen unit. Builds,
# the flood on new3, the ignored timings on new3, keyboards and startup in the window for new2,
# new3 and lto, the terminal matrix for new3 and lto.
set -u
here=$(cd "$(dirname "$0")" && pwd)
o=$HOME/sig-out/r3-perf
"$here/build.sh" new3 light || exit 1
"$here/build.sh" new3 full || exit 1
PERF_AT=600 PERF_OUT=$o/flood-new3.perf LIMIT=300 python3 "$here/tui-flood.py" "$o/bin/new3-light/sig" "$o/flood-new3" > "$o/flood-new3.json"
perf report -i "$o/flood-new3.perf" --no-children -g none --sort symbol --percent-limit 0.4 --stdio 2>&1 | grep -v '^#' | grep -v '^$' | head -60 > "$o/flood-new3.symbols.txt"
"$here/micro.sh" "$o/micro-new3" 3
cfg=(--config 'profile.release.debug="line-tables-only"' --config 'profile.release.package."*".debug=false')
for r in 1 2 3; do cargo test --release "${cfg[@]}" -p sighurt-wayland --lib compose_cost -- --ignored --nocapture; done > "$o/micro-new3/compose_cost.txt" 2>&1
/usr/bin/time -v "$here/build.sh" lto light-lto > "$o/build-lto.log" 2>&1 || echo "lto build failed"
tools/headless-sway --renderer gles2 -- bash -c "
  '$here/keymaps.sh' '$o/keymaps' 3 'new2 new3'
  '$here/../startup/startup.sh' '$o/startup-r4' 10 '$o/bin/new2-light/sig' '$o/bin/new3-light/sig' '$o/bin/lto-light/sig'
"
TUI_CASES="sixel:drag-stream kitty:drag-stream kitty:drag-iso sixel:idle" "$here/tui-run.sh" "$o/tui-r4" 5 "new3 lto"
echo "round4 done"
