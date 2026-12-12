"""Compare native document commands in isolated synthetic profiles."""
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from api_native import kernel_api, post

BOOK = "20251229084023-rendert"
A = "20251229084023-rendera"
B = "20251229084023-renderb"
C = "20251229084023-renderc"
APP = Path("../siyuanVIP/app").resolve()
KERNEL = Path("../.siyuan-dev/SiYuan-Kernel").resolve()


def scenario(call):
    def run(endpoint, **body):
        reply = call("filetree/" + endpoint, body)
        assert reply["code"] == 0, (endpoint, reply)
        return reply["data"]

    def pins():
        return [(item["id"], item["path"], item["name"], item["subFileCount"])
                for item in run("getPinnedDocs")]

    def pin(ids, action="pin", target="", after=False):
        run("updatePinnedDocs", ids=ids, action=action, targetID=target, after=after)

    for key, parent, title in [(A, None, "父"), (B, A, "子"), (C, None, "文档")]:
        run("createDocByParent", id=key, parentID=parent, notebook=BOOK,
            title={"format": "plain", "text": title}, markdown="测试")
    pin([A, C, B, C])
    initial = pins()
    pin([C], target=B, after=True)
    ordered = pins()
    pin([B], "unpin")
    unpinned = pins()
    modes = [run("setDocSortMode", id=A, sortMode=mode) for mode in (1, None)]
    request = dict(sourceIDs=[C], targetID=B, respectSort=True, position="before")
    preview = run("reorderDocs", **request, preview=True)
    assert run("getPathByID", id=C)["path"] == f"/{C}.sy"
    change = run("reorderDocs", **request, removeSorts=False)
    assert run("getPathByID", id=C)["path"] == f"/{A}/{C}.sy"
    run("moveDocs", fromPaths=[f"/{A}/{C}.sy"], toNotebook=BOOK, toPath="/")
    daily = dict(notebook=BOOK, date="2024-02-29")
    created = run("createDailyNote", app="test", **daily)
    existing = run("createDailyNote", app="test", **daily)
    info = run("getDailyNoteInfo", **daily)
    assert created["id"] == existing["id"] == info["id"], (created, existing, info)
    run("removeDoc", notebook=BOOK, path=f"/{A}.sy")
    return initial, ordered, unpinned, pins(), modes, preview, change, info["hPath"]


def main():
    with TemporaryDirectory() as tmp:
        folder = Path(tmp)
        for root in (folder / "workspace/data", folder / "source"):
            conf = root / BOOK / ".siyuan/conf.json"
            conf.parent.mkdir(parents=True)
            conf.write_text(json.dumps(dict(name="文件树", sort=1, sortMode=6, closed=False,
                dailyNoteSavePath='/Journal/{{now | date "2006/01/02"}}')))
        with kernel_api(folder, APP, KERNEL) as base:
            def native(k, v):
                r = post(base, k, v)
                post(base, "sqlite/flushTransaction", {})
                return r
            result = scenario(native)

        harness = Path(os.environ["CARGO_TARGET_DIR"]) / "debug/examples/renderer_tree_interop"
        output = folder / "second/workspace/data"
        output.parent.mkdir(parents=True)
        with subprocess.Popen([harness, folder / "source", output], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, text=True) as proc:
            def bridge(route, body):
                print(json.dumps([route, body]), file=proc.stdin, flush=True)
                return json.loads(proc.stdout.readline())
            actual = scenario(bridge)
            proc.stdin.close()
            assert proc.wait(timeout=10) == 0
        assert result == actual, (result, actual)
        with kernel_api(folder / "second", APP, KERNEL) as base:
            pins = post(base, "filetree/getPinnedDocs", {})["data"]
            assert [p["id"] for p in pins] == [C], pins
            daily = post(base, "filetree/getDailyNoteInfo", dict(notebook=BOOK, date="2024-02-29"))
            assert daily["data"]["hPath"] == result[-1] and daily["data"]["existed"], daily
        print("Native navigation and exported pins/daily verified.")


if __name__ == "__main__":
    main()
