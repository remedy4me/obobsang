"""Open Rust's per-block database selections in an isolated SiYuan kernel."""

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
BOOK = "20210808180117-czj9bvb"
SELECTED = "custom-sy-av-view"
VISIBLE = "custom-sy-av-visible-views"


def check_files(guide, data, ids):
    def block(folder, document, block_id):
        path, = folder.rglob(document + ".sy")
        tree = json.loads(path.read_bytes())
        if tree["Spec"] != "2":
            raise AssertionError("switching a database view upgraded the document")
        node, = (n for n in tree["Children"] if n.get("ID") == block_id)
        if node["Type"] != "NodeAttributeView" or node["AttributeViewID"] != ids["av"]:
            raise AssertionError("database binding changed")
        return node

    original = block(guide, ids["doc"], ids["block"])
    exported = block(data / BOOK, ids["doc"], ids["block"])
    mirror = block(data / BOOK, ids["other"], ids["mirror"])
    for node, layout in ((original, "gallery"), (exported, "table"), (mirror, "gallery")):
        if node["AttributeViewType"] != layout or node["Properties"][SELECTED] != ids[layout]:
            raise AssertionError(f"wrong saved {layout} selection: {node}")
    if mirror["Properties"][VISIBLE] != f"{ids['gallery']}, {ids['table']},{ids['gallery']}":
        raise AssertionError("changing the selection also changed tab visibility")
    av = Path("storage/av") / (ids["av"] + ".json")
    source = json.loads((guide / av).read_bytes())
    if source["spec"] != 3 or source["viewID"] != ids["gallery"]:
        raise AssertionError("expected a legacy database with a non-first global viewID")
    if (guide / av).read_bytes() != (data / av).read_bytes():
        raise AssertionError("a block-level selection rewrote the shared database")


# tests/interop.py starts its own test at import time. Use its JSON protocol
# here with a dedicated process and check its workspace before any writes.
def check_kernel(folder, app, kernel, ids, port):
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

    def check_view(block, layout, explicit=True):
        # No viewID override: the kernel must discover the preference itself.
        rendered = post("av/renderAttributeView", id=ids["av"], blockID=block,
                        createIfNotExist=False, deferHTTPTemplates=True)
        if (rendered["id"], rendered["viewID"], rendered["viewType"]) != (
                ids["av"], ids[layout], layout):
            raise AssertionError(f"wrong automatic selection for {block}")
        if "三体" not in json.dumps(rendered["view"], ensure_ascii=False):
            raise AssertionError(f"missing guide rows in {layout}")
        if explicit:
            attrs = post("attr/getBlockAttrs", id=block)
            dom = post("block/getBlockDOM", id=block)["dom"]
            if attrs.get(SELECTED) != ids[layout] or f'data-av-type="{layout}"' not in dom:
                raise AssertionError(f"{block}: saved selection and editor layout disagree")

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
            check_view(ids["block"], "table")
            check_view(ids["mirror"], "gallery")
            check_view(ids["fallback"], "table", explicit=False)
            post("av/setDatabaseBlockView", id=ids["mirror"], avID=ids["av"], viewID=ids["table"])
            check_view(ids["mirror"], "table")
            check_view(ids["block"], "table")
            post("av/setDatabaseBlockView", id=ids["block"], avID=ids["av"], viewID=ids["gallery"])
            check_view(ids["block"], "gallery")
            check_view(ids["mirror"], "table")
            post("sqlite/flushTransaction")
            # SiYuan removes its built-in guide and the corresponding AVs
            # during shutdown. Preserve the native files before that cleanup.
            for sub in (BOOK, "storage/av"):
                shutil.copytree(workspace / "data" / sub, folder / "readback" / sub)
            saved = folder / "readback/storage/av" / (ids["av"] + ".json")
            av = json.loads(saved.read_bytes())
            if av["spec"] >= 7 and "viewID" in av:
                raise AssertionError("unexpected legacy selected view on upgraded database")
            print(f"SiYuan {info['siyuanVer']} opened the guide table, independent gallery mirror "
                  f"and first-view fallback without a viewID override (AV spec 3 -> {av['spec']}).",
                  flush=True)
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
    with tempfile.TemporaryDirectory(prefix="obobsang-av-view-") as tmp:
        folder = Path(tmp)
        app = folder / "app"
        for sub in ("appearance", "stage", "guide"):
            shutil.copytree(args.app / sub, app / sub)
        guide = app / "guide" / BOOK
        workspace = folder / "workspace"
        workspace.mkdir()
        output = workspace / "data"
        example = ["cargo", "run", "--locked", "--no-default-features", "--example", "av_view_interop", "--"]
        ids = json.loads(subprocess.check_output([*example, output, guide], cwd=ROOT))
        check_files(guide, output, ids)
        check_kernel(folder, app, args.kernel.resolve(), ids, args.port)
        subprocess.run([*example, "--read-back", folder / "readback"], cwd=ROOT, check=True)


if __name__ == "__main__":
    main()
