"""Protyle AV drag receipts, grouping, settings and new rows on temporary workspaces."""
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from api_av_native import AV, TB, K, X, FIRST, SECOND, V, write
from api_av_render_native import group_data, STATUS, ROUTE
from api_native import ROOT, differences, kernel_api, post
from renderer_av_write_native import ROW, SRC, APP, GO, READ, compare

PREVIEW = "av/getAttributeViewRowSort"
DEFAULTS = "av/getAttributeViewAddingBlockDefaultValues"
BASE = dict(avID=AV, blockID=TB, viewID=V)
FIXED = {"20240208155932-xyjs1n" + suffix for suffix in "abc"} | {"20261025000001-value00"}


@contextmanager
def renderer(source, export):
    binary = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug/examples/renderer_av_ops"
    with subprocess.Popen([binary, source, export], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True) as process:
        def call(path, body):
            print(json.dumps(dict(path="/api/" + path, body=body)), file=process.stdin, flush=True)
            reply = process.stdout.readline()
            assert reply, (path, str(body)[:300])
            return json.loads(reply)

        try:
            yield call
        finally:
            process.stdin.close()
    assert process.returncode == 0


def normalize(reply):
    """Only clocks and IDs newly allocated by each backend may differ."""
    assert reply["code"] == 0, reply["msg"]
    data = reply["data"]

    def visit(value):
        if isinstance(value, list):
            for item in value:
                visit(item)
        if not isinstance(value, dict):
            return
        if isinstance(value.get("value"), dict) and "keyID" in value["value"] and "id" in value:
            assert value["id"] == value["value"]["id"]
            if value["id"] not in FIXED:
                value["id"] = "allocated"
        if "type" in value and value.get("keyID") and value.get("id") not in FIXED:
            assert re.fullmatch(r"\d{14}-[0-9a-z]{7}", value["id"]), value
            value["id"] = "allocated"
        for key in ("createdAt", "updatedAt", "created", "updated"):
            if key in value and type(value[key]) is int:
                value[key] = "clock"
        for item in value.values():
            visit(item)

    visit(data)
    return data


def exercise(folder, kind):
    source = folder / "source"
    group_data(source, kind)
    path = source / "storage/av" / (AV + ".json")
    doc = json.loads(path.read_bytes())
    doc["views"][0]["extension"] = "keep"
    write(path, doc)
    if kind != "table":
        # Allocate native group IDs once so both clients receive the same stable input.
        bootstrap = folder / "bootstrap"
        shutil.copytree(source, bootstrap / "workspace/data")
        with kernel_api(bootstrap, APP, GO) as base:
            result = post(base, "av/setAttrViewGroup", dict(avID=AV, blockID=TB,
                          group=dict(field=STATUS, method=0, order=0, range=None, hideEmpty=False)))
            assert result["code"] == 0, result
        doc = json.loads((bootstrap / "workspace/data/storage/av" / (AV+".json")).read_bytes())
        doc["views"][0]["extension"] = "keep"
        write(path, doc)
    native, out = folder / "native", folder / "out"
    shutil.copytree(source, native / "workspace/data")
    (out / "workspace").mkdir(parents=True)
    with kernel_api(native, APP, GO) as base, renderer(source, out / "workspace/data") as rust:
        count = 0

        def both(path, payload):
            expected = post(base, path, payload)
            actual = rust(path, payload)
            if path == "transactions":
                assert expected["code"] == 0, expected
                compare((kind, count, "transaction"), expected, actual)
                return expected["data"]
            compare((kind, count, path), normalize(expected), normalize(actual))
            return expected["data"]

        def apply(ops, undo=None):
            nonlocal count
            count += 1
            tx = dict(doOperations=ops)
            if undo is not None:
                tx["undoOperations"] = undo
            both("transactions", dict(reqId=2300+count, app="test", session="test", transactions=[tx]))
            return both(ROUTE, READ)

        def edit(action, **args):
            return apply([dict(BASE, action=action, **args)])

        def drag(item, previous="", group="", next_id=""):
            result = both(PREVIEW, dict(BASE, groupID=group, itemIDs=[item], previousID=previous, nextID=next_id))
            assert result["doOperations"], result
            return apply(result["doOperations"], result["undoOperations"])

        initial = both(ROUTE, READ)
        edit("setAttrViewViewName", id=V, data="  Notes  ")
        edit("setAttrViewViewDesc", id=V, data="  Reading list  ")
        edit("setAttrViewViewIcon", id=V, data="1f4da")
        edit("setAttrViewColIcon", id=X, data="1f4dd")
        edit("setAttrViewColDesc", id=X, data="Who?")
        edit("setAttrViewWrapField", data=True)
        edit("setAttrViewShowIcon", data=False)
        edit("setAttrViewShowRelationIcon", data=False)
        edit("hideAttrViewName", data=True)
        edit("setAttrViewPageSize", data=30)
        if kind == "table":
            edit("setAttrViewColAlign", id=X, data="right")
            dom = ('<div class="p" data-type="NodeParagraph" data-node-id="20261212120112-dwm3u7f">'
                   '<div contenteditable="true" spellcheck="false">One &amp; Two</div></div>')
            edit("updateAttrViewCell", id="20240208155932-xyjs1na", rowID=FIRST, keyID=K,
                 data=dict(type="block", isDetached=True, block=dict(content="One & Two",
                           rich=None, richBlockDOM=dom)))
            title_dom = "".join(
                f'<div data-node-id="{node}" data-node-index="{idx}" data-type="NodeParagraph" '
                f'class="p" updated="{node[:14]}"><div contenteditable="true" spellcheck="false">'
                f'{label}</div><div class="protyle-attr" contenteditable="false">\u200b</div></div>'
                for idx, (node, label) in enumerate([("20261212113546-l6oum66", "star"),
                                                     ("20261212113547-v6iw1kf", "")], 1))
            primary = "20240208155932-xyjs1na"
            edit("updateAttrViewCell", id=primary, rowID=FIRST, keyID=K,
                 data=dict(type="block", blockID=FIRST, id=primary, isDetached=True, keyID=K,
                           block=dict(content="star", icon="", rich=None, richBlockDOM=title_dom)))
            options = [dict(name="进行中", color="2"), dict(name="已完成", color="4"),
                       dict(name="Review", color="5")]
            apply([dict(BASE, action="updateAttrViewColOptions", id=STATUS, data=options),
                   dict(BASE, action="updateAttrViewCell", id="20261025000001-value00", rowID=FIRST,
                        keyID=STATUS, data=dict(type="select", mSelect=[dict(content="Review", color="5")]))])
            edit("updateAttrViewColOptions", id=STATUS, data=list(reversed(options)))
            both(DEFAULTS, dict(BASE, previousID=SECOND, groupID=""))
            drag(SECOND)
            edit("setAttrViewSorts", data=[dict(column=X, order="ASC")])
            drag(SECOND)
            edit("setAttrViewFilters", data=[dict(combination="and", filters=[dict(
                column=X, operator="=", value=dict(type="text", text=dict(content="typed")))])])
            both(DEFAULTS, dict(BASE, previousID=""))
            edit("setAttrViewFilters", data=[dict(combination="and")])
        else:
            edit("setAttrViewCardWidth", data=324)
            edit("setAttrViewCardAspectRatioValue", data=1.5)
            edit("setAttrViewCardLayout", data=1)
            edit("setAttrViewColFullRow", id=X, data=True)
            edit("setAttrViewDisplayEmptyFields", data=True)
            edit("setAttrViewDisplayFieldName", data=True)
            edit("setAttrViewCoverFrom", data=0)
            edit("setAttrViewFitImage", data=True)
            if kind == "kanban":
                edit("setAttrViewFillColBackgroundColor", data=True)
            a, b, empty = [g["id"] for g in initial["view"]["groups"]]
            for item in (a, b, empty):
                both(DEFAULTS, dict(BASE, groupID=item, previousID=""))
            edit("foldAttrViewGroup", id=a, data=True)
            edit("foldAttrViewGroups", data={a: False, b: True})
            edit("hideAttrViewGroup", id=b, data=2)
            edit("hideAttrViewAllGroups", data=False)
            edit("foldAttrViewGroup", id=b, data=False)
            edit("sortAttrViewGroup", id=b, previousID="")
            edit("sortAttrViewRow", id=FIRST, groupID=a, targetGroupID=empty, previousID=SECOND)
            drag(FIRST, group=empty)
            edit("sortAttrViewRow", id=FIRST, groupID=empty, targetGroupID=b, previousID="")
            edit("insertAttrViewBlock", groupID=b, previousID="", srcs=[
                dict(itemID=ROW, id=SRC, isDetached=True, content="")])
            edit("setAttrViewGroup", data=dict(field=STATUS, method=0, order=3, hideEmpty=True))
            if kind == "gallery":
                edit("removeAttrViewGroup")
        expected = both(ROUTE, READ)
    saved = json.loads((out / "workspace/data/storage/av" / (AV+".json")).read_bytes())
    assert saved["views"][0]["extension"] == "keep"
    with kernel_api(out, APP, GO) as base:
        compare((kind, "export"), expected, normalize(post(base, ROUTE, READ)))
    print(kind, count, "transactions including native export reread")


if __name__ == "__main__":
    for layout in ("table", "gallery", "kanban"):
        with tempfile.TemporaryDirectory(prefix="renderer-av-ops-") as tmp:
            exercise(Path(tmp), layout)
