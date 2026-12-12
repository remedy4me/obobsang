"""Compare native database filter results in SiYuan and Rust on temporary copies."""

import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from av_group_compat import (
    AV, AVFILE, FIRST, GALLERY, GB, GENRE, ROOT, SECOND, STATUS, TABLE, TB, THIRD,
    api, compare, kernel_api, native_edits, projection, render, seed, snapshot,
)

COLUMNS = {"block": "20240208155918-gex3vhc", "select": STATUS, "mSelect": GENRE}
VALUES = {
    "text": ["Project Red", "Blue"],
    "url": ["https://example.org/Red", "https://example.org/Blue"],
    "email": ["red@example.org", "blue@example.org"],
    "phone": ["010123", "021456"],
    "number": [7.5, 0],
    "checkbox": [True, False],
}
COLUMNS.update({kind: f"20261028000000-field{i:02}" for i, kind in enumerate(VALUES)})
VIEWS = [("table", TB, TABLE, "rows"), ("gallery", GB, GALLERY, "cards")]
ALL = [SECOND, FIRST, THIRD]


def payload(kind, value):
    if kind in ("select", "mSelect"):
        return {"type": kind, "mSelect": [{"content": label} for label in value or []]}
    inner = {}
    if value is not None:
        if kind == "checkbox":
            inner["checked"] = value
        elif kind == "number":
            inner.update(content=value, isNotEmpty=True)
        else:
            inner["content"] = value
    return {"type": kind, kind: inner}


def leaf(kind, operator, value=None):
    return {"column": COLUMNS[kind], "operator": operator, "value": payload(kind, value)}


def combine(mode, *children):
    return {"column": "", "operator": "", "value": None, "combination": mode,
            "filters": list(children)}


AWARD = leaf("mSelect", "Contains", ["获奖"])
PENDING = leaf("select", "=", ["待审核"])
UNASSIGNED = leaf("select", "Is empty")
# These two independent rules will be written by Rust, before and after grouping.
WRITE = {"table": [combine("or", AWARD, UNASSIGNED)],
         "gallery": [PENDING, leaf("mSelect", "Contains", ["科幻"])]}


def legacy_fixture(data, app):
    seed(data, app)
    raw = json.loads((data / AVFILE).read_bytes())
    assert raw["spec"] == 3
    for i, (kind, pair) in enumerate(VALUES.items()):
        # Deliberately leave THIRD without a cell. Native renderers synthesize
        # default values, which can differ from explicit zero or false.
        key = COLUMNS[kind]
        values = [dict(payload(kind, value), id=f"20261028000000-cell{i:02}{j}",
                       keyID=key, blockID=row)
                  for j, (row, value) in enumerate(zip((FIRST, SECOND), pair, strict=True))]
        raw["keyValues"].append({"key": {"id": key, "name": kind, "type": kind},
                                 "values": values})
        for view in raw["views"]:
            layout = view["type"]
            view[layout]["columns" if layout == "table" else "fields"].append(
                {"id": key, "hidden": False})
    for view in raw["views"]:
        view["filters"] = ([PENDING, AWARD] if view["type"] == "table" else
                           [leaf("mSelect", "Does not contains", ["获奖"])])
    (data / AVFILE).write_text(json.dumps(raw, ensure_ascii=False), encoding="utf-8")


def cases():
    yield "nested", [combine("and", PENDING, combine("or", AWARD, leaf("text", "=", "BLUE")))], [
        combine("or", UNASSIGNED, combine("and", PENDING, AWARD))]
    for kind, positive, negative, options in [
        ("select", "=", "!=", ["待审核", "已完成"]),
        ("mSelect", "Contains", "Does not contains", ["改编", "获奖"]),
    ]:
        yield kind, [leaf(kind, positive, options)], [leaf(kind, negative, options)]
        yield kind + "_empty", [leaf(kind, "Is empty")], [leaf(kind, "Is not empty")]
    yield "title", [leaf("block", "Starts with", "海底")], [leaf("block", "Ends with", "球")]
    yield "text", [leaf("text", "Contains", "red")], [leaf("text", "Does not contains", "blue")]
    yield "text_blank", [leaf("text", "=", "  ")], [leaf("text", "Is empty")]
    yield "url", [leaf("url", "Ends with", "BLUE")], [leaf("url", "Starts with", "https:")]
    yield "email", [leaf("email", "=", "RED@example.org")], [leaf("email", "Is not empty")]
    yield "phone", [leaf("phone", "!=", "021456")], [leaf("phone", "Contains", "456")]
    for name, left, right in [("zero", "=", "!="), ("positive", ">", "<="), ("limit", ">=", "<")]:
        yield name, [leaf("number", left, 0)], [leaf("number", right, 0)]
    yield "decimals", [leaf("number", "=", 7.5)], [leaf("number", "Is empty")]
    yield "checkbox", [leaf("checkbox", "=", False)], [leaf("checkbox", "!=", True)]
    yield "boolean", [leaf("checkbox", "Is true", True)], [leaf("checkbox", "Is false", False)]
    yield "cleared", [], []


def visible(base):
    return {layout: [row["id"] for row in render(base, block, view)["view"][items] or []]
            for layout, block, view, items in VIEWS}


def native_samples(folder, args, samples):
    data = folder / "workspace/data"
    legacy_fixture(data, args.app)
    snapshot(data, samples / "legacy")
    expected = {}
    with kernel_api(folder, args.app, args.kernel) as base:
        expected["legacy"] = expected["migrated"] = visible(base)
        assert expected["legacy"] == {"table": [FIRST], "gallery": [SECOND, THIRD]}
        assert json.loads((data / AVFILE).read_bytes())["spec"] == 8
        snapshot(data, samples / "migrated")
        for name, table, gallery in cases():
            for block, rules in [(TB, table), (GB, gallery)]:
                api(base, "av/setAttrViewFilters", avID=AV, blockID=block, data=rules)
            expected[name] = visible(base)
            snapshot(data, samples / name)
        assert expected["nested"] == {"table": [SECOND, FIRST], "gallery": [FIRST, THIRD]}
        assert expected["cleared"] == {"table": ALL, "gallery": ALL}
    return expected


def run_example(input_dir, output):
    (input_dir / "rules.json").write_text(json.dumps(WRITE, ensure_ascii=False), encoding="utf-8")
    output.mkdir()
    return json.loads(subprocess.check_output([
        "cargo", "run", "--locked", "--offline", "--no-default-features",
        "--example", "av_filter_interop", "--", input_dir, output], cwd=ROOT))


def stored(path):
    raw = json.loads((path / AVFILE).read_bytes())
    return raw["spec"], {view["type"]: view for view in raw["views"]}


def check_cache(original, output):
    # A filter can hide a whole group or part of a group. Native groupItemIds
    # still contains *all* its members in the saved manual order.
    _, before = stored(original)
    _, after = stored(output)
    for layout in ("table", "gallery"):
        assert before[layout]["itemIds"] == after[layout]["itemIds"] == ALL
        assert before[layout]["groupCreated"] == after[layout]["groupCreated"]
        for old, new in zip(before[layout]["groups"], after[layout]["groups"], strict=True):
            for prop in ("id", "groupItemIds", "groupSort", "groupFolded", "groupHidden"):
                assert old[prop] == new[prop], (layout, prop, old[prop], new[prop])


def native_rules(folder, args, snapshots):
    data = folder / "workspace/data"
    shutil.copytree(snapshots / "folded", data)
    with kernel_api(folder, args.app, args.kernel) as base:
        # Keep a populated group manually hidden (2) through a series of
        # changes that can independently hide empty gallery groups (1).
        group = projection(base)["table"]["groups"][-1]
        hide = dict(action="hideAttrViewGroup", avID=AV, viewID=TABLE, blockID=TB,
                    id=group["id"], data=2)
        api(base, "transactions", reqId=1, app="obobsang", session="avfilter",
            transactions=[{"doOperations": [hide], "undoOperations": [dict(hide, data=0)]}])
        api(base, "sqlite/flushTransaction")
        assert stored(data)[1]["table"]["groups"][-1]["groupHidden"] == 2
        snapshot(data, snapshots / "manual")
        for layout, block, _, _ in VIEWS:
            api(base, "av/setAttrViewFilters", avID=AV, blockID=block, data=WRITE[layout])
        result = projection(base)
        check_cache(snapshots / "manual", data)
        return result


def check_export(folder, args, source, name, state):
    data = folder / "workspace/data"
    shutil.copytree(source, data)
    spec, views = stored(data)
    assert spec == (3 if name == "legacy" else 8), (name, spec)
    for layout, view in views.items():
        root, = view["filters"]
        assert root["combination"] == ("or" if name != "cleared" and layout == "table" else "and")
        assert len(root.get("filters") or []) == (0 if name == "cleared" else 2)
    with kernel_api(folder, args.app, args.kernel) as base:
        if name == "legacy":
            assert visible(base) == state["rows"]
            assert stored(data)[0] == 8
        else:
            native = projection(base)
            compare(state, native)
            for layout, grouping in native.items():
                # A multi-select row may appear twice. Compare canonical rows
                # in the original view order independently of group order.
                members = {row for group in grouping["groups"] for row in group["rows"]}
                assert [row for row in ALL if row in members] == state["rows"][layout]
        print(f"SiYuan re-opened {name} filters", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, help="write the native rules and both ordered results to a new JSON file")
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    args.app = args.app.resolve()
    args.kernel = args.kernel.resolve()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        snapshots, output = root / "snapshots", root / "rust"
        expected = native_samples(root / "matrix", args, snapshots / "samples")
        native_edits(root / "native", args, snapshots)
        original = native_rules(root / "native-rules", args, snapshots)
        report = run_example(snapshots, output)
        different = {key: (expected[key], actual) for key, actual in report["samples"].items()
                     if expected[key] != actual}
        assert report["samples"].keys() == expected.keys()
        assert not different, different
        print(f"Compared {len(expected)} native samples in table and gallery views", flush=True)

        compare(original, report["grouped"])
        check_cache(snapshots / "manual", output / "grouped")
        check_cache(output / "edited", output / "cleared")
        assert report["cleared"]["table"]["groups"][-1]["hidden"]
        assert report["edited"]["gallery"]["groups"][1]["hidden"]
        assert not report["cleared"]["gallery"]["groups"][1]["hidden"]
        assert report["grouped"]["rows"] == report["legacy"]["rows"] == {
            "table": [FIRST, THIRD], "gallery": [SECOND, FIRST]}
        assert report["edited"]["rows"] == {"table": [THIRD], "gallery": [SECOND]}
        assert report["cleared"]["rows"] == {"table": ALL, "gallery": ALL}
        for name in ("legacy", "grouped", "edited", "cleared"):
            check_export(root / name, args, output / name, name, report[name])
        if args.report:
            comparisons = []
            for name, views in expected.items():
                spec, saved = stored(snapshots / "samples" / name)
                for layout, rows in views.items():
                    comparisons.append({
                        "sample": name,
                        "spec": spec,
                        "layout": layout,
                        "filters": saved[layout].get("filters", []),
                        "siyuan_rows": rows,
                        "rust_rows": report["samples"][name][layout],
                    })
            with args.report.open("x", encoding="utf-8") as out:
                json.dump(comparisons, out, ensure_ascii=False, indent=2)
                out.write("\n")
        print("SiYuan ↔ Rust native filters verified")


if __name__ == "__main__":
    main()
