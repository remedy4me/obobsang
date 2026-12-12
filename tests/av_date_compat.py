"""Round-trip native dates and filters. Set TZ before running, e.g. TZ=America/New_York."""

import argparse
from copy import deepcopy
from datetime import datetime, timedelta
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from av_group_compat import (
    AV, AVFILE, FIRST, ROOT, SECOND, THIRD, api, kernel_api, render, seed, snapshot,
)
from av_filter_compat import VIEWS, stored

DATE = "20261028000000-date001"
FOURTH = "20261028000000-date002"
ORDER = [SECOND, FIRST, THIRD, FOURTH]
UNITS = ("day", "week", "month", "year")


def millis(value):
    if value is None:
        return None
    if isinstance(value, str):
        value = datetime.fromisoformat(value)
    return round(value.timestamp() * 1000)


def cell(start=None, end=None, date_only=True):
    return {"start": millis(start), "end": millis(end), "date_only": date_only}


def value(date):
    start, end = date["start"], date["end"]
    return {"type": "date", "date": {
        "content": start or 0, "isNotEmpty": start is not None,
        "content2": end or 0, "isNotEmpty2": end is not None,
        "hasEndDate": end is not None, "isNotTime": date["date_only"]}}


def fixed(op, start=None, end=None, endpoint="start"):
    operand = value(cell(start, end))
    operand["date"]["formattedContent"] = ""
    return {"column": DATE, "operator": op, "dateEndpoint": endpoint,
            "value": operand}


def relative(unit, direction, other=None, endpoint="start"):
    def span(d):
        return {"count": int(d != 0), "direction": d, "unit": unit}

    result = fixed("=" if other is None else "Is between", endpoint=endpoint)
    result["relativeDate"] = span(direction)
    if other is not None:
        result["relativeDate2"] = span(other)
    return result


def initial_cells():
    # New York's spring transition has only 23 hours. Keep the last millisecond
    # and the following days separate; a fixed 24-hour offset is incorrect.
    return {
        FIRST: cell("2026-03-07T15:30:24.321"),
        SECOND: cell("2026-03-08T23:59:59.999", "2026-03-10T00:00", False),
        THIRD: cell(),
    }


def edited_cells():
    # Exercise a 25-hour local day, clearing a range, updating an existing
    # empty cell and inserting a previously absent cell, respectively.
    return {
        FIRST: cell("2026-11-01T00:45:12.321", "2026-11-02T00:05:56.987", False),
        SECOND: cell(),
        THIRD: cell("2026-11-02T13:25:59.999"),
        FOURTH: cell("2026-10-31", "2026-11-01"),
    }


def fixed_cases():
    yield "same_day", fixed("=", "2026-03-08"), fixed("!=", "2026-03-08")
    yield "endpoint", fixed("=", "2026-03-10", endpoint="end"), fixed("=", "2026-03-07", endpoint="end")
    yield "limits", fixed(">", "2026-03-07"), fixed("<", "2026-03-08")
    yield "inclusive", fixed(">=", "2026-03-08"), fixed("<=", "2026-03-08")
    yield "range", fixed("Is between", "2026-03-07", "2026-03-08"), fixed(
        "Is between", "2026-03-10", "2026-03-08", "end")
    yield "empty", fixed("Is empty"), fixed("Is not empty", endpoint="end")


def dynamic_cells(today, unit):
    # Choose time points at local noon, without assuming the length of a
    # day, week or month. Python and both engines inherit the same TZ.
    day = today.replace(hour=12, minute=0, second=0, microsecond=0)
    if unit < 2:
        jump = timedelta(days=1 if unit == 0 else 7)
        previous, following = day - jump, day + jump
    elif unit == 2:
        previous = day.replace(day=1) - timedelta(days=1)
        following = (day.replace(day=28) + timedelta(days=4)).replace(day=1)
    else:
        previous = day.replace(year=day.year - 1, month=12, day=31)
        following = day.replace(year=day.year + 1, month=1, day=1)
    return {FIRST: cell(previous), SECOND: cell(day), THIRD: cell(following), FOURTH: cell()}


def stage(data, app):
    seed(data, app)
    raw = json.loads((data / AVFILE).read_bytes())
    primary = next(k for k in raw["keyValues"] if k["key"]["type"] == "block")
    row = deepcopy(primary["values"][-1])
    row.update(id="20261028000000-date003", blockID=FOURTH)
    row["block"].update(id=FOURTH, content="尚无日期")
    primary["values"].append(row)
    raw["keyValues"].append({
        "key": {"id": DATE, "name": "日期", "type": "date",
                "date": {"autoFillNow": False, "fillSpecificTime": False}}, "values": []})
    for view in raw["views"]:
        layout = view["type"]
        view["itemIds"].append(FOURTH)
        view[layout]["columns" if layout == "table" else "fields"].append(
            {"id": DATE, "hidden": False})
    (data / AVFILE).write_text(json.dumps(raw, ensure_ascii=False), encoding="utf-8")


def apply_cells(base, cells):
    for row, date in cells.items():
        api(base, "av/setAttributeViewBlockAttr", avID=AV, keyID=DATE, itemID=row, value=value(date))


def apply_rules(base, rules):
    for layout, block, _, _ in VIEWS:
        api(base, "av/setAttrViewFilters", avID=AV, blockID=block, data=rules.get(layout, []))


def persisted(data):
    raw = json.loads((data / AVFILE).read_bytes())
    column = next(k for k in raw["keyValues"] if k["key"]["id"] == DATE)
    return {v["blockID"]: v["date"] for v in column["values"]}


def projection(base):
    result = {}
    for layout, block, view, items in VIEWS:
        rows = []
        for row in render(base, block, view)["view"][items] or []:
            values = row["cells" if layout == "table" else "values"]
            saved = next(v["value"]["date"] for v in values if v["valueType"] == "date")
            date = {"start": saved["content"] if saved["isNotEmpty"] else None,
                    "end": saved["content2"] if saved["hasEndDate"] and saved["isNotEmpty2"] else None,
                    "date_only": saved["isNotTime"]}
            rows.append({"id": row["id"], "date": date, "text": saved["formattedContent"]})
        result[layout] = rows
    return result


def check_ids(result, table, gallery):
    actual = {layout: [r["id"] for r in rows] for layout, rows in result.items()}
    assert actual == {"table": table, "gallery": gallery}, actual


def native_samples(folder, args, samples, today, config):
    data = folder / "workspace/data"
    stage(data, args.app)
    expected = {}
    with kernel_api(folder, args.app, args.kernel) as base:
        def save(name, table=None, gallery=None):
            apply_rules(base, {"table": [table], "gallery": [gallery]} if table else {})
            expected[name] = projection(base)
            snapshot(data, samples / name)
            return expected[name]

        # Make the Go kernel produce both an explicit clear and a missing value.
        apply_cells(base, {THIRD: cell("2026-01-01")})
        apply_cells(base, initial_cells())
        check_ids(save("initial"), ORDER, ORDER)
        assert persisted(data).keys() == initial_cells().keys()
        for name, table, gallery in fixed_cases():
            save(name, table, gallery)
        check_ids(expected["same_day"], [SECOND], [FIRST])
        saved = stored(samples / "same_day")[1]["gallery"]["filters"]
        assert saved[0]["filters"][0]["operator"] == "!="
        check_ids(expected["endpoint"], [SECOND], [FIRST])
        check_ids(expected["range"], [SECOND, FIRST], [SECOND])
        check_ids(expected["empty"], [THIRD, FOURTH], [SECOND, FIRST])

        apply_rules(base, {})
        apply_cells(base, config["edits"])
        check_ids(save("edited"), ORDER, ORDER)
        fixed_rules = config["fixed"]
        result = save("filtered", fixed_rules["table"][0], fixed_rules["gallery"][0])
        check_ids(result, [FIRST, THIRD, FOURTH], [FIRST])

        for unit, name in enumerate(UNITS):
            apply_rules(base, {})
            apply_cells(base, dynamic_cells(today, unit))
            if unit == 0:
                save("dynamic")
            result = save(name + "_past", relative(unit, -1), relative(unit, 0))
            check_ids(result, [FIRST], [SECOND])
            result = save(name + "_future", relative(unit, 1), relative(unit, -1, 1, "end"))
            check_ids(result, [THIRD], [SECOND, FIRST, THIRD])
    return expected


def run_example(inputs, output, config):
    (inputs / "config.json").write_text(json.dumps(config, ensure_ascii=False), encoding="utf-8")
    output.mkdir()
    return json.loads(subprocess.check_output([
        "cargo", "run", "--locked", "--offline", "--no-default-features",
        "--example", "av_date_interop", "--", inputs, output], cwd=ROOT))


def verify_export(folder, args, original, exported, expected):
    # Compare stored dates before opening the Rust output. This catches stale
    # formattedContent even when an original client can regenerate it.
    assert persisted(original) == persisted(exported), (persisted(original), persisted(exported))
    data = folder / "workspace/data"
    shutil.copytree(exported, data)
    with kernel_api(folder, args.app, args.kernel) as base:
        actual = projection(base)
        assert actual == expected, (actual, expected)
        for layout, view in stored(data)[1].items():
            original_view = stored(original)[1][layout]
            assert view["filters"] == original_view["filters"], (
                layout, view["filters"], original_view["filters"])
        return actual


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, help="create a new JSON file with dates, rules and both results")
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    args.app = args.app.resolve()
    args.kernel = args.kernel.resolve()
    today = datetime.now()
    zone = os.environ.get("TZ", time.tzname[0])
    config = {
        "edits": edited_cells(),
        "empty": {"table": [fixed("Is empty")], "gallery": [fixed("Is not empty", endpoint="end")]},
        "fixed": {"table": [fixed("Is between", "2026-11-01", "2026-11-02", "end")],
                  "gallery": [fixed("=", "2026-11-01")]},
        "relative": {"table": [relative(0, 1)], "gallery": [relative(0, -1, 1, "end")]},
    }
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        inputs, output = root / "inputs", root / "rust"
        samples = inputs / "samples"
        expected = native_samples(root / "native", args, samples, today, config)
        result = run_example(inputs, output, config)
        assert expected.keys() == result["samples"].keys()
        comparisons = []
        for name, native in expected.items():
            actual = result["samples"][name]
            assert actual == native, (name, actual, native)
            spec, saved = stored(samples / name)
            for layout, rows in native.items():
                comparisons.append({"sample": name, "spec": spec, "layout": layout,
                                    "filters": saved[layout]["filters"],
                                    "siyuan": rows, "rust": actual[layout]})
        print(f"{zone}: compared {len(comparisons)} date projections", flush=True)
        exports = {}
        for name in ("same_day", "empty", "edited", "filtered", "day_future"):
            assert result[name] == expected[name], (name, result[name], expected[name])
            reread = verify_export(root / name, args, samples / name, output / name, result[name])
            exports[name] = {"stored": persisted(output / name), "rust": result[name],
                             "siyuan_reopened": reread}
            print(f"SiYuan re-opened {name}", flush=True)
        if today.date() != datetime.now().date():
            raise RuntimeError("Local midnight passed during the relative-date checks. Run again.")
        if args.report:
            with args.report.open("x", encoding="utf-8") as out:
                json.dump({"timezone": zone, "today": today.date().isoformat(),
                           "comparisons": comparisons, "exports": exports},
                          out, ensure_ascii=False, indent=2)
                out.write("\n")


if __name__ == "__main__":
    main()
