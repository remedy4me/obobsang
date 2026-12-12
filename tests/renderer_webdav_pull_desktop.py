"""Download a synthetic DejaVu snapshot via the original menu on private Xvfb.

Use a debug renderer, obobsang-cli and a disposable D-Bus session. No real
credentials, WebDAV account, clipboard or user workspace are involved.
"""
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from threading import Thread
import argparse
import os
import re
import secrets
import subprocess
import tempfile
import time

from dejavu import compare, fixture
from renderer_desktop import Display, Run, check, seed, wait_for
from renderer_webdav_desktop import INDEX, LATEST, ROOT, TIP, Peer, basic, catalogue, contents, fill_dialog
from renderer_workspace_desktop import choose, snapshot


DIALOG = "下载 WebDAV 加密快照"
FOLDER = "选择 WebDAV 加密副本的保存目录"
LOCK = ROOT + "lock-sync"


def repository(cli, key, command, source, target, *, reject=False):
    result = subprocess.run([cli, command, source, target], input=(key + "\n").encode(),
                            capture_output=True, timeout=30)
    check(key.encode() not in result.stdout + result.stderr, "CLI printed a repository key")
    check((result.returncode != 0) == reject, "Unexpected result from " + command)


class Download(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        peer = self.server
        if (self.path not in peer.files
                or self.headers.get_all("Authorization") != [peer.accepted]
                or self.headers.get_all("Content-Length", ["0"]) != ["0"]
                or "Transfer-Encoding" in self.headers
                or peer.key in self.headers.as_bytes()):
            peer.events.append("unexpected request")
            self.send_error(400)
            return
        # Only retain known fixture paths, never arbitrary request data.
        peer.events.append(self.path)
        body = peer.files[self.path]
        self.send_response(404 if body is None else 200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(len(body or b"")))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body or b"")


@contextmanager
def loopback(encrypted, user, password, key):
    # Serve an in-memory allowlist. Never resolve a request to a filesystem path.
    files = {ROOT + path.as_posix(): data for path, data in encrypted.items()}
    tip = files[LATEST]
    check(re.fullmatch(b"[0-9a-f]{40}", tip), "Invalid fixture reference")
    # Same-length substitution in the head test's single raw Zstandard block.
    files[INDEX] = catalogue().replace(TIP.encode(), tip)
    files[LOCK] = None
    with Peer(("127.0.0.1", 0), Download) as server:
        server.events, server.connections = [], 0
        server.files, server.accepted, server.key = files, basic(user, password), key.encode()
        worker = Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield server
        finally:
            server.shutdown()
            worker.join()


def check_reads(server):
    index = ROOT + "indexes/" + server.files[LATEST].decode()
    objects = sorted(p for p in server.files if p.startswith(ROOT + "objects/"))
    # One read-only head, then pull with a lock check and a second read of the
    # selected index and head before publication. All objects are deduplicated.
    first = [LATEST, INDEX, LOCK, LATEST, INDEX, index]
    last = [index, LATEST, INDEX, LOCK]
    events = server.events
    check(server.connections == len(events) and events[:len(first)] == first
          and events[-len(last):] == last and objects
          and sorted(events[len(first):-len(last)]) == objects,
          "Expected only authenticated bodyless GETs for the selected snapshot")


def download(display, fields, server, destination=None):
    fill_dialog(display, DIALOG, fields, steps=6)
    check(not server.connections, "Premature WebDAV connection")
    choose(display, destination, title=FOLDER)  # Return in key field, then native chooser.


def published(folder):
    entries = list(folder.iterdir())
    if len(entries) == 1 and re.fullmatch(r"obobsang-webdav-[0-9a-f]{32}", entries[0].name):
        return entries[0]


def verify_copy(cli, root, received, encrypted, expected, key):
    check(received.is_dir() and not received.is_symlink() and not received.stat().st_mode & 0o077,
          "Expected a private, standalone repository")
    check(not any(p.is_symlink() for p in received.rglob("*")) and snapshot(received) == encrypted,
          "Download did not preserve the exact encrypted repository")
    denied = root / "wrong-key"
    wrong = ("b" if key[0] == "a" else "a") + key[1:]
    repository(cli, wrong, "repo-restore", received, denied, reject=True)
    check(not denied.exists(), "Wrong key published a plaintext directory")
    restored = root / "readback"
    repository(cli, key, "repo-restore", received, restored)
    compare(restored, expected)


def exercise(app, cli):
    source, data = app.root / "source", app.root / "remote-data"
    seed(source)
    original = snapshot(source)
    expected = fixture(data, False)  # Separate notebook, duplicate objects and an empty file.
    repo = app.root / "remote-repo"
    # Canonical Base64 for 32 disposable bytes, using unshifted Xvfb keys.
    key = secrets.token_hex(21) + "0="
    repository(cli, key, "repo-create", data, repo)
    encrypted = snapshot(repo)
    user, password = "test" + secrets.token_hex(5), secrets.token_hex(12)
    destination = app.root / "downloads"
    destination.mkdir()
    gtk = app.root / "config/gtk-3.0"
    gtk.mkdir(parents=True)
    (gtk / "bookmarks").write_text(destination.as_uri() + "\n", encoding="utf-8")
    (gtk / "settings.ini").write_text(
        "[Settings]\ngtk-dialogs-use-header=false\ngtk-alternative-button-order=false\n",
        encoding="utf-8")

    app.start(importing=True)
    app.display.click(65, 100)
    app.until("API /api/filetree/listDocTreeRange 0")
    time.sleep(.7)
    app.display.click(149, 130)
    app.until("API /api/filetree/getDoc 0")
    time.sleep(1)
    before = contents(app)
    with loopback(encrypted, user, password, key) as server:
        endpoint = f"http://127.0.0.1:{server.server_port}/dav"
        fields = (endpoint, "synthetic", user, password, key)
        download(app.display, fields, server)
        check(not server.connections and not any(destination.iterdir()),
              "Cancelling the folder chooser contacted the server or wrote files")
        print("Native folder cancellation made no request and published nothing", flush=True)
        download(app.display, fields, server, destination)
        received = wait_for(lambda: published(destination), "No standalone encrypted snapshot")
        app.display.click(1099, 20)
        check(app.p.wait(12) == 0, "Failed to close after WebDAV download")
    check_reads(server)
    check(contents(app) == before and snapshot(source) == original,
          "Download modified the active notebook or its source")
    app.check_data("Daily notes.")
    check(snapshot(repo) == encrypted, "Download changed the served repository")
    compare(data, expected)
    sensitive = (user, password, server.accepted[6:], endpoint, key)
    for path in [app.log, *app.profile.glob("*.json"), *app.profile.glob("*.sqlite*")]:
        raw = path.read_bytes()
        check(not any(value.encode() in raw for value in sensitive),
              "WebDAV credentials or repository key persisted in logs or profile")
    # Only the explicit CLI restore, after the app and HTTP peer stop, produces plaintext.
    verify_copy(cli, app.root, received, encrypted, expected, key)
    print("GET-only download restored byte-for-byte offline; live notes unchanged", flush=True)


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
        app = Run(display, Path(tmp), args.binary.resolve(), None, "webdav-pull")
        try:
            exercise(app, args.cli.resolve())
        finally:
            app.stop()


if __name__ == "__main__":
    main()
