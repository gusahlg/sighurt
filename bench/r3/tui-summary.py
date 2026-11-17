#!/usr/bin/env python3
"""tui-summary.py OUT: medians over repetitions of tui-run.sh's per-run results, per label and case."""
import json, pathlib, statistics as st, sys, collections
root = pathlib.Path(sys.argv[1])
rows = collections.defaultdict(lambda: collections.defaultdict(list))
for res in root.glob("*/*/result.json"):
    label, case = res.parent.parent.name, res.parent.name.rsplit("-", 1)[0]
    r = json.loads(res.read_text())
    R = rows[(case, label)]
    def put(k, v):
        if v is not None: R[k].append(v)
    for k in ("input_to_image_end", "key_to_first_output", "image_interval", "image_transfer"):
        if r.get(k): put(k + ".p50", r[k]["median_ms"]); put(k + ".p90", r[k]["p90"])
    s = r.get("startup_ms") or {}
    put("startup.exec_to_query", s.get("exec_to_query")); put("startup.exec_to_first_image", s.get("exec_to_first_image_end"))
    for k in ("sig_cpu_pct", "sig_wakeups_per_s", "sig_rss_mib", "sig_hwm_mib", "images", "image_bytes_median", "bytes_out_per_s", "tmux_server_cpu_s"):
        put(k, r.get(k))
for d in root.glob("*/dump-*"):
    w = d / "wall_us.txt"
    if w.exists():
        v = [int(x) / 1000 for x in w.read_text().split()]
        rows[("dump", d.parent.name)]["dump_wall_ms"].append(st.median(v))
for (case, label), R in sorted(rows.items()):
    cells = ", ".join(f"{k} {st.median(v):.2f}" + (f" [{min(v):.2f}-{max(v):.2f}]" if len(v) > 1 else "") for k, v in sorted(R.items()))
    print(f"{case} | {label} | n={max(len(v) for v in R.values())} | {cells}")
