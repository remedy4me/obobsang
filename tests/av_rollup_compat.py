"""Render native rollups, switch operators in Rust, and reopen the export in SiYuan."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from av_group_compat import AVFILE, FIRST, SECOND, THIRD, GENRE, STATUS, kernel_api, api
from av_option_links import (
    AUTHORS, AUTHOR_FILE, AUTHORS_VIEW, AUTHORS_BLOCK, AUTHORS_REL, BOOKS_REL, ROOT,
    author_data, author_rows, field_data, raw, stage, transaction, copy_pair,
)

COMMON = ["", "Unique values", "Count all", "Count values", "Count empty", "Count not empty",
          "Count unique values", "Percent empty", "Percent not empty", "Percent unique values"]
NUMBERS = ["Sum", "Average", "Median", "Min", "Max", "Range"]
DATES = ["Earliest", "Latest", "Range"]
CHECKS = ["", "Count all", "Checked", "Unchecked", "Percent checked", "Percent unchecked"]


def fixture(data, app):
    stage(data, app)
    books, authors = raw(data), author_data(data)
    ids = [FIRST, SECOND, THIRD]
    for doc in [books, authors]:
        doc["keyIDs"] = [c["key"]["id"] for c in doc["keyValues"]]
    def add(kind, values, **settings):
        key = f"20261101000000-key{len(books['keyValues']):04}"
        field = {"key": dict(id=key, name=kind, type=kind, **settings), "values": [
            {"id": f"2026110200000{i}-{key[-7:]}", "type": kind, "keyID": key,
             "blockID": row, kind: value}
            for i, (row, value) in enumerate(zip(ids, values)) if value is not None]}
        books["keyValues"].append(field)
        books["keyIDs"].append(key)
        books["views"][0]["table"]["columns"].append({"id": key})
        return key

    num = add("number", [{"content": v, "isNotEmpty": True} for v in [0.1, 0.2, 0.1]])
    money = add("number", [{"content": -2345.61, "isNotEmpty": True}, None,
                           {"content": 0, "isNotEmpty": False}], numberFormat="CNY")
    dates = add("date", [{"content": t, "isNotEmpty": True, "isNotTime": True} for t in
                         (1767225600000, 1767312000000, 1767484800000)])
    text = add("text", [{"content": " A "}, None, {"content": ""}])
    check = add("checkbox", [{"checked": True}, {"checked": False}, None])
    # Keep a single-value row to exercise native Range's short-list behavior.
    works = field_data(authors, BOOKS_REL)["values"][0]
    works["relation"]["blockIDs"] = ids
    reverse = next(v for v in field_data(books, AUTHORS_REL)["values"] if v["blockID"] == SECOND)
    reverse["relation"]["blockIDs"].append(works["blockID"])
    fields = {}
    def rollups(dest, prefix, ops, filters=None):
        for op in ops:
            key = f"20261103000000-sum{len(fields):04}"
            rule = dict(relationKeyID=BOOKS_REL, keyID=dest, calc={"operator": op, "result": None})
            if filters is not None:
                rule["filters"] = filters
            name = prefix + "/" + (op or "Original")
            fields[name] = key
            authors["keyValues"].append({"key": dict(id=key, type="rollup", name=name, rollup=rule)})
            authors["keyIDs"].append(key)
            authors["views"][0]["table"]["columns"].append({"id": key})

    rollups(num, "number", COMMON + NUMBERS)
    rollups(money, "currency", ["", "Count all", "Count empty", "Sum", "Average", "Range"])
    rollups(text, "text", COMMON)
    rollups(GENRE, "multi", COMMON)
    rollups(check, "check", CHECKS)
    rollups(dates, "date", [""] + DATES)
    rollups(num, "filtered", ["Sum", "Average", "Count all"], [
        {"column": STATUS, "operator": "=", "value": {"type": "select",
         "mSelect": [{"content": "待审核", "color": "3"}]}}])
    for path, doc in [(AVFILE, books), (AUTHOR_FILE, authors)]:
        (data / path).write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")
    return fields


def projection(base, fields):
    def display(value):
        kind = value["type"]
        if kind == "mSelect":
            return " ".join(v["content"] for v in value.get("mSelect") or [])
        if kind == "checkbox":
            return "√" if value["checkbox"]["checked"] else ""
        if kind == "text":
            return value[kind]["content"].strip()
        return value[kind]["formattedContent"]
    result = {}
    for row in author_rows(base):
        cells = {c["value"]["keyID"]: c["value"] for c in row["cells"] if c.get("value")}
        result[row["id"]] = {
            name: ", ".join(display(v) for v in cells[key]["rollup"]["contents"] or []).strip()
            for name, key in fields.items()}
    return result


def set_language(folder):
    # Match the app's Chinese duration strings, without changing the real profile.
    conf = folder / "workspace/conf/conf.json"
    conf.parent.mkdir(exist_ok=True)
    conf.write_text('{"lang":"zh_CN"}', encoding="utf-8")


def check(expected, actual, label):
    assert expected.keys() == actual.keys(), (label, expected.keys(), actual.keys())
    for row, columns in expected.items():
        assert columns.keys() == actual[row].keys()
        for name, value in columns.items():
            assert actual[row][name] == value, (label, row, name, value, actual[row][name])


def run_case(root, app, kernel, filtered):
    folder = root / "native"
    data = folder / "workspace/data"
    fields = fixture(data, app)
    if not filtered:
        doc = author_data(data)
        for field in doc["keyValues"]:
            if field["key"]["name"].startswith("filtered/"):
                field["key"]["rollup"].pop("filters")
        (data / AUTHOR_FILE).write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")
    source = root / "source"
    copy_pair(data, source, False)
    set_language(folder)
    key = fields["number/Sum"]
    with kernel_api(folder, app, kernel) as base:
        expected = {"initial": projection(base, fields)}
        config = field_data(author_data(data), key)["key"]["rollup"]

        def edit(op):
            return dict(action="updateAttrViewColRollup", avID=AUTHORS, blockID=AUTHORS_BLOCK,
                        viewID=AUTHORS_VIEW, id=key, parentID=BOOKS_REL, keyID=config["keyID"],
                        data={"calc": {"operator": op}})

        transaction(base, [(edit("Average"), edit("Sum"))])
        expected["updated"] = projection(base, fields)
        assert expected["updated"] != expected["initial"]
        version = api(base, "system/getWorkspaceInfo")["siyuanVer"]

    exported = root / "reopen/workspace/data"
    exported.parent.mkdir(parents=True)
    rust = json.loads(subprocess.check_output([
        "cargo", "run", "--locked", "--offline", "--no-default-features",
        "--example", "av_rollup_interop", "--", source, exported], cwd=ROOT))
    for phase in expected:
        check(expected[phase], rust[phase], phase)
    source_doc = author_data(source)
    field_data(source_doc, key)["key"]["rollup"]["calc"]["operator"] = "Average"
    assert author_data(exported) == source_doc
    assert (exported / AVFILE).read_bytes() == (source / AVFILE).read_bytes()
    set_language(root / "reopen")
    with kernel_api(root / "reopen", app, kernel) as base:
        reopened = projection(base, fields)
        check(expected["updated"], reopened, "reopened")
    return {"version": version, "fields": len(fields), "native": expected,
            "rust": rust, "reopened": reopened}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--report", type=Path, help="write a new JSON report")
    args = parser.parse_args()
    os.environ["TZ"] = "UTC"
    with tempfile.TemporaryDirectory() as tmp:
        report = {name: run_case(Path(tmp) / name, args.app.resolve(), args.kernel.resolve(), filtered)
                  for name, filtered in [("sparse", False), ("filtered", True)]}
        if args.report:
            with args.report.open("x", encoding="utf-8") as file:
                json.dump(report, file, ensure_ascii=False, indent=2)
                file.write("\n")
        print("Rollup operator changes and sparse/filtered snapshots match the original kernel.")


if __name__ == "__main__":
    main()
