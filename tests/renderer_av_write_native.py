"""Native AV transaction replay, including a fresh SiYuan read of Rust's exported data."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from api_av_native import AV, TB, K, X, FIRST, SECOND, V, prepare
from api_native import ROOT, differences, kernel_api, post

ROW, SRC, COL = ("20261212123456-" + name for name in ("newrow1", "source1", "column1"))
READ = dict(id=AV, blockID=TB)
APP = ROOT.parent / "siyuanVIP/app"
GO = ROOT.parent / ".siyuan-dev/SiYuan-Kernel"


def operations():
    base = dict(avID=AV)
    view = dict(base, blockID=TB, viewID=V)
    # Even an unformatted Protyle text editor emits paragraph/document IALs.
    rich = dict(format="kramdown", spec=1, content='liu\n{: id="20261212112113-7aix7qw"}\n\n{: id="20261212112114-hju18zi"}')
    yield dict(base, action="updateAttrViewCell", id="20240208155932-xyjs1nc", blockID=TB,
               keyID=X, rowID=FIRST, data=dict(type="text", blockID=FIRST, keyID=X,
               id="20240208155932-xyjs1nc", text=dict(content="liu", rich=rich)))
    yield dict(base, action="updateAttrViewCell", id="20240208155932-xyjs1nc", keyID=X,
               rowID=FIRST, data=dict(type="text", text=dict(content="更新")))
    yield dict(view, action="addAttrViewCol", id=COL, name="备注", type="text", previousID=K)
    yield dict(view, action="insertAttrViewBlock", previousID=FIRST,
               srcs=[dict(itemID=ROW, id=SRC, isDetached=True, content="")])
    yield dict(base, action="updateAttrViewCell", id="", keyID=K, rowID=ROW,
               data=dict(type="block", block=dict(content="hello")))
    yield dict(base, action="updateAttrViewCell", id="20261212123456-cell001", keyID=COL, rowID=ROW,
               data=dict(type="text", text=dict(content="test")))
    yield dict(base, action="sortAttrViewRow", id=ROW, viewID=V, previousID=SECOND)
    yield dict(view, action="setAttrViewColHidden", id=COL, data=True)
    yield dict(view, action="sortAttrViewCol", id=COL, previousID=X)
    yield dict(base, action="updateAttrViewCol", id=COL, name="新列", type="text")
    yield dict(view, action="setAttrViewColsWidth", data={K: "216px", X: "132px"})
    yield dict(view, action="setAttrViewColWrap", id=X, data=True)
    yield dict(view, action="setAttrViewColPin", id=X, data=True)
    yield dict(base, action="updateAttrViewCells", cellUpdates=[
        dict(keyID=X, rowID=FIRST, data=dict(type="text", text=dict(content="第二次"))),
        dict(keyID=COL, rowID=ROW, data=dict(type="text", text=dict(content="修改后")))])
    yield dict(view, action="setAttrViewFilters", data=[dict(combination="and", filters=[
        dict(column=X, operator="Contains", value=dict(type="text", text=dict(content="第二")))])])
    yield dict(view, action="setAttrViewFilters", data=[dict(combination="and")])
    yield dict(base, action="setAttrViewSorts", data=[dict(column=X, order="ASC")], blockID=TB)
    yield dict(action="setAttrViewName", id=AV, data="记录册")
    yield dict(base, action="removeAttrViewBlock", srcIDs=[ROW])
    yield dict(view, action="removeAttrViewCol", id=COL)


def batches():
    for i, op in enumerate(operations()):
        do = [op]
        if op["action"] in ("setAttrViewName", "addAttrViewCol", "insertAttrViewBlock"):
            do.append(dict(action="doUpdateUpdated", id=TB, data="20261212123456"))
        tx = dict(doOperations=do)
        if op["action"] == "setAttrViewName":
            tx["undoOperations"] = [dict(op, data="书单"), dict(do[-1], data="20261212112233")]
        yield dict(reqId=1000 + i, app="test", session="test", transactions=[tx])


def normalize(response):
    assert response["code"] == 0, response["msg"]
    data = response["data"]
    for row in data["view"]["rows"]:
        for cell in row["cells"]:
            value = cell["value"]
            if value["keyID"] == COL or row["id"] == ROW or (value["keyID"] == X and row["id"] == SECOND):
                assert value["id"] == cell["id"] and re.fullmatch(r"\d{14}-[a-z0-9]{7}", cell["id"])
                value["id"] = cell["id"] = "generated"
            # Creation/update use the kernel clock. Preserve presence and type.
            for obj, keys in [(value, ("createdAt", "updatedAt")), (value.get("block", {}), ("created", "updated"))]:
                for key in keys:
                    if key in obj:
                        assert isinstance(obj[key], int)
                        obj[key] = "clock"
    return data


def compare(label, expected, actual):
    if expected != actual:
        raise AssertionError((label, [line[:220] for line in differences(expected, actual)][:6]))


def run(folder):
    original = folder / "native"
    source = original / "workspace/data"
    prepare(source, False)
    output = folder / "export"
    output.mkdir()
    binary = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug/examples/renderer_av_write"
    calls = list(batches())
    snapshots = [0, 9, len(calls) - 1]
    payload = dict(read=READ, batches=calls, snapshots=snapshots)
    result = subprocess.run([binary, source, output], input=json.dumps(payload), text=True,
                            check=True, stdout=subprocess.PIPE)
    rust = json.loads(result.stdout)
    assert len(rust) == len(calls)
    native = []
    with kernel_api(original, APP, GO) as base:
        for i, call in enumerate(calls):
            tx = post(base, "transactions", call)
            assert tx["code"] == 0, tx
            compare((i, "reply"), tx, rust[i]["response"])
            view = normalize(post(base, "av/renderAttributeView", READ))
            native.append(view)
            compare((i, "view"), view, normalize(rust[i]["render"]))
    for i in snapshots:
        copy = folder / str(i)
        shutil.copytree(output / str(i), copy / "workspace/data")
        with kernel_api(copy, APP, GO) as base:
            view = normalize(post(base, "av/renderAttributeView", READ))
            compare((i, "export"), native[i], view)
            assert post(base, "transactions", calls[0])["code"] == 0
    print(f"{len(calls)} native AV transactions, full responses and renders, {len(snapshots)} export rereads")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="renderer-av-tx-") as tmp:
        run(Path(tmp))
