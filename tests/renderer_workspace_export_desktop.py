"""Original desktop export and offline read-back by the pinned SiYuan kernel.

Use a fresh Xvfb and dbus-run-session. The kernel uses a temporary copy
and a seccomp filter that blocks outbound connections.
"""
from functools import partial
from html.parser import HTMLParser
from pathlib import Path
from unittest.mock import patch
import argparse
import json
import os
import re
import shutil
import subprocess
import tempfile
import time

from api_native import kernel_api, post
from renderer_desktop import Display, Run, check, seed, wait_for
from renderer_native import no_network
from renderer_workspace_desktop import choose, snapshot


def export(app, destination=None):
    d = app.display
    d.key("Alt_L", "backslash")
    time.sleep(.6)
    # Settings -> Panels -> Workspaces. Its submenu starts at Import;
    # pass Create, Recovery and Backup to select Export.
    for key in ("Down", "Down", "Right", "Down", "Down", "Down", "Down", "Return"):
        d.key(key)
        time.sleep(.12)
    time.sleep(.35)
    offset = app.log.stat().st_size
    choose(d, destination, title="选择思源数据导出的保存目录")
    app.until("API /api/system/setUILayout 0", offset)


def published(destination):
    entries = list(destination.iterdir())
    if len(entries) == 1 and re.fullmatch(r"obobsang-export-[0-9a-f]{32}", entries[0].name):
        return entries[0]


class BlockText(HTMLParser):
    """Collect only the editable text, not the Protyle attribute footer."""

    def __init__(self):
        super().__init__()
        self.editable = False
        self.text = ""

    def handle_starttag(self, tag, attrs):
        if tag == "div":
            self.editable = dict(attrs).get("contenteditable") == "true"

    def handle_endtag(self, tag):
        if tag == "div":
            self.editable = False

    def handle_data(self, data):
        if self.editable:
            self.text += data


def readback(folder, kernel, app_dir, exported, document, block, expected):
    # The reference kernel writes its own indexes and settings. It must never
    # see either the source workspace or the actual published directory.
    shutil.copytree(exported, folder / "workspace")
    isolated = partial(subprocess.Popen, preexec_fn=no_network)
    with patch("subprocess.Popen", isolated), kernel_api(folder, app_dir, kernel) as base:
        # Boot progress can reach 100 before document and block indexing
        # completes. Retry only these reads; once present, compare exactly.
        def read(route, field, item_id=None, **body):
            def probe():
                try:
                    reply = post(base, route, body)
                except ConnectionResetError:
                    return None
                if reply["code"] == 0:
                    value = (reply.get("data") or {}).get(field)
                    if item_id is None or any(row["id"] == item_id for row in value or []):
                        return value

            return wait_for(probe, "SiYuan did not return the expected " + route, timeout=18)

        check(read("system/getWorkspaceInfo", "siyuanVer") == "3.9.0-beta.11",
              "Unexpected reference kernel version")
        book = document.parent.name
        books = read("notebook/lsNotebooks", "notebooks", book, flashcard=False)
        matches = [b for b in books if b["id"] == book]
        check(len(matches) == 1 and matches[0]["name"] == "桌面验证" and not matches[0]["closed"],
              "SiYuan did not open the exported notebook")
        docs = read("filetree/listDocsByPath", "files", document.stem,
                    notebook=book, path="/", flashcard=False)
        check([(f["id"], f["path"]) for f in docs] == [(document.stem, "/" + document.name)],
              "SiYuan did not find the exported document")
        dom = read("block/getBlockDOM", "dom", notebook=book, id=block)
        paragraph = BlockText()
        paragraph.feed(dom)
        paragraph.close()
        check(f'data-node-id="{block}"' in dom and paragraph.text == expected,
              "SiYuan rendered a different paragraph or a stale edit")


def exercise(app, kernel, app_dir):
    source = app.root / "source"
    document = seed(source)
    original = snapshot(source)
    paragraph = json.loads(document.read_bytes())["Children"][-1]
    block = paragraph["ID"]
    text = paragraph["Children"][0]["Data"]
    destination = app.root / "exports"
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

    def append(letters):
        d.click(454, 265)
        time.sleep(.35)
        d.key("End")
        for letter in letters:
            d.key(letter)

    append("alpha")
    export(app)  # Cancel the native chooser, not the preceding confirmation.
    app.check_data(text + "alpha")
    check(not any(destination.iterdir()) and not list(app.root.rglob("obobsang-export-*")),
          "Cancel published files or left a staging directory")
    print("Native export cancellation passed; current edit retained", flush=True)

    append("bravo")
    export(app, destination)  # Start immediately, without waiting for autosave.
    expected = text + "alphabravo"
    exported = wait_for(lambda: published(destination), "Expected one published export")
    app.check_data(expected)
    d.click(1099, 20)
    check(app.p.wait(12) == 0, "Could not close after export")
    data = exported / "data"
    check(not exported.is_symlink() and list(exported.iterdir()) == [data]
          and not any(p.is_symlink() or ".sqlite" in p.name for p in data.rglob("*")),
          "Unexpected profile files or links in the export")
    copy = data / document.relative_to(source)
    check((copy.parent / ".siyuan/conf.json").is_file() and not copy.samefile(document),
          "Missing notebook configuration or aliased source document")
    tree = json.loads(copy.read_bytes())
    check(tree["ID"] == document.stem and any(
        p.get("ID") == block and expected in json.dumps(p, ensure_ascii=False)
        for p in tree["Children"]), "Export omitted the latest paragraph edit")
    check(snapshot(source) == original, "Export changed the source workspace")
    print("Published data contains the final edit; opening a copy in SiYuan", flush=True)

    before = snapshot(exported)
    readback(app.root / "reference", kernel, app_dir, exported, document, block, expected)
    check(snapshot(exported) == before and snapshot(source) == original,
          "Reading the copy changed the published export or its original")
    print("SiYuan read back the notebook, document and exact edited paragraph", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--private-display", required=True)
    parser.add_argument("--kernel", required=True, type=Path)
    parser.add_argument("--app", required=True, type=Path)
    args = parser.parse_args()
    display = Display(args.private_display)
    with tempfile.TemporaryDirectory(prefix="obobsang", dir="/tmp") as tmp:
        os.environ.update(HOME=tmp, XDG_STATE_HOME=tmp + "/state", GTK_USE_PORTAL="0",
                          GTK_CSD="0", GSETTINGS_BACKEND="memory")
        os.environ.pop("APPIMAGE", None)
        app = Run(display, Path(tmp), args.binary.resolve(), None, "export")
        try:
            exercise(app, args.kernel.resolve(), args.app.resolve())
        finally:
            app.stop()


if __name__ == "__main__":
    main()
