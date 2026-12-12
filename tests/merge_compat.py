"""Compare DejaVu Sync decisions and round-trip a Rust merge offline."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from dejavu import HERE, WORKSPACE, compare
from webdav_compat import build, config, dav, line, local, native, server

BOX = "20250101000000-aaaaaaa"
DOC = "20250101000001-bbbbbbb"
PARENT = "20250101000002-ccccccc"
BASE_TIME = 1735689600


def generate(root, args):
    cloud = build(root, args)
    tool = args.toolchain.resolve()
    env = dict(os.environ, GOENV="off", GOFLAGS="", GOWORK="off", GOPROXY="off",
               GOSUMDB="off", GOTOOLCHAIN="local", GONOPROXY="none",
               GOROOT=str(tool / "go"), GOPATH=str(tool / "gopath"),
               GOMODCACHE=str(tool / "gopath/pkg/mod"), GOCACHE=str(tool / "go-cache"))
    sync = root / "sync"
    subprocess.run([tool / "go/bin/go", "build", "-mod=readonly", "-o", sync, HERE / "merge.go"],
                   cwd=root, env=env, check=True)
    (root / "merge-fixture").touch()
    return cloud, sync


def doc(identifier, text, fold=False):
    attrs = {"id": "20250101000003-ddddddd" if identifier == DOC else "20250101000004-eeeeeee"}
    if fold:
        attrs["fold"] = "1"
    data = {"ID": identifier, "Type": "NodeDocument", "Spec": "2",
            "Properties": {"id": identifier, "title": "合并 🪴"},
            "Children": [{"ID": attrs["id"], "Type": "NodeParagraph", "Properties": attrs,
                          "Children": [{"Type": "NodeText", "Data": text}]}]}
    return json.dumps(data, ensure_ascii=False)


def snapshot(folder):
    return {p.relative_to(folder).as_posix(): p.read_bytes() for p in folder.rglob("*") if p.is_file()}


def fingerprint(path):
    return {name: hashlib.sha256(raw).hexdigest() for name, raw in snapshot(path).items()}


def write(data, name, value, stamp=0):
    path = data / name
    if value is None:
        path.unlink()
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(value)
    when = BASE_TIME + stamp
    os.utime(path, (when, when))


def branches(root, sync, settings):
    def phase(name):
        result = subprocess.run([sync, name, root], cwd=root, input=(settings["key"]+"\n").encode(),
                                capture_output=True, timeout=90)
        if result.returncode:
            raise AssertionError((name, result.stderr.decode(errors="replace")[-400:]))

    a, b = root / "a/data", root / "b/data"
    for name in ("local-only", "cloud-only", "local-delete", "cloud-delete", "both-delete",
                 "same-second", "stale", "boundary", "local-remove", "cloud-remove",
                 "metadata", "same-edit", "rename"):
        write(a, name + ".txt", "base-" + name)
    write(a, "seed.txt", "seed")
    write(a, f"{BOX}/.siyuan/conf.json", '{"name":"合并测试"}')
    write(a, f"{BOX}/{DOC}.sy", doc(DOC, "折叠"))
    write(a, f"{BOX}/{PARENT}.sy", doc(PARENT, "移动"))
    write(b, "seed.txt", "seed")
    phase("initial")
    compare(b, snapshot(a))
    base = root / "base"
    shutil.copytree(root / "b/repo", base)
    for folder, side in ((a, "cloud"), (b, "local")):
        write(folder, side + "-only.txt", side, 1)
        write(folder, side + "-delete.txt", None)
        write(folder, side + "-add.txt", side, 2)
        write(folder, "both-delete.txt", None)
        write(folder, "same-second.txt", "remote" if side == "cloud" else "device", 3)
        write(folder, "stale.txt", side, 425 if side == "cloud" else 4)
        write(folder, "boundary.txt", side, 424 if side == "cloud" else 4)
        write(folder, "local-remove.txt", None if side == "local" else "remote", 3)
        write(folder, "cloud-remove.txt", None if side == "cloud" else "device", 4)
        write(folder, "both-add.txt", side, 5)
        write(folder, "same-edit.txt", "identical", 7 if side == "cloud" else 6)
    write(a, "metadata.txt", "base-metadata", 40)
    write(b, "rename.txt", None)
    write(b, "renamed.txt", "base-rename", 10)
    write(a, f"{BOX}/{DOC}.sy", doc(DOC, "原版内容"), 10)
    write(b, f"{BOX}/{DOC}.sy", doc(DOC, "折叠", True), 9)
    write(a, f"{BOX}/{PARENT}.sy", None)
    write(a, f"{BOX}/{DOC}/{PARENT}.sy", doc(PARENT, "移动"), 11)
    phase("branches")
    local_repo, cloud_repo = root / "local", root / "cloud"
    shutil.copytree(root / "b/repo", local_repo)
    shutil.copytree(root / "a/repo", cloud_repo)
    phase("decide")
    return base, local_repo, cloud_repo, snapshot(b), json.loads((root / "conflicts.json").read_bytes())


def check(cli, root, args):
    settings = config()
    cloud, sync = generate(root, args)
    base, device, remote, expected, decisions = branches(root, sync, settings)
    print("Go Sync recorded", len(decisions), "conflicts")
    with server(cloud, root, settings):
        published = dav(cli, settings, "webdav-push", remote, "empty")
        pulled = root / "pulled"
        head = dav(cli, settings, "webdav-pull", pulled)
        assert head["latest"] == published["latest"]
        sources = [base, device, pulled]
        saved = list(map(fingerprint, sources))
        preview = local(cli, settings, "repo-merge-preview", *sources)
        observed = [{k: row[k] for k in ("path", "conflict", "suggested")}
                    for row in preview["changes"] if row["conflict"]]
        assert len(decisions) == 6 and observed == decisions, (observed, decisions)
        assert preview["conflicts"] == len(observed)
        rows = {row["path"]: row for row in preview["changes"]}
        assert rows["/rename.txt"]["local_delta"] == "move"
        assert rows[f"/{BOX}/{PARENT}.sy"]["cloud_delta"] == "move"
        assert rows[f"/{BOX}/{DOC}.sy"]["suggested"] == "cloud"
        # Native diffLocalFiles retains the old entry when only mtime changes.
        assert "/metadata.txt" not in rows
        assert rows["/boundary.txt"]["suggested"] == "local"
        assert rows["/stale.txt"]["suggested"] == "cloud"
        choices = [{"path": c["path"], "side": c["suggested"]} for c in decisions]
        output = root / "merged"
        command = [cli, "repo-merge", *sources, output]
        body = {"key": settings["key"], "token": preview["token"], "choices": choices}
        for reject in (dict(body, token="0"*64), dict(body, choices=choices[:-1])):
            result = subprocess.run(command, input=line(reject), capture_output=True, timeout=60)
            assert result.returncode and not output.exists() and not list(root.glob(".obobsang-*"))
        result = subprocess.run(command, input=line(body), capture_output=True, timeout=60)
        assert not result.returncode, result.stderr.decode()
        merged = json.loads(result.stdout)
        assert list(map(fingerprint, sources)) == saved
        assert len(local(cli, settings, "repo-list", output)) == 4
        restored = root / "restored"
        local(cli, settings, "repo-restore", output, restored)
        compare(restored, expected)
        print("Rust matched all Go conflict decisions and materialized file bytes")
        update = dav(cli, settings, "webdav-push", output, head["token"])
        assert update["latest"] == merged["id"] and update["reused"] and update["uploaded"]
        native(cloud, settings, root / "verified", "pull")
        compare(root / "verified/data", expected)
        assert dav(cli, settings, "webdav-head")["indexes"] == 2
        print("Original DejaVu read back the published incremental merge")
        return {"conflicts": decisions, "verified_files": len(expected), "changed": len(rows),
                "publish": update, "input_repositories_unchanged": True}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    parser.add_argument("--toolchain", type=Path, default=WORKSPACE / ".siyuan-dev")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="obobsang-merge-") as tmp:
        report = check(args.cli.resolve(), Path(tmp), args)
        if args.report:
            with args.report.open("x", encoding="utf-8") as output:
                json.dump(report, output, indent=2)
                output.write("\n")


if __name__ == "__main__":
    main()
