"""Check explicit subtree edits, soft deletion and undo against native loopback DejaVu."""
import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import select
import sqlite3
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from automatic_backup import WORKSPACE, s3_compat, service, webdav_compat
from sync_updates import files
from sync_updates_desktop import BOX, DOC, DOOMED, TARGET, structure


def seed(root):
    source = root / "original/data"
    structure(source)
    (root / "private.dat").write_bytes((source / BOX / DOC / "assets/private.dat").read_bytes())
    for n, (parent, name) in enumerate(((DOC, "移动子页"), (DOOMED, "回收子页")), 4):
        child = json.loads((source / BOX / f"{parent}.sy").read_bytes())
        key = child["ID"] = child["Properties"]["id"] = f"20261027110400-doc000{n}"
        child["Properties"]["title"] = name
        child["Children"][0]["ID"] = f"20261027110200-par000{n}"
        (source / BOX / parent / f"{key}.sy").write_text(json.dumps(child, ensure_ascii=False))
    (root / "baseline").mkdir()
    return files(source)


@contextmanager
def open_session(argv, settings, folder):
    proc = subprocess.Popen(argv, cwd=folder, stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE)

    def check(raw):
        for name in ("key", "access_key", "secret_key", "username", "password"):
            if name in settings:
                assert settings[name].encode() not in raw

    def send(payload, reject=False):
        proc.stdin.write(webdav_compat.line(payload))
        proc.stdin.flush()
        assert select.select([proc.stdout], [], [], 60)[0], "no response"
        raw = proc.stdout.readline()
        check(raw)
        if reject:
            assert proc.wait(timeout=5) != 0 and not raw
            return
        if not raw:
            error = proc.stderr.read()
            check(error)
            raise AssertionError(error.decode())
        return json.loads(raw)
    try:
        yield send, send(settings)
    finally:
        proc.stdin.close()
        try:
            proc.wait(timeout=10)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            proc.stdout.close()
            check(proc.stderr.read())
            proc.stderr.close()


def inspect(root):
    db = sqlite3.connect(f"file:{root / 'profile/notes.sqlite'}?mode=ro", uri=True)
    try:
        return db.execute(
            "SELECT n.id,n.title,n.body,n.trash,n.position,n.source_path,p.title FROM notes n "
            "LEFT JOIN notes p ON n.parent=p.id WHERE n.source_path IS NOT NULL ORDER BY n.id"
        ).fetchall()
    finally:
        db.close()


def run(args, root, provider):
    def fixture(*actions):
        return subprocess.run([args.worker, *actions], cwd=root, stdout=subprocess.PIPE,
                              timeout=15, check=True).stdout

    initial = seed(root)
    book = str(json.loads(fixture("init"))["book"])
    prefix = "s3" if provider == s3_compat else "webdav"
    transfer = provider.s3 if provider == s3_compat else provider.dav
    local = webdav_compat.local
    with service(args, root, provider) as (native, cfg, read):
        # The actual Go client publishes the base. Never create or edit a receipt by hand.
        provider.native(native, cfg, root / "baseline", "push")
        common = [prefix, root / "profile", "isolated", book]
        with open_session([args.cli, "repo-updates", *common, "-"], cfg, root) as (_, anchor):
            assert anchor["latest"] == read()["refs/latest"].decode()
        fixture("edit", book)
        fixture("peer")
        baseline, peer = root / "baseline/repo", root / "peer"
        local(args.cli, cfg, "repo-create", peer, root / "remote", baseline)
        head = transfer(args.cli, cfg, prefix + "-head")
        transfer(args.cli, cfg, prefix + "-push", root / "remote", head["token"])
        published = read()
        before = inspect(root)
        args_write = [args.cli, "repo-updates-write", *common, anchor["path"]]
        denied = ("plain", "partial", "duplicate", "reordered", "stale", "readonly")
        for case in (*denied, "undo", "finish"):
            argv = [args.cli, "repo-updates", *common, anchor["path"]] if case == "readonly" else args_write
            with open_session(argv, cfg, root) as (send, review):
                merge = review["merge"]
                conflicts = [item for item in merge["changes"] if item["conflict"]]
                assert any(c["conflict"] == "local-upsert-cloud-remove" for c in conflicts)
                assert any(c["conflict"] == "divergent-move" for c in conflicts)
                select_cloud = [dict(path=c["path"], side="cloud") for c in conflicts]
                approval = send(dict(action="prepare", token=merge["token"], choices=select_cloud))
                assert approval["reason"] is None, approval["reason"]
                effects = approval["effects"]
                assert sorted(e["action"] for e in effects) == [
                    "hide_asset", "move", "move", "move_asset", "trash", "trash"
                ], effects
                assert len(approval["updates"]) == 1 and not approval["additions"]
                payload = dict(action="apply_changes", effects=effects, confirmation=approval["confirmation"])
                if case == "plain":
                    payload = dict(action="apply", confirmation=approval["confirmation"])
                if case == "partial":
                    payload["effects"] = effects[:-1]
                if case == "duplicate":
                    payload["effects"] = [*effects[:-1], effects[0]]
                if case == "reordered":
                    payload["effects"] = effects[::-1]
                if case == "stale":
                    again = send(dict(action="prepare", token=merge["token"], choices=select_cloud))
                    assert approval["confirmation"] != again["confirmation"] and effects == again["effects"]
                if case in denied:
                    send(payload, reject=True)
                    assert inspect(root) == before
                    continue
                result = send(payload)
                assert result["undo"] and result["anchor_ready"] and len(result["applied"]) == 4
                rows = {r[1]: r for r in inspect(root)}
                assert rows["传输 🌱"][-1] == "目标目录" and rows["移动子页"][-1] == "传输 🌱"
                assert rows["待回收"][2:4] == ("keep even in trash", 1) and rows["回收子页"][3] == 1
                if case == "undo":
                    assert send(dict(action="undo", token=result["undo"])) == result["applied"]
                    assert inspect(root) == before
                else:
                    send_result = result
            if case == "undo":
                fixture("restored", book)
                assert files(root / "restored") == files(root / "before")
        fixture("after", book)
        local(args.cli, cfg, "repo-restore", send_result["recovery"], root / "recovery")
        local(args.cli, cfg, "repo-restore", send_result["merged"], root / "merged")
        assert files(root / "recovery") == files(root / "before")
        assert files(root / "original-copy") == files(root / "original/data") == initial
        assert files(root / "merged") == files(root / "after") == files(peer)
        assert (root / "after" / BOX / TARGET / DOC / "assets/private.dat").read_bytes() == initial[f"{BOX}/{DOC}/assets/private.dat"]
        assert read() == published and "lock-sync" not in published
        provider.native(native, cfg, root / "verified", "pull")
        assert files(root / "verified/data") == files(root / "after")

        # A changed attachment is never authorized as a move of identical bytes.
        (peer / BOX / TARGET / DOC / "assets/private.dat").write_bytes(b"changed outside")
        local(args.cli, cfg, "repo-create", peer, root / "unsafe", root / "remote")
        head = transfer(args.cli, cfg, prefix + "-head")
        transfer(args.cli, cfg, prefix + "-push", root / "unsafe", head["token"])
        latest, prior = read(), inspect(root)
        with open_session([args.cli, "repo-updates-write", *common, send_result["download"]], cfg, root) as (send, review):
            assert review["merge"]["conflicts"] == 0
            approval = send(dict(action="prepare", token=review["merge"]["token"], choices=[]))
            assert approval["reason"] and not approval["effects"]
            send(dict(action="apply", confirmation=approval["confirmation"]), reject=True)
        assert prior == inspect(root) and latest == read()
        return dict(native=True, move=2, trash=2, private_assets=2, conflicts=len(conflicts),
                    undo=True, unauthorized=len(denied), resource_overwrite_blocked=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    parser.add_argument("--cli", required=True, type=Path)
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    parser.add_argument("--toolchain", type=Path, default=WORKSPACE / ".siyuan-dev")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    args.worker, args.cli = args.worker.resolve(), args.cli.resolve()
    results = {}
    for backend in (s3_compat, webdav_compat):
        with tempfile.TemporaryDirectory(prefix="sync-structure-") as tmp:
            result = run(args, Path(tmp), backend)
            results[backend.__name__] = result
            print(backend.__name__, result, flush=True)
    if args.report:
        with args.report.open("x", encoding="utf-8") as out:
            json.dump(results, out, ensure_ascii=False, indent=2)
            out.write("\n")
