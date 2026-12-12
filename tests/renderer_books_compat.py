"""Exercise the upstream notebook flow and reopen the Rust export in Go."""
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from api_native import kernel_api, post

BOOK = "20251229084023-rendert"
APP = Path("../siyuanVIP/app").resolve()
KERNEL = Path("../.siyuan-dev/SiYuan-Kernel").resolve()


def projection(data):
    # IDs are generated independently. Compare the visible order, names and
    # metadata including the closed-on-restore flag.
    return [(b["name"], b["icon"], b["closed"], b["sortMode"])
            for b in data["notebooks"]]


def scenario(call):
    def run(endpoint, **body):
        route = "notebook/" + endpoint if "/" not in endpoint else endpoint
        response = call(route, body)
        assert response["code"] == 0, (route, response)
        return response["data"]

    second = run("createNotebook", name="工作")["notebook"]["id"]
    run("setNotebookIcon", notebook=second, icon="1f34e")
    run("renameNotebook", notebook=second, name="新工作")
    result = run("reorder", sourceIDs=[second], targetID=BOOK, position="before")
    assert result == {"changed": True}, result
    run("closeNotebook", notebook=second)
    run("openNotebook", notebook=second)
    before = projection(run("lsNotebooks", flashcard=False))
    run("removeNotebook", notebook=second)
    removed = projection(run("lsNotebooks", flashcard=False))
    history = run("history/getNotebookHistory")
    item = history["histories"][0]["items"][0]
    assert item["title"] == "新工作" and item["op"] == "delete"
    run("history/rollbackNotebookHistory", historyPath=item["path"])
    after = projection(run("lsNotebooks", flashcard=False))
    assert after[0][2] is True
    return before, removed, after


def main():
    harness = Path(os.environ["CARGO_TARGET_DIR"]) / "debug/examples/renderer_tree_interop"
    with TemporaryDirectory() as tmp:
        folder = Path(tmp)
        for root in (folder / "workspace/data", folder / "source"):
            conf = root / BOOK / ".siyuan/conf.json"
            conf.parent.mkdir(parents=True)
            conf.write_text(json.dumps(dict(name="文件树", sort=1, sortMode=6, closed=False)))
        with kernel_api(folder, APP, KERNEL) as base:
            native = scenario(lambda k, v: post(base, k, v))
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
        assert native == actual, (native, actual)
        with kernel_api(folder / "second", APP, KERNEL) as base:
            books = post(base, "notebook/lsNotebooks", {"flashcard": False})
            assert projection(books["data"]) == native[-1], books
        print("Native notebook workflow and kernel readback verified.")


if __name__ == "__main__":
    main()
