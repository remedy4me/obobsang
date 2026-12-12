"""Round-trip grouped table and gallery views through an isolated SiYuan kernel."""

import argparse
from copy import deepcopy
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from api_native import BOX, DOC, ROOT, kernel_api, post
from av_choices_compat import AV, BOOK, STATUS

TABLE, GALLERY = "20240208155918-7wjzu7p", "20250615173530-5yn6s87"
TB, GB = "20261027000000-avtab01", "20261027000001-avgal01"
GENRE = "20240208160021-bpcl3hm"
AVFILE = Path("storage/av") / f"{AV}.json"
FIRST, SECOND, THIRD = "20240208155931-cr0e00b", "20240208160855-iv1fsnu", "20240208161625-9lg8l80"


def seed(data, app):
    # Reuse only the guide's detached Books records, without the guide's own
    # workspace state. Bind each view to a separate block for native editing.
    books = json.loads((app / "guide" / BOOK / AVFILE).read_bytes())
    genre = next(item for item in books["keyValues"] if item["key"]["id"] == GENRE)
    genre["key"]["options"] = [
        {"name": name, "color": color} for name, color in [("获奖", "4"), ("改编", "8"), ("科幻", "1")]]
    genre["values"] = [v for v in genre["values"] if v["blockID"] != THIRD]
    next(v for v in genre["values"] if v["blockID"] == FIRST)["mSelect"].append(
        {"content": "获奖", "color": "4"})
    status = {
        "key": {"id": STATUS, "name": "状态", "type": "select", "options": [
            {"name": "待审核", "color": "3"}, {"name": "已完成", "color": "6"}]},
        "values": [dict(v, id=f"20261025000000-value{i:02}", keyID=STATUS, type="select",
                        mSelect=[{"content": "待审核", "color": "3"}])
                   for i, v in enumerate(genre["values"])],
    }
    books["keyValues"].append(status)
    table = next(view for view in books["views"] if view["type"] == "table")
    table["table"]["columns"].append({"id": STATUS, "hidden": False})
    gallery = next(view for view in books["views"] if view["type"] == "gallery")
    gallery["gallery"]["fields"].append({"id": STATUS, "hidden": False})
    (data / AVFILE).parent.mkdir(parents=True)
    (data / AVFILE).write_text(json.dumps(books, ensure_ascii=False), encoding="utf-8")
    conf = data / BOX / ".siyuan/conf.json"
    conf.parent.mkdir(parents=True)
    conf.write_text(json.dumps({"name": "分组测试", "closed": False}), encoding="utf-8")
    blocks = [
        {"ID": i, "Type": "NodeAttributeView", "AttributeViewID": AV, "AttributeViewType": layout,
         "Properties": {"id": i, "updated": i[:14], "custom-sy-av-view": view}}
        for i, layout, view in [(TB, "table", TABLE), (GB, "gallery", GALLERY)]
    ]
    doc = {"ID": DOC, "Type": "NodeDocument", "Spec": "2", "Children": blocks,
           "Properties": {"id": DOC, "updated": DOC[:14], "type": "doc", "title": "分组测试"}}
    (data / BOX / f"{DOC}.sy").write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")


def api(base, endpoint, **body):
    result = post(base, endpoint, body)
    if result["code"] != 0:
        raise AssertionError((endpoint, body, result))
    return result["data"]


def group(base, block, field, hide):
    return api(base, "av/setAttrViewGroup", avID=AV, blockID=block,
               group={"field": field, "method": 0, "order": 3, "hideEmpty": hide})


def render(base, block, view):
    return api(base, "av/renderAttributeView", id=AV, blockID=block, viewID=view,
               createIfNotExist=False, deferHTTPTemplates=True)


def snapshot(data, target):
    shutil.copytree(data / BOX, target / BOX)
    (target / AVFILE).parent.mkdir(parents=True)
    shutil.copyfile(data / AVFILE, target / AVFILE)


def projection(base, new_row=None):
    result = {}
    for name, block, view, items in [
        ("table", TB, TABLE, "rows"), ("gallery", GB, GALLERY, "cards")
    ]:
        v = render(base, block, view)["view"]
        rule = v["group"]
        assert rule["method"] == 0 and rule["order"] == 3, rule
        groups = []
        for g in v["groups"]:
            val = g["groupValue"]
            empty = val == {"type": "text", "text": {"content": "_@default@_"}}
            label = "" if empty else val["mSelect"][0]["content"]
            if not empty:
                assert label == g["name"]
            assert g["groupKey"]["id"] == rule["field"]
            if empty and new_row:
                row = next(r for r in g[items] if r["id"] == new_row)
                cells = row["cells" if items == "rows" else "values"]
                title = next(c["value"] for c in cells if c["valueType"] == "block")
                assert title["isDetached"] and title["blockID"] == new_row
                assert title["block"]["content"] == "新书待分类"
            groups.append(dict(id=g["id"], label=label, empty=empty,
                               hidden=g["groupHidden"] != 0, folded=g["groupFolded"],
                               rows=[row["id"] for row in g[items] or []]))
        result[name] = dict(field=rule["field"], name=v["groups"][0]["groupKey"]["name"],
                            hide_empty=rule["hideEmpty"], groups=groups)
    return result


def compare(expected, actual):
    for layout in ["table", "gallery"]:
        if actual[layout] != expected[layout]:
            raise AssertionError(f"{layout}: expected {expected[layout]}, got {actual[layout]}")


def group_rows(state, layout):
    return [(g["label"], g["rows"]) for g in state[layout]["groups"]]


def native_edits(folder, args, snapshots):
    data = folder / "workspace/data"
    seed(data, args.app)
    with kernel_api(folder, args.app, args.kernel) as base:
        # Open the legacy guide database in SiYuan to perform its own spec migration.
        render(base, TB, TABLE)
        render(base, GB, GALLERY)
        snapshot(data, snapshots / "plain")
        group(base, TB, STATUS, False)
        group(base, GB, GENRE, True)
        state = projection(base)
        assert group_rows(state, "table") == [
            ("待审核", [SECOND, FIRST]), ("已完成", []), ("", [THIRD])]
        assert group_rows(state, "gallery") == [
            ("获奖", [FIRST]), ("改编", []), ("科幻", [SECOND, FIRST]), ("", [THIRD])]
        assert not state["table"]["groups"][1]["hidden"]
        assert state["gallery"]["groups"][1]["hidden"]

        ops = []
        for layout, block, view in [("table", TB, TABLE), ("gallery", GB, GALLERY)]:
            first = state[layout]["groups"][0]
            ops.append(dict(action="foldAttrViewGroup", avID=AV, blockID=block,
                            viewID=view, id=first["id"], data=True))
            first["folded"] = True
        group_id = ops[0]["id"]
        reorder = dict(action="sortAttrViewRow", avID=AV, blockID=TB, viewID=TABLE,
                       groupID=group_id, targetGroupID=group_id, id=FIRST, previousID="")
        undo = [dict(reorder, previousID=SECOND)] + [dict(op, data=False) for op in reversed(ops)]
        api(base, "transactions", reqId=1, app="obobsang", session="avtest",
            transactions=[{"doOperations": ops + [reorder], "undoOperations": undo}])
        api(base, "sqlite/flushTransaction")
        folded = projection(base)
        state["table"]["groups"][0]["rows"] = [FIRST, SECOND]
        compare(state, folded)
        snapshot(data, snapshots / "folded")

        api(base, "av/setAttrViewFilters", avID=AV, blockID=GB,
            data=[{"column": STATUS, "operator": "Is not empty",
                   "value": {"type": "select", "mSelect": []}}])
        api(base, "sqlite/flushTransaction")
        filtered = projection(base)
        state["gallery"]["groups"][-1].update(rows=[], hidden=True)
        compare(state, filtered)
        snapshot(data, snapshots / "filtered")
        return folded, filtered


def check_export(folder, args, source, name, expected):
    data = folder / "workspace/data"
    shutil.copytree(source, data)
    with kernel_api(folder, args.app, args.kernel) as base:
        if name == "disabled":
            for block, view, items in [(TB, TABLE, "rows"), (GB, GALLERY, "cards")]:
                v = render(base, block, view)["view"]
                assert not v.get("group") and not v.get("groups")
                assert [item["id"] for item in v[items]] == [SECOND, FIRST, THIRD]
        else:
            compare(expected, projection(base, expected.get("row")))
        print(f"SiYuan re-opened {name}", flush=True)


def gallery_filters(path):
    raw = json.loads((path / AVFILE).read_bytes())
    return next(v["filters"] for v in raw["views"] if v["id"] == GALLERY)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    args.app = args.app.resolve()
    args.kernel = args.kernel.resolve()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        snapshots, output = root / "snapshots", root / "rust"
        output.mkdir()
        folded, filtered = native_edits(root / "native", args, snapshots)
        report = json.loads(subprocess.check_output([
            "cargo", "run", "--locked", "--offline", "--no-default-features",
            "--example", "av_group_interop", "--", snapshots, output], cwd=ROOT))
        compare(folded, report["folded"])
        assert not report["folded"]["filtered"]
        assert report["filtered"]["filtered"]
        assert gallery_filters(snapshots / "filtered") == gallery_filters(output / "filtered")

        added = report["added"]
        expected = deepcopy(folded)
        for layout in ["table", "gallery"]:
            expected[layout]["groups"][-1]["rows"].append(added["row"])
        compare(expected, added)
        edited = deepcopy(folded)
        edited["table"]["groups"][0]["rows"] = [SECOND]
        edited["table"]["groups"][1]["rows"] = [FIRST]
        edited["gallery"]["groups"][1].update(hidden=False, rows=[FIRST])
        edited["gallery"]["groups"][2]["rows"] = [SECOND]
        compare(edited, report["edited"])
        assert report["disabled"]["table"] is report["disabled"]["gallery"] is None

        # The independent Rust creation gets fresh group IDs and starts in
        # view order. Check all IDs again when the native kernel reopens it.
        created = report["created"]
        for layout in ["table", "gallery"]:
            for native, new in zip(folded[layout]["groups"], created[layout]["groups"], strict=True):
                assert new["id"] and new["id"] != native["id"]
                native["id"] = new["id"]
        folded["table"]["groups"][0]["rows"] = [SECOND, FIRST]
        compare(folded, created)

        # The Rust reader intentionally exposes the unapplied filter. Check the
        # original filtered projection after changing only the fold state.
        filtered["gallery"]["groups"][0]["folded"] = False
        for name in ["added", "created", "edited", "disabled", "filtered"]:
            expected = filtered if name == "filtered" else report[name]
            check_export(root / name, args, output / name, name, expected)
        print("SiYuan ↔ Rust table and gallery groups verified")


if __name__ == "__main__":
    main()
