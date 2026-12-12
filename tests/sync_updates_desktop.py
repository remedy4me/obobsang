"""Exercise the complete three-way update UI on a synthetic local test bucket."""
import argparse
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import time

from s3_compat import WORKSPACE, build, local, native, s3, server
from transfers_desktop import BOX, DOC, seed


TARGET = "20261027110300-doc0002"
DOOMED = "20261027110400-doc0003"


def structure(folder):
    files = seed(folder)
    for index, (key, title) in enumerate(((TARGET, "目标目录"), (DOOMED, "待回收")), 2):
        doc = json.loads(files[f"{BOX}/{DOC}.sy"])
        doc["ID"] = doc["Properties"]["id"] = key
        doc["Properties"]["title"] = title
        doc["Children"][0]["ID"] = f"20261027110200-par000{index}"
        path = f"{BOX}/{key}.sy"
        files[path] = json.dumps(doc, ensure_ascii=False).encode()
        (folder / path).write_bytes(files[path])
    for key in (DOC, DOOMED):
        path = f"{BOX}/{key}/assets/private.dat"
        files[path] = secrets.token_bytes(256)
        (folder / path).parent.mkdir(parents=True)
        (folder / path).write_bytes(files[path])
    return files


def run(args, root):
    cli = args.cli.resolve()
    go = build(root, args)
    source = root / "origin/data"
    initial = structure(source)
    profile = root / "profile"
    with server() as bucket:
        settings = bucket.settings
        settings["session_token"] = secrets.token_urlsafe(48)
        sensitive = [settings[k].encode() for k in ("key", "session_token", "access_key", "secret_key")]
        fixture = root / "fixture.json"
        fixture.write_text(json.dumps(dict(settings, source=str(source.parent))))
        env = dict(os.environ, XDG_DATA_HOME=str(profile), XDG_CONFIG_HOME=str(root / "cfg"),
                   XDG_CACHE_HOME=str(root / "cache"), OBOBSANG_TEST_UPDATES=str(fixture))
        process = subprocess.Popen([args.desktop.resolve()], env=env, stdout=subprocess.PIPE,
                                   stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 60
            while not any(profile.glob("*/isolated-smoke/.obobsang-*/agreed-v1.bin")):
                if process.poll() is not None or time.monotonic() > deadline:
                    break
                time.sleep(.08)
            if process.poll() is None and time.monotonic() < deadline:
                old, data, new = root / "base", root / "data", root / "next"
                head = s3(cli, settings, "s3-pull", old)
                local(cli, settings, "repo-restore", old, data)
                path = data / BOX / f"{DOC}.sy"
                doc = json.loads(path.read_text())
                doc["Children"][0]["Children"][0]["Data"] = "remote version"
                path.write_text(json.dumps(doc, ensure_ascii=False))
                dest = data / BOX / TARGET
                dest.mkdir()
                path.rename(dest / path.name)
                (data / BOX / DOC).rename(dest / DOC)
                (data / BOX / DOOMED).rename(root / DOOMED)
                (data / BOX / f"{DOOMED}.sy").rename(root / f"{DOOMED}.sy")
                local(cli, settings, "repo-create", data, new, old)
                s3(cli, settings, "s3-push", new, head["token"])
            output, _ = process.communicate(timeout=120)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
        assert all(value not in output for value in sensitive), "credentials in log"
        if process.returncode or b"desktop smoke passed" not in output:
            raise RuntimeError(output.decode(errors="replace"))
        assert sum(m == "PUT" and k == "repo/refs/latest" for m, k, _ in bucket.requests) == 2
        assert "repo/lock-sync" not in bucket.files
        del settings["session_token"]
        native(go, settings, root / "native-data", "pull")
        native_root = root / "native-data/data" / BOX
        assert b"remote version" in (native_root / TARGET / f"{DOC}.sy").read_bytes()
        assert (native_root / TARGET / DOC / "assets/private.dat").read_bytes() == initial[f"{BOX}/{DOC}/assets/private.dat"]
        assert not (native_root / f"{DOOMED}.sy").exists() and not (native_root / DOOMED).exists()
        assert all((source / p).read_bytes() == value for p, value in initial.items())
    base, = profile.glob("*/isolated-smoke")
    for path in base.rglob("*"):
        if path.is_file():
            raw = path.read_bytes()
            assert all(value not in raw for value in sensitive), "credentials in profile"
    print("Verified Tauri update check, conflict preview, explicit apply, undo, refresh and native remote readback")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("desktop", type=Path)
    parser.add_argument("cli", type=Path)
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    parser.add_argument("--toolchain", type=Path, default=WORKSPACE / ".siyuan-dev")
    with tempfile.TemporaryDirectory(prefix="obobsang-pull-desk-") as folder:
        run(parser.parse_args(), Path(folder))
