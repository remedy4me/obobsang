"""Restore a synthetic encrypted repository through the original desktop UI.

Run on a fresh Xvfb with a private D-Bus, never on a user's desktop. There
is no WebDAV server or endpoint. Only the CLI fixture and test key are used.
"""
from pathlib import Path
import argparse
import ctypes as C
import os
import re
import secrets
import select
import subprocess
import tempfile
import time

from dejavu import compare, fixture
from renderer_desktop import Display, Run, check, seed, wait_for
from renderer_webdav_desktop import contents, fill_dialog
from renderer_webdav_pull_desktop import repository
from renderer_workspace_desktop import picker, snapshot


SOURCE = "选择要离线恢复的加密仓库"
DESTINATION = "选择明文副本的保存目录"
CONFIRM = "离线恢复为明文副本"


def focus(display, title):
    xid = wait_for(lambda: picker(title), "Missing native dialog: " + title)
    # Xvfb has no WM to focus successive modal windows.
    display.x.XSetInputFocus(display.d, C.c_ulong(xid), 2, 0)
    display.sync()
    time.sleep(.35)
    return xid


def folder(display, title, path, bookmark):
    # Unlike the single-picker workspace tests, these dialogs follow each
    # other without a second Return or a focus change to the main window.
    xid = focus(display, title)
    libc = C.CDLL(None)
    fd = libc.inotify_init1(os.O_NONBLOCK | os.O_CLOEXEC)
    check(fd >= 0, "Cannot monitor the synthetic folder")
    try:
        check(libc.inotify_add_watch(fd, os.fsencode(path), 1) >= 0, "Cannot watch GTK folder")
        display.key("Alt_L", bookmark)
        check(select.select([fd], [], [], 8)[0], "GTK did not browse the expected bookmark")
    finally:
        os.close(fd)
    time.sleep(.4)
    check(picker(title) == xid, "GTK folder chooser changed during navigation")
    info = subprocess.check_output(["xwininfo", "-id", str(xid)], text=True, timeout=3)

    def field(name):
        value = re.search(rf"(?m)^\s*{name}:\s*(-?\d+)", info)
        check(value, "Missing GTK window geometry")
        return int(value[1])

    # Return can open a child folder instead of selecting the current folder.
    display.click(field("Absolute upper-left X") + field("Width") - 56,
                  field("Absolute upper-left Y") + field("Height") - 26)
    wait_for(lambda: not picker(title), "Folder chooser did not close: " + title)


def restore(display, repo, destination, key, *, cancel):
    # The workspace menu puts offline restore immediately after download.
    fill_dialog(display, SOURCE, (), steps=7)
    folder(display, SOURCE, repo, "1")
    folder(display, DESTINATION, destination, "2")
    xid = focus(display, CONFIRM)
    check(picker(CONFIRM) == xid, "Expected the native repository-key prompt")
    for char in key:
        display.key("equal" if char == "=" else char)
    check(picker(CONFIRM) == xid and not any(destination.iterdir()),
          "Plaintext created before explicit consent")
    if cancel:
        display.key("Return")
        time.sleep(.35)
        check(picker(CONFIRM) == xid and not any(destination.iterdir()),
              "Pressing Return in the key field accepted a plaintext restore")
        display.key("Escape")
    else:
        # Move from the masked key to Cancel, then deliberately activate Restore.
        for button in ("Tab", "Tab", "space"):
            display.key(button)
            time.sleep(.12)
    wait_for(lambda: not picker(CONFIRM), "Native restore confirmation did not close")
    display.focus()


def published(folder):
    children = list(folder.iterdir())
    if len(children) == 1 and re.fullmatch(r"obobsang-restored-[0-9a-f]{32}", children[0].name):
        return children[0]


def verify(output, expected):
    check(output.is_dir() and not output.is_symlink() and not output.stat().st_mode & 0o077,
          "Expected a private standalone plaintext directory")
    check(not any(p.is_symlink() for p in output.rglob("*")), "Unexpected link in plaintext copy")
    compare(output, expected)


def exercise(app, cli):
    source, data = app.root / "source", app.root / "fixture"
    seed(source)
    original = snapshot(source)
    expected = fixture(data, False)  # Another notebook with empty and duplicate files.
    repo = app.root / ("obobsang-webdav-" + secrets.token_hex(16))
    key = secrets.token_hex(21) + "0="  # Canonical Base64 for a disposable 32-byte key.
    repository(cli, key, "repo-create", data, repo)
    encrypted = snapshot(repo)
    destination = app.root / "plaintext"
    destination.mkdir()
    gtk = app.root / "config/gtk-3.0"
    gtk.mkdir(parents=True)
    (gtk / "bookmarks").write_text(repo.as_uri() + "\n" + destination.as_uri() + "\n",
                                   encoding="utf-8")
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

    def unchanged():
        check(contents(app) == before and snapshot(source) == original,
              "Offline restore changed the active notebook or its source")
        check(snapshot(repo) == encrypted, "Offline restore changed the encrypted repository")
        compare(data, expected)

    restore(app.display, repo, destination, key, cancel=True)
    check(not any(destination.iterdir()) and not list(app.root.rglob("obobsang-restored-*")),
          "Cancelling the native confirmation left a plaintext copy")
    unchanged()
    print("Cancelled the filled key prompt; no plaintext copy published", flush=True)

    restore(app.display, repo, destination, key, cancel=False)
    output = wait_for(lambda: published(destination), "Missing restored directory or leftover staging")
    app.display.click(1099, 20)
    check(app.p.wait(12) == 0, "Could not close the app after offline restore")
    check(published(destination) == output, "Unexpected output after closing the renderer")
    verify(output, expected)
    unchanged()
    app.check_data("Daily notes.")
    for path in [app.log, *app.profile.glob("*.json"), *app.profile.glob("*.sqlite*")]:
        check(key.encode() not in path.read_bytes(), "Repository key in logs or profile")
    print("Verified standalone plaintext bytes; encrypted source and live notes unchanged", flush=True)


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
        app = Run(display, Path(tmp), args.binary.resolve(), None, "webdav-restore")
        try:
            exercise(app, args.cli.resolve())
        finally:
            app.stop()


if __name__ == "__main__":
    main()
