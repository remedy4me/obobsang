"""Compare the original Protyle render call with the read-only Rust implementation."""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

from api_av_native import AV, TB, B, BT, FIRST, SECOND, K, X, prepare, write
from api_native import ROOT, MISSING, differences, kernel_api, post, query, rust_api

ROUTE = "av/renderAttributeView"
GALLERY = "20240208155918-j5lys79"


def requests():
    original = dict(id=AV, blockID=TB, viewID="", page=1, pageSize=0, groupPaging={},
                    query="", automaticRefresh=False, preserveHTTPResults=False,
                    initialLayout="table", createIfNotExist=True, targetItemID="",
                    targetGroupID="", deferHTTPTemplates=True)
    for extra in ({}, dict(page=2, pageSize=1), dict(viewID=GALLERY),
                  dict(ignoreRows=True), dict(query="First"), dict(query="刘"),
                  dict(targetItemID=SECOND), dict(targetItemID=MISSING),
                  dict(viewID=MISSING), dict(blockID=MISSING), dict(blockID=""),
                  dict(id=B, blockID=BT), dict(temporarySort=dict(column=K, order="DESC")),
                  dict(id=MISSING, blockID="", createIfNotExist=False)):
        yield dict(original, **extra)
    yield from [{}, dict(id=123), dict(id=AV, blockID=TB, query=123), dict(id=AV)]


def canonical(response, filtered):
    # Only the missing text cell gets a newly allocated seven-character suffix.
    if filtered or response["code"] != 0:
        return response
    view = response["data"]["view"]
    for row in view.get("rows", view.get("cards", [])):
        for cell in row.get("cells", row.get("values", [])):
            v = cell["value"]
            if (v.get("keyID"), v.get("blockID")) == (X, SECOND):
                assert cell["id"] == v["id"]
                assert re.fullmatch(SECOND[:14] + "-[0-9a-z]{7}", cell["id"])
                cell["id"] = v["id"] = "<generated>"
    return response


def run(folder, filtered):
    data, db = folder / "workspace/data", folder / "db"
    prepare(data, filtered)
    path = data / "storage/av" / (AV + ".json")
    source = json.loads(path.read_bytes())
    source["views"].append(dict(id=GALLERY, name="Gallery", type="gallery", itemIds=[SECOND, FIRST],
                                gallery=dict(id=GALLERY, fields=[dict(id=K), dict(id=X)])))
    write(path, source)
    bins = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug"
    cli = bins / "obobsang-cli"
    subprocess.run([bins / "examples/api_fixture", data, db], check=True)
    failures = []
    with kernel_api(folder, ROOT.parent / "siyuanVIP/app", ROOT.parent / ".siyuan-dev/SiYuan-Kernel") as base, rust_api(cli, db) as http:
        for i, body in enumerate(requests()):
            native = canonical(post(base, ROUTE, body), filtered)
            for label, response in (("CLI", query(cli, db, ROUTE, body)), ("HTTP", http(ROUTE, body))):
                actual = canonical(response, filtered)
                if actual != native:
                    failures.append((label, i, list(differences(native, actual))[:4]))
    assert not failures, failures


STATUS = "20261025000000-status1"


def group_data(data, kind):
    prepare(data, False)
    path = data / "storage/av" / (AV + ".json")
    doc = json.loads(path.read_bytes())
    key = dict(id=STATUS, name="阶段", type="select",
               options=[dict(name="进行中", color="2"), dict(name="已完成", color="4")])
    doc["keyValues"].append(dict(key=key, values=[dict(
        id="20261025000001-value00", keyID=STATUS, type="select", blockID=FIRST,
        mSelect=[dict(content="进行中", color="2")])]))
    doc["keyIDs"].append(STATUS)
    view = doc["views"][0]
    view["type"] = kind
    if kind == "table":
        view["table"]["columns"].append(dict(id=STATUS))
    else:
        del view["table"]
        view[kind] = dict(id=view["id"], fields=[dict(id=k) for k in doc["keyIDs"]])
    write(path, doc)


def normalize_groups(response):
    assert response["code"] == 0, response["msg"]
    view = response["data"]["view"]
    assert len(view["groups"]) == 3
    for child in view["groups"]:
        for row in child.get("rows", child.get("cards", [])):
            for cell in row.get("cells", row.get("values", [])):
                v = cell["value"]
                if v["blockID"] == SECOND and v["keyID"] in (X, STATUS):
                    assert cell["id"] == v["id"]
                    assert re.fullmatch(SECOND[:14] + "-[0-9a-z]{7}", cell["id"])
                    cell["id"] = v["id"] = "<generated>"
    return response


def grouped(folder, kind):
    data, db = folder / "workspace/data", folder / "db"
    group_data(data, kind)
    bodies = [dict(id=AV, blockID=TB), dict(id=AV, blockID=TB, targetItemID=SECOND)]
    with kernel_api(folder, ROOT.parent / "siyuanVIP/app", ROOT.parent / ".siyuan-dev/SiYuan-Kernel") as base:
        result = post(base, "av/setAttrViewGroup", dict(
            avID=AV, blockID=TB, group=dict(field=STATUS, method=0, order=3, hideEmpty=True)))
        assert result["code"] == 0, result
        native = [normalize_groups(post(base, ROUTE, body)) for body in bodies]
    # Import the actual saved groups with their native IDs, never our own reconstruction.
    bins = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug"
    cli = bins / "obobsang-cli"
    subprocess.run([bins / "examples/api_fixture", data, db], check=True)
    with rust_api(cli, db) as http:
        for body, expected in zip(bodies, native):
            for result in [query(cli, db, ROUTE, body), http(ROUTE, body)]:
                actual = normalize_groups(result)
                assert expected == actual, (kind, list(differences(expected, actual))[:8])


if __name__ == "__main__":
    for kind in ("table", "gallery", "kanban"):
        with tempfile.TemporaryDirectory(prefix="native-av-groups-") as tmp:
            grouped(Path(tmp), kind)
    for mode in (False, True):
        with tempfile.TemporaryDirectory(prefix="native-av-render-") as tmp:
            run(Path(tmp), mode)
    print(f"{6 + 2 * len(list(requests()))} AV render requests matched Go, CLI and HTTP")
