"""Run the opt-in desktop backup flow against an isolated local test bucket."""

import argparse
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile

from s3_compat import WORKSPACE, build, native, server


def run(args, root):
    go = build(root, args)
    profile = root / "profile"
    with server() as bucket:
        settings = bucket.settings
        settings["session_token"] = secrets.token_urlsafe(48)
        sensitive = [settings[k].encode() for k in ("key", "session_token", "access_key", "secret_key")]
        fixture = root / "synthetic.json"
        fixture.write_text(json.dumps(settings))
        env = dict(os.environ, XDG_DATA_HOME=str(profile), XDG_CONFIG_HOME=str(root / "cfg"),
                   XDG_CACHE_HOME=str(root / "cache"), OBOBSANG_TEST_AUTOMATIC=str(fixture))
        result = subprocess.run([args.desktop.resolve()], env=env, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, timeout=150)
        assert all(value not in result.stdout for value in sensitive), "credentials in log"
        if result.returncode or b"desktop smoke passed" not in result.stdout:
            raise RuntimeError(result.stdout.decode(errors="replace"))
        assert bucket.rejected == 0 and bucket.verified > 10
        assert "repo/lock-sync" not in bucket.files
        assert sum(m == "PUT" and k == "repo/refs/latest" for m, k, _ in bucket.requests) == 2
        del settings["session_token"]
        native(go, settings, root / "readback", "pull")
        docs = "".join(p.read_text() for p in (root / "readback/data").rglob("*.sy"))
        assert "backup smoke first" in docs and "backup smoke second" in docs
    base, = profile.glob("*/isolated-smoke")
    for path in base.rglob("*"):
        if path.is_file():
            raw = path.read_bytes()
            assert all(value not in raw for value in sensitive), "credentials in application profile"
    print("Verified opt-in desktop preview, consent, pause, reopen, incremental upload, stop and native Go pull")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("desktop", type=Path)
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    parser.add_argument("--toolchain", type=Path, default=WORKSPACE / ".siyuan-dev")
    with tempfile.TemporaryDirectory(prefix="obobsang-auto-desk-") as folder:
        run(parser.parse_args(), Path(folder))
