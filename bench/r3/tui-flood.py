#!/usr/bin/env python3
"""A megabyte of random terminal input into `sig --tui` with the default keys, as
apps/sighurt-browser/tests/tui.rs's `random_input` makes it (the same generator and seed), from a
fake terminal on a private pty: how fast sig takes it, and how that changes as the input opens
tabs (`?` and F1 open sig://help). The port lane saw about 20 KiB/s once hundreds of tabs were
open (17 November 2026).

  tui-flood.py SIG OUT [SEED] [BYTES]

Writes the input in 4 KiB pieces, as fast as sig reads it, and every 64 KiB records the time
and the number of tabs (from the diagnostics report, SIGUSR1). PERF_AT=N, PERF_OUT=FILE: a
perf profile of sig while it takes the 64 KiB block after the first one with N or more tabs.
Gives up after LIMIT seconds (default 600). Prints a JSON summary; raw output in OUT.
"""
import fcntl, json, os, pty, select, shutil, signal, struct, subprocess, sys, termios, time

sig, out = sys.argv[1:3]
seed = int(sys.argv[3], 0) if len(sys.argv) > 3 else 0x5EED
size = int(sys.argv[4]) if len(sys.argv) > 4 else 1 << 20
limit = float(os.environ.get("LIMIT", "600"))
MASK = (1 << 64) - 1


class Random:
    def __init__(self, seed):
        self.s = seed

    def next(self):
        s = self.s
        s ^= (s << 13) & MASK
        s ^= s >> 7
        s ^= (s << 17) & MASK
        self.s = s
        return s

    def below(self, n):
        return self.next() % n


def random_input(seed, size):
    r = Random(seed)
    out = bytearray()
    while len(out) < size:
        k = r.below(10)
        if k <= 2:
            for _ in range(r.below(12)):
                b = 0x20 + r.below(0x5F)
                out.append(ord("p") if b == ord("q") else b)
        elif k == 3:
            out += ["å", "ä", "ö", "→", "😀", "‮"][r.below(6)].encode()
        elif k == 4:
            c = r.below(32)
            out.append(0x04 if c == 0x03 else c)
        elif k == 5:
            params = ";".join(str(r.below(300)) for _ in range(r.below(4)))
            finals = b"ABCDEFGHJKPQRSZ~mnhlu"
            fin = finals[r.below(len(finals))]
            if fin in b"u~" and (params.startswith("99") or params.startswith("27")):
                params = "1" + params
            out += f"\x1b[{params}".encode()
            out.append(fin)
        elif k == 6:
            out += ("\x1b[<%d;%d;%d%s" % (r.below(70), r.below(120), r.below(40), "M" if r.below(2) == 0 else "m")).encode()
        elif k == 7:
            out += ["\x1bOP", "\x1bOA", "\x1b", "\x1b[", "\x1b[<", "\x1b]52;c;", "\x1bP"][r.below(7)].encode()
        elif k == 8:
            body = bytes(0x20 + r.below(0x5F) for _ in range(r.below(64)))
            start, end = [(b"\x1b]0;", b"\x07"), (b"\x1bP1+r", b"\x1b\\"), (b"\x1b[200~", b"\x1b[201~"), (b"\x1b_G", b"\x1b\\")][r.below(4)]
            out += start + body + end
        else:
            out.append(0x80 + r.below(0x80))
    return bytes(out)


data = random_input(seed, size)
shutil.rmtree(out, ignore_errors=True)
os.makedirs(f"{out}/config/sighurt")
env = {k: v for k, v in os.environ.items() if k not in ("TMUX", "WAYLAND_DISPLAY", "DISPLAY", "SIG_DIAG")}
for k in ("CONFIG", "STATE", "DATA", "CACHE"):
    env[f"XDG_{k}_HOME"] = f"{out}/{k.lower()}"
env["HOME"] = f"{out}/home"
os.makedirs(env["HOME"])
env["TERM"] = "xterm-256color"
env["SIG_NO_RESTART"] = "1"  # sig's crash supervisor off: the pid started is measured (docs/rewrite/recover-2026-11-29.md)
open(f"{out}/config/sighurt/config.toml", "w").write(
    'version = 1\n[engines]\ndefault = "demo"\n[routing.demo]\nschemes = ["demo"]\n')
diag = f"{out}/diag.json"
pid, fd = pty.fork()
if pid == 0:
    os.dup2(os.open(f"{out}/stderr", os.O_WRONLY | os.O_CREAT, 0o644), 2)
    os.execve(sig, [sig, "--tui", "--diagnostics", diag, "demo://pattern"], env)
cols, rows, cw, ch = 100, 30, 10, 20
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, cols * cw, rows * ch))
fcntl.fcntl(fd, fcntl.F_SETFL, fcntl.fcntl(fd, fcntl.F_GETFL) | os.O_NONBLOCK)
got = bytearray()


def drain():
    while True:
        try:
            d = os.read(fd, 1 << 20)
        except (BlockingIOError, OSError):
            return
        if not d:
            return
        got.extend(d)


t0 = time.monotonic()
while b"\x1b[c" not in got and time.monotonic() - t0 < 30:
    select.select([fd], [], [], 0.05)
    drain()
os.write(fd, f"\x1b[6;{ch};{cw}t\x1b[?62;4c".encode())
time.sleep(2)
drain()


def tabs():
    before = os.stat(diag).st_mtime_ns if os.path.exists(diag) else 0
    os.kill(pid, signal.SIGUSR1)
    end = time.monotonic() + 30
    while time.monotonic() < end:
        drain()
        if os.path.exists(diag) and os.stat(diag).st_mtime_ns != before:
            try:
                return len(json.load(open(diag)).get("tabs", []))
            except ValueError:
                pass
        time.sleep(0.02)
    return None


perf_at = int(os.environ.get("PERF_AT", "-1"))
perf = None
marks = []  # (bytes written, seconds, tabs)
start = time.monotonic()
off = 0
block_end = 64 << 10
while off < len(data) and time.monotonic() - start < limit:
    piece = data[off:off + 4096]
    try:
        n = os.write(fd, piece)
        off += n
    except BlockingIOError:
        r, w, _ = select.select([fd], [fd], [], 0.5)
    drain()
    if off >= block_end or off >= len(data):
        n_tabs = tabs()
        marks.append((off, round(time.monotonic() - start, 3), n_tabs))
        if perf:
            perf.send_signal(signal.SIGINT)
            perf.wait()
            perf = None
            perf_at = -1
        if perf_at >= 0 and n_tabs is not None and n_tabs >= perf_at and os.environ.get("PERF_OUT"):
            perf = subprocess.Popen(["perf", "record", "-q", "-F", "1999", "--call-graph", "dwarf,8192", "-p", str(pid),
                                     "-o", os.environ["PERF_OUT"]], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            time.sleep(0.3)
        block_end += 64 << 10
rates = []
for (a, ta, _), (b, tb, n) in zip([(0, 0, 0)] + marks, marks):
    rates.append({"tabs": n, "kib_per_s": round((b - a) / 1024 / max(tb - ta, 1e-6), 1)})
res = {"bytes": off, "seconds": round(time.monotonic() - start, 2), "marks": marks, "rates": rates}
os.kill(pid, signal.SIGKILL)
os.waitpid(pid, 0)
json.dump(res, open(f"{out}/result.json", "w"), indent=1)
print(json.dumps(res))
