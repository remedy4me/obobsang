"""Input and recovery smoke checks in an empty, disposable X11 display.

Use a debug build, dbus-run-session and a private Xvfb or dummy Xorg server
without clipboard sharing. The split case copies synthetic recovery text.
Never point this program at the user's desktop. The only database it edits
directly is created by the test inside a temporary directory.
"""
from contextlib import closing
from pathlib import Path
import argparse
import ctypes as C
import json
import os
import re
import signal
import sqlite3
import subprocess
import tempfile
import time


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def wait_for(test, label, timeout=18):
    start = time.monotonic()
    while time.monotonic() - start < timeout:
        value = test()
        if value:
            return value
        time.sleep(.08)
    raise TimeoutError(label)


def windows():
    # A GTK dialog can vanish between xwininfo's tree and geometry requests.
    # Retry only that transient X11 race, never a broken display or command.
    for attempt in range(5):
        result = subprocess.run(["xwininfo", "-root", "-tree"], text=True,
                                capture_output=True, timeout=3)
        if result.returncode == 0:
            return result.stdout
        transient = "Bad Window" in result.stderr or "Bad Drawable" in result.stderr
        if not transient or attempt == 4:
            result.check_returncode()
        time.sleep(.04)
    raise AssertionError("unreachable")


class Display:
    def __init__(self, name):
        check(re.fullmatch(r":\d{1,5}", name) and name == os.environ.get("DISPLAY"),
              "Run on a dedicated local display and specify it explicitly")
        children = re.search(r"(?m)^\s*(\d+) (?:child|children)\b", windows())
        check(children and children[1] == "0",
              "The test requires a newly started X server with no other windows")
        os.environ["GDK_BACKEND"] = "x11"
        self.x = C.CDLL("libX11.so.6")
        self.fake = C.CDLL("libXtst.so.6")
        self.x.XOpenDisplay.restype = C.c_void_p
        self.d = C.c_void_p(self.x.XOpenDisplay(None))
        check(self.d, "X display unavailable")

    def focus(self):
        def find():
            for line in windows().splitlines():
                if '"obobsang"' in line and re.search(r" \d{3,4}x\d{3,4}\+", line):
                    return int(line.split()[0], 16)

        self.win = C.c_ulong(wait_for(find, "Tauri window not found"))
        self.x.XResizeWindow(self.d, self.win, 1120, 760)
        self.x.XMoveWindow(self.d, self.win, 0, 0)
        self.x.XSetInputFocus(self.d, self.win, 2, 0)
        self.sync()
        time.sleep(.5)

    def sync(self):
        self.x.XSync(self.d, 0)

    def click(self, x, y, immediately=False):
        self.fake.XTestFakeMotionEvent(self.d, 0, x, y, 0)
        self.sync()
        if not immediately:
            time.sleep(.12)
        for down in (1, 0):
            self.fake.XTestFakeButtonEvent(self.d, 1, down, 0)
        self.sync()

    def key(self, *keys):
        codes = [self.x.XKeysymToKeycode(self.d, self.x.XStringToKeysym(k.encode())) for k in keys]
        check(all(codes), "Key unavailable")
        for key in codes:
            self.fake.XTestFakeKeyEvent(self.d, key, 1, 0)
        for key in reversed(codes):
            self.fake.XTestFakeKeyEvent(self.d, key, 0, 0)
        self.sync()

    def check_recovery_copy(self, expected):
        # Verify the visible, copyable result, not just the IPC status code.
        gtk = C.CDLL("libgtk-3.so.0")
        check(gtk.gtk_init_check(None, None), "GTK unavailable")
        gtk.gdk_atom_intern.restype = C.c_void_p
        gtk.gtk_clipboard_get.restype = C.c_void_p
        gtk.gtk_clipboard_wait_for_text.restype = C.c_void_p
        atom = C.c_void_p(gtk.gdk_atom_intern(b"CLIPBOARD", 0))
        clip = C.c_void_p(gtk.gtk_clipboard_get(atom))

        def copied():
            data = gtk.gtk_clipboard_wait_for_text(clip)
            if data:
                try:
                    return expected.encode() in C.string_at(data)
                finally:
                    gtk.g_free(C.c_void_p(data))

        self.click(560, 380)  # center of the startup recovery textarea
        self.key("Control_L", "a")
        self.key("Control_L", "c")
        wait_for(copied, "The recovered edit could not be copied from the dialog")


def seed(root):
    book = root / "20261020120000-bench01"
    (book / ".siyuan").mkdir(parents=True)
    (book / ".siyuan/conf.json").write_text(json.dumps({"name": "桌面验证", "closed": False}))

    def node(kind, suffix, **args):
        key = "20261020123000-" + suffix
        return {"Type": "Node" + kind, "ID": key, "Properties": {"id": key, "updated": key[:14]}, **args}

    heading = node("Heading", "h005000", HeadingLevel=2, Children=[{"Type": "NodeText", "Data": "项目回顾"}])
    text = node("Paragraph", "a005000", Children=[{"Type": "NodeText", "Data": "第一段。Daily notes."}])
    doc = node("Document", "d005000", Spec="2", Children=[heading, text])
    doc["Properties"]["title"] = "桌面测试"
    path = book / (doc["ID"] + ".sy")
    path.write_text(json.dumps(doc, ensure_ascii=False))
    return path


class Run:
    def __init__(self, display, root, exe, screenshots, case):
        self.display, self.root, self.exe = display, root, exe
        self.profile = root / "profile"
        self.screenshots, self.case = screenshots, case
        self.p = None

    def start(self, importing=False, restart=False):
        self.log = self.root / ("restart.log" if restart else "start.log")
        args = [self.exe]
        if importing:
            args += ["--import-workspace", self.root / "source"]
        env = dict(os.environ, OBOBSANG_PROFILE=str(self.profile),
                   OBOBSANG_RENDERER_TRACE="1", XDG_DATA_HOME=str(self.root / "data"),
                   XDG_CONFIG_HOME=str(self.root / "config"), XDG_CACHE_HOME=str(self.root / "cache"))
        with self.log.open("wb") as log:
            self.p = subprocess.Popen(args, stdout=log, stderr=subprocess.STDOUT, env=env, start_new_session=True)
        self.until("WEB ready")
        self.display.focus()

    def stop(self):
        if self.p and self.p.poll() is None:
            os.killpg(self.p.pid, signal.SIGTERM)
            try:
                self.p.wait(5)
            except subprocess.TimeoutExpired:
                os.killpg(self.p.pid, signal.SIGKILL)
                self.p.wait(5)

    def until(self, marker, offset=0):
        def is_ready():
            check(self.p.poll() is None, "Application exited before " + marker)
            return marker.encode() in self.log.read_bytes()[offset:]
        wait_for(is_ready, marker)

    def shot(self, name):
        if self.screenshots:
            subprocess.run(["import", "-window", str(self.display.win.value),
                            self.screenshots / (self.case + "-" + name + ".png")], check=True, timeout=12)

    def check_data(self, expected, failed=False):
        db = sqlite3.connect(f"file:{self.profile}/notes.sqlite?mode=ro", uri=True)
        try:
            rows = db.execute("SELECT title,body,structure FROM notes WHERE trash=0").fetchall()
            check(len(rows) == 1, f"Expected a single visible document, got {len(rows)}")
            title, text, tree = rows[0]
            if self.case == "blank":
                check(title == "hello", "First title did not survive")
            check((expected in text) != failed and (expected in str(tree)) != failed,
                  "Unexpected plain text or native block structure")
        finally:
            db.close()
        journal = sqlite3.connect(f"file:{self.profile}/renderer-recovery.sqlite?mode=ro", uri=True)
        try:
            entries = journal.execute("SELECT body FROM pending").fetchall()
            check(bool(entries) == failed, "Unexpected recovery journal contents")
            if failed:
                check(any(expected in str(r) for r in entries), "Failed edit was not recoverable")
        finally:
            journal.close()

    def enable_split(self):
        # Bind the upstream splitLR action (copyTab -> new Editor/Protyle).
        # Its default shortcut is empty. Only seed this disposable profile.
        def bindings(node):
            if isinstance(node, dict):
                return {name: bindings(value) for name, value in node.items()}
            return {"default": node, "custom": node}

        schema = Path(__file__).resolve().parents[1] / "src/renderer_config/shortcuts.json"
        keymap = bindings(json.loads(schema.read_text(encoding="utf-8")))
        keymap["general"]["splitLR"]["custom"] = "F8"
        self.profile.mkdir()
        (self.profile / "renderer-settings-v1.json").write_text(
            json.dumps({"keymap": {"revision": 1, "value": keymap}}), encoding="utf-8")

    def rows(self, name, sql, *values):
        with closing(sqlite3.connect(f"file:{self.profile}/{name}.sqlite?mode=ro", uri=True)) as db:
            return db.execute(sql, values).fetchall()

    def active_documents(self):
        # A second getDoc can also be a preview. Require two distinct panes
        # with active native Editor tabs, as persisted by layoutToJSON.
        def walk(node):
            if node.get("instance") == "Wnd":
                for tab in node.get("children", []):
                    model = tab.get("children", {})
                    if tab.get("active") and model.get("instance") == "Editor":
                        yield model.get("rootId")
            else:
                for child in node.get("children", []):
                    yield from walk(child)

        rows = self.rows("renderer-storage", "SELECT value FROM prefs WHERE section='ui' AND key='layout'")
        return list(walk(json.loads(rows[0][0])["layout"])) if rows else []

    def exercise_split(self, source):
        d = self.display
        root = source.stem
        block = json.loads(source.read_bytes())["Children"][-1]["ID"]

        def snapshot():
            rows = self.rows("notes", "SELECT n.id,n.revision,n.body,n.structure FROM notes n "
                             "JOIN source_blocks b ON n.id=b.note WHERE b.block=? AND n.trash=0", root)
            check(len(rows) == 1, "Missing or duplicated imported document")
            return rows[0]

        def pending():
            return self.rows("renderer-recovery", "SELECT note,root,body FROM pending ORDER BY id")

        before = snapshot()
        offset = self.log.stat().st_size
        d.key("F8")
        self.until("API /api/filetree/getDoc 0", offset)
        wait_for(lambda: self.active_documents() == [root, root], "Two live editors did not open")
        self.shot("two-editors")
        d.click(454, 265)
        d.key("End")
        for letter in "alpha":
            d.key(letter)
        self.until("API /api/transactions 0", offset)

        def committed():
            state = snapshot()
            return (state[1] > before[1] and all("Daily notes.alpha" in part for part in state[2:])
                    and not pending() and state)

        saved = wait_for(committed, "The left editor did not commit its entire edit")
        d.click(850, 265)
        d.key("End")
        offset = self.log.stat().st_size
        for letter in "bravo":
            d.key(letter)
        d.key("Control_L", "n")  # switch immediately, without waiting for the stale save
        self.until("API /api/filetree/createDocByParent 0", offset)
        self.until("API /api/filetree/getDoc 0", offset)
        self.until("API /api/transactions -1", offset)

        def switched():
            ids = self.active_documents()
            return len(ids) == 2 and ids[0] == root and ids[1] and ids[1] != root

        wait_for(switched, "The right pane did not switch documents")
        d.click(1099, 20)
        time.sleep(1)
        check(self.p.poll() is None, "The stale edit did not block closing")
        self.shot("blocked")
        self.stop()

        def verify():
            check(snapshot() == saved, "Stale edit replaced the committed version")
            entries = pending()
            check(entries and all(note == saved[0] and doc == root for note, doc, _ in entries),
                  "Stale edit missing or attributed to another document")
            check(any(op.get("id") == block and op.get("action") == "update" and
                      "bravo" in str(op.get("data")) for op in json.loads(entries[-1][2])),
                  "The final stale input was not journaled")

        verify()
        self.start(restart=True)
        self.until("API /api/filetree/getDoc 0")
        self.until("API /api/obobsang/getRecovery 0")
        time.sleep(1)
        self.shot("restart")
        d.check_recovery_copy("bravo")
        verify()

    def exercise(self):
        d = self.display
        empty = self.case == "blank"
        failure = self.case == "conflict"
        if not empty:
            source = seed(self.root / "source")
            original = source.read_bytes()
        if self.case == "split":
            self.enable_split()
        self.start(importing=not empty)
        if empty:
            d.key("Control_L", "n")
        else:
            d.click(65, 100)
            self.until("API /api/filetree/listDocTreeRange 0")
            time.sleep(.7)
            d.click(149, 130)
        self.until("API /api/filetree/getDoc 0")
        time.sleep(1)
        if self.case == "split":
            self.exercise_split(source)
            check(source.read_bytes() == original, "The import source changed")
            print(self.case, "passed", flush=True)
            return
        if failure:
            # Simulate a conflicting save in the isolated copy. Do not
            # touch the imported source or use any shared desktop profile.
            db = sqlite3.connect(self.profile / "notes.sqlite")
            with db:
                db.execute("UPDATE notes SET revision=revision+1 WHERE trash=0")
            db.close()
        if empty:
            for letter in "hello":
                d.key(letter)
                time.sleep(.09)
            time.sleep(.9)
            d.click(455, 214)
            expected = "world"
        else:
            d.click(454, 265)
            expected = "Daily notes.hello"
        time.sleep(.35)
        d.key("End")
        for letter in ("world" if empty else "hello"):
            d.key(letter)
            if empty or failure:
                time.sleep(.083)
        d.click(1099, 20, immediately=True)
        if failure:
            self.until("API /api/transactions -1")
            time.sleep(1)
            check(self.p.poll() is None, "A rejected write failed to block closing")
            self.shot("blocked")
            self.stop()  # intentionally interrupt the UI after a rejection
        else:
            check(self.p.wait(12) == 0, "Closing the window failed")
        self.check_data(expected, failure)
        self.start(restart=True)
        self.until("API /api/filetree/getDoc 0")
        if failure:
            self.until("API /api/obobsang/getRecovery 0")
        time.sleep(1.1)
        self.shot("restart")
        self.check_data(expected, failure)
        if not empty:
            check(source.read_bytes() == original, "The import source changed")
        print(self.case, "passed", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--private-display", required=True)
    parser.add_argument("--screenshots", type=Path, help="new, empty output directory")
    cases = ["blank", "quick", "conflict", "split"]
    parser.add_argument("--case", choices=cases + ["all"], default="all")
    args = parser.parse_args()
    display = Display(args.private_display)
    if args.screenshots:
        args.screenshots.mkdir(mode=0o700)
    for case in (cases if args.case == "all" else [args.case]):
        with tempfile.TemporaryDirectory() as root:
            app = Run(display, Path(root), args.binary.resolve(), args.screenshots, case)
            try:
                app.exercise()
            finally:
                app.stop()


if __name__ == "__main__":
    main()
