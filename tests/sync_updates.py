"""Explicit encrypted update checks, conflict choices and guarded SQLite application."""

import argparse
import json
from pathlib import Path
import select
import sqlite3
import subprocess
import sys
import tempfile
from unittest.mock import patch

sys.dont_write_bytecode = True
from automatic_backup import WORKSPACE, s3_compat, webdav_compat, service


def files(directory):
    return {str(f.relative_to(directory)): f.read_bytes() for f in directory.rglob("*") if f.is_file()}


def exercise_cli(binary, tree, provider, settings, tamper=False):
    fixture = json.loads((tree / "cli.json").read_text())
    profile = tree / "second-profile"
    args = [binary.resolve(), "repo-updates-write", "s3" if provider == s3_compat else "webdav",
            profile, "isolated", str(fixture["book"]), fixture["base"]]
    secret = webdav_compat.line(settings)
    proc = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, cwd=tree)

    def request(data):
        proc.stdin.write(data if isinstance(data, bytes) else webdav_compat.line(data))
        proc.stdin.flush()
        assert select.select([proc.stdout], [], [], 30)[0]
        raw = proc.stdout.readline()
        assert raw
        for field in ("key", "access_key", "password", "secret_key", "username"):
            if field in settings:
                assert settings[field].encode() not in raw
        return json.loads(raw)

    def body():
        db = sqlite3.connect(f"file:{profile / 'notes.sqlite'}?mode=ro", uri=True)
        try:
            return db.execute("SELECT body FROM notes WHERE title='first'").fetchone()[0]
        finally:
            db.close()

    try:
        review = request(secret)
        blocked = subprocess.run(args, input=secret, capture_output=True, cwd=tree, timeout=8)
        assert blocked.returncode != 0 and not blocked.stdout
        assert body() == "initial first"
        token = review["merge"]["token"]
        proposal = request({"action":"prepare", "token":token, "choices":[]})
        assert not proposal["reason"] and len(proposal["updates"]) == 1
        if tamper:
            # Simulate a remote overwriting a ciphertext without changing
            # latest, its ETag, the S3 sequence, or indexes-v2.json.
            original = s3_compat.Handler.do_GET
            intercepted = []
            def corrupt(handler):
                if "/repo/objects/" not in handler.path:
                    return original(handler)
                bucket = handler.server.state
                key = "repo/objects/" + handler.path.split("/repo/objects/")[1]
                data = bucket.files[key]
                bucket.files[key] = bytes([data[0] ^ 1]) + data[1:]
                intercepted.append(key)
                try:
                    return original(handler)
                finally:
                    bucket.files[key] = data
            with patch.object(s3_compat.Handler, "do_GET", corrupt):
                proc.stdin.write(webdav_compat.line({"action":"apply","confirmation":proposal["confirmation"]}))
                proc.stdin.flush()
                assert proc.wait(timeout=30) != 0
            assert intercepted and not proc.stdout.read()
            assert body() == "initial first"
            return
        result = request({"action":"apply","confirmation":proposal["confirmation"]})
        assert result["anchor_ready"]
        assert body() == "changed again"
        assert request({"action":"undo","token":result["undo"]}) == result["applied"]
        assert body() == "initial first"
        assert proc.wait(timeout=5) == 0
    finally:
        proc.stdin.close()
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        proc.stdout.close()
        error = proc.stderr.read()
        proc.stderr.close()
        for field in ("key", "access_key", "password", "secret_key", "username"):
            if field in settings:
                assert settings[field].encode() not in error


def run(args, root, provider):
    with service(args, root, provider) as (go, settings, read):
        tree = root / "scenarios"
        result = subprocess.run([args.worker, tree], input=webdav_compat.line(settings),
                                cwd=root, timeout=140, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        for field in ("key", "access_key", "password", "secret_key", "username"):
            if field in settings:
                assert settings[field].encode() not in result.stdout
        if result.returncode != 0:
            raise RuntimeError(result.stdout.decode(errors="replace"))
        receipt = json.loads(result.stdout)
        assert files(tree / "original/data") == files(tree / "original-copy")
        assert files(tree / "after-apply") == files(tree / "merged")
        before = b"".join(files(tree / "before-apply").values())
        assert b"new local first" in before and b"initial second" in before
        assert b"cloud second" not in before
        latest = read()
        assert "lock-sync" not in latest
        assert not any(b"new local first" in b or b"cloud second" in b for b in latest.values())
        if args.cli:
            if provider == s3_compat:
                exercise_cli(args.cli, tree, provider, settings, tamper=True)
                receipt["same_head_tamper_rejected"] = True
            exercise_cli(args.cli, tree, provider, settings)
            assert latest == read()
            receipt["cli_undo"] = True
        provider.native(go, settings, root / "go", "pull")
        assert files(tree / "remote4/data") == files(tree / "review-copy")
        assert files(tree / "remote5/data") == files(root / "go/data")
        receipt["native_go"] = True
        return receipt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    parser.add_argument("--toolchain", type=Path, default=WORKSPACE / ".siyuan-dev")
    parser.add_argument("--report", type=Path)
    parser.add_argument("--cli", type=Path)
    args = parser.parse_args()
    args.worker = args.worker.resolve()
    results = {}
    for backend in (s3_compat, webdav_compat):
        with tempfile.TemporaryDirectory(prefix="pull-session-") as tmp:
            result = run(args, Path(tmp), backend)
            results[backend.__name__] = result
            print(backend.__name__, result, flush=True)
    if args.report:
        with args.report.open("x", encoding="utf-8") as out:
            json.dump(results, out, ensure_ascii=False, indent=2)
            out.write("\n")


if __name__ == "__main__":
    main()
