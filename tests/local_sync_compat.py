"""Check byte-exact import snapshots and open the synchronized .sy tree with SiYuan."""

import argparse
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
TEXTS = {
    "parent": ("同步父文档", "普通更新完成"),
    "existing": ("已有文档", "冲突采用源版本"),
    "child": ("新增子文档", "新增一级内容"),
    "leaf": ("新增孙文档", "新增二级内容"),
}
EDGES = [("parent", "leaf", "新增目标"), ("leaf", "existing", "原有目标")]


def files(folder):
    return {path.relative_to(folder): path.read_bytes() for path in folder.rglob("*") if path.is_file()}


def check_exports(folder, ids):
    original = files(folder / "source/initial")
    snapshot = files(folder / "snapshot")
    if original != snapshot:
        raise AssertionError("snapshot differs from the original import")
    expected = {ids[key]["doc"] for key in ("parent", "existing")}
    if {p.stem for p in snapshot if p.suffix == ".sy"} != expected:
        raise AssertionError("the original snapshot includes an added document")
    if original[Path("assets/sample.bin")] != bytes([0, 255, 42, 0]):
        raise AssertionError("binary resource missing from snapshot")
    incoming = files(folder / "source/data")
    if incoming != files(folder / "expected"):
        raise AssertionError("synchronization changed the source files")
    current = files(folder / "workspace/data")
    if current.keys() != incoming.keys():
        raise AssertionError(f"changed workspace paths: {current.keys() ^ incoming.keys()}")
    for path, actual in current.items():
        expected = incoming[path]
        if path.suffix == ".sy":
            expected, actual = json.loads(expected), json.loads(actual)
        if actual != expected:
            raise AssertionError(f"current file differs from the selected source: {path}")


def check_documents(post, ids):
    parent, child = ids["parent"]["doc"], ids["child"]["doc"]
    prefixes = {"parent": "/", "existing": "/", "child": f"/{parent}/", "leaf": f"/{parent}/{child}/"}
    markdown = {}
    for key, (title, text) in TEXTS.items():
        doc, block = ids[key]["doc"], ids[key]["block"]
        expected = prefixes[key] + doc + ".sy"
        for identity in (doc, block):
            if post("block/getBlockInfo", id=identity)["path"] != expected:
                raise AssertionError(f"wrong document or paragraph path for {key}")
        if post("attr/getBlockAttrs", id=doc)["title"] != title:
            raise AssertionError(f"wrong title for {key}")
        markdown[key] = post("block/getBlockKramdown", id=block)["kramdown"]
        if text not in markdown[key]:
            raise AssertionError(f"wrong content for {key}: {markdown[key]}")
    for origin, target, label in EDGES:
        block, definition = ids[origin]["block"], ids[target]["block"]
        if f'(({definition} "{label}"))' not in markdown[origin]:
            raise AssertionError(f"missing cross-document reference in {origin}")
        refs = post("block/getRefIDs", id=definition)["refDefs"]
        if not any(r["refID"] == block and definition in r["defIDs"] for r in refs):
            raise AssertionError(f"missing indexed backlink from {origin} to {target}")


def check_kernel(folder, app, kernel, ids, port):
    # tests/interop.py executes its scenarios on import. Use its loopback
    # protocol here with a temporary app, home and fresh kernel process.
    home, workspace = folder / "home", folder / "workspace"
    home.mkdir()
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", port))
        port = probe.getsockname()[1]
    base = f"http://127.0.0.1:{port}/api/"
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def post(endpoint, **values):
        request = urllib.request.Request(base + endpoint, json.dumps(values).encode(),
                                         {"Content-Type": "application/json"})
        with opener.open(request, timeout=10) as response:
            payload = json.load(response)
        if payload["code"] != 0:
            raise AssertionError(f"{endpoint}: {payload}")
        return payload["data"]

    with (folder / "kernel.log").open("wb") as log:
        process = subprocess.Popen(
            [kernel, "serve", "--mode=dev", "--fixed-port=false", f"--port={port}",
             f"--home-dir={home}", f"--workspace={workspace}", f"--wd={app}"],
            cwd=app, env=dict(os.environ, HOME=str(home)), stdout=log, stderr=subprocess.STDOUT)
        try:
            for _ in range(180):
                if process.poll() is not None:
                    raise RuntimeError("isolated SiYuan kernel stopped during startup")
                try:
                    if post("system/bootProgress")["progress"] == 100:
                        break
                except urllib.error.URLError:
                    pass
                time.sleep(0.5)
            else:
                raise TimeoutError("SiYuan did not finish booting")
            info = post("system/getWorkspaceInfo")
            if Path(info["workspaceDir"]).resolve() != workspace.resolve():
                raise RuntimeError("unexpected SiYuan workspace")
            check_documents(post, ids)
            if "gone" in ids:
                for target in ids["gone"].values():
                    if post("block/checkBlockExist", id=target):
                        raise AssertionError("recycled block unexpectedly reappeared")
            print(f"SiYuan {info['siyuanVer']} verified four documents, three levels, two links "
                  "and backlinks.")
        finally:
            process.terminate()
            try:
                process.wait(timeout=20)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path, nargs="?", default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("kernel", type=Path, nargs="?", default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--port", type=int, default=0, help="unused loopback port, default automatic")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="obobsang-local-sync-") as tmp:
        folder = Path(tmp) / "run"
        ids = json.loads(subprocess.check_output(
            ["cargo", "run", "--locked", "--no-default-features", "--example",
             "local_sync_interop", "--", folder], cwd=ROOT))
        check_exports(folder, ids)
        print("Source files and the original two-document snapshot remained byte-exact.", flush=True)
        app = folder / "app"
        for sub in ("appearance", "stage", "guide"):
            shutil.copytree(args.app / sub, app / sub)
        check_kernel(folder, app, args.kernel.resolve(), ids, args.port)


if __name__ == "__main__":
    main()
