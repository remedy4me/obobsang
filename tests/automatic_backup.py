"""Session-only backups against synthetic loopback WebDAV/S3 and native DejaVu."""

import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import select
import subprocess
import sys
import tempfile
import time
from threading import Event
from unittest.mock import patch

sys.dont_write_bytecode = True
import s3_compat
import webdav_compat
from dejavu import WORKSPACE


class Driver:
    def __init__(self, binary, root, settings):
        self.profile = root / "profile"
        self.settings = settings
        self.process = subprocess.Popen([binary, self.profile], stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, cwd=root)

    def close(self):
        self.process.stdin.close()
        try:
            assert self.process.wait(timeout=60) == 0
        finally:
            if self.process.poll() is None:
                self.process.kill()
                self.process.wait()
            self.process.stdout.close()

    def call(self, op, reject=False, **opts):
        request = {"op": op, **opts}
        if op in ("preview", "foreign"):
            request["settings"] = self.settings
        self.process.stdin.write(webdav_compat.line(request))
        self.process.stdin.flush()
        assert select.select([self.process.stdout], [], [], 45)[0], "driver timeout"
        raw = self.process.stdout.readline()
        for field in ("key", "access_key", "password", "secret_key", "username"):
            if field in self.settings:
                assert self.settings[field].encode() not in raw
        data = json.loads(raw)
        assert ("error" in data) == reject
        return data.get("ok")

    def wait(self, phase, timeout=40, min_checks=0):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            s = self.call("status")
            if s["phase"] == phase and s["checks"] >= min_checks:
                return s
            if s["phase"] == "blocked":
                break
            time.sleep(0.06)
        raise AssertionError((phase, s["phase"], s["message"]))

    def control(self, action, reject=False, **extra):
        return self.call("control", reject=reject, control={"action": action, **extra})

    def preview(self, token="empty"):
        self.call("preview", expected=token)
        return self.wait("review")["confirmation"]


@contextmanager
def service(args, root, protocol):
    native = protocol.build(root, args)
    if protocol == s3_compat:
        with protocol.server() as state:
            def read():
                with state.lock:
                    return {k.removeprefix("repo/"): v for k, v in state.files.items()}
            yield native, state.settings, read
    else:
        settings = protocol.config()
        with protocol.server(native, root, settings) as repo:
            def read():
                return {str(p.relative_to(repo)): p.read_bytes() for p in repo.rglob("*") if p.is_file()}
            yield native, settings, read


def exercise(args, root, protocol):
    with service(args, root, protocol) as (native, settings, read):
        d = Driver(args.worker, root, settings)
        try:
            token = d.preview()
            assert not read()
            review = d.call("status")
            assert review["contents"]["documents"] == 2
            assert len(review["contents"]["books"]) == 1
            assert review["contents"]["files"] == review["contents"]["additions"] == 3
            assert review["token"] == "empty"
            assert settings["endpoint"] in review["destination"]
            d.control("confirm", reject=True, confirmation=token + "x")
            d.call("edit", body="edited during preview")
            d.control("confirm", confirmation=token)
            d.wait("blocked")
            assert not read(), "a stale local review wrote to the server"
            token = d.preview()
            d.control("stop")
            d.wait("stopped")
            assert not read()
            next_token = d.preview()
            d.control("confirm", reject=True, confirmation=token)
            d.control("confirm", confirmation=next_token)
            first = d.wait("waiting")
            before = read()
            assert first["publications"] == 1 and first["uploaded"] == 6
            assert before["refs/latest"] == first["latest"].encode()
            assert not d.call("inspect")["structured"], "backup modified local note"
            d.call("edit", body="unrelated local note", other=True)
            d.control("check")
            same = d.wait("waiting")
            assert same["publications"] == 1 and read() == before
            d.control("pause")
            d.wait("paused")
            d.call("edit", body="incremental body")
            d.control("check", reject=True)
            assert read() == before
            d.control("resume")
            after = d.wait("waiting")
            assert after["publications"] == 2 and after["uploaded"] == 2 and after["reused"] == 4
            assert after["contents"]["modified"] == 1 and after["contents"]["removed"] == 0
            assert after["token"] != first["token"] and not d.call("inspect")["structured"]
            assert "lock-sync" not in read()
            if args.timer and protocol == s3_compat:
                d.call("edit", body="real timer body")
                after = d.wait("waiting", timeout=90, min_checks=after["checks"] + 1)
                assert after["publications"] == 3
            d.control("stop")
            stopped = d.wait("stopped")
            stable = read()
            assert Path(stopped["base"], "refs/latest").read_text() == after["latest"]
            assert len(list(Path(stopped["base"], "indexes").iterdir())) == 2
            for path in d.profile.rglob("*"):
                if path.is_file():
                    data = path.read_bytes()
                    for field in ("key", "access_key", "password", "secret_key", "username"):
                        if field in settings:
                            assert settings[field].encode() not in data
            protocol.native(native, settings, root / "go", "pull")
            docs = list((root / "go/data").rglob("*.sy"))
            joined = b"".join(p.read_bytes() for p in docs)
            assert len(docs) == 2 and b"second draft" in joined and b"unrelated" not in joined
            assert (b"real timer body" if args.timer and protocol == s3_compat else b"incremental body") in joined
            assert not any(b"first draft" in raw or b"incremental body" in raw for raw in stable.values())
            # A native pull can take and release a lock, but it cannot change the head.
            assert read()["refs/latest"] == stable["refs/latest"]
            d.call("preview", expected=first["token"])
            d.wait("blocked")
            token = d.preview(after["token"])
            current = d.call("status")
            assert current["contents"]["changes"] == []
            d.control("confirm", confirmation=token)
            assert d.wait("waiting")["publications"] == 0
            d.call("trash")
            d.control("check")
            blocked = d.wait("blocked")
            assert blocked["local"] and blocked["base"] and read()["refs/latest"] == stable["refs/latest"]
            token = d.preview(after["token"])
            assert d.call("status")["contents"]["removed"] == 1
            d.control("confirm", confirmation=token)
            d.wait("waiting")
            d.call("edit", body="private local change")
            other = d.call("foreign")
            raced = read()
            d.control("check")
            paused = d.wait("blocked")
            assert read() == raced and raced["refs/latest"] == other["latest"].encode()
            assert paused["base"] and paused["local"]
            assert "远端" in paused["message"] and "合并" in paused["message"]
            d.control("resume", reject=True)
            d.call("shutdown")
            return dict(native_docs=len(docs), unchanged_skipped=True, incremental_uploaded=2,
                        pause_resume=True, previous_token_rejected=True, no_write_before_confirm=True,
                        deletion_review=True, conflict_stopped=True, timer=args.timer and protocol == s3_compat)
        finally:
            d.close()



def failure_cases(args):
    result = {}
    for fault in ("ignore-conditions", "race", "lost-sequence", "stop-before", "stop-after", "pause-during", "exit"):
        with tempfile.TemporaryDirectory(prefix="auto-failure-") as tmp, s3_compat.server() as bucket:
            driver = Driver(args.worker, Path(tmp), bucket.settings)
            release = Event()
            try:
                confirm = driver.preview()
                assert not bucket.files and not any(op not in ("GET", "HEAD") for op, _, _ in bucket.requests)
                if fault in ("ignore-conditions", "race", "lost-sequence"):
                    with bucket.fault(fault):
                        driver.control("confirm", confirmation=confirm)
                        stopped = driver.wait("blocked")
                    assert stopped["message"] and stopped["local"]
                    if fault == "lost-sequence":
                        assert stopped["publications"] == 1
                        assert bucket.files["repo/refs/latest"] == stopped["latest"].encode()
                        assert not stopped["token"]
                    elif fault == "race":
                        assert bucket.files["repo/refs/latest"] == b"a" * 40
                    else:
                        assert "repo/refs/latest" not in bucket.files
                elif fault == "exit":
                    driver.control("confirm", confirmation=confirm)
                    driver.wait("waiting")
                    driver.call("shutdown")
                    driver.call("preview", expected="empty", reject=True)
                    assert driver.call("status")["phase"] == "stopped"
                else:
                    # Hold exactly one request on the wire. A stop or pause before
                    # committing latest must still clean up the lease. After that
                    # boundary cancellation must not abandon catalog/sequence work.
                    entered = Event()
                    original = s3_compat.Handler.do_PUT

                    def delay(handler):
                        path = handler.path.split("?", 1)[0]
                        hold = path.endswith("/repo/refs/latest") if fault == "stop-after" else "/repo/objects/" in path
                        if hold and not entered.is_set():
                            entered.set()
                            assert release.wait(timeout=30)
                        return original(handler)

                    if fault == "pause-during":
                        driver.control("confirm", confirmation=confirm)
                        prior = driver.wait("waiting")
                        driver.call("edit", body="hold for pause")
                    with patch.object(s3_compat.Handler, "do_PUT", delay):
                        if fault == "pause-during":
                            driver.control("check")
                        else:
                            driver.control("confirm", confirmation=confirm)
                        assert entered.wait(timeout=30)
                        assert "repo/lock-sync" in bucket.files
                        driver.control("pause" if fault == "pause-during" else "stop")
                        release.set()
                        if fault == "pause-during":
                            driver.wait("paused")
                            assert bucket.files["repo/refs/latest"] == prior["latest"].encode()
                            assert "repo/lock-sync" not in bucket.files
                            driver.control("resume")
                            assert driver.wait("waiting")["publications"] == 2
                            driver.control("stop")
                        stopped = driver.wait("stopped")
                    if fault == "stop-after":
                        assert stopped["publications"] == 1
                        tip = stopped["latest"]
                        assert bucket.files[f"repo/refs/latest-1-{tip}"] == tip.encode()
                        assert bucket.files["repo/refs/latest"] == tip.encode()
                        assert "repo/indexes-v2.json" in bucket.files
                        assert Path(stopped["base"], "refs/latest").read_text() == tip
                    elif fault == "stop-before":
                        assert stopped["publications"] == 0 and "repo/refs/latest" not in bucket.files
                assert bucket.rejected == 0 and "repo/lock-sync" not in bucket.files
                result[fault] = True
            finally:
                release.set()
                driver.close()
    return result

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path, help="--no-default-features --example automatic_backup")
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    parser.add_argument("--toolchain", type=Path, default=WORKSPACE / ".siyuan-dev")
    parser.add_argument("--report", type=Path)
    parser.add_argument("--timer", action="store_true", help="also wait for a real 1-minute tick")
    args = parser.parse_args()
    args.worker = args.worker.resolve()
    receipt = {}
    for backend in (webdav_compat, s3_compat):
        with tempfile.TemporaryDirectory(prefix="auto-backup-") as tmp:
            row = exercise(args, Path(tmp), backend)
            receipt[backend.__name__] = row
            print(backend.__name__, row, flush=True)
    receipt["failure_cases"] = failure_cases(args)
    print("failure_cases", receipt["failure_cases"], flush=True)
    if args.report:
        with args.report.open("x", encoding="utf-8") as out:
            json.dump(receipt, out, ensure_ascii=False, indent=2)
            out.write("\n")


if __name__ == "__main__":
    main()
