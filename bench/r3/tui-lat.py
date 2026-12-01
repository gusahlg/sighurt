#!/usr/bin/env python3
"""sig --tui on a private pty with a fake terminal: startup, input-to-output latency, frame
cadence, CPU, wakeups and memory. The speed round's lat.py (6 November 2026,
research_notes/Sighurt speed and input latency/terminal_frontend_latency.md) with startup, idle,
text-mode and process counters added.

  tui-lat.py SIG OUT PROTO SCENARIO [COLS ROWS CW CH] [N]

PROTO: sixel | kitty | text ([tui] graphics = "none"). Environment: FPS and INPUT_FPS set
[tui] fps and input-fps (default: sig's own defaults), WRAP=tmux runs sig in a private tmux
(TMUX_CONF names its configuration; default a minimal one with escape-time 0), READ_RATE
throttles the fake terminal's reads (bytes/s), SIG_PRELOAD is sig's LD_PRELOAD.

SCENARIO:
  drag-iso     demo://resize, a held left button, one motion every 700 ms (input from idle):
               input -> the end of the next image (isolated, so that image is the input's)
  drag-stream  demo://resize, one motion every 16 ms for 6 s: image cadence, input -> next image
  key-line     demo://pattern, 'o' opens the address line, a letter every 300 ms: key -> echo
  text-scroll  demo://pattern in text mode ('m'), Tab / Shift+Tab every 300 ms (the next link): key
               -> first output
  idle         demo://pattern, 10 s without input: CPU and wakeups of sig
  anim         demo://animation for 6 s: image cadence, CPU
Every scenario also reports startup (exec -> the probe's query, -> first output after the
replies, -> the first image's last byte) and sig's CPU time, voluntary context switches
(wakeups) and RSS over the measured window. PERF_OUT=FILE records a perf profile of sig over
the window; PERF_EXEC=FILE runs sig under perf record from its exec (startup). Prints a JSON summary; raw output in OUT.
"""
import fcntl, json, os, pty, re, select, shutil, signal, statistics, struct, subprocess, sys, termios, time

sig, out, proto, scen = sys.argv[1:5]
cols, rows, cw, ch = (int(v) for v in (sys.argv[5:9] if len(sys.argv) >= 9 else (160, 45, 10, 20)))
N = int(sys.argv[9]) if len(sys.argv) >= 10 else 25
shutil.rmtree(out, ignore_errors=True); os.makedirs(out)
env = {k: v for k, v in os.environ.items() if k not in ("TMUX", "WAYLAND_DISPLAY", "DISPLAY", "SIG_DIAG")}
for k in ("CONFIG", "STATE", "DATA", "CACHE"):
    env[f"XDG_{k}_HOME"] = f"{out}/{k.lower()}"
env["HOME"] = f"{out}/home"; os.makedirs(env["HOME"])
os.makedirs(f"{out}/config/sighurt")
env["TERM"] = "xterm-256color"
env["SIG_NO_RESTART"] = "1"  # sig's crash supervisor off: the pid started is measured (docs/rewrite/recover-2026-11-29.md)
if os.environ.get("SIG_PRELOAD"): env["LD_PRELOAD"] = os.environ["SIG_PRELOAD"]  # sig's alone
graphics = {"sixel": "sixel", "kitty": "kitty", "text": "none"}[proto]
tui = f'graphics = "{graphics}"\n'
if os.environ.get("FPS"): tui += f'fps = {os.environ["FPS"]}\n'
if os.environ.get("INPUT_FPS"): tui += f'input-fps = {os.environ["INPUT_FPS"]}\n'
open(f"{out}/config/sighurt/config.toml", "w").write(
    'version = 1\n[engines]\ndefault = "demo"\n[routing.demo]\nschemes = ["demo"]\n'
    f'[tui]\n{tui}[history]\nremember = false\n[session]\nrestore = false\n')
url = {"drag-iso": "demo://resize", "drag-stream": "demo://resize", "key-line": "demo://pattern",
       "text-scroll": "demo://pattern", "idle": "demo://pattern", "anim": "demo://animation"}[scen]
WRAP = os.environ.get("WRAP", "")
if WRAP == "tmux":
    conf_path = os.environ.get("TMUX_CONF")
    conf = open(conf_path).read() if conf_path else "set -s escape-time 0\n"
    conf += '\nset -as terminal-features ",xterm-256color:sixel"\nset -g status-interval 0\n'
    open(f"{out}/tmux.conf", "w").write(conf)
    os.makedirs(f"{out}/tmux", mode=0o700)
    env["TMUX_TMPDIR"] = f"{out}/tmux"
    open(f"{out}/run.sh", "w").write(f"exec {sig} --tui --diagnostics {out}/diag.json {url} 2>{out}/stderr\n")
    argv = ["tmux", "-L", "r3", "-f", f"{out}/tmux.conf", "new-session", "-s", "t", "--", "bash", f"{out}/run.sh"]
t_exec = time.monotonic()
pid, fd = pty.fork()
if pid == 0:
    err = os.open(f"{out}/stderr.outer", os.O_WRONLY | os.O_CREAT, 0o644); os.dup2(err, 2)
    if WRAP == "tmux":
        os.execvpe("tmux", argv, env)
    argv = [sig, "--tui", "--diagnostics", f"{out}/diag.json", url]
    if os.environ.get("PERF_EXEC"):  # the whole run under perf record, startup included
        argv = ["perf", "record", "-q", "-F", "20000", "--call-graph", "dwarf,8192", "-o", os.environ["PERF_EXEC"], "--"] + argv
        os.execvpe("perf", argv, env)
    os.execve(sig, argv, env)
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, cols * cw, rows * ch))
fcntl.fcntl(fd, fcntl.F_SETFL, fcntl.fcntl(fd, fcntl.F_GETFL) | os.O_NONBLOCK)
REPLIES = (b"\x1b_Gi=31;OK\x1b\\" if proto == "kitty" else b"") + f"\x1b[6;{ch};{cw}t".encode() + b"\x1b[?62;4c"
RATE = float(os.environ.get("READ_RATE", "0")); CHUNK = 65536 if RATE else 1 << 20
buf = bytearray(); reads = []  # (offset_end, t)
def pump(t):
    end = time.monotonic() + t
    while True:
        left = end - time.monotonic()
        if left <= 0: return
        r, _, _ = select.select([fd], [], [], left)
        if r:
            try: d = os.read(fd, CHUNK)
            except OSError: return
            if not d: return
            buf.extend(d); reads.append((len(buf), time.monotonic()))
            if RATE: time.sleep(len(d) / RATE)

def sig_pid():
    if WRAP != "tmux":
        return pid
    q = subprocess.run(["pgrep", "-f", f"--diagnostics {out}/diag.json"], capture_output=True, text=True).stdout.split()
    q = [int(p) for p in q if os.path.exists(f"/proc/{p}/exe") and os.readlink(f"/proc/{p}/exe").endswith("sig")]
    return q[0] if q else None

def proc_counters(p):
    """(cpu seconds, voluntary switches over all threads, involuntary, rss KiB, hwm KiB)."""
    try:
        st = open(f"/proc/{p}/stat").read().rsplit(")", 1)[1].split()
        cpu = (int(st[11]) + int(st[12])) / os.sysconf("SC_CLK_TCK")
        vol = inv = 0
        for t in os.listdir(f"/proc/{p}/task"):
            try:
                for line in open(f"/proc/{p}/task/{t}/status"):
                    if line.startswith("voluntary_ctxt_switches"): vol += int(line.split()[1])
                    elif line.startswith("nonvoluntary_ctxt_switches"): inv += int(line.split()[1])
            except OSError:
                pass
        rss = hwm = 0
        for line in open(f"/proc/{p}/status"):
            if line.startswith("VmRSS"): rss = int(line.split()[1])
            elif line.startswith("VmHWM"): hwm = int(line.split()[1])
        return cpu, vol, inv, rss, hwm
    except (OSError, IndexError):
        return None

t0 = time.monotonic()
if WRAP == "tmux":
    pump(1.0); os.write(fd, b"\x1b[?62;4c"); pump(5.0)
    t_query = t_replied = None
else:
    while b"\x1b[c" not in buf and time.monotonic() - t0 < 30: pump(0.005)
    t_query = time.monotonic()
    replied_at = len(buf)
    os.write(fd, REPLIES)
    t_replied = time.monotonic()
    pump(3.0)
startup_bytes = bytes(buf)
inputs = []  # (t, offset_at_write)
def send(b):
    os.write(fd, b); inputs.append((time.monotonic(), len(buf)))
X0, Y = 20, 15
if scen.startswith("drag"):
    os.write(fd, f"\x1b[<0;{X0};{Y}M".encode()); pump(1.0)
elif scen == "key-line":
    os.write(fd, b"o"); pump(1.0)
elif scen == "text-scroll":
    os.write(fd, b"m"); pump(1.5)
sp = sig_pid()
perf = None
if os.environ.get("PERF_OUT") and sp:
    # perf record on sig for the measured window (frame pointers are absent: DWARF unwinding).
    perf = subprocess.Popen(["perf", "record", "-q", "-F", os.environ.get("PERF_FREQ", "1999"), "--call-graph",
                             "dwarf,8192", "-p", str(sp), "-o", os.environ["PERF_OUT"]],
                            stdout=subprocess.DEVNULL, stderr=open(f"{out}/perf.err", "w"))
    pump(0.5)
c0 = proc_counters(sp) if sp else None
w0 = time.monotonic()
inputs.clear()
if scen == "drag-iso":
    for i in range(N):
        send(f"\x1b[<32;{X0 + 1 + (i % 2) * 7 + i % 5};{Y + i % 3}M".encode()); pump(0.7)
elif scen == "drag-stream":
    start = time.monotonic(); i = 0
    while time.monotonic() - start < 6.0:
        send(f"\x1b[<32;{10 + (i % 120)};{Y + (i // 120) % 5}M".encode()); i += 1
        nxt = start + i * 0.016
        pump(max(0, nxt - time.monotonic()))
    pump(1.0)
elif scen == "key-line":
    for i in range(N):
        send(b"abcdefghij"[i % 10:i % 10 + 1]); pump(0.3)
elif scen == "text-scroll":
    for i in range(N):
        send(b"\t" if i % 4 < 2 else b"\x1b[Z"); pump(0.3)
elif scen == "idle":
    pump(10.0)
elif scen == "anim":
    pump(6.0)
w1 = time.monotonic()
c1 = proc_counters(sp) if sp else None
if perf:
    perf.send_signal(signal.SIGINT)
    while perf.poll() is None: pump(0.1)
data = bytes(buf)
open(f"{out}/out.bin", "wb").write(data)
imgs = []
if proto == "sixel":
    for m in re.finditer(rb"\x1bP[0-9;]*q", data):
        e = data.find(b"\x1b\\", m.end()); imgs.append((m.start(), e + 2 if e >= 0 else len(data)))
elif proto == "kitty":
    for m in re.finditer(rb"\x1b_Ga=T", data):
        e = data.find(b"m=0", m.start()); e2 = data.find(b"\x1b\\", e) if e >= 0 else -1
        imgs.append((m.start(), e2 + 2 if e2 >= 0 else len(data)))
def at_time(off):
    for e, t in reads:
        if e > off: return t
    return None
img_t = [(s, e, at_time(s), at_time(e - 1), e - s) for s, e in imgs]
res = {"scenario": scen, "proto": proto, "wrap": WRAP or None, "fps": os.environ.get("FPS"),
       "input_fps": os.environ.get("INPUT_FPS"), "size": [cols, rows, cw, ch], "images": len(img_t)}
def stats(v):
    v = [x * 1000 for x in v if x is not None]
    if not v: return None
    v.sort()
    return {"n": len(v), "median_ms": round(statistics.median(v), 2), "p10": round(v[len(v) // 10], 2),
            "p90": round(v[min(len(v) - 1, (len(v) * 9) // 10)], 2), "min": round(v[0], 2), "max": round(v[-1], 2)}
if t_query is not None:
    first_after = next((t for e, t in reads if e > replied_at), None)
    first_img = img_t[0][3] if img_t else None
    res["startup_ms"] = {"exec_to_query": round(1000 * (t_query - t_exec), 2),
                         "replies_to_first_output": None if first_after is None else round(1000 * (first_after - t_replied), 2),
                         "exec_to_first_image_end": None if first_img is None else round(1000 * (first_img - t_exec), 2)}
if scen.startswith("drag"):
    first, last = [], []
    for t, off in inputs:
        nxt = next(((ts, te) for s, e, ts, te, n in img_t if s >= off and ts is not None and ts >= t), None)
        if nxt: first.append(nxt[0] - t); last.append(nxt[1] - t)
    res["input_to_image_start"] = stats(first); res["input_to_image_end"] = stats(last)
if scen in ("key-line", "text-scroll"):
    lat = []
    for t, off in inputs:
        nt = next((rt for e, rt in reads if e > off and rt >= t), None)
        lat.append(None if nt is None else nt - t)
    res["key_to_first_output"] = stats(lat)
win = [x for x in img_t if x[2] is not None and w0 <= x[2] <= w1]
if len(win) > 2:
    starts = [x[2] for x in win]
    gaps = [b - a for a, b in zip(starts, starts[1:])]
    res["image_interval"] = stats(gaps)
    res["image_bytes_median"] = statistics.median(x[4] for x in win)
    res["image_transfer"] = stats([te - ts for _, _, ts, te, _ in win if ts and te])
if c0 and c1:
    span = w1 - w0
    res["window_s"] = round(span, 2)
    res["sig_cpu_pct"] = round(100 * (c1[0] - c0[0]) / span, 2)
    res["sig_wakeups_per_s"] = round((c1[1] - c0[1]) / span, 1)
    res["sig_invol_per_s"] = round((c1[2] - c0[2]) / span, 1)
    res["sig_rss_mib"] = round(c1[3] / 1024, 1); res["sig_hwm_mib"] = round(c1[4] / 1024, 1)
    res["bytes_out_per_s"] = round((len(data) - len(startup_bytes)) / span)
if WRAP == "tmux":
    q = subprocess.run(["tmux", "-L", "r3", "display", "-p", "#{client_discarded} #{pid}"], env=env, capture_output=True, text=True).stdout.split()
    res["tmux_client_discarded"] = int(q[0]) if q else None
    if len(q) > 1:
        st = open(f"/proc/{q[1]}/stat").read().rsplit(")", 1)[1].split()
        res["tmux_server_cpu_s"] = (int(st[11]) + int(st[12])) / os.sysconf("SC_CLK_TCK")
    subprocess.run(["tmux", "-L", "r3", "kill-server"], env=env)
else:
    os.kill(pid, signal.SIGTERM)
time.sleep(0.5)
try: os.waitpid(pid, 0)
except ChildProcessError: pass
json.dump(res, open(f"{out}/result.json", "w"), indent=1)
print(json.dumps(res))
