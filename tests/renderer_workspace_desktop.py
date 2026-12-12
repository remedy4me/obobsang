"""Real workspace import and relaunch on a private Linux Xvfb + D-Bus session.

Run once per empty X server, never on a user display. The only launch by
the test is a normal (non-CLI) start. Both replacements must be Tauri's.
"""
from contextlib import suppress
from pathlib import Path
import argparse
import ctypes as C
import json
import os
import re
import select
import signal
import subprocess
import tempfile
import time

from renderer_desktop import Display, Run, check, seed, wait_for, windows


def workspace_menu(display, *, importing=False):
    """Open the import dialog or switch confirmation in a two-profile fixture."""
    # Keyboard opening selects Settings. The next two items are Panels
    # and Workspaces. Right selects Import; Up wraps to the last entry
    # (the only inactive workspace), regardless of the recovery menu item.
    display.key("Alt_L", "backslash")
    time.sleep(.6)  # The menu awaits the host's profile list.
    keys = ["Down", "Down", "Right"]
    if not importing:
        keys.append("Up")
    for key in [*keys, "Return"]:
        display.key(key)
        time.sleep(.12)
    time.sleep(.35)


IMPORT_PICKER = "选择思源工作空间或笔记本目录"


def picker(title=IMPORT_PICKER):
    for line in windows().splitlines():
        if title in line:
            xid = int(line.split()[0], 16)
            state = subprocess.run(["xwininfo", "-id", str(xid)], capture_output=True,
                                   text=True, timeout=3)
            if "Map State: IsViewable" in state.stdout:
                return xid


def accept_folder(display, xid, source, *, title=IMPORT_PICKER):
    # In GTK's SelectFolder mode Return can open a row instead of accepting
    # the dialog. Use the real bookmark shortcut, then the actual action
    # button. Never submit the chooser until it has read the fixture.
    libc = C.CDLL(None)
    fd = libc.inotify_init1(os.O_NONBLOCK | os.O_CLOEXEC)
    check(fd >= 0, "Cannot monitor the synthetic workspace")
    try:
        access = 0x00000001  # IN_ACCESS
        check(libc.inotify_add_watch(fd, os.fsencode(source), access) >= 0,
              "Cannot watch the synthetic workspace")
        display.key("Alt_L", "1")
        check(select.select([fd], [], [], 8)[0], "GTK did not browse the fixture bookmark")
    finally:
        os.close(fd)

    time.sleep(.4)  # Let the file list finish loading before the click.
    check(picker(title) == xid, "GTK chooser changed during navigation")
    geometry = subprocess.check_output(["xwininfo", "-id", str(xid)], text=True, timeout=3)

    def field(key):
        match = re.search(rf"(?m)^\s*{key}:\s*(-?\d+)", geometry)
        check(match, "Missing chooser geometry: " + key)
        return int(match[1])

    x = field("Absolute upper-left X") + field("Width") - 56
    y = field("Absolute upper-left Y") + field("Height") - 26
    print(f"GTK opened the fixture; clicking Accept at ({x}, {y})", flush=True)
    display.click(x, y)


def choose(display, source=None, *, title=IMPORT_PICKER):
    display.key("Return")  # Submit the original input or confirmation dialog.
    xid = wait_for(lambda: picker(title), "The native GTK folder chooser did not appear")
    # Xvfb has no window manager to focus this modal window or restore focus.
    display.x.XSetInputFocus(display.d, C.c_ulong(xid), 2, 0)
    display.sync()
    time.sleep(.35)
    if source is None:
        display.key("Escape")
    else:
        accept_folder(display, xid, source, title=title)
    wait_for(lambda: not picker(title), "The native GTK folder chooser did not close")
    display.focus()


def snapshot(source):
    return {f.relative_to(source): f.read_bytes() for f in source.rglob("*") if f.is_file()}


class WorkspaceRun(Run):
    def until(self, marker, offset=0):
        # Rust's restart() spawns a replacement with inherited stdout/stderr.
        # Run.p is the first child only, not a liveness check after a switch.
        wait_for(lambda: marker.encode() in self.log.read_bytes()[offset:], marker)

    def window_pid(self):
        prop = subprocess.check_output(["xprop", "-id", str(self.display.win.value),
                                        "-notype", "_NET_WM_PID"], text=True, timeout=3)
        pid = int(prop.split("=")[-1])
        check(os.getpgid(pid) == self.p.pid, "Unexpected process outside this test session")
        return pid

    def exit_via(self, action):
        pid = self.window_pid()
        # A replacement is not our direct child. pidfds also signal exit
        # before init reaps the process; X window IDs alone can be reused.
        fd = os.pidfd_open(pid)
        try:
            action()
            check(select.select([fd], [], [], 18)[0], "The previous window's process did not exit")
        finally:
            os.close(fd)
        if pid == self.p.pid:
            check(self.p.wait(3) == 0, "The first process did not exit cleanly")
        return pid

    def switch(self, selected):
        offset = self.log.stat().st_size
        old = self.exit_via(lambda: self.display.key("Return"))
        self.until("WEB ready", offset)
        self.display.focus()
        check(self.window_pid() != old, "Expected a replacement process")
        check(json.loads(self.index.read_bytes())["selected"] == selected,
              "The selected workspace was not persisted")

    def exercise(self):
        d = self.display
        default = self.profile
        folder = default / ".renderer-profiles"
        self.index = folder / "index.json"
        source = self.root / "source"
        document = seed(source)
        initial = snapshot(source)
        # Run.start sets XDG_CONFIG_HOME to this test's temporary config.
        # Keep Cancel/Import at the bottom right, independent of system
        # header-bar preferences. The bookmark is local to this X session.
        gtk = self.root / "config/gtk-3.0"
        gtk.mkdir(parents=True)
        (gtk / "bookmarks").write_text(source.as_uri() + "\n", encoding="utf-8")
        (gtk / "settings.ini").write_text(
            "[Settings]\ngtk-dialogs-use-header=false\ngtk-alternative-button-order=false\n",
            encoding="utf-8")
        self.start()
        check(self.window_pid() == self.p.pid, "Expected the initial renderer window")
        check(not any(folder.iterdir()), "Expected an empty workspace catalog")
        workspace_menu(d, importing=True)
        for char in "copy":
            d.key(char)
        choose(d)
        check(not any(folder.iterdir()), "Cancelling left a catalog entry or partial copy")
        print("Native chooser cancellation passed", flush=True)

        # Cancel returns to the name dialog. Retry without a second menu launch.
        choose(d, source)
        wait_for(self.index.is_file, "No catalog after native import")
        listing = json.loads(self.index.read_bytes())
        home, copy = listing["entries"]
        check(home["id"] == listing["selected"] == "default", "Import switched without consent")
        check(copy["name"] == "copy" and copy["imported"] and re.fullmatch("[A-Za-z0-9]{32}", copy["id"]),
              "Unexpected imported workspace")
        check({path.name for path in folder.iterdir()} == {"index.json", copy["id"]},
              "Unexpected partial profile after import")
        check(not self.rows("notes", "SELECT id FROM notes"), "Import wrote to the default workspace")
        check(snapshot(source) == initial, "Import modified the source")
        print("Native import passed; confirming first switch", flush=True)

        self.switch(copy["id"])
        self.profile = folder / copy["id"]
        check(self.rows("notes", "SELECT name FROM books WHERE workspace IS NOT NULL") == [("桌面验证",)],
              "Expected one imported notebook")
        self.check_data("Daily notes.")
        offset = self.log.stat().st_size
        d.click(65, 100)
        self.until("API /api/filetree/listDocTreeRange 0", offset)
        time.sleep(.7)
        d.click(149, 130)
        self.until("API /api/filetree/getDoc 0", offset)
        wait_for(lambda: self.active_documents() == [document.stem], "Imported document did not open")
        time.sleep(.8)
        d.click(454, 265)
        time.sleep(.35)
        d.key("End")
        offset = self.log.stat().st_size
        for char in "copied":
            d.key(char)
        self.until("API /api/transactions 0", offset)
        print("Opened and edited the imported document; switching back", flush=True)
        workspace_menu(d)
        self.switch("default")
        self.check_data("Daily notes.copied")

        # Prove the second replacement really uses the default database,
        # rather than merely trusting the selected ID in the catalog.
        self.profile = default
        check(not self.rows("notes", "SELECT id FROM notes"), "Imported notes leaked into default")
        offset = self.log.stat().st_size
        d.key("Control_L", "n")
        self.until("API /api/filetree/getDoc 0", offset)
        time.sleep(1)
        for char in "home":
            d.key(char)
            time.sleep(.09)
        self.exit_via(lambda: d.click(1099, 20))
        check(self.rows("notes", "SELECT title FROM notes WHERE trash=0") == [("home",)],
              "The replacement did not save to the default workspace")
        self.profile = folder / copy["id"]
        self.check_data("Daily notes.copied")
        check(snapshot(source) == initial, "An edit changed the original workspace")
        print("Both automatic relaunches and isolated writes passed", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--private-display", required=True)
    args = parser.parse_args()
    display = Display(args.private_display)
    with tempfile.TemporaryDirectory(prefix="obobsang", dir="/tmp") as root:
        os.environ.update(HOME=root, XDG_STATE_HOME=root + "/state",
                          GTK_USE_PORTAL="0", GTK_CSD="0", GSETTINGS_BACKEND="memory")
        os.environ.pop("APPIMAGE", None)
        app = WorkspaceRun(display, Path(root), args.binary.resolve(), None, "workspace")
        try:
            app.exercise()
        except Exception:
            if app.p:
                # Even after the first process exits, its replacements inherit
                # the private group created by Run.start(start_new_session=True).
                with suppress(ProcessLookupError):
                    os.killpg(app.p.pid, signal.SIGKILL)
                app.p.wait(5)
                trace = app.log.read_text(errors="replace").splitlines()
                print("\n".join(trace[-20:]), flush=True)
            raise


if __name__ == "__main__":
    main()
