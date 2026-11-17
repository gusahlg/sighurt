#!/usr/bin/env python3
"""gui-analyze.py OUT... (bench/r3/gui-run.sh's output; the speed round's analyze.py with the idle window added): per build x workload, medians over runs of per-run numbers, and pooled
distributions (all runs) of frame intervals, paint/present times and latencies."""
import json, pathlib, statistics as st, sys, collections, math


def pct(v, q):
    if not v:
        return None
    v = sorted(v)
    return v[max(0, math.ceil(q * len(v)) - 1)]


def f(x, nd=1):
    return "-" if x is None else f"{x:.{nd}f}"


rows = collections.defaultdict(lambda: collections.defaultdict(list))
pools = collections.defaultdict(lambda: collections.defaultdict(list))
for out in sys.argv[1:]:
    for j in sorted(pathlib.Path(out).glob("[0-9]*-*.json")):
        name = j.stem
        rep, rest = name.split("-", 1)
        run = json.loads(j.read_text())
        wl, build = run["workload"], rest[len(run["workload"]) + 1:]
        key = (wl, build)
        m = run["metrics"]
        R = rows[key]
        R["n"].append(1)
        R["anom"].append(len(run["anomalies"]))
        for k in ["startup.first_frame_s", "active.cpu_pct", "active.input_to_frame_p50_ms", "active.input_to_frame_p95_ms",
                  "active.input_to_frame_missed", "active.input_to_pixels_p50_ms", "active.input_to_pixels_p95_ms",
                  "active.input_to_pixels_missed", "active.inputs", "startup.first_frame_after_navigate_ms", "exit.max_present_ms",
                  "exit.max_pump_ms", "exit.max_chrome_paint_ms", "active.compositor_cpu_pct",
                  "steady.cpu_pct", "steady.wakeups_per_s", "steady.rss_mean_mib", "steady.pss_mean_mib", "active.rss_peak_mib"]:
            if m.get(k) is not None:
                R[k].append(m[k])
        s = pathlib.Path(out) / "raw" / name / "samples.json"
        if not s.exists():
            continue
        S = json.loads(s.read_text())
        a, b = S["marks"].get("steady_end"), S["marks"].get("active_end")
        if a is None or b is None:
            continue
        fr = [(t, e) for t, e in S["events"] if e["kind"] == "frame" and a <= t <= b]
        ts = [t for t, _ in fr]
        iv = [1000 * (y - x) for x, y in zip(ts, ts[1:])]
        P = pools[key]
        P["interval"] += iv
        P["paint"] += [e["paint_ms"] for _, e in fr if e["paint_ms"] is not None]
        P["present"] += [e["present_ms"] for _, e in fr if e["present_ms"] is not None]
        ch = [e["draw_ms"] for t, e in S["events"] if e["kind"] == "browser-frame" and a <= t <= b]
        P["chrome_draw"] += ch
        R["frames_per_s"].append(len(fr) / (b - a))
        if iv:
            R["iv_p50"].append(pct(iv, .5)); R["iv_p95"].append(pct(iv, .95)); R["iv_max"].append(max(iv))
            R["jank25"].append(sum(x > 25 for x in iv) / len(iv))
        # input -> next frame, every input (also those followed by another input before the frame)
        inputs = [t for t, k in S.get("inputs", []) if k == "page"]
        lat = []
        for t in inputs:
            nxt = [u for u in ts if u > t]
            if nxt and nxt[0] - t < 1.0:
                lat.append(1000 * (nxt[0] - t))
        P["in2frame_all"] += lat
        P["pixels"] += [1000 * d for _, d in S.get("pixels", []) if d is not None]
        P["pixels_missed"] += [1 for _, d in S.get("pixels", []) if d is None]

print("| workload | build | runs | anomalies | first frame s | active CPU % | frames/s | frame interval p50/p95/max ms | intervals >25 ms | input->frame p50/p95 ms (missed) | input->pixels p50/p95 ms (missed) | paint p50/p95 ms | present p50/p95 ms | chrome draw p50/p95 ms | idle CPU % | idle wakeups/s | idle RSS MiB | idle PSS MiB | active peak RSS MiB |")
print("|" + "---|" * 20)
for key in sorted(rows):
    R, P = rows[key], pools[key]
    md = lambda k: st.median(R[k]) if R[k] else None
    print(f"| {key[0]} | {key[1]} | {len(R['n'])} | {sum(R['anom'])} | {f(md('startup.first_frame_s'),2)} | {f(md('active.cpu_pct'))} | "
          f"{f(md('frames_per_s'))} | {f(md('iv_p50'))}/{f(md('iv_p95'))}/{f(md('iv_max'))} | {f(100*md('jank25') if md('jank25') is not None else None)} % | "
          f"{f(md('active.input_to_frame_p50_ms'))}/{f(md('active.input_to_frame_p95_ms'))} ({f(md('active.input_to_frame_missed'),0)}) | "
          f"{f(pct(P['pixels'],.5))}/{f(pct(P['pixels'],.95))} ({len(P['pixels_missed'])}) | "
          f"{f(pct(P['paint'],.5),2)}/{f(pct(P['paint'],.95),2)} | {f(pct(P['present'],.5),2)}/{f(pct(P['present'],.95),2)} | "
          f"{f(pct(P['chrome_draw'],.5),2)}/{f(pct(P['chrome_draw'],.95),2)} | "
          f"{f(md('steady.cpu_pct'),2)} | {f(md('steady.wakeups_per_s'))} | {f(md('steady.rss_mean_mib'))} | {f(md('steady.pss_mean_mib'))} | {f(md('active.rss_peak_mib'))} |")
