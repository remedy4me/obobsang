"""Exercise first publication from the original UI on a fresh Xvfb + D-Bus.

Only disposable synthetic data and a numeric loopback WebDAV peer. The
peer holds all resources in memory and never resolves paths on disk.
"""
from contextlib import contextmanager
from hashlib import sha256
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from threading import Thread
import argparse
import json
import os
import re
import secrets
import subprocess
import tempfile
import time

from dejavu import compare, fixture
from renderer_desktop import Display, Run, check, seed, wait_for
from renderer_webdav_desktop import (INDEX, LATEST, ROOT, TIP, Peer, basic, catalogue,
                                     contents, fill_dialog)
from renderer_webdav_pull_desktop import LOCK, repository, verify_copy
from renderer_webdav_restore_desktop import focus, folder
from renderer_workspace_desktop import picker, snapshot


SOURCE = "选择要首次发布的加密仓库"
FORM = "首次发布 WebDAV 加密快照"
CONFIRM = "确认首次发布 WebDAV 加密快照"
PREVIEW = [("GET", path, 404) for path in (LATEST, INDEX, LOCK)]


def etag(data):
    return '"' + sha256(data).hexdigest() + '"'


class DAV(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def handle_resource(self):
        peer, path, method = self.server, self.path, self.command
        probe = re.fullmatch(ROOT + r"obobsang-check-[0-9a-f]{40}", path)
        collection = method == "MKCOL"
        check(path in peer.folders if collection else probe or path in peer.allowed, "scope")
        check(self.headers.get_all("Authorization") == [peer.accepted], "auth")
        check(peer.key not in self.headers.as_bytes(), "key in headers")
        lengths = self.headers.get_all("Content-Length", ["0"])
        check(len(lengths) == 1 and "Transfer-Encoding" not in self.headers, "framing")
        size = int(lengths[0])
        check(0 < size <= 65536 if method == "PUT" else size == 0, "size")
        body = self.rfile.read(size)
        check(len(body) == size and peer.key not in body, "payload")

        previous = peer.files.get(path)
        if method == "GET":
            return (404, b"") if previous is None else (200, previous)
        check(peer.writable, "unexpected write")
        check(path.rsplit("/", 1)[0] in peer.created, "missing parent")
        if collection:
            if path in peer.created:
                return 405, b""
            peer.created.add(path)
            return 201, b""

        # All snapshot resources must be created, never replaced. Only the
        # random probe and lock permit compare-and-swap or conditional deletion.
        absent = self.headers.get_all("If-None-Match", [])
        match = self.headers.get_all("If-Match", [])
        if method == "PUT" and absent == ["*"] and not match:
            if previous is not None:
                return 412, b""
        else:
            check((probe or path == LOCK) and not absent and len(match) == 1, "condition")
            if previous is None or match[0] != etag(previous):
                return 412, b""
        if method == "DELETE":
            del peer.files[path]
            return 204, b""
        peer.files[path] = body
        return (201 if previous is None else 204), b""

    def serve(self):
        try:
            status, data = self.handle_resource()
        except (RuntimeError, ValueError):
            self.server.events.append(("rejected", "", 400))
            self.send_error(400)
            return
        path = self.path if self.path in self.server.allowed | self.server.folders else "probe"
        self.server.events.append((self.command, path, status))
        self.send_response(status)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Connection", "close")
        if status == 200:
            self.send_header("ETag", etag(data))
            self.send_header("Content-Type", "application/octet-stream")
        self.end_headers()
        if data:
            self.wfile.write(data)

    do_GET = do_MKCOL = do_PUT = do_DELETE = serve


@contextmanager
def loopback(encrypted, user, password, key):
    with Peer(("127.0.0.1", 0), DAV) as peer:
        peer.events, peer.connections, peer.writable = [], 0, False
        peer.accepted, peer.key = basic(user, password), key.encode()
        peer.expected = {ROOT + name.as_posix(): data for name, data in encrypted.items()}
        peer.allowed = set(peer.expected) | {INDEX, LOCK}
        peer.folders = {str(parent) for p in peer.allowed for parent in Path(p).parents
                        if str(parent).startswith("/dav/")}
        peer.files, peer.created = {}, {"/dav"}
        peer.endpoint = f"http://127.0.0.1:{peer.server_port}/dav"
        worker = Thread(target=peer.serve_forever, daemon=True)
        worker.start()
        try:
            yield peer
        finally:
            peer.shutdown()
            worker.join()


def review(display, repo, peer, credentials):
    start = peer.connections
    fill_dialog(display, SOURCE, (), steps=8)
    # Retry may open at the last selected directory. Move away first so
    # inotify observes a new read of the actual fixture bookmark.
    display.key("Alt_L", "2")
    time.sleep(.4)
    folder(display, SOURCE, repo, "1")
    xid = focus(display, FORM)
    symbols = {":": ("Shift_L", "semicolon"), "/": ("slash",), ".": ("period",), "=": ("equal",)}
    for i, text in enumerate((peer.endpoint, "synthetic", *credentials)):
        check(picker(FORM) == xid, "First-publication form changed during input")
        if i:
            display.key("Tab")
        for char in text:
            display.key(*symbols.get(char, (char,)))
    check(picker(FORM) == xid and peer.connections == start, "Contact before preview")
    display.key("Return")
    wait_for(lambda: picker(FORM) != xid, "First-publication form did not close")
    if not peer.files:
        focus(display, CONFIRM)
        check(peer.events[start:] == PREVIEW and peer.connections == len(peer.events)
              and not peer.files and peer.created == {"/dav"},
              "Preview must only read the reference, catalogue and lock")
    return start


def respond(display, peer, *, cancel=False):
    check(picker(CONFIRM), "Missing the separate publication confirmation")
    if cancel:
        display.key("Escape")
    else:
        display.key("Tab")  # Initial focus is Cancel, not Publish.
        time.sleep(.15)
        peer.writable = True
        display.key("space")
    wait_for(lambda: not picker(CONFIRM), "Publication confirmation did not close")
    display.focus()


def refused(display, peer, start, previous):
    wait_for(lambda: len(peer.events) > start, "No read of the competing reference")
    display.focus()
    events = peer.events[start:]
    check(not picker(CONFIRM) and peer.files == previous and peer.connections == len(peer.events)
          and events[0] == ("GET", LATEST, 200)
          and all(e in [("GET", LATEST, 200), ("GET", INDEX, 200), ("GET", LOCK, 404)]
                  for e in events), "Existing publication was not refused read-only")


def published(peer):
    check(peer.connections == len(peer.events) and all(isinstance(e, tuple) and e[2] != 400
                                                      for e in peer.events), "Invalid DAV request")
    probe = [(m, code) for m, name, code in peer.events if name == "probe"]
    check(probe == [("PUT", 201), ("GET", 200), ("PUT", 412), ("PUT", 412),
                    ("DELETE", 412), ("GET", 200), ("GET", 200), ("DELETE", 204)],
          "Expected conditional write and delete checks with probe cleanup")
    writes = [(m, name, code) for m, name, code in peer.events
              if m in ("PUT", "DELETE") and name != "probe"]
    check(writes[0] == ("PUT", LOCK, 201)
          and writes[-3:] == [("PUT", LATEST, 201), ("PUT", INDEX, 201), ("DELETE", LOCK, 204)]
          and set(peer.files) == set(peer.expected) | {INDEX}
          and all(peer.files[name] == value for name, value in peer.expected.items()),
          "Published bytes, order or lock cleanup differed from the synthetic snapshot")


def readback(cli, root, peer, credentials, encrypted, expected):
    user, password, key = credentials
    config = dict(endpoint=peer.endpoint, directory="synthetic", username=user,
                  password=password, key=key)
    copy = root / "downloaded"
    result = subprocess.run([cli, "webdav-pull", copy], input=(json.dumps(config) + "\n").encode(),
                            capture_output=True, timeout=30)
    check(result.returncode == 0 and not any(s.encode() in result.stdout + result.stderr
                                             for s in (*credentials, peer.endpoint, peer.accepted[6:])),
          "Could not safely read back the newly published snapshot")
    head = json.loads(result.stdout)
    check(head["latest"].encode() == peer.expected[LATEST] and head["catalog_current"]
          and head["indexes"] == 1, "Incomplete published catalogue")
    verify_copy(cli, root, copy, encrypted, expected, key)


def exercise(app, cli):
    source, data = app.root / "source", app.root / "fixture"
    seed(source)
    original = snapshot(source)
    expected = fixture(data, False)
    repo = app.root / ("obobsang-webdav-" + secrets.token_hex(16))
    credentials = ("test" + secrets.token_hex(5), secrets.token_hex(12), secrets.token_hex(21) + "0=")
    repository(cli, credentials[-1], "repo-create", data, repo)
    encrypted = snapshot(repo)
    other = app.root / "other"
    other.mkdir()
    gtk = app.root / "config/gtk-3.0"
    gtk.mkdir(parents=True)
    (gtk / "bookmarks").write_text(repo.as_uri() + "\n" + other.as_uri() + "\n", encoding="utf-8")
    (gtk / "settings.ini").write_text(
        "[Settings]\ngtk-dialogs-use-header=false\ngtk-alternative-button-order=false\n",
        encoding="utf-8")

    app.start(importing=True)
    d = app.display
    d.click(65, 100)
    app.until("API /api/filetree/listDocTreeRange 0")
    time.sleep(.7)
    d.click(149, 130)
    app.until("API /api/filetree/getDoc 0")
    time.sleep(1)
    before = contents(app)
    with loopback(encrypted, *credentials) as peer:
        first = peer.endpoint
        review(d, repo, peer, credentials)
        respond(d, peer, cancel=True)
        check(peer.events == PREVIEW and not peer.files and peer.created == {"/dav"},
              "Cancellation wrote to the remote")
        print("Cancelled after a GET-only preview", flush=True)

        review(d, repo, peer, credentials)
        # Simulate another publisher committing between review and consent.
        peer.files.update({LATEST: TIP.encode(), INDEX: catalogue()})
        previous, start = peer.files.copy(), len(peer.events)
        respond(d, peer)
        refused(d, peer, start, previous)
        print("A competing reference stopped the confirmed publication before any write", flush=True)

    with loopback(encrypted, *credentials) as peer:
        review(d, repo, peer, credentials)
        respond(d, peer)
        wait_for(lambda: ("DELETE", LOCK, 204) in peer.events, "No publication lease cleanup")
        peer.writable = False
        published(peer)
        previous = peer.files.copy()
        start = review(d, repo, peer, credentials)
        refused(d, peer, start, previous)
        d.click(1099, 20)
        check(app.p.wait(12) == 0, "Could not close the app after publication")
        check(peer.files == previous, "A second publication changed the remote")
        readback(cli, app.root, peer, credentials, encrypted, expected)
    check(contents(app) == before and snapshot(source) == original and snapshot(repo) == encrypted,
          "Publication changed live notes, import source or encrypted repository")
    compare(data, expected)
    app.check_data("Daily notes.")
    for path in [app.log, *app.profile.glob("*.json"), *app.profile.glob("*.sqlite*")]:
        raw = path.read_bytes()
        check(not any(v.encode() in raw for v in (*credentials, first, peer.endpoint, peer.accepted[6:])),
              "Publication secrets in logs or profile")
    print("Verified first-only publication, conditional writes, clean release and exact read-back", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--cli", required=True, type=Path)
    parser.add_argument("--private-display", required=True)
    args = parser.parse_args()
    display = Display(args.private_display)
    with tempfile.TemporaryDirectory(prefix="obobsang", dir="/tmp") as tmp:
        os.environ.update(HOME=tmp, XDG_STATE_HOME=tmp + "/state", GTK_USE_PORTAL="0",
                          GTK_CSD="0", GSETTINGS_BACKEND="memory")
        os.environ.pop("APPIMAGE", None)
        app = Run(display, Path(tmp), args.binary.resolve(), None, "webdav-publish")
        try:
            exercise(app, args.cli.resolve())
        finally:
            app.stop()


if __name__ == "__main__":
    main()
