"""Exercise the original workspace backup menu on a disposable Linux X server.

Requires a debug obobsang-siyuan binary, private Xvfb and dbus-run-session.
Never run this on a user display. All notes and destinations are temporary.
"""
from contextlib import closing
from pathlib import Path
import argparse
import os
import re
import sqlite3
import tempfile
import time

from renderer_desktop import Display, Run, check, seed, wait_for
from renderer_workspace_desktop import choose, snapshot


NOTES = "SELECT source_id,title,revision,body,structure FROM notes WHERE trash=0"


def backup(app, destination=None):
    d = app.display
    d.key("Alt_L", "backslash")
    time.sleep(.6)
    # Main menu: Settings -> Panels -> Workspaces. Enter the submenu at
    # Import, then pass Create and Recovery to activate Backup.
    for key in ("Down", "Down", "Right", "Down", "Down", "Down", "Return"):
        d.key(key)
        time.sleep(.12)
    time.sleep(.35)
    offset = app.log.stat().st_size
    choose(d, destination, title="选择笔记库备份的保存目录")
    app.until("API /api/system/setUILayout 0", offset)


def published(destination):
    files = list(destination.iterdir())
    if len(files) == 1 and re.fullmatch(r"obobsang-notes-[0-9a-f]{32}\.sqlite", files[0].name):
        return files[0]


def verify(path, expected):
    check(path.is_file() and not path.is_symlink() and not path.stat().st_mode & 0o077,
          "Expected one private SQLite file")
    # immutable=1 prevents SQLite from creating sidecars and requires this
    # archive to contain the committed data without the live profile's WAL.
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
        check(db.execute("PRAGMA integrity_check").fetchall() == [("ok",)], "Damaged backup")
        check(not db.execute("PRAGMA foreign_key_check").fetchall(), "Invalid backup references")
        check(db.execute(NOTES).fetchall() == expected, "Backup did not preserve the saved revision")


def exercise(app):
    source = app.root / "source"
    document = seed(source)
    original = snapshot(source)
    destination = app.root / "backups"
    destination.mkdir()
    gtk = app.root / "config/gtk-3.0"
    gtk.mkdir(parents=True)
    (gtk / "bookmarks").write_text(destination.as_uri() + "\n", encoding="utf-8")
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

    def append(text):
        d.click(454, 265)
        time.sleep(.35)
        d.key("End")
        for letter in text:
            d.key(letter)

    append("alpha")
    backup(app)  # Cancel the native chooser, not the preceding confirmation.
    app.check_data("Daily notes.alpha")
    check(not any(destination.iterdir()) and not list(app.root.rglob("obobsang-notes-*.sqlite")),
          "Cancel published a backup or left temporary files")
    print("Native backup cancellation passed; current edit retained", flush=True)

    append("bravo")
    backup(app, destination)  # Do not wait for autosave before opening the menu.
    archive = wait_for(lambda: published(destination), "Expected one backup without staging files")
    app.check_data("Daily notes.alphabravo")
    saved = app.rows("notes", NOTES)
    check(saved[0][0] == document.stem, "Unexpected document in the active profile")
    check(not archive.samefile(app.profile / "notes.sqlite"), "Backup aliases the live database")
    verify(archive, saved)
    before = archive.read_bytes()

    # The picker must release the editor and leave an independent snapshot.
    append("charlie")
    d.click(1099, 20, immediately=True)
    check(app.p.wait(12) == 0, "Failed to close after backup")
    app.check_data("Daily notes.alphabravocharlie")
    check(published(destination) == archive and archive.read_bytes() == before,
          "Later edits changed the standalone backup")
    check(snapshot(source) == original, "Backup or later edits modified the import source")
    print("Native backup includes the latest saved edit and is independent of later writes", flush=True)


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
        app = Run(display, Path(tmp), args.binary.resolve(), None, "backup")
        try:
            exercise(app)
        finally:
            app.stop()


if __name__ == "__main__":
    main()
