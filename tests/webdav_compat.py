"""Test native DejaVu and Rust on a disposable loopback WebDAV server only."""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from dejavu import HERE, WORKSPACE, compare, fixture


def build(root, args):
    for name in ("go.mod", "go.sum"):
        shutil.copyfile(args.kernel / name, root / name)
    env = dict(os.environ, GOENV="off", GOFLAGS="", GOWORK="off", GOPROXY="off",
               GOSUMDB="off", GOTOOLCHAIN="local", GONOPROXY="none")
    tool = args.toolchain.resolve()
    env.update(GOROOT=str(tool / "go"), GOPATH=str(tool / "gopath"),
               GOMODCACHE=str(tool / "gopath/pkg/mod"), GOCACHE=str(tool / "go-cache"))
    binary = root / "native"
    subprocess.run([tool / "go/bin/go", "build", "-mod=readonly", "-o", binary, HERE / "webdav.go"],
                   cwd=root, env=env, check=True)
    return binary


def config():
    return {"username": "test-user", "password": secrets.token_hex(18), "directory": "测试目录",
            "key": base64.b64encode(secrets.token_bytes(32)).decode()}


def line(settings):
    return (json.dumps(settings) + "\n").encode()


@contextmanager
def server(binary, root, settings):
    process = subprocess.Popen([binary, "serve", root], stdin=subprocess.PIPE, stdout=subprocess.PIPE, cwd=root)
    try:
        process.stdin.write(line(settings))
        process.stdin.flush()
        endpoint = process.stdout.readline().decode().strip()
        assert endpoint.startswith("http://127.0.0.1:") and endpoint.endswith("/dav")
        settings["endpoint"] = endpoint
        yield root / "storage" / settings["directory"] / "siyuan/repo"
    finally:
        process.stdin.close()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
        process.stdout.close()


def native(binary, settings, root, action):
    if action == "pull":
        (root / "data").mkdir(parents=True)
        (root / "data/to-be-removed").write_bytes(b"local temporary placeholder")
    result = subprocess.run([binary, action, root], cwd=root, input=line(settings), capture_output=True, timeout=60)
    if result.returncode:
        raise AssertionError((action, result.returncode))


def go_transfer(binary, root, settings, repo):
    original = root / "go-origin"
    expected = fixture(original / "data", True)
    native(binary, settings, original, "push")
    assert (repo / "refs/latest").read_bytes() == (original / "repo/refs/latest").read_bytes()
    assert not (repo / "lock-sync").exists()
    print("Go published a real WebDAV snapshot", flush=True)
    return expected


def dav(cli, settings, *arguments, reject=False):
    # The client must ignore ambient proxy settings and never print any credentials.
    proxy = "http://127.0.0.1:1"
    env = dict(os.environ, HTTP_PROXY=proxy, HTTPS_PROXY=proxy, ALL_PROXY=proxy,
               http_proxy=proxy, https_proxy=proxy, all_proxy=proxy, NO_PROXY="", no_proxy="")
    result = subprocess.run([cli, *arguments], input=line(settings), env=env, capture_output=True, timeout=60)
    for field in ("password", "username", "endpoint", "key"):
        assert settings[field].encode() not in result.stdout + result.stderr
    if reject:
        assert result.returncode != 0, arguments
        return result.stderr.decode()
    if result.returncode:
        raise AssertionError((arguments, result.stderr.decode()))
    return json.loads(result.stdout)


def local(cli, settings, *arguments):
    result = subprocess.run([cli, *arguments], input=settings["key"].encode()+b"\n",
                            capture_output=True, timeout=60)
    if result.returncode:
        raise AssertionError((arguments, result.stderr.decode()))
    return json.loads(result.stdout)


def rust_transfer(cli, root, settings, repo, expected):
    original = (repo / "refs/latest").read_text()
    remote = dav(cli, settings, "webdav-head")
    assert remote["latest"] == original and remote["indexes"] == 1
    downloaded, data = root / "downloaded", root / "restored"
    assert dav(cli, settings, "webdav-pull", downloaded) == remote
    local(cli, settings, "repo-restore", downloaded, data)
    compare(data, expected)
    print("Rust verified and restored every object from Go", flush=True)
    new = "assets/增量.txt"
    expected[new] = "Rust 新增内容".encode()
    (data / new).write_bytes(expected[new])
    update = root / "update"
    built = local(cli, settings, "repo-create", data, update, downloaded)
    result = dav(cli, settings, "webdav-push", update, remote["token"])
    assert result["latest"] == built["id"] and result["lease_released"] and result["catalog_current"]
    assert result["uploaded"] == 2 and result["reused"] > 2, result
    assert not (repo / "lock-sync").exists()
    assert (repo / "indexes" / original).is_file()
    assert dav(cli, settings, "webdav-head")["indexes"] == 2
    dav(cli, settings, "webdav-push", update, remote["token"], reject=True)
    print("Rust published a two-object increment and rejected its stale token", flush=True)
    return result


@contextmanager
def fault(root, mode):
    (root / "mode").write_text(mode)
    try:
        yield
    finally:
        (root / "mode").write_text("")


def read_safety(cli, root, settings, repo):
    fresh = root / "should-not-exist"
    before = (repo / "refs/latest").read_bytes()
    for mode in ("html", "oversized", "busy", "hidden", "redirect", "disconnect"):
        with fault(root, mode):
            dav(cli, settings, "webdav-pull", fresh, reject=True)
        assert not fresh.exists() and not list(root.glob(".obobsang-*"))
    assert "no-follow" not in (root / "requests").read_text()
    for invalid in (dict(settings, key=config()["key"]), dict(settings, password=secrets.token_hex(18))):
        dav(cli, invalid, "webdav-pull", fresh, reject=True)
        assert not fresh.exists()
    existing = root / "existing"
    existing.mkdir()
    (existing / "keep").write_bytes(b"keep")
    dav(cli, settings, "webdav-pull", existing, reject=True)
    compare(existing, {"keep": b"keep"})
    # The server deliberately returns a bad pointer, never a valid client path.
    (repo / "refs/latest").write_text("../bad/" + "0"*33)
    dav(cli, settings, "webdav-pull", fresh, reject=True)
    assert "bad/" not in (root / "requests").read_text()
    (repo / "refs/latest").write_bytes(before)
    chunk = next((repo / "objects").glob("*/*"))
    original = chunk.read_bytes()
    chunk.write_bytes(original[:-1] + bytes([original[-1] ^ 1]))
    dav(cli, settings, "webdav-pull", fresh, reject=True)
    assert not fresh.exists() and not list(root.glob(".obobsang-*"))
    chunk.write_bytes(original)
    print("Rejected bad credentials, broken transfers, redirects, malformed refs and modified objects", flush=True)


def contention(binary, cli, root, settings, renew):
    settings = dict(settings, directory="rust initial")
    repo = root / "storage" / settings["directory"] / "siyuan/repo"
    data, initial = root / "small-data", root / "small-repo"
    expected = fixture(data, False)
    first = local(cli, settings, "repo-create", data, initial)
    assert dav(cli, settings, "webdav-head")["token"] == "empty"
    with fault(root, "ignore-conditions"):
        dav(cli, settings, "webdav-push", initial, "empty", reject=True)
    assert not (repo / "lock-sync").exists() and not (repo / "refs/latest").exists()
    published = dav(cli, settings, "webdav-push", initial, "empty")
    assert published["latest"] == first["id"] and published["reused"] == 0
    native(binary, settings, root / "read-initial", "pull")
    compare(root / "read-initial/data", expected)
    dav(cli, settings, "webdav-push", initial, "empty", reject=True)
    print("Rust initialized a new cloud repository and Go verified it", flush=True)
    head = dav(cli, settings, "webdav-head")
    lock = repo / "lock-sync"
    current = {"deviceID": "another", "time": int(time.time() * 1000), "leaseID": "active"}
    lock.write_bytes(line(current))
    dav(cli, settings, "webdav-push", initial, head["token"], reject=True)
    assert json.loads(lock.read_bytes()) == current
    lock.write_bytes(line(dict(current, time=current["time"]-66000)))
    log, event = root / "requests", f"PUT {settings['directory']}/siyuan/repo/lock-sync"
    before = log.read_text().count(event)
    with fault(root, "renew" if renew else ""):
        noop = dav(cli, settings, "webdav-push", initial, head["token"])
    writes = log.read_text().count(event) - before
    if renew:
        assert writes >= 2, writes
        print("Lease renewed during a slow transfer", flush=True)
    assert noop["uploaded"] == 0 and noop["lease_released"] and not lock.exists()
    with fault(root, "weak"):
        weak = dav(cli, settings, "webdav-head")
        dav(cli, settings, "webdav-push", initial, weak["token"], reject=True)
    assert not lock.exists()
    candidates = []
    for i in range(2):
        folder = root / f"branch-{i}"
        (data / "note.txt").write_text(f"branch {i}")
        built = local(cli, settings, "repo-create", data, folder, initial)
        candidates.append((folder, built["id"]))

    def attempt(item):
        folder, index = item
        try:
            response = dav(cli, settings, "webdav-push", folder, head["token"])
        except AssertionError as error:
            if "其他设备" not in str(error):
                raise
            return None
        assert response["latest"] == index
        return index

    with ThreadPoolExecutor(max_workers=2) as pool:
        results = list(pool.map(attempt, candidates))
    winner, = [value for value in results if value is not None]
    pointer = repo / "refs/latest"
    assert pointer.read_text() == winner and not lock.exists()
    active = next(path for path, index in candidates if index == winner)
    base = dav(cli, settings, "webdav-head")
    dav(cli, settings, "webdav-push", initial, base["token"], reject=True)
    print("Exactly one writer advanced the pointer, with live and expired leases checked", flush=True)

    (data / "note.txt").write_text("lease replacement")
    next_repo = root / "lease-update"
    next_tip = local(cli, settings, "repo-create", data, next_repo, active)
    with fault(root, "steal"):
        dav(cli, settings, "webdav-push", next_repo, base["token"], reject=True)
    assert json.loads(lock.read_bytes())["leaseID"] == "theirs" and pointer.read_text() == winner
    # Reset only the fixture server after simulating another writer.
    lock.unlink()
    with fault(root, "race"):
        dav(cli, settings, "webdav-push", next_repo, base["token"], reject=True)
    assert pointer.read_text() == "f"*40 and not lock.exists()
    pointer.write_text(winner)
    # Same ID but a fresh ETag is a different version.
    dav(cli, settings, "webdav-push", next_repo, base["token"], reject=True)
    base = dav(cli, settings, "webdav-head")
    with fault(root, "lost-ack"):
        message = dav(cli, settings, "webdav-push", next_repo, base["token"], reject=True)
    assert "未能确认" in message and pointer.read_text() == next_tip["id"]
    lost = dav(cli, settings, "webdav-head")
    assert not lost["catalog_current"]
    (data / "note.txt").write_text("catalog repair")
    last_repo = root / "final"
    local(cli, settings, "repo-create", data, last_repo, next_repo)
    # Do not strand the last committed snapshot outside the history list.
    dav(cli, settings, "webdav-push", last_repo, lost["token"], reject=True)
    assert pointer.read_text() == next_tip["id"]
    repaired = dav(cli, settings, "webdav-push", next_repo, lost["token"])
    assert repaired["catalog_current"] and repaired["uploaded"] == 0
    latest = dav(cli, settings, "webdav-head")
    with fault(root, "catalog-failure"):
        partial = dav(cli, settings, "webdav-push", last_repo, latest["token"])
    assert partial["latest"] == pointer.read_text() and not partial["catalog_current"]
    base = dav(cli, settings, "webdav-head")
    assert dav(cli, settings, "webdav-push", last_repo, base["token"])["catalog_current"]
    assert not lock.exists()
    native(binary, settings, root / "recovered", "pull")
    compare(root / "recovered/data", dict(expected, **{"note.txt": b"catalog repair"}))
    final = dav(cli, settings, "webdav-head")
    assert final["indexes"] == 4 and final["catalog_current"]
    print("Lease replacement, CAS conflict, lost acknowledgement and catalog repair verified", flush=True)
    return {"initial": published, "race_winner": winner, "lost_ack_recovered": lost["latest"],
            "repaired_catalog_entries": final["indexes"], "stale_takeover_lock_writes": writes}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path, nargs="?")
    parser.add_argument("--go-only", action="store_true")
    parser.add_argument("--renew", action="store_true", help="also exercise a 20-second lock renewal")
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    parser.add_argument("--toolchain", type=Path, default=WORKSPACE / ".siyuan-dev")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    if bool(args.cli) == args.go_only:
        parser.error("specify --go-only or a built obobsang-cli")
    with tempfile.TemporaryDirectory(prefix="obobsang-dav-") as tmp:
        root = Path(tmp)
        binary = build(root, args)
        settings = config()
        with server(binary, root, settings) as repo:
            expected = go_transfer(binary, root, settings, repo)
            if args.cli:
                cli = args.cli.resolve()
                result = rust_transfer(cli, root, settings, repo, expected)
            native(binary, settings, root / "readback", "pull")
            compare(root / "readback/data", expected)
            print("Go read back the snapshot and history catalog", flush=True)
            if args.cli:
                read_safety(cli, root, settings, repo)
                extra = contention(binary, cli, root, settings, args.renew)
                if args.report:
                    with args.report.open("x", encoding="utf-8") as out:
                        json.dump({"incremental": result, "checks": extra, "verified_files": len(expected),
                                   "verified_bytes": sum(map(len, expected.values()))}, out, indent=2)
                        out.write("\n")


if __name__ == "__main__":
    main()
