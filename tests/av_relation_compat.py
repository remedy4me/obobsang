"""Round-trip relation cell updates and compare both native write paths."""

import argparse
from copy import deepcopy
import json
from pathlib import Path
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from av_group_compat import AVFILE, FIRST, SECOND, STATUS, THIRD, TABLE, TB, api, kernel_api, render
from av_option_links import (
    AUTHORS, AUTHORS_BLOCK, AUTHORS_REL, AUTHORS_VIEW, AV, BOOKS_REL, INDEX, ROLLUP, ROOT,
    author_data, author_rows, copy_pair, field_data, raw, setup, stage, transaction,
)
from av_option_compat import compare

LIU = "20240208155900-dsz2mbr"
VERNE = "20240208160902-bv0t5ug"
ONE_WAY = [SECOND, "20260101120000-book000"]
QUERIES = [("", 1), ("海底", 1), ("获奖", 1), ("流浪", 1), ("", 2)]
STEPS = {
    "added": [THIRD, FIRST, SECOND],
    "removed": [THIRD, SECOND],
    "cleared": [],
    "reselected": [SECOND, FIRST],
    "reordered": [FIRST, SECOND],
}


def configure(base):
    setup(base)
    # THIRD is already selected but fails this rule. It may be kept or
    # removed, but the native delta operation refuses a new link to it.
    rule = {"column": STATUS, "operator": "=", "value": {
        "type": "select", "mSelect": [{"content": "待审核", "color": "3"}]}}
    op = dict(action="setAttrViewColRelationFilters", avID=AUTHORS, keyID=BOOKS_REL,
              blockID=AUTHORS_BLOCK, viewID=AUTHORS_VIEW, data=[rule])
    transaction(base, [(op, dict(op, data=[]))])


def cells(doc, field):
    entries = field_data(doc, field)["values"]
    rows = {v["blockID"]: v for v in entries}
    assert len(rows) == len(entries)
    return rows


def links(data):
    return cells(author_data(data), BOOKS_REL)[LIU]["relation"]["blockIDs"] or []


def delta(base, data, items):
    current = links(data)
    add = [i for i in items if i not in current]
    remove = [i for i in current if i not in items]
    op = dict(action="updateAttrViewRelationItems", avID=AUTHORS, keyID=BOOKS_REL, rowID=LIU,
              blockID=AUTHORS_BLOCK, viewID=AUTHORS_VIEW,
              data=dict(addItemIDs=add, removeItemIDs=remove))
    inverse = dict(op, data=dict(addItemIDs=remove, removeItemIDs=add))
    transaction(base, [(op, inverse)])


def write_cell(base, items):
    api(base, "av/setAttributeViewBlockAttr", avID=AUTHORS, keyID=BOOKS_REL, itemID=LIU,
        value={"type": "relation", "relation": {"blockIDs": items}})


def candidates(base, selected, keyword, page, two_way=True):
    result = api(base, "av/getAttributeViewRelationCandidates", avID=AUTHORS, keyID=BOOKS_REL,
                 blockID=AUTHORS_BLOCK, page=page, pageSize=50, keyword=keyword,
                 selectedBlockIDs=selected)

    def item(row):
        title = next(c["value"] for c in row["cells"] if c["valueType"] == "block")
        return {"id": row["id"], "label": title["block"]["content"]}

    return {"target_name": result["name"], "two_way": two_way,
            "selected": [item(r) for r in result["selectedRows"]],
            "items": [item(r) for r in result["rows"]], "page": page,
            "total": result["total"], "has_more": page * 50 < result["total"]}


def rendered_links(rows, field):
    return {row["id"]: next(c["value"]["relation"]["blockIDs"] or [] for c in row["cells"]
                            if c.get("value") and c["value"]["keyID"] == field) for row in rows}


def native_state(base, data):
    selected = links(data)
    authors = author_rows(base)
    books = render(base, TB, TABLE)["view"]["rows"]
    forward = rendered_links(authors, BOOKS_REL)
    reverse = rendered_links(books, AUTHORS_REL)
    assert forward[LIU] == selected and forward[VERNE] == [SECOND]
    assert set(reverse) == {FIRST, SECOND, THIRD}
    for book, people in reverse.items():
        assert (LIU in people) == (book in selected)
        assert (VERNE in people) == (book == SECOND)
    counts = {}
    for row in authors:
        value = next(c["value"] for c in row["cells"] if c["valueType"] == "rollup")
        assert value["keyID"] == ROLLUP
        number, = value["rollup"]["contents"]
        counts[row["id"]] = str(number["number"]["content"])
    return {"forward": forward, "reverse": reverse, "counts": counts,
            "candidates": [candidates(base, selected, *query) for query in QUERIES]}


def storage(data):
    # The two independent edits have different wall-clock timestamps. Keep
    # the original cell IDs, createdAt, null/[] distinction and all metadata.
    source, target = author_data(data), raw(data)
    key = field_data(source, BOOKS_REL)["key"]
    assert key["relation"]["avID"] == AV and key["relation"]["isTwoWay"]
    assert key["relation"]["backKeyID"] == AUTHORS_REL
    primary = next(k["key"]["id"] for k in source["keyValues"] if k["key"]["type"] == "block")
    title = cells(source, primary)[LIU]
    assert title.pop("updatedAt") > 0 and title["block"].pop("updated") > 0
    assert cells(source, BOOKS_REL)[LIU].pop("updatedAt") > 0
    for cell in cells(target, AUTHORS_REL).values():
        assert cell.pop("updatedAt") > 0
    return {"authors": source, "books": target}


def timestamps(data):
    source = author_data(data)
    primary = next(k["key"]["id"] for k in source["keyValues"] if k["key"]["type"] == "block")
    title = cells(source, primary)[LIU]
    return {"forward": cells(source, BOOKS_REL)[LIU]["updatedAt"],
            "primary": title["updatedAt"], "block": title["block"]["updated"],
            "reverse": {r: c["updatedAt"] for r, c in cells(raw(data), AUTHORS_REL).items()}}


def verify_times(initial, snapshots):
    result = {"initial": timestamps(initial)}
    previous, selected = result["initial"], set(links(initial))
    for name, items in STEPS.items():
        current = timestamps(snapshots / name)
        assert current["forward"] >= previous["forward"]
        assert current["primary"] == current["block"]
        assert current["primary"] > result["initial"]["primary"]
        # The native kernel touches existing back-link timestamps on removal
        # only. Appending to a back-link keeps its previous timestamp.
        changed = {row for row, ts in current["reverse"].items()
                   if ts > previous["reverse"][row]}
        assert changed == selected.difference(items), (name, changed)
        assert all(ts >= previous["reverse"][row] for row, ts in current["reverse"].items())
        result[name] = current
        previous, selected = current, set(items)
    return result


def native_steps(folder, args, inputs):
    data = folder / "workspace/data"
    stage(data, args.app)
    with kernel_api(folder, args.app, args.kernel) as base:
        configure(base)
        copy_pair(data, inputs / "initial", True)
        expected = {"initial": native_state(base, data)}
        assert expected["initial"]["forward"][LIU] == [THIRD, FIRST]
        assert [v["id"] for v in expected["initial"]["candidates"][0]["items"]] == [SECOND, FIRST]
        assert [v["id"] for v in expected["initial"]["candidates"][2]["items"]] == [FIRST]
        for name, items in STEPS.items():
            delta(base, data, items)
            if name == "reordered":
                # A delta only changes membership. An existing selection
                # cannot be reordered by sending an empty add/remove list.
                assert links(data) == STEPS["reselected"]
                write_cell(base, items)
            assert links(data) == items
            expected[name] = native_state(base, data)
            copy_pair(data, inputs / name, True)
        before = storage(data)
        delta(base, data, STEPS["reordered"] + [THIRD])
        # The native transaction can return success while leaving the files
        # untouched. Assert the persisted state, not only the response code.
        compare("filtered delta", before, storage(data))
    return expected


def direct_controls(folder, args, inputs, expected):
    data = folder / "workspace/data"
    copy_pair(inputs / "initial", data, True)
    with kernel_api(folder, args.app, args.kernel) as base:
        for name, items in STEPS.items():
            write_cell(base, items)
            compare((name, "direct cell"), expected[name], native_state(base, data))
            compare((name, "direct files"), storage(inputs / name), storage(data))
        # In this version the generic cell API allows a filtered-out ID.
        # The relation picker follows the stricter delta semantics instead.
        write_cell(base, STEPS["reordered"] + [THIRD])
        assert links(data) == [FIRST, SECOND, THIRD]
        return native_state(base, data)


def check_one_way(base, data):
    key = field_data(author_data(data), BOOKS_REL)["key"]
    assert not key["relation"]["isTwoWay"] and not key["relation"]["backKeyID"]
    assert links(data) == ONE_WAY
    pages = [candidates(base, ONE_WAY, *query, two_way=False) for query in QUERIES]
    assert pages[0]["total"] == 55 and pages[0]["has_more"]
    assert len(pages[0]["items"]) == 50 and len(pages[-1]["items"]) == 5
    return pages


def one_way_fixture(folder, args, inputs):
    data = folder / "workspace/data"
    copy_pair(inputs / "initial", data, True)
    # Fill the target beyond a single page. Use unique creation timestamps
    # so the native descending order has no ambiguous ties.
    books = raw(data)
    title = next(c for c in books["keyValues"] if c["key"]["type"] == "block")
    for i in range(52):
        row = f"202601011200{i:02}-book{i:03}"
        stamp = 1767268800000 + 1000 * i
        item = deepcopy(title["values"][0])
        item.update(blockID=row, id=f"202601011200{i:02}-valu{i:03}", createdAt=stamp, updatedAt=stamp)
        item["block"].update(id=row, content=f"分页书目 {i:02}", created=stamp, updated=stamp)
        title["values"].append(item)
        for view in books["views"]:
            view["itemIds"].append(row)
    (data / AVFILE).write_text(json.dumps(books, ensure_ascii=False), encoding="utf-8")
    with kernel_api(folder, args.app, args.kernel) as base:
        op = dict(action="updateAttrViewColRelation", avID=AUTHORS, keyID=BOOKS_REL, id=AV,
                  blockID=AUTHORS_BLOCK, viewID=AUTHORS_VIEW, isTwoWay=False,
                  backRelationKeyID=AUTHORS_REL, name="作者", format="作品")
        transaction(base, [(op, dict(op, isTwoWay=True))])
        clear = dict(action="setAttrViewColRelationFilters", avID=AUTHORS, keyID=BOOKS_REL,
                     blockID=AUTHORS_BLOCK, data=[])
        previous = field_data(author_data(data), BOOKS_REL)["key"]["relation"]["candidateFilters"]
        transaction(base, [(clear, dict(clear, data=previous))])
        copy_pair(data, inputs / "one_way", True)
        delta(base, data, ONE_WAY)
        assert raw(data) == raw(inputs / "one_way")
        return check_one_way(base, data)


def run_example(inputs, output):
    config = {"steps": list(STEPS.items()), "queries": QUERIES, "one_way": ONE_WAY}
    (inputs / "config.json").write_text(json.dumps(config, ensure_ascii=False), encoding="utf-8")
    output.mkdir()
    return json.loads(subprocess.check_output([
        "cargo", "run", "--locked", "--offline", "--no-default-features",
        "--example", "av_relation_interop", "--", inputs, output], cwd=ROOT))


def reopen(folder, args, data):
    copied = folder / "workspace/data"
    copy_pair(data, copied, True)
    with kernel_api(folder, args.app, args.kernel) as base:
        return native_state(base, copied)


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
        inputs, output = root / "snapshots", root / "rust"
        expected = native_steps(root / "native", args, inputs)
        bypass = direct_controls(root / "direct", args, inputs, expected)
        one_way = one_way_fixture(root / "one-way", args, inputs)
        print("Compared native delta and direct cell edits", flush=True)
        rust = run_example(inputs, output)
        compare("Rust import", expected, rust["native"])
        report = {"queries": QUERIES, "siyuan": expected, "direct_cell_filtered_add": bypass,
                  "rust": rust, "reopened": {}, "timestamps": {
                      "siyuan": verify_times(inputs / "initial", inputs),
                      "rust": verify_times(inputs / "initial", output)}}
        for name in STEPS:
            source = output / name
            compare((name, "Rust state"), expected[name], rust["rust"][name])
            compare((name, "saved databases"), storage(inputs / name), storage(source))
            assert (inputs / name / INDEX).read_bytes() == (source / INDEX).read_bytes()
            actual = reopen(root / name, args, source)
            compare((name, "reopened"), expected[name], actual)
            report["reopened"][name] = actual
            print(f"SiYuan re-opened {name} links", flush=True)
        compare("one-way pagination", one_way, rust["one_way"])
        assert (inputs / "one_way" / AVFILE).read_bytes() == (output / "one_way" / AVFILE).read_bytes()
        folder = root / "one-way-readback"
        data = folder / "workspace/data"
        copy_pair(output / "one_way", data, True)
        with kernel_api(folder, args.app, args.kernel) as base:
            actual = check_one_way(base, data)
            compare("one-way readback", one_way, actual)
            report["one_way"] = {"original": one_way, "reopened": actual}
            print("SiYuan re-opened one-way links across two pages", flush=True)
        if args.report:
            with args.report.open("x", encoding="utf-8") as out:
                json.dump(report, out, ensure_ascii=False, indent=2)
                out.write("\n")


if __name__ == "__main__":
    main()
