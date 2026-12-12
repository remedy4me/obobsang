"""Round-trip AV field changes through isolated, real SiYuan kernel instances."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from av_group_compat import AV, AVFILE, TABLE, GALLERY, TB, GB, GENRE, STATUS, FIRST, render, api, kernel_api
from av_option_links import (ROOT, AUTHORS, AUTHOR_FILE, AUTHORS_VIEW, AUTHORS_BLOCK, INDEX, BOOKS_REL,
                             author_data, author_rows, field_data, raw, stage, transaction, copy_pair, index_edges)
from av_option_compat import compare
from av_relation_compat import LIU, rendered_links

NATIVE = "20261212123456-native1"
KINDS = ["number", "date", "text", "mSelect", "select", "url", "email", "phone", "checkbox"]


def operation(action, field, author=False, gallery=False, **args):
    return dict(action=action, avID=AUTHORS if author else AV, id=field,
                blockID=AUTHORS_BLOCK if author else GB if gallery else TB,
                viewID=AUTHORS_VIEW if author else GALLERY if gallery else TABLE, **args)


def add(key, kind, name, previous, author=False):
    op = operation("addAttrViewCol", key, author, name=name, type=kind, previousID=previous)
    return op, dict(op, action="removeAttrViewCol")


def prepare(base, data):
    render(base, TB, TABLE)
    author_rows(base)
    hidden = operation("setAttrViewColHidden", NATIVE, data=True)
    # Start with a real native edit in each file. Preserve the guide's widths,
    # gallery styles and the filter on a field unrelated to any changes.
    desc = operation("setAttrViewColDesc", BOOKS_REL, True, data="原版说明")
    f = operation("setAttrViewFilters", AV, data=[{"column": STATUS, "operator": "=",
                  "value": {"type": "select", "mSelect": [{"content": "待审核", "color": "3"}]}}])
    transaction(base, [add(NATIVE, "text", "原版字段", GENRE), (hidden, dict(hidden, data=False)),
                       (desc, dict(desc, data="")), (f, dict(f, data=[]))])
    assert field_data(raw(data), NATIVE)["key"]["name"] == "原版字段"
    assert len(render(base, TB, TABLE)["view"]["rows"]) == 2
    assert not (data / INDEX).exists()


def native_schema(base, data, keys):
    previous = raw(data)["views"][0]["table"]["columns"][-1]["id"]
    changes = []
    for kind in KINDS:
        key = keys["columns"][kind]
        changes.append(add(key, kind, "字段 " + kind, previous))
        previous = key
    number = keys["columns"]["number"]
    rename = operation("updateAttrViewCol", number, gallery=True, type="number", name="实付金额")
    hide = operation("setAttrViewColHidden", number, gallery=True, data=True)
    move = operation("sortAttrViewCol", number, gallery=True, previousID=GENRE)
    changes.extend([(rename, dict(rename, name="字段 number")), (hide, dict(hide, data=False)),
                    (move, dict(move, previousID=STATUS))])
    transaction(base, changes)
    previous = author_data(data)["views"][0]["table"]["columns"][-1]["id"]
    link, back, total = (keys[k] for k in ("relation", "back", "rollup"))
    rel = operation("updateAttrViewColRelation", AV, True, keyID=link, isTwoWay=True,
                    backRelationKeyID=back, name="推荐人", format="推荐")
    calc = operation("updateAttrViewColRollup", total, True, keyID=number, parentID=link,
                     data={"calc": {"operator": "Sum"}})
    transaction(base, [add(link, "relation", "推荐", previous, True), (rel, dict(rel, isTwoWay=False)),
                       add(total, "rollup", "总金额", link, True), (calc, dict(calc, data={"calc": {"operator": ""}}))])
    assert field_data(author_data(data), total)["key"]["rollup"]["keyID"] == number


def verify_reopened(base, data, keys):
    books = render(base, TB, TABLE)["view"]["rows"]
    authors = author_rows(base)
    assert len(books) == 2 and len(authors) == 2
    assert rendered_links(authors, keys["relation"])[LIU] == [FIRST]
    assert rendered_links(books, keys["back"])[FIRST] == [LIU]
    assert index_edges(data) == {AUTHORS: [AV], AV: [AUTHORS]}
    def row_cells(rows, item):
        row = next(row for row in rows if row["id"] == item)
        return {c["value"]["keyID"]: c["value"] for c in row["cells"] if c.get("value")}
    cells = row_cells(books, FIRST)
    columns = keys["columns"]
    assert cells[columns["text"]]["text"]["content"] == "中文 & <原值>"
    assert cells[columns["checkbox"]]["checkbox"]["checked"] is True
    assert cells[columns["number"]]["number"]["content"] == 21.75
    gallery = api(base, "av/getAttributeView", id=AV)["av"]["views"][1]["gallery"]["fields"]
    pos = next(i for i, col in enumerate(gallery) if col["id"] == GENRE)
    assert gallery[pos + 1]["id"] == columns["number"] and gallery[pos + 1]["hidden"]
    assert render(base, GB, GALLERY)["view"]["cards"]
    def total():
        value = row_cells(author_rows(base), LIU)[keys["rollup"]]
        return value["rollup"]["contents"][0]["number"]["content"]
    assert total() == float(keys["total"])
    # Verify the kernel can write our generated cells and re-evaluate the rollup.
    api(base, "av/setAttributeViewBlockAttr", avID=AV, keyID=columns["number"], itemID=FIRST,
        value={"type": "number", "number": {"content": 33.5, "isNotEmpty": True}})
    assert total() == 33.5


def run(root, app, kernel):
    native = root / "native"
    data = native / "workspace/data"
    source, export = root / "source", root / "rust"
    stage(data, app)
    # Preserve the distinct global property-panel order during per-view edits.
    books = raw(data)
    books["keyIDs"] = [f["key"]["id"] for f in reversed(books["keyValues"])]
    (data / AVFILE).write_text(json.dumps(books, ensure_ascii=False), encoding="utf-8")
    export.mkdir()
    with kernel_api(native, app, kernel) as base:
        prepare(base, data)
        copy_pair(data, source, False)
        keys = json.loads(subprocess.check_output([
            "cargo", "run", "--offline", "--locked", "--no-default-features", "--example",
            "av_fields_interop", "--", source, export], cwd=ROOT))
        assert not (export / "snapshot" / INDEX).exists()
        for file in [AVFILE, AUTHOR_FILE]:
            assert (source / file).read_bytes() == (export / "snapshot" / file).read_bytes()
        native_schema(base, data, keys)
        for label, read in [("books", raw), ("authors", author_data)]:
            compare(label, read(data), read(export / "schema"))
        assert index_edges(export / "schema") == index_edges(data) == {AUTHORS: [AV], AV: [AUTHORS]}
        version = api(base, "system/getWorkspaceInfo")["siyuanVer"]
    reopened = root / "reopen"
    dest = reopened / "workspace/data"
    copy_pair(export / "values", dest, True)
    with kernel_api(reopened, app, kernel) as base:
        verify_reopened(base, dest, keys)
    return {"kernel": version, "fields": keys, "nativeSchemaMatches": True,
            "index": index_edges(dest), "afterNativeUpdate": 33.5}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        result = run(Path(tmp), args.app.resolve(), args.kernel.resolve())
        if args.report:
            with args.report.open("x", encoding="utf-8") as f:
                json.dump(result, f, indent=2, ensure_ascii=False)
                f.write("\n")
        print("SiYuan field definitions, layouts, reverse index and re-opened cell updates match.")


if __name__ == "__main__":
    main()
