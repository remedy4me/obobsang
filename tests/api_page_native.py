"""Exercise editor paging, revision hashes and scoped contexts on synthetic notebooks."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

from api_native import (BOX, CHILD, CHILD_PATH, CP, DOC, H1, H2, LEAF, MISSING, P1, P2, P3,
                        ROOT, SIBLING, differences, kernel_api, post, rust_api, seed)
from dom_tokens import DOM


def matrix(data):
    for key in (DOC, P2, H1, H2, P3, LEAF, CHILD):
        for mode in range(5):
            for size in (0, 1, 2, 5, 30):
                yield "filetree/getDoc", dict(id=key, mode=mode, size=size, includeDocInfo=True)
    for index in (1, 2, 5, 7, 10, 17, 50):
        for mode in range(5):
            yield "filetree/getDoc", dict(id=DOC, index=index, mode=mode, size=2)
    for key in (P1, H1, DOC):
        for word in ("段落", "first", "不存在"):
            for highlight in (False, True):
                for mode in (0, 3):
                    yield "filetree/getDoc", dict(id=key, query=word, highlight=highlight, mode=mode)
    for key in (P1, H1, H2, DOC, P3):
        yield "filetree/getDoc", dict(id=key, isBacklink=True)
    for route in ("ref/getBacklinkDoc", "ref/getBackmentionDoc"):
        for key in (DOC, P2, MISSING, H1):
            for keyword in ("", "子", "不存在"):
                for options in ({}, {"highlight": False}, {"containChildren": False}):
                    yield route, dict(defID=key, refTreeID=CHILD, keyword=keyword, **options)


def dynamic(data):
    path = data / BOX / (DOC + ".sy")
    doc = json.loads(path.read_text())
    ids = [f"20261027111100-par{i:04}" for i in range(230)]
    doc["Children"] = [
        {"ID": key, "Type": "NodeParagraph", "Properties": {"id": key},
         "Children": [{"Type": "NodeText", "Data": str(i)}]} for i, key in enumerate(ids)]
    path.write_text(json.dumps(doc))
    for mode in range(5):
        for key in (DOC, ids[12]):
            yield "filetree/getDoc", dict(id=key, mode=mode, size=2, startID=ids[40], endID=ids[45])
        yield "filetree/getDoc", dict(id=DOC, mode=mode, size=2)


def propagation(data, heading):
    path = data / BOX / CHILD_PATH.lstrip("/")
    doc = json.loads(path.read_text())
    nodes = doc["Children"]
    nodes[0]["Children"].pop(0)
    if heading:
        key = "20261027110202-head111"
        nodes.insert(0, {"ID": key, "Type": "NodeHeading", "HeadingLevel": 1,
                         "Properties": {"id": key, "updated": key[:14]},
                         "Children": [{"Type": "NodeText", "Data": "层级标题"}]})
    else:
        key = "20261027110202-para111"
        nodes.append({"ID": key, "Type": "NodeParagraph", "Properties": {"id": key, "updated": key[:14]},
                      "Children": [{"Type": "NodeText", "Data": "正文"}]})
    path.write_text(json.dumps(doc, ensure_ascii=False))
    path = data / BOX / (SIBLING + ".sy")
    sibling = json.loads(path.read_text())
    sibling["Children"][0]["Children"][0]["Data"] = "参考父文档，父文档，子文档"
    path.write_text(json.dumps(sibling, ensure_ascii=False))
    yield "ref/getBacklinkDoc", dict(defID=DOC, refTreeID=CHILD, keyword="")
    for word in ("", "参考", "无"):
        yield "ref/getBackmentionDoc", dict(defID=DOC, refTreeID=SIBLING, keyword=word)
    yield "ref/getGlobalBacklinkContexts", dict(id=DOC, sort=1, containChildren=True, ids=[CP, CP])


def request(api, endpoint, body):
    if endpoint == "ref/getGlobalBacklinkContexts":
        page = api("ref/getGlobalBacklinks", {k: v for k, v in body.items() if k != "ids"})
        body = dict(body, snapshot=page["data"]["snapshot"])
    result = api(endpoint, body)
    assert result["code"] == 0, (endpoint, body, result)
    data = result["data"]
    if endpoint == "filetree/getDoc" and data["content"]:
        data["content"] = DOM(data["content"]).parts
    if endpoint in ("ref/getBacklinkDoc", "ref/getBackmentionDoc") and data["revision"]:
        again = api(endpoint, dict(body, knownRevision=data["revision"]))
        assert again["data"]["unchanged"] is True, (endpoint, again)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--bin-dir", type=Path, default=Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "debug")
    args = parser.parse_args()
    total = 0
    for cases in (matrix, dynamic, lambda data: propagation(data, False), lambda data: propagation(data, True)):
        with tempfile.TemporaryDirectory(prefix="native-page-") as tmp:
            folder = Path(tmp)
            data, db = folder / "workspace/data", folder / "example.sqlite"
            seed(data)
            rows = list(cases(data))
            subprocess.run([args.bin_dir / "examples/api_fixture", data, db], check=True, timeout=30)
            with kernel_api(folder, args.app.resolve(), args.kernel.resolve()) as base, \
                    rust_api(args.bin_dir / "obobsang-cli", db) as local:
                for endpoint, body in rows:
                    expected = request(lambda e, b: post(base, e, b), endpoint, body)
                    actual = request(local, endpoint, body)
                    assert expected == actual, (endpoint, body, list(differences(expected, actual))[:3])
                    total += 1
    print(f"{total} editor and backlink responses matched")


if __name__ == "__main__":
    main()
