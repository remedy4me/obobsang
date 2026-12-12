"""Check a dpkg-deb -x tree offline, without installing it or starting the GUI.

Requires desktop-file-utils, shared-mime-info and gio. All MIME caches, handlers
and defaults live under a disposable HOME. A stub records arguments to obobsang.
"""

import argparse
import configparser
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

DOCUMENT = "application/x-siyuan-document"
MARKDOWN = "text/markdown"
SCHEME = "x-scheme-handler/siyuan"
TYPES = (DOCUMENT, MARKDOWN, SCHEME)
APP = "obobsang.desktop"
EXISTING = "existing.desktop"


def check(package, root):
    # Use the stock shared-mime-info definitions but no host desktop entries,
    # config directories, user profile, inherited session bus or display.
    share, config, programs = root / "share", root / "config", root / "bin"
    env = dict(HOME=str(root), PATH=f"{programs}:/usr/bin:/bin", LC_ALL="C.UTF-8",
               XDG_DATA_HOME=str(share), XDG_CONFIG_HOME=str(config),
               XDG_CACHE_HOME=str(root / "cache"), XDG_RUNTIME_DIR=str(root / "runtime"),
               XDG_DATA_DIRS=str(root / "system-data"), XDG_CONFIG_DIRS=str(root / "system-config"),
               GIO_USE_VFS="local", GSETTINGS_BACKEND="memory")
    apps = share / "applications"
    mime = share / "mime/packages"
    for folder in (apps, mime, config, programs, root / "runtime"):
        folder.mkdir(parents=True, mode=0o700)
    shutil.copyfile("/usr/share/mime/packages/freedesktop.org.xml", mime / "freedesktop.org.xml")

    def run(*args):
        return subprocess.check_output(args, cwd=root, env=env, encoding="utf-8")

    def refresh():
        run("update-mime-database", mime.parent)
        run("update-desktop-database", apps)

    (apps / EXISTING).write_text(
        "[Desktop Entry]\nType=Application\nName=Existing\nExec=/bin/false %u\n"
        f"MimeType={';'.join(TYPES)};text/plain;\n")
    previous = "[Default Applications]\n" + "".join(
        f"{kind}={EXISTING};\n" for kind in (*TYPES, "text/plain"))
    defaults = config / "mimeapps.list"
    defaults.write_text(previous)

    def check_handlers(installed):
        for kind in (*TYPES, "text/plain"):
            output = run("gio", "mime", kind)
            lines = output.splitlines()
            if not lines or not lines[0].endswith(": " + EXISTING):
                raise AssertionError(f"existing default lost for {kind}: {output}")
            registered = {line.strip() for line in lines[1:]}
            if (APP in registered) != (installed and kind in TYPES):
                raise AssertionError(f"unexpected handlers for {kind}: {output}")
        if defaults.read_text() != previous:
            raise AssertionError("the existing mimeapps.list was changed")

    refresh()
    check_handlers(False)
    if any(next(package.rglob(name), None) for name in ("mimeapps.list", "defaults.list")):
        raise AssertionError("package must not supply a desktop defaults list")
    desktop = apps / APP
    shutil.copyfile(package / "usr/share/applications" / APP, desktop)
    shutil.copyfile(package / "usr/share/mime/packages/obobsang.xml", mime / "obobsang.xml")
    run("desktop-file-validate", desktop)
    entry = configparser.ConfigParser(interpolation=None)
    entry.read(desktop, encoding="utf-8")
    app = entry["Desktop Entry"]
    if app["Exec"] != "obobsang --open %u" or set(app["MimeType"].rstrip(";").split(";")) != set(TYPES):
        raise AssertionError("unexpected desktop launch command or MIME types")

    stub = programs / "obobsang"
    stub.write_text('#!/bin/sh\nprintf \'%s\\0\' "$@" > "$CAPTURE.tmp"\nmv "$CAPTURE.tmp" "$CAPTURE"\n')
    stub.chmod(0o700)
    refresh()
    check_handlers(True)

    def launch(target=None, *, as_uri=False):
        capture = root / "arguments"
        capture.unlink(missing_ok=True)
        env["CAPTURE"] = str(capture)
        argument = target.as_uri() if as_uri else target
        run("gio", "launch", desktop, *([argument] if argument is not None else []))
        for _ in range(100):
            if capture.exists():
                break
            time.sleep(0.02)
        else:
            raise AssertionError(f"launcher did not dispatch {target!r}")
        args = capture.read_bytes().decode("utf-8").removesuffix("\0").split("\0")
        if isinstance(target, Path):
            # GIO may convert a local file URI to its absolute filesystem path.
            valid = [["--open", str(target)], ["--open", target.as_uri()]]
        else:
            valid = [["--open", target] if target else ["--open"]]
        if args not in valid:
            raise AssertionError(f"unexpected arguments for {target!r}: {args}")

    launch()
    for suffix, kind in [("sy", DOCUMENT), ("md", MARKDOWN), ("markdown", MARKDOWN), ("txt", "text/plain")]:
        path = root / f"中文 笔记 #100% & example.{suffix}"
        path.write_text('{"Type":"NodeDocument","Spec":"2"}' if suffix == "sy" else "ordinary text")
        info = run("gio", "info", "-a", "standard::content-type", path)
        if f"standard::content-type: {kind}" not in {line.strip() for line in info.splitlines()}:
            raise AssertionError(f"incorrect MIME detection for {path}: {info}")
        if kind in TYPES:
            launch(path)
            launch(path, as_uri=True)
    launch("siyuan://blocks/20261212093000-abc1234?focus=1&query=a%20b#anchor")
    check_handlers(True)
    print("GIO recognized .sy and Markdown, preserved existing defaults, excluded text/plain "
          "and passed the file and siyuan: arguments intact.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="directory produced by dpkg-deb -x")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="obobsang-xdg-") as temporary:
        check(args.root.resolve(), Path(temporary))
