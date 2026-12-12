"""Compare option-definition updates in a native SiYuan workspace and Rust."""

import argparse
from copy import deepcopy
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from av_group_compat import (
    AV, AVFILE, GALLERY, GB, GENRE, ROOT, STATUS, TABLE, TB, api, kernel_api,
    native_edits, projection, snapshot,
)
from av_filter_compat import combine

FIELDS = [(STATUS, "select", TB, TABLE), (GENRE, "mSelect", GB, GALLERY)]
TEMPLATE = "20261030000000-templ01"
CHANGES = {
    "added": [
        {"action": "add", "name": "备选", "color": "8", "desc": "后续处理"},
        {"action": "add", "name": "小说", "color": "9", "desc": "新类型"},
    ],
    "renamed": [
        {"action": "update", "old": "待审核", "name": "待复核", "color": "10", "desc": "请复核"},
        {"action": "update", "old": "获奖", "name": "入选", "color": "11", "desc": "本月入选"},
    ],
    "colored": [
        {"action": "update", "old": "待复核", "name": "待复核", "color": "12", "desc": "请复核"},
        {"action": "update", "old": "入选", "name": "入选", "color": "13", "desc": "本月入选"},
    ],
    "described": [
        {"action": "update", "old": "待复核", "name": "待复核", "color": "12", "desc": "二审 & 三审"},
        {"action": "update", "old": "入选", "name": "入选", "color": "13", "desc": "入选书目"},
    ],
    "reordered": [
        {"action": "reorder", "names": ["备选", "待复核", "已完成"]},
        {"action": "reorder", "names": ["科幻", "改编", "小说", "入选"]},
    ],
    "removed": [
        {"action": "remove", "old": "待复核"},
        {"action": "remove", "old": "入选"},
    ],
}


def raw(data):
    return json.loads((data / AVFILE).read_bytes())


def field_data(data, field):
    return next(k for k in data["keyValues"] if k["key"]["id"] == field)


def transaction(base, changes):
    operations, undo = zip(*changes, strict=True)
    api(base, "transactions", reqId=1, app="obobsang", session="avoptions",
        transactions=[{"doOperations": list(operations), "undoOperations": list(reversed(undo))}])
    api(base, "sqlite/flushTransaction")


def op(action, data, field, block=TB, view=TABLE):
    return dict(action=action, avID=AV, blockID=block, viewID=view, id=field, data=data)


def setup(base):
    status = {"type": "select", "mSelect": [{"content": "待审核", "color": "3"}]}
    genre = {"type": "mSelect", "mSelect": [{"content": "获奖", "color": "4"},
                                            {"content": "科幻", "color": "1"}]}
    defaults = {key: {"mode": "static", "value": value} for key, value in [
        (STATUS, status), (GENRE, genre)]}
    config = {"defaultTemplateID": TEMPLATE, "templates": [
        {"id": TEMPLATE, "name": "新书", "targetType": "detached", "fieldValues": defaults}]}
    action = "setAttrViewNewItemTemplates"
    changes = [(op(action, config, AV), op(action, {"templates": []}, AV))]
    for field, kind, block, view in FIELDS:
        value = status if kind == "select" else genre
        rule = {"column": field, "operator": "=" if kind == "select" else "Contains", "value": value}
        rules = [rule]
        if field == STATUS:
            # Only one of two pending books is visible. Both must count toward
            # usage, and deleting the award must prune the nested filter.
            award = {"column": GENRE, "operator": "Contains",
                     "value": {"type": "mSelect", "mSelect": genre["mSelect"][:1]}}
            rules = [combine("and", rule, combine("or", award))]
        api(base, "av/setAttrViewFilters", avID=AV, blockID=block, data=rules)
        color = {"id": "20261030000000-color0" + ("1" if kind == "select" else "2"),
                 "filter": rule, "target": "item", "color": {"content": "", "color": "7"},
                 "matchOption": False}
        action = "setAttrViewConditionalColors"
        changes.append((op(action, [color], field, block, view), op(action, [], field, block, view)))
    transaction(base, changes)


def original_change(base, data, name, edits):
    actions = []
    for (field, _, block, view), edit in zip(FIELDS, edits, strict=True):
        options = field_data(raw(data), field)["key"]["options"]
        if name not in ("added", "reordered"):
            previous = next(o for o in options if o["name"] == edit["old"])
        if name in ("added", "colored", "reordered"):
            action = inverse = "updateAttrViewColOptions"
            undo = options
            changed = deepcopy(options)
            if name == "reordered":
                by_name = {o["name"]: o for o in options}
                changed = [by_name[n] for n in edit["names"]]
            elif name == "added":
                changed.append({k: edit[k] for k in ("name", "color", "desc")})
            else:
                target = next(o for o in changed if o["name"] == edit["old"])
                target["color"] = edit["color"]
        elif name == "renamed":
            action = inverse = "updateAttrViewColOption"
            changed = dict(oldName=edit["old"], newName=edit["name"], newDesc=edit["desc"],
                           newColor=edit["color"])
            undo = dict(oldName=edit["name"], newName=previous["name"], newDesc=previous["desc"],
                        newColor=previous["color"])
        elif name == "described":
            action = inverse = "setAttrViewColOptionDesc"
            changed = dict(name=edit["old"], desc=edit["desc"])
            undo = dict(name=edit["old"], desc=previous["desc"])
        else:
            action, inverse = "removeAttrViewColOption", "updateAttrViewColOptions"
            changed, undo = edit["old"], options
        actions.append((op(action, changed, field, block, view), op(inverse, undo, field, block, view)))
    transaction(base, actions)


def native_samples(folder, args, snapshots):
    data = folder / "workspace/data"
    shutil.copytree(snapshots / "folded", data)
    rendered = {}
    with kernel_api(folder, args.app, args.kernel) as base:
        setup(base)
        rendered["initial"] = projection(base)
        snapshot(data, snapshots / "initial")
        for name, edits in CHANGES.items():
            original_change(base, data, name, edits)
            rendered[name] = projection(base)
            snapshot(data, snapshots / name)
    return rendered


def option_fields(doc):
    fields = []
    for col in doc["keyValues"]:
        key = col["key"]
        if key["type"] not in ("select", "mSelect"):
            continue
        options = []
        for choice in key["options"]:
            uses = sum(entry["content"] == choice["name"]
                       for value in col.get("values", []) for entry in value.get("mSelect", []))
            options.append(dict(choice, uses=uses))
        fields.append(dict(id=key["id"], name=key["name"], kind=key["type"], options=options))
    return fields


def stored(doc):
    # Compare the saved ranks and full, unfiltered member lists independently
    # of the order and visibility computed by each renderer.
    result = {key: doc[key] for key in ("spec", "newItemTemplates", "defaultTemplateID")}
    result["columns"] = {field: field_data(doc, field) for field, *_ in FIELDS}
    for view in doc["views"]:
        saved = {k: view[k] for k in ("id", "filters", "conditionalColors", "group", "itemIds")}
        groups = {}
        for group in view["groups"]:
            val = group["groupVal"]
            label = "" if val["type"] == "text" else val["mSelect"][0]["content"]
            assert label not in groups
            groups[label] = {k: group[k] for k in (
                "groupVal", "groupItemIds", "groupFolded", "groupSort", "groupHidden")}
            # setAttrViewColOptionDesc updates the field definition and leaves
            # the cached options, including their previous descriptions, intact.
            groups[label]["key"] = group["groupKey"]["id"]
            groups[label]["options"] = group["groupKey"]["options"]
        saved["groups"] = groups
        saved["storedOrder"] = list(groups)
        result[view["type"]] = saved
    return result


def compare(name, expected, actual):
    if expected != actual:
        from api_native import differences
        raise AssertionError((name, list(differences(expected, actual))[:8]))


def check_projection(name, native, state, new_ids=None):
    for layout, label in [("table", "备选"), ("gallery", "小说")]:
        expected = deepcopy(native[layout])
        if new_ids is not None:
            # Only the independently created groups have different random IDs.
            # Check their stability, and retain all original IDs during rename.
            group = next(g for g in expected["groups"] if g["label"] == label)
            actual = next(g for g in state[layout]["groups"] if g["label"] == label)
            assert actual["id"]
            group["id"] = new_ids.setdefault(layout, actual["id"])
        compare((name, layout), expected, state[layout])


def check_native(snapshots, rendered):
    assert len(rendered["initial"]["table"]["groups"][0]["rows"]) == 1
    for name, edits in CHANGES.items():
        doc = raw(snapshots / name)
        for (field, _, _, _), edit in zip(FIELDS, edits, strict=True):
            options = field_data(doc, field)["key"]["options"]
            if edit["action"] == "reorder":
                assert [o["name"] for o in options] == edit["names"]
            elif edit["action"] == "remove":
                assert all(o["name"] != edit["old"] for o in options)
            else:
                assert {key: edit[key] for key in ("name", "color", "desc")} in options
    removed = raw(snapshots / "removed")
    assert STATUS not in removed["newItemTemplates"][0]["fieldValues"]
    assert all("mSelect" not in v for v in field_data(removed, STATUS)["values"])
    assert all(len(v["mSelect"]) == 1 for v in field_data(removed, GENRE)["values"])
    assert rendered["removed"]["table"]["groups"][-1]["empty"]
    assert len(rendered["removed"]["table"]["groups"][-1]["rows"]) == 3


def run_example(snapshots, output):
    steps = [{"name": name, "edits": [[field, edit] for (field, *_), edit in zip(FIELDS, edits, strict=True)]}
             for name, edits in CHANGES.items()]
    (snapshots / "changes.json").write_text(json.dumps(steps, ensure_ascii=False), encoding="utf-8")
    output.mkdir()
    return json.loads(subprocess.check_output([
        "cargo", "run", "--locked", "--offline", "--no-default-features",
        "--example", "av_option_interop", "--", snapshots, output], cwd=ROOT))


def reopen(folder, args, source, state):
    data = folder / "workspace/data"
    shutil.copytree(source, data)
    with kernel_api(folder, args.app, args.kernel) as base:
        doc = api(base, "av/getAttributeView", id=AV)["av"]
        compare("reopened options", state["options"], option_fields(doc))
        check_projection("reopened", projection(base), state)
        return stored(doc)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, help="write comparison details to a new JSON file")
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    args.app = args.app.resolve()
    args.kernel = args.kernel.resolve()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        snapshots, output = root / "snapshots", root / "rust"
        native_edits(root / "groups", args, snapshots)
        rendered = native_samples(root / "native", args, snapshots)
        check_native(snapshots, rendered)
        result = run_example(snapshots, output)
        for engine, path in [("native", snapshots), ("rust", output)]:
            before = raw(path / "colored")
            after = raw(path / "described")
            compare((engine, "description-only view caches"), before["views"], after["views"])
        for name, native in rendered.items():
            source = raw(snapshots / name)
            state = result["native"][name]
            compare((name, "options"), option_fields(source), state["options"])
            check_projection(name, native, state)
        print(f"Compared {len(rendered)} native snapshots in table and gallery views", flush=True)

        new_ids, report = {}, {}
        for name in CHANGES:
            source = raw(snapshots / name)
            expected = stored(source)
            state = result["rust"][name]
            compare((name, "options"), option_fields(source), state["options"])
            check_projection(name, rendered[name], state, new_ids)
            exported = stored(raw(output / name))
            compare((name, "stored"), expected, exported)
            reopened = reopen(root / name, args, output / name, state)
            compare((name, "reopened"), expected, reopened)
            report[name] = {"operations": CHANGES[name], "native": expected,
                            "rust": exported, "reopened": reopened, "groups": rendered[name],
                            "rust_state": state}
            print(f"SiYuan re-opened {name} options", flush=True)
        if args.report:
            with args.report.open("x", encoding="utf-8") as out:
                json.dump(report, out, ensure_ascii=False, indent=2)
                out.write("\n")


if __name__ == "__main__":
    main()
