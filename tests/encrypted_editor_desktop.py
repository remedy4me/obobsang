"""Run the isolated GTK3 editor with synthetic data and a local SiYuan kernel.

Requires a Linux --features smoke build. Uses an existing test DISPLAY or
xvfb-run. Never run on a shared display, or with real profiles or passwords.
"""

import argparse
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from encrypted_notebook_compat import ROOT, KEY, TEXT, ROW, api, create, files, kernel, state


def exercise(args, root):
    initial, master, fresh = [secrets.token_urlsafe(32) for _ in range(3)]
    marker = "合成编辑 " + secrets.token_hex(18)
    fixture, reference = create(args, root, initial, master)
    box, parent, child, link, _, av = fixture
    source, backup = root / "native" / box, root / "native.json"
    original, key = files(source), backup.read_bytes()
    target = root / "new"
    prefix = [] if os.environ.get("DISPLAY") else ["xvfb-run", "-a"]
    for mode in ("manual", "idle", "save"):
        private = root / ("home-" + mode)
        private.mkdir()
        tmp = root / ("tmp-" + mode)
        tmp.mkdir()
        env = dict(os.environ, HOME=str(private), TMPDIR=str(tmp), SQLITE_TMPDIR=str(tmp),
                   GSETTINGS_BACKEND="memory", NO_AT_BRIDGE="1", GDK_BACKEND="x11")
        for name in ("XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME"):
            env[name] = str(private / name)
        for name in ("GTK_MODULES", "GTK_DEBUG", "G_DEBUG", "RUST_LOG", "RUST_BACKTRACE"):
            env.pop(name, None)
        args_list = prefix + [args.app_bin, "--encrypted-editor-smoke", mode, source, backup, target]
        result = subprocess.run(args_list, cwd=private, env=env, capture_output=True, timeout=90,
                                input=("\n".join((master, fresh, marker)) + "\n").encode())
        secrets_forbidden = [initial, master, fresh, marker, TEXT, ROW, "discarded-gtk-marker"]
        assert not any(s.encode() in result.stdout + result.stderr for s in secrets_forbidden)
        if result.returncode or result.stdout.strip() != b"verified":
            stage = next((s for s in result.stderr.splitlines() if s.startswith(b"editor smoke stage ")), b"")
            raise RuntimeError((mode, result.returncode, stage))
        assert b"Gtk-CRITICAL" not in result.stderr and b"GLib-CRITICAL" not in result.stderr
        for directory in (private, tmp):
            for name, data in files(directory).items():
                assert "notes.sqlite" not in str(name)
                assert not any(s.encode() in data for s in secrets_forbidden)
        assert files(source) == original and backup.read_bytes() == key
        assert target.exists() == (mode == "save")
        print("verified", mode, flush=True)

    assert (target / KEY).read_bytes() != key
    for payload in files(target).values():
        assert not any(s.encode() in payload for s in secrets_forbidden)
    for rel in (Path(f"{parent}.sy"), Path(parent) / f"{child}.sy",
                Path(f"storage/av/{av}.json"), Path(link.split("?")[0])):
        before, after = (source / rel).read_bytes(), (target / box / rel).read_bytes()
        assert before[:4] == after[:4] and before != after
    with kernel(args, target) as (base, _):
        api(base, "notebook/unlockAndOpenNotebook", notebook=box, password=fresh)
        actual = state(base, fixture)
        assert marker in actual[parent] and "discarded-gtk-marker" not in actual[parent]
        assert all(actual[k] == v for k, v in reference.items() if k != parent)
        api(base, "notebook/lockNotebook", notebook=box)
    return {"editor": "GTK3", "source_unchanged": True, "manual_lock": True,
            "idle_lock": True, "copy_and_cut_blocked": True, "cancel_and_retry": True,
            "kernel_reopened": True, "verified": ["documents", "metadata", "AV", "attachment SHA-256"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app_bin", type=Path)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    args.app, args.kernel, args.app_bin = args.app.resolve(), args.kernel.resolve(), args.app_bin.resolve()
    if not __debug__ or not any(line.split()[1:3] == ["/dev/shm", "tmpfs"]
                                for line in Path("/proc/mounts").read_text().splitlines()):
        raise RuntimeError("enable Python assertions and provide tmpfs /dev/shm")
    if not os.environ.get("DISPLAY") and not shutil.which("xvfb-run"):
        raise RuntimeError("requires isolated DISPLAY or xvfb-run")
    if "XAUTHORITY" not in os.environ and (Path.home() / ".Xauthority").exists():
        os.environ["XAUTHORITY"] = str(Path.home() / ".Xauthority")
    with tempfile.TemporaryDirectory(dir="/dev/shm") as tmp:
        tempfile.tempdir = tmp
        os.environ["TMPDIR"] = tmp
        receipt = exercise(args, Path(tmp))
    if args.report:
        with args.report.open("x", encoding="utf-8") as out:
            json.dump(receipt, out, ensure_ascii=False, indent=2)
            out.write("\n")
    print(json.dumps(receipt, ensure_ascii=False))


if __name__ == "__main__":
    main()
