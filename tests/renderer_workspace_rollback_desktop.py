"""Linux workspace failures in a disposable Xvfb session, never a user's desktop.

Use a debug obobsang-siyuan binary and the same private display setup as
renderer_desktop.py. Only the temporary fixture's inactive files are changed.
"""
from contextlib import closing, suppress
from pathlib import Path
import argparse
import ctypes as C
import json
import os
import select
import signal
import sqlite3
import struct
import tempfile
import time

from renderer_desktop import Display, Run, check, seed, wait_for, windows
from renderer_workspace_desktop import snapshot, workspace_menu


def confirm_and_observe_read(display, index):
    # Only Index.replace re-reads the catalog during a switch. A missed menu
    # click or a rejection *before* the close/save handshake must not pass.
    libc = C.CDLL(None)
    fd = libc.inotify_init1(os.O_CLOEXEC | os.O_NONBLOCK)
    check(fd >= 0, "Could not start the workspace catalog watcher")
    try:
        access = 0x00000001  # IN_ACCESS
        watch = libc.inotify_add_watch(fd, os.fsencode(index), access)
        check(watch >= 0, "Could not watch the synthetic catalog")
        display.key("Return")
        check(select.select([fd], [], [], 18)[0], "Switch never reached catalog commit")
        wd, mask = struct.unpack_from("iI", os.read(fd, 4096))
        check(wd == watch and mask & access, "Catalog was replaced without validation")
    finally:
        os.close(fd)


def prepare_target(profile):
    # Set up a healthy second profile while the host is stopped; the menu's
    # actual creation/import path is exercised in renderer_workspace_desktop.py.
    folder = profile / ".renderer-profiles"
    entry = {"id": "b" * 32, "name": "second", "imported": True}
    target = folder / entry["id"] / "notes.sqlite"
    target.parent.mkdir()
    with closing(sqlite3.connect((profile / "notes.sqlite").as_uri() + "?mode=ro", uri=True)) as old:
        with closing(sqlite3.connect(target)) as copy:
            old.backup(copy)
    current = {"id": "default", "name": "first", "imported": False}
    catalog = {"version": 1, "selected": "default", "entries": [current, entry]}
    index = folder / "index.json"
    index.write_text(json.dumps(catalog), encoding="utf-8")
    return index, catalog, target


def append(app, letters, expected):
    d = app.display
    d.click(454, 265)
    time.sleep(.35)
    d.key("End")
    offset = app.log.stat().st_size
    for letter in letters:
        d.key(letter)
    app.until("API /api/transactions 0", offset)

    def saved():
        rows = app.rows("notes", "SELECT body,structure FROM notes WHERE trash=0")
        return (len(rows) == 1 and all(expected in value for value in rows[0])
                and not app.rows("renderer-recovery", "SELECT 1 FROM pending"))

    wait_for(saved, "Expected the full edit in the original profile: " + expected)


def close(app):
    app.display.click(1099, 20)
    check(app.p.wait(12) == 0, "Ordinary close failed")


def exercise(app):
    d = app.display
    source = app.root / "source"
    seed(source)
    original = snapshot(source)
    app.start(importing=True)
    d.click(65, 100)
    app.until("API /api/filetree/listDocTreeRange 0")
    time.sleep(.7)
    d.click(149, 130)
    app.until("API /api/filetree/getDoc 0")
    time.sleep(1)
    close(app)
    index, catalog, target = prepare_target(app.profile)
    untouched = target.read_bytes()

    app.start(restart=True)
    app.until("API /api/filetree/getDoc 0")
    time.sleep(1)
    append(app, "alpha", "Daily notes.alpha")
    workspace_menu(d)  # choose the only inactive entry; stop at its confirmation dialog
    # Make the in-memory index stale but leave the target valid. Selection
    # must pass preflight, flush the editor, then refuse the concurrent edit.
    catalog["entries"][1]["name"] = "renamed"
    changed = json.dumps(catalog).encode()
    index.write_bytes(changed)
    offset = app.log.stat().st_size
    confirm_and_observe_read(d, index)
    app.until("API /api/system/setUILayout 0", offset)
    check(index.read_bytes() == changed, "Failed switch overwrote the external catalog edit")
    time.sleep(.7)
    check(any(int(line.split()[0], 16) == d.win.value
              for line in windows().splitlines() if line.lstrip().startswith("0x")),
          "Rollback did not preserve the original window")
    app.check_data("Daily notes.alpha")
    append(app, "bravo", "Daily notes.alphabravo")
    close(app)
    check(index.read_bytes() == changed, "A later close replayed the canceled switch")
    check(target.read_bytes() == untouched, "Inactive database changed during rollback")
    print("workspace concurrent catalog edit: switch rolled back, original window writable", flush=True)

    # A different failure: a previously selected profile disappears between
    # launches. Do not create a blank replacement or silently remove its entry.
    catalog["selected"] = catalog["entries"][1]["id"]
    selected = json.dumps(catalog).encode()
    index.write_bytes(selected)
    missing = target.with_suffix(".saved")
    target.rename(missing)
    app.start(restart=True)
    app.until("API /api/filetree/getDoc 0")
    time.sleep(1)
    app.check_data("Daily notes.alphabravo")
    append(app, "charlie", "Daily notes.alphabravocharlie")
    close(app)
    app.check_data("Daily notes.alphabravocharlie")
    check(not target.exists() and missing.read_bytes() == untouched, "Missing database was replaced")
    check(index.read_bytes() == selected, "Fallback unexpectedly rewrote the catalog")
    check(snapshot(source) == original, "Import source changed")
    print("workspace missing selected database: startup fell back without overwriting it", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--private-display", required=True)
    args = parser.parse_args()
    display = Display(args.private_display)
    with tempfile.TemporaryDirectory() as tmp:
        os.environ.update(HOME=tmp, XDG_STATE_HOME=tmp + "/state", GSETTINGS_BACKEND="memory")
        os.environ.pop("APPIMAGE", None)
        app = Run(display, Path(tmp).resolve(), args.binary.resolve(), None, "rollback")
        try:
            exercise(app)
        except Exception:
            # A regression might have started an unexpected replacement.
            # Include it in cleanup, not just the original Tauri process.
            if app.p:
                with suppress(ProcessLookupError):
                    os.killpg(app.p.pid, signal.SIGKILL)
                app.p.wait(5)
            raise


if __name__ == "__main__":
    main()
