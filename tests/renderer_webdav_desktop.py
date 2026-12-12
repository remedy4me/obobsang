"""Drive the original WebDAV menu and GTK dialog on a private Xvfb + D-Bus.

Only an ephemeral numeric loopback peer and disposable credentials are used.
No clipboard, real server, workspace settings, repository key or uploads.
"""
from base64 import b64encode
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from threading import Thread
import argparse
import ctypes as C
import json
import os
import secrets
import tempfile
import time

from renderer_desktop import Display, Run, check, seed, wait_for, windows
from renderer_workspace_desktop import picker, snapshot


TITLE = "只读检查 WebDAV 快照"
ROOT = "/dav/synthetic/siyuan/repo/"
LATEST = ROOT + "refs/latest"
INDEX = ROOT + "indexes-v2.json"
TIP = "a7" * 20


def catalogue():
    # One small, uncompressed Zstandard block, as consumed by DejaVu.
    # Single segment, one-byte content size, last block set. No extra package.
    data = json.dumps({"indexes": [{"id": TIP}]}).encode()
    return b"\x28\xb5\x2f\xfd\x20" + bytes([len(data)]) + (
        (len(data) << 3) | 1).to_bytes(3, "little") + data


def basic(user, password):
    return "Basic " + b64encode(f"{user}:{password}".encode()).decode()


class Peer(HTTPServer):
    def get_request(self):
        sock, address = super().get_request()
        self.connections += 1
        sock.settimeout(4)
        return sock, address

    def handle_error(self, request, client_address):
        # No request line, headers, response or traceback in CI logs.
        self.events.append("transport failure")


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def parse_request(self):
        if not super().parse_request():
            self.server.events.append("invalid request")
            return False
        if (self.command != "GET" or self.path not in (LATEST, INDEX)
                or self.headers.get("Content-Length", "0") != "0"
                or "Transfer-Encoding" in self.headers):
            self.server.events.append("unexpected method, path or body")
            self.send_error(405)
            return False
        return True

    def do_GET(self):
        # Retain only outcomes, never captured credentials or request bodies.
        auth = self.headers.get_all("Authorization", [])
        if auth == [self.server.accepted]:
            status = 200
            payload = TIP.encode() if self.path == LATEST else catalogue()
            outcome = "reference" if self.path == LATEST else "catalogue"
        else:
            status, payload = 401, b""
            outcome = ("denied" if self.path == LATEST and auth == [self.server.rejected]
                       else "unexpected credentials")
        self.send_response(status)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(len(payload)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(payload)
        self.server.events.append(outcome)


@contextmanager
def loopback(user, password, wrong):
    with Peer(("127.0.0.1", 0), Handler) as server:
        server.events = []
        server.connections = 0
        server.accepted = basic(user, password)
        server.rejected = basic(user, wrong)
        worker = Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield server
        finally:
            server.shutdown()
            worker.join()


def fill_dialog(display, title, fields, *, steps):
    # Leaving the pointer over the file tree puts it inside the main menu
    # when it opens. SiYuan's mouseover handler then replaces the keyboard
    # selection. Focus the open note as in the backup/export desktop tests,
    # then park the pointer clear of both menu columns before each attempt.
    display.click(454, 265)
    display.fake.XTestFakeMotionEvent(display.d, 0, 870, 620, 0)
    display.sync()
    time.sleep(.35)
    display.key("Alt_L", "backslash")
    time.sleep(.6)
    # Settings -> Panels -> Workspaces -> Import, Create, Recovery, Backup,
    # Export, WebDAV check, WebDAV download.
    for key in ("Down", "Down", "Right", *("Down",) * steps, "Return"):
        display.key(key)
        time.sleep(.12)
    try:
        xid = wait_for(lambda: picker(title), "Native WebDAV dialog did not appear")
    except TimeoutError:
        # Distinguish an unmapped dialog from an absent one. No raw titles,
        # logs or screenshots: these checks also run on a credential retry.
        tree = windows().splitlines()
        print("WebDAV prompt timeout: expected title present =", any(title in row for row in tree),
              "WebDAV windows =", sum("WebDAV" in row for row in tree),
              "app present =", any('"obobsang"' in row for row in tree), flush=True)
        raise
    display.x.XSetInputFocus(display.d, C.c_ulong(xid), 2, 0)
    display.sync()
    time.sleep(.35)
    symbols = {":": ("Shift_L", "semicolon"), "/": ("slash",), ".": ("period",), "=": ("equal",)}
    for i, text in enumerate(fields):
        check(picker(title) == xid, "WebDAV dialog closed while entering test data")
        if i:
            display.key("Tab")
        for char in text:
            display.key(*symbols.get(char, (char,)))
    check(picker(title) == xid, "WebDAV dialog closed before confirmation")


def prompt(display, fields, server, *, cancel=False):
    before = server.connections
    fill_dialog(display, TITLE, fields, steps=5)
    check(server.connections == before, "WebDAV connected before explicit confirmation")
    display.key("Escape" if cancel else "Return")
    wait_for(lambda: not picker(TITLE), "Native WebDAV dialog did not close")
    display.focus()


def contents(app):
    return [app.rows("notes", "SELECT * FROM " + table + " ORDER BY rowid")
            for table in ("books", "notes", "history", "resources", "attachments")]


def exercise(app):
    source = app.root / "source"
    document = seed(source)
    original = snapshot(source)
    app.start(importing=True)
    app.display.click(65, 100)
    app.until("API /api/filetree/listDocTreeRange 0")
    time.sleep(.7)
    app.display.click(149, 130)
    app.until("API /api/filetree/getDoc 0")
    time.sleep(1)
    check(app.rows("notes", "SELECT source_id FROM notes") == [(document.stem,)],
          "Expected the synthetic note in the active profile")
    before = contents(app)
    user = "test" + secrets.token_hex(5)
    password, wrong = secrets.token_hex(12), secrets.token_hex(12)
    with loopback(user, password, wrong) as server:
        endpoint = f"http://127.0.0.1:{server.server_port}/dav"
        fields = (endpoint, "synthetic", user)
        prompt(app.display, (*fields, password), server, cancel=True)
        check(not server.connections and not server.events, "Cancel contacted WebDAV")
        print("Cancelled a populated native dialog without connecting", flush=True)

        prompt(app.display, (*fields, wrong), server)
        wait_for(lambda: server.events, "Missing WebDAV authentication attempt")
        check(server.events == ["denied"], "Expected one GET rejected with HTTP 401")
        print("HTTP 401 stopped the check before the catalogue", flush=True)

        prompt(app.display, (*fields, password), server)
        wait_for(lambda: len(server.events) >= 3, "Missing WebDAV snapshot reads")
        app.display.click(1099, 20)
        check(app.p.wait(12) == 0, "Could not close the app after the WebDAV check")
    check(server.connections == 3 and server.events == ["denied", "reference", "catalogue"],
          "Unexpected requests: only authenticated, bodyless snapshot GETs are allowed")
    check(contents(app) == before and snapshot(source) == original,
          "WebDAV modified the notes database or the source directory")
    app.check_data("Daily notes.")
    # Check the application log and the disposable profile's settings/databases,
    # including SQLite sidecars, without printing any matched value.
    sensitive = [user, password, wrong, endpoint, server.accepted[6:], server.rejected[6:]]
    for path in [app.log, *app.profile.glob("*.json"), *app.profile.glob("*.sqlite*")]:
        data = path.read_bytes()
        check(not any(value.encode() in data for value in sensitive),
              "WebDAV connection details found in logs or local application data")
    print("Authenticated retry read only the reference and catalogue; notes unchanged", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--private-display", required=True)
    args = parser.parse_args()
    display = Display(args.private_display)
    with tempfile.TemporaryDirectory(prefix="obobsang", dir="/tmp") as tmp:
        os.environ.update(HOME=tmp, XDG_STATE_HOME=tmp + "/state", GTK_USE_PORTAL="0",
                          GTK_CSD="0", GSETTINGS_BACKEND="memory")
        os.environ.pop("APPIMAGE", None)
        app = Run(display, Path(tmp), args.binary.resolve(), None, "webdav")
        try:
            exercise(app)
        finally:
            app.stop()


if __name__ == "__main__":
    main()
