"""Test the desktop against a disposable signed, local S3 bucket."""
import argparse
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile

from s3_compat import WORKSPACE, build, compare, local, native, server
from transfers_desktop import seed


def run(args, root):
    cli = args.cli.resolve()
    binary = build(root, args)
    repo = root / "local"
    source = root / "source"
    expected = seed(source)
    profile = root / "profile"
    with server() as bucket:
        settings = bucket.settings
        settings["session_token"] = secrets.token_urlsafe(48)
        secrets_in_use = [settings[k].encode() for k in ("key", "session_token", "access_key", "secret_key")]
        snapshot = local(cli, settings, "repo-create", source, repo)
        fixture = root / "fixture.json"
        fixture.write_text(json.dumps(dict(settings, source=str(repo), tip=snapshot["id"])))
        env = dict(os.environ, XDG_DATA_HOME=str(profile), XDG_CONFIG_HOME=str(root / "cfg"),
                   XDG_CACHE_HOME=str(root / "cache"), OBOBSANG_TEST_S3=str(fixture))
        result = subprocess.run([args.desktop.resolve()], env=env, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, timeout=140)
        assert all(value not in result.stdout for value in secrets_in_use), "credentials in log"
        if result.returncode or b"desktop smoke passed" not in result.stdout:
            raise RuntimeError(result.stdout.decode(errors="replace"))
        tip = snapshot["id"]
        assert bucket.files["repo/refs/latest"] == tip.encode()
        assert bucket.files[f"repo/refs/latest-1-{tip}"] == tip.encode()
        assert "repo/lock-sync" not in bucket.files
        assert bucket.rejected == 0 and bucket.verified > 10
        del settings["session_token"]
        native(binary, settings, root / "readback", "pull")
        compare(root / "readback/data", expected)
    base, = profile.glob("*/isolated-smoke")
    received, = (base / "repositories").iterdir()
    local(cli, settings, "repo-restore", received, root / "check-download")
    compare(root / "check-download", expected)
    compare(source, expected)
    for path in base.rglob("*"):
        if path.is_file():
            raw = path.read_bytes()
            assert all(value not in raw for value in secrets_in_use), "credentials in application profile"
    print("Verified Tauri S3 review, upload, conflict, download, signatures, session token and native Go pull")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("desktop", type=Path)
    parser.add_argument("cli", type=Path)
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    parser.add_argument("--toolchain", type=Path, default=WORKSPACE / ".siyuan-dev")
    with tempfile.TemporaryDirectory(prefix="obobsang-s3-desk-") as folder:
        run(parser.parse_args(), Path(folder))
