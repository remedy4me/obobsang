"""Check cross-database option references in the original kernel and Rust."""

import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from av_choices_compat import BOOK
from av_filter_compat import combine
from av_group_compat import (
    AV, AVFILE, BOX, DOC, FIRST, GENRE, ROOT, SECOND, STATUS, THIRD, api, kernel_api, seed,
)
from av_option_compat import (
    CHANGES, FIELDS, field_data, original_change, raw, transaction,
)

AUTHORS = "20240208155809-en6nazm"
AUTHOR_FILE = AVFILE.parent / f"{AUTHORS}.json"
AUTHORS_BLOCK = "20261031000000-authors"
AUTHORS_VIEW = "20240208155809-s7q4t80"
BOOKS_REL = "20240208160305-zpea2hv"
AUTHORS_REL = "20240208160313-c1j9gn3"
ROLLUP = "20240208161647-9kouyoq"
INDEX = AVFILE.parent / "relations.msgpack"
STEPS = ("renamed", "colored", "removed")


def stage(data, app):
    seed(data, app)
    shutil.copyfile(app / "guide" / BOOK / AUTHOR_FILE, data / AUTHOR_FILE)
    path = data / BOX / f"{DOC}.sy"
    doc = json.loads(path.read_bytes())
    doc["Children"].append({
        "ID": AUTHORS_BLOCK, "Type": "NodeAttributeView", "AttributeViewID": AUTHORS,
        "AttributeViewType": "table",
        "Properties": {"id": AUTHORS_BLOCK, "updated": AUTHORS_BLOCK[:14],
                       "custom-sy-av-view": AUTHORS_VIEW}})
    path.write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")


def author_data(data):
    return json.loads((data / AUTHOR_FILE).read_bytes())


def conditions(doc):
    relation = field_data(doc, BOOKS_REL)["key"]["relation"]
    rollup = field_data(doc, ROLLUP)["key"]["rollup"]
    assert relation["avID"] == AV and relation["backKeyID"] == AUTHORS_REL
    assert rollup["relationKeyID"] == BOOKS_REL and rollup["calc"]["operator"] == "Count all"
    for owner, key in [(relation, "candidateFilters"), (rollup, "filters")]:
        if key in owner:
            assert isinstance(owner[key], list) and owner[key]
    return {"candidateFilters": relation.get("candidateFilters"), "rollupFilters": rollup.get("filters")}


def setup(base):
    # Reapply the guide's actual two-way relationship via the native operation.
    # This is what creates storage/av/relations.msgpack in an ordinary workspace.
    relation = dict(action="updateAttrViewColRelation", avID=AUTHORS, keyID=BOOKS_REL, id=AV,
                    blockID=AUTHORS_BLOCK, viewID=AUTHORS_VIEW, isTwoWay=True,
                    backRelationKeyID=AUTHORS_REL, name="作者", format="作品")
    transaction(base, [(relation, relation.copy())])
    status = {"column": STATUS, "operator": "=", "value": {
        "type": "select", "mSelect": [{"content": "待审核", "color": "3"}]}}
    genre = {"column": GENRE, "operator": "Contains", "value": {
        "type": "mSelect", "mSelect": [{"content": "获奖", "color": "4"}]}}
    actions = []
    for kind, field, rule in [
        ("Relation", BOOKS_REL, combine("and", status, combine("or", genre))),
        ("Rollup", ROLLUP, combine("or", status, genre)),
    ]:
        op = dict(action=f"setAttrViewCol{kind}Filters", avID=AUTHORS, blockID=AUTHORS_BLOCK,
                  viewID=AUTHORS_VIEW, keyID=field, data=[rule])
        actions.append((op, dict(op, data=[])))
    transaction(base, actions)


def candidates(base):
    return api(base, "av/getAttributeViewRelationCandidates", avID=AUTHORS, keyID=BOOKS_REL,
               blockID=AUTHORS_BLOCK, keyword="", page=1, pageSize=50, selectedBlockIDs=[])


def author_rows(base):
    view = api(base, "av/renderAttributeView", id=AUTHORS, blockID=AUTHORS_BLOCK,
               viewID=AUTHORS_VIEW, createIfNotExist=False, deferHTTPTemplates=True)
    return view["view"]["rows"]


def copy_pair(data, target, indexed):
    shutil.copytree(data / BOX, target / BOX)
    (target / AVFILE).parent.mkdir(parents=True)
    for path in (AVFILE, AUTHOR_FILE):
        shutil.copyfile(data / path, target / path)
    if indexed:
        shutil.copyfile(data / INDEX, target / INDEX)


def index_edges(data):
    # Decode just this native fixture's MessagePack fixmap of two 22-byte
    # database IDs to singleton fixarrays. No index is manufactured here.
    if not (data / INDEX).exists():
        return {}
    content = (data / INDEX).read_bytes()
    count = content[0] - 0x80
    assert count in (0, 1, 2) and len(content) == 1 + count * 47, content
    edges = {}
    for i in range(count):
        entry = content[1 + i * 47:1 + (i + 1) * 47]
        assert entry[0] == 0xB6 and entry[23:25] == bytes([0x91, 0xB6])
        target, source = entry[1:23].decode("ascii"), entry[25:].decode("ascii")
        assert {source, target} == {AUTHORS, AV} and target not in edges
        edges[target] = [source]
    return edges


def readings(base, data):
    on_disk = author_data(data)
    reread = api(base, "av/getAttributeView", id=AUTHORS)["av"]
    assert conditions(reread) == conditions(on_disk)
    result = candidates(base)
    rows = [r["id"] for r in result["rows"]]
    assert result["total"] == len(rows)
    counts = {}
    for row in author_rows(base):
        result = next(c["value"] for c in row["cells"] if c["valueType"] == "rollup")
        assert result["keyID"] == ROLLUP
        number, = result["rollup"]["contents"]
        counts[row["id"]] = str(number["number"]["content"])
    return {"conditions": conditions(reread), "candidates": rows, "counts": counts}


def source_columns(data):
    doc = raw(data)
    return {field: field_data(doc, field) for field, *_ in FIELDS}


def native_samples(folder, args, inputs):
    data = folder / "workspace/data"
    stage(data, args.app)
    native, columns = {}, {}
    with kernel_api(folder, args.app, args.kernel) as base:
        setup(base)
        assert index_edges(data) == {AV: [AUTHORS], AUTHORS: [AV]}
        copy_pair(data, inputs / "indexed", True)
        copy_pair(data, inputs / "no_index", False)
        native["initial"] = readings(base, data)
        for name in STEPS:
            # Isolate each no-index control so a stale rename cannot explain
            # a subsequent color or removal mismatch.
            copy_pair(data, inputs / "controls" / name, False)
            original_change(base, data, name, CHANGES[name])
            native[name] = readings(base, data)
            columns[name] = source_columns(data)
    for name, state in native.items():
        if name == "removed":
            assert state["conditions"] == {"candidateFilters": None, "rollupFilters": None}
            assert state["candidates"] == [THIRD, SECOND, FIRST]
            assert sorted(state["counts"].values()) == ["1", "2"]
        else:
            assert state["candidates"] == [FIRST]
            assert sorted(state["counts"].values()) == ["1", "1"]
            if name != "initial":
                for tree in state["conditions"].values():
                    # Ensure the original actually rewrote both option colors,
                    # rather than merely rendering the unchanged selections.
                    leaves = list(tree)
                    while any("filters" in node for node in leaves):
                        leaves = [child for node in leaves for child in node.get("filters", [node])]
                    operands = {node["column"]: node["value"]["mSelect"] for node in leaves}
                    for (field, *_), edit in zip(FIELDS, CHANGES[name], strict=True):
                        assert operands[field] == [{"content": edit["name"], "color": edit["color"]}]
    return native, columns


def control(folder, args, source, name, expected_columns):
    data = folder / "workspace/data"
    shutil.copytree(source, data)
    with kernel_api(folder, args.app, args.kernel) as base:
        before = readings(base, data)
        assert not index_edges(data)
        original_change(base, data, name, CHANGES[name])
        after = readings(base, data)
        assert source_columns(data) == expected_columns
        edges = index_edges(data)
        assert AV not in edges
        assert before["conditions"] == after["conditions"]
        if name == "colored":
            assert before == after
        else:
            assert not after["candidates"] and set(after["counts"].values()) == {"0"}
        return {"before": before, "after": after, "index_after": edges}


def run_example(inputs, output):
    steps = [{"name": name, "edits": [[field, edit] for (field, *_), edit in
                                       zip(FIELDS, CHANGES[name], strict=True)]} for name in STEPS]
    (inputs / "changes.json").write_text(json.dumps(steps, ensure_ascii=False), encoding="utf-8")
    output.mkdir()
    return json.loads(subprocess.check_output([
        "cargo", "run", "--locked", "--offline", "--no-default-features",
        "--example", "av_option_links", "--", inputs, output], cwd=ROOT))


def reopen(folder, args, source, indexed, expected):
    data = folder / "workspace/data"
    assert conditions(author_data(source)) == expected["conditions"]
    assert (source / INDEX).exists() == indexed
    copy_pair(source, data, indexed)
    with kernel_api(folder, args.app, args.kernel) as base:
        actual = readings(base, data)
        assert actual == expected, (actual, expected)
        return actual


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
        inputs, output = root / "inputs", root / "rust"
        native, columns = native_samples(root / "native", args, inputs)
        controls = {name: control(root / f"control-{name}", args, inputs / "controls" / name,
                                  name, columns[name]) for name in STEPS}
        print("SiYuan native edits compared with three independent missing-index controls", flush=True)
        counts = run_example(inputs, output)
        report = {"reverse_index": index_edges(inputs / "indexed"),
                  "book_columns": columns, "indexed_native": native,
                  "unindexed_native": controls, "rust": {}}
        for mode in ("indexed", "no_index"):
            indexed = mode == "indexed"
            observations = {"counts": counts[mode], "reopened": {}, "exported_indexes": {}}
            for name in ("initial", *STEPS):
                assert counts[mode][name] == native[name]["counts"], (
                    mode, name, counts[mode][name], native[name]["counts"])
            for name in STEPS:
                source = output / mode / name
                assert source_columns(source) == columns[name]
                if indexed:
                    assert (source / INDEX).read_bytes() == (inputs / mode / INDEX).read_bytes()
                observations["exported_indexes"][name] = index_edges(source)
                observations["reopened"][name] = reopen(
                    root / f"{mode}-{name}", args, source, indexed, native[name])
                print(f"SiYuan re-opened {mode} / {name}", flush=True)
            report["rust"][mode] = observations
        if args.report:
            with args.report.open("x", encoding="utf-8") as out:
                json.dump(report, out, ensure_ascii=False, indent=2)
                out.write("\n")


if __name__ == "__main__":
    main()
