#!/usr/bin/env python3
"""The web server of engines.sh: serves tests/pages on 127.0.0.1, and a few answers of its own.

    serve.py PAGES GUESTS PORT_FILE LOG

Writes the port it listens on to PORT_FILE and one line per request to LOG (the monotonic time
and the path), so the tests can count loads. Besides the files in PAGES:

    /guests/NAME       the file NAME in GUESTS (Wasm apps)
    /attachment/NAME   the same file as an attachment (a download)
    /count.html        a page whose title is "load N", N counting the requests for it
    /ua.html           a page that puts the User-Agent header of its request and what its script
                       sees as navigator.userAgent in its address: #["header","script"]
    /cached.html       a page with an ETag and Cache-Control: max-age=0, must-revalidate, which
                       loads /cached.js, served the same way; a request with If-None-Match is
                       answered 304 and logged as "GET <path> conditional" (others as "GET <path>")
    /pic/...           the hints scenario's pictures (engines.sh hints): /pic/start.html sets the
                       cookie sid=s3cret and shows two pictures; /pic/secret.png is PIC (64 x 48),
                       only with that cookie (403 without); /pic/photo.jpg is a 48 x 32 JPEG
    /slow.html?s=N     a page that answers after N seconds
    /hold.png          an image held for a minute, or until the client gives up
    /auth/TAG          wants HTTP basic credentials user:secret (realm "sig test"): with them a
                       page that reports /said/TAG/auth/ok, without them a 401
    /coexist.html      coexist.sh's page: its title, background and link depend on the Host
                       header (127.0.0.N); a script reports what is typed into its field as
                       GET /typed/HOST/VALUE
    /dl/...            the downloads scenario's (engines.sh downloads): /dl/start.html sets the
                       cookie sid=s3cret (HttpOnly, host-only) and shows a page of download
                       links; /dl/secret.bin is an attachment only with that cookie (403
                       without); /dl/again redirects to it; /dl/away redirects to 127.0.0.2,
                       whose /dl/echo is an attachment holding the Cookie header it got (or
                       "none"); /dl/archive.zip is a zip with no name; /dl/plain.txt is text;
                       /dl/private.html is an HTML page only with that cookie (page.save);
                       /dl/slow.bin sends 64 KiB every half second of 16 MiB, and /dl/slow.html
                       is a page that does the same (page.save while it loads); /dl/to-private
                       redirects to /dl/private.html; /dl/pic.png is a picture (PIC below);
                       /dl/frame.html is the start page's frame, a download link to plain.txt;
                       /dl/notes.txt is text sent as an attachment, its header holding a
                       byte outside ASCII

SERVE_BIND (default 127.0.0.1) and SERVE_PORT (default: any) choose the address.
"""

import http.server
import json
import os
import sys
import threading
import time
import urllib.parse
import zlib

pages, guests, port_file, log_file = sys.argv[1:5]
lock = threading.Lock()
counts = {}


class Handler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=pages, **kwargs)

    def log_message(self, *args):
        pass

    def page(self, body):
        data = body.encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        url = urllib.parse.urlsplit(self.path)
        query = urllib.parse.parse_qs(url.query)
        with lock:
            counts[url.path] = counts.get(url.path, 0) + 1
            count = counts[url.path]
            cached = url.path in ("/cached.html", "/cached.js")
            conditional = cached and "If-None-Match" in self.headers
            with open(log_file, "a") as log:
                log.write(f"{time.monotonic():.6f} GET {url.path}"
                          f"{' conditional' if conditional else ''}\n")
        if cached:
            etag = '"cached-1"'
            if self.headers.get("If-None-Match") == etag:
                self.send_response(304)
                self.send_header("ETag", etag)
                self.send_header("Cache-Control", "max-age=0, must-revalidate")
                self.end_headers()
                return
            if url.path == "/cached.js":
                data, kind = b"document.title = 'cached';\n", "text/javascript"
            else:
                data = (b"<!DOCTYPE html><meta charset=utf-8><title>cached</title><h1>Cached</h1>"
                        b"<script src=/cached.js></script>")
                kind = "text/html; charset=utf-8"
            self.send_response(200)
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("ETag", etag)
            self.send_header("Cache-Control", "max-age=0, must-revalidate")
            self.end_headers()
            self.wfile.write(data)
        elif url.path == "/count.html":
            self.page(f"<!DOCTYPE html><meta charset=utf-8><title>load {count}</title>"
                      f"<h1>Load {count}</h1><p>This page counts its loads.</p>")
        elif url.path == "/ua.html":
            header = json.dumps(self.headers.get("User-Agent", ""))
            self.page("<!DOCTYPE html><meta charset=utf-8><title>user agent</title><script>"
                      f"history.replaceState(null, '', '#' + JSON.stringify([{header}, "
                      "navigator.userAgent]));</script>")
        elif url.path == "/coexist.html":
            host = self.headers.get("Host", "?").split(":")[0]
            colour = {"127.0.0.1": "#d9ecff", "127.0.0.2": "#d9ffd9", "127.0.0.3": "#fff2c2",
                      "127.0.0.4": "#f0d9ff", "127.0.0.5": "#ffe0c2"}.get(host, "#ffffff")
            port = self.headers.get("Host", "").partition(":")[2]
            self.page(f"""<!DOCTYPE html><meta charset=utf-8><title>coexist@{host}</title>
<body style="margin:0;background:{colour};font:24px sans-serif">
<input id=field autocomplete=off style="position:absolute;left:20px;top:20px;width:300px;height:30px;font-size:20px">
<a href="http://127.0.0.2:{port}/coexist.html?from={host}" style="position:absolute;left:20px;top:100px;width:500px;height:60px;display:block;background:#c33;color:#fff">link to 127.0.0.2</a>
<p style="position:absolute;left:20px;top:200px">page of {host}</p>
<script>document.getElementById('field').addEventListener('input', e => fetch('/typed/' + location.hostname + '/' + encodeURIComponent(e.target.value)));</script>""")
        elif url.path.startswith("/auth/"):
            tag = url.path.removeprefix("/auth/")
            if self.headers.get("Authorization", "") == "Basic dXNlcjpzZWNyZXQ=":
                self.page("<!DOCTYPE html><meta charset=utf-8><title>auth ok</title>"
                          # Servo keeps the credentials in the page's address, and fetch()
                          # refuses an address with credentials: report by the origin.
                          f"<script>fetch(location.origin + '/said/{tag}/auth/ok')</script>")
            else:
                data = b"<!DOCTYPE html><title>auth denied</title>denied"
                self.send_response(401)
                self.send_header("WWW-Authenticate", 'Basic realm="sig test"')
                self.send_header("Content-Type", "text/html")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
        elif url.path == "/slow.html":
            time.sleep(float(query.get("s", ["3"])[0]))
            self.page("<!DOCTYPE html><meta charset=utf-8><title>slow</title>"
                      "<h1>A slow answer</h1>")
        elif url.path.startswith("/guests/"):
            name = url.path.removeprefix("/guests/")
            try:
                data = open(f"{guests}/{name}", "rb").read() if "/" not in name else None
            except OSError:
                data = None
            if data is None:
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Type", "application/wasm")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
        elif url.path.startswith("/attachment/"):
            # A file every engine must save rather than show (the files of GUESTS).
            name = url.path.removeprefix("/attachment/")
            try:
                data = open(f"{guests}/{name}", "rb").read() if "/" not in name else None
            except OSError:
                data = None
            if data is None:
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Disposition", f'attachment; filename="{name}"')
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
        elif url.path.startswith("/dl/"):
            self.downloads(url.path.removeprefix("/dl/"))
        elif url.path.startswith("/pic/"):
            self.pictures(url.path.removeprefix("/pic/"))
        elif url.path == "/hold.png":
            # Nothing is sent, so the document stays loading; a client that gives up closes
            # the connection and the write below fails.
            for _ in range(600):
                time.sleep(0.1)
            try:
                self.send_error(404)
            except OSError:
                pass
        else:
            super().do_GET()


    def blob(self, data, content_type, name=None, headers=()):
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        if name:
            self.send_header("Content-Disposition", f'attachment; filename="{name}"')
        for header in headers:
            self.send_header(*header)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)

    def redirect(self, location):
        self.send_response(302)
        self.send_header("Location", location)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def pictures(self, name):
        cookie = self.headers.get("Cookie")
        if name == "start.html":
            data = open(f"{pages}/pictures.html", "rb").read()
            self.blob(data, "text/html; charset=utf-8",
                      headers=[("Set-Cookie", "sid=s3cret; HttpOnly; Path=/; SameSite=Lax")])
        elif name == "secret.png":
            # PIC, only with the page's cookie: a copy of it needs the engine's cookies.
            if cookie and "sid=s3cret" in cookie:
                self.blob(PIC, "image/png")
            else:
                self.send_error(403)
        elif name == "photo.jpg":
            self.blob(open(f"{pages}/../fixtures/photo.jpg", "rb").read(), "image/jpeg")
        else:
            self.send_error(404)

    def downloads(self, name):
        cookie = self.headers.get("Cookie")
        port = self.server.server_address[1]
        if name == "start.html":
            data = open(f"{pages}/downloads.html", "rb").read()
            self.blob(data, "text/html; charset=utf-8",
                      headers=[("Set-Cookie", "sid=s3cret; HttpOnly; Path=/; SameSite=Lax")])
        elif name == "secret.bin":
            if cookie and "sid=s3cret" in cookie:
                self.blob(b"secret bytes for a logged-in user\n", "application/octet-stream",
                          "secret.bin")
            else:
                self.send_error(403)
        elif name == "private.html":
            # A page, not an attachment: page.save of it needs the cookie too.
            if cookie and "sid=s3cret" in cookie:
                self.blob(b"<p>private page for a logged-in user</p>\n", "text/html; charset=utf-8")
            else:
                self.send_error(403)
        elif name == "again":
            self.redirect("/dl/secret.bin")
        elif name == "to-private":
            self.redirect("/dl/private.html")
        elif name == "pic.png":
            self.blob(PIC, "image/png")
        elif name == "frame.html":
            self.blob(b'<!DOCTYPE html><meta charset=utf-8><style>body{margin:0}a{display:block;'
                      b'height:50px;background:#c63;color:#fff;font:20px sans-serif;line-height:50px}'
                      b'</style><a href="/dl/plain.txt" download="framed.txt">a download link in a'
                      b' frame</a>', "text/html; charset=utf-8")
        elif name == "slow.html":
            chunk = b"<!--" + b"x" * (64 * 1024 - 7) + b"-->\n"
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(64 + 256 * len(chunk)))
            self.end_headers()
            try:
                self.wfile.write(b"<!DOCTYPE html><title>slow</title><p>a slow page</p>".ljust(64))
                for _ in range(256):
                    self.wfile.write(chunk)
                    self.wfile.flush()
                    time.sleep(0.5)
            except OSError:
                pass
        elif name == "away":
            self.redirect(f"http://127.0.0.2:{port}/dl/echo")
        elif name == "echo":
            self.blob((cookie or "none").encode(), "application/octet-stream", "echo.txt")
        elif name == "archive.zip":
            # An empty zip: the end-of-central-directory record alone.
            self.blob(b"PK\x05\x06" + bytes(18), "application/zip")
        elif name == "notes.txt":
            # A byte outside ASCII in the header (http.server sends Latin-1), as sites that
            # write a file name raw do: it is an attachment all the same.
            disposition = 'attachment; filename="notes.txt"; x-note="r\u00e4tt"'
            self.blob(b"notes sent as an attachment\n", "text/plain; charset=utf-8",
                      headers=[("Content-Disposition", disposition)])
        elif name == "plain.txt":
            self.blob(b"plain text the page names\n", "text/plain; charset=utf-8")
        elif name == "slow.bin":
            chunk, total = bytes(64 * 1024), 16 * 1024 * 1024
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Disposition", 'attachment; filename="slow.bin"')
            self.send_header("Content-Length", str(total))
            self.end_headers()
            try:
                for _ in range(total // len(chunk)):
                    self.wfile.write(chunk)
                    self.wfile.flush()
                    time.sleep(0.5)
            except OSError:
                pass
        else:
            self.send_error(404)


def png(width, height, rgb):
    """A PNG of one colour."""
    def chunk(kind, data):
        body = kind + data
        return len(data).to_bytes(4, "big") + body + zlib.crc32(body).to_bytes(4, "big")
    rows = b"".join(b"\0" + bytes(rgb) * width for _ in range(height))
    header = width.to_bytes(4, "big") + height.to_bytes(4, "big") + bytes([8, 2, 0, 0, 0])
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows))
            + chunk(b"IEND", b""))


# /dl/pic.png; engines.sh compares a saved copy with it (written next to the port file).
PIC = png(64, 48, (40, 120, 200))
with open(os.path.join(os.path.dirname(os.path.abspath(port_file)), "pic.png"), "wb") as f:
    f.write(PIC)

server = http.server.ThreadingHTTPServer(
    (os.environ.get("SERVE_BIND", "127.0.0.1"), int(os.environ.get("SERVE_PORT", "0"))), Handler)
server.daemon_threads = True
with open(port_file, "w") as f:
    f.write(str(server.server_address[1]))
server.serve_forever()
