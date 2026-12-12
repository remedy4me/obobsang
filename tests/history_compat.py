"""Check native history indexing, content, recovered documents and original snapshots."""
import argparse
import datetime
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

from api_native import BOX, ROOT, kernel_api
from notebook_compat import api, files, ready

DOC = "20261027110000-doc0001"
ORPHAN = "20261027110000-doc0002"
BLOCKS = {DOC: "20261027110000-par0001", ORPHAN: "20261027110000-par0002"}
OLD = {DOC: "archived text", ORPHAN: "orphan text"}


def document(key, text):
    return json.dumps({
        "ID": key, "Type": "NodeDocument", "Spec": "2",
        "Properties": {"id": key, "title": "History " + key[-1], "type": "doc", "updated": key[:14]},
        "Children": [{"ID": BLOCKS[key], "Type": "NodeParagraph",
                      "Properties": {"id": BLOCKS[key]}, "Children": [{"Type": "NodeText", "Data": text}]}],
    })


def seed(workspace, archived):
    book = workspace / "data" / BOX
    (book / ".siyuan").mkdir(parents=True)
    (book / ".siyuan/conf.json").write_text(json.dumps({"name": "Archive book", "closed": False, "encrypted": False}))
    for key, text in (OLD if archived else {DOC: "current text"}).items():
        (book / (key + ".sy")).write_text(document(key, text))


def native_history(base, workspace):
    for key in OLD:
        api(base, "history/createDocHistory", id=key)
    archive = workspace / "history"
    paths = []
    for key, content in OLD.items():
        candidates = sorted(archive.glob(f"*-update/{BOX}/{key}.sy"))
        assert candidates, key
        source = candidates[-1]
        path = "/history/" + source.relative_to(archive).as_posix()
        stamp = datetime.datetime.strptime(source.parent.parent.name[:17], "%Y-%m-%d-%H%M%S")
        for _ in range(150):
            rows = api(base, "history/getHistoryItems", created=str(int(stamp.timestamp())),
                       op="update", notebook=BOX, type=3, query=key)["items"]
            if any(item["path"] == path and item["id"] == key for item in rows):
                break
            time.sleep(0.1)
        else:
            raise AssertionError((key, path, rows))
        detail = api(base, "history/getDocHistoryContent", historyPath=path, highlight=False)
        assert detail["rootID"] == key and content in detail["content"], detail
        paths.append(path)
    return sorted(paths)


def run(root, app, kernel):
    first = root / "native"
    seed(first / "workspace", True)
    source = root / "source"
    seed(source, False)
    with kernel_api(first, app, kernel) as base:
        ready(base, BOX)
        paths = native_history(base, first / "workspace")
        for path in paths:
            dest = source / path.lstrip("/")
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(first / "workspace" / path.lstrip("/"), dest)
    before = files(source)
    second = root / "verify"
    (second / "workspace").mkdir(parents=True)
    output = subprocess.check_output(
        ["cargo", "run", "--locked", "--offline", "--no-default-features", "--example",
         "history_interop", "--", root], cwd=ROOT, text=True)
    assert sorted(json.loads(output)) == paths
    assert files(source) == before and files(source / "data") == files(root / "original")
    with kernel_api(second, app, kernel) as base:
        ready(base, BOX)
        for key, text in OLD.items():
            assert text in api(base, "block/getBlockKramdown", id=BLOCKS[key])["kramdown"]
        native_history(base, second / "workspace")
    print("SiYuan created and indexed both histories and reopened the restored documents")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="obobsang-history-") as folder:
        run(Path(folder), options.app.resolve(), options.kernel.resolve())
