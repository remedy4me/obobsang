"""Native SiYuan formulas and display templates through two isolated real kernel copies."""
import argparse
import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.dont_write_bytecode = True
from av_group_compat import AV, AVFILE, TABLE, GALLERY, TB, GB, FIRST, SECOND, THIRD, ROOT, api, render, kernel_api
from av_option_links import stage, copy_pair
from av_option_compat import compare, transaction, raw
from av_fields_compat import operation, add
from av_visual_compat import DATE, BOARD, MONTH, initial, settings, dates
from av_date_compat import millis

PRICE = "20261213000000-price01"
TOTAL = "20261213000000-total01"
LABEL = "20261213000000-label01"
ACTIONS = {
    "total": '.action{printf "%.2f" (mulf .单价 2)}',
    "label": '.action{.书名} .action{.总计} · .action{join "+" .类型} .action{.类型_str} | .action{addf 0.1 0.2} .action{mulf 0.14 0.2} .action{divf 1 6} .action{round -1.23 1}',
    "price": '¥.action{printf "%.2f" .单价}',
    "date": '.action{if .日期}.action{date "2006-01-02" (dateModify "24h" .日期)}.action{end}',
    "new": '.action{.说明} | .action{(index .id_mod_raw "' + PRICE + '").Number.Content}',
    "changed": '.action{printf "%.2f" (addf (index .id_mod "' + PRICE + '") 3.25)}',
}


def rust(root, edits=False):
    cmd = ["cargo", "run", "--locked", "--offline", "--no-default-features", "--example", "av_formula_interop", "--", root]
    if edits:
        plan = root / "actions.json"
        plan.write_text(json.dumps(ACTIONS, ensure_ascii=False), encoding="utf-8")
        cmd.append(plan)
    return json.loads(subprocess.check_output(cmd, cwd=ROOT))


def formula(field, kind, value, old=""):
    op = operation("updateAttrViewColTemplate", field, type=kind, data=ACTIONS[value])
    return op, dict(op, data=old)


def price(base, row, amount):
    api(base, "av/setAttributeViewBlockAttr", avID=AV, keyID=PRICE, itemID=row,
        value={"type": "number", "number": {"content": amount, "isNotEmpty": True}})


def projection(base, expected):
    def check(view, values):
        rows = {}
        for row in values:
            rendered = {}
            for cell in (row.get("cells") or row.get("values") or []):
                val = cell.get("value") or {}
                if val.get("type") == "template":
                    rendered[val["keyID"]] = val["template"]["content"]
                elif val.get("hasRenderTemplate"):
                    rendered[val["keyID"]] = val.get("renderedContent", "")
            rows[row["id"]] = rendered
        compare(view, rows, expected[view])
    check("table", render(base, TB, TABLE)["view"]["rows"])
    check("gallery", render(base, GB, GALLERY)["view"]["cards"])
    groups = render(base, TB, BOARD)["view"]["groups"]
    check("kanban", [card for group in groups for card in (group["cards"] or [])])
    ids = dates(base, MONTH)
    assert ids == [[], [FIRST], [SECOND]], ids
    compare("events", {FIRST: millis("2026-03-08"), SECOND: millis("2026-03-09")}, expected["events"])


def run(root, app, kernel):
    folder = root / "native"
    data = folder / "workspace/data"
    stage(data, app)
    with kernel_api(folder, app, kernel) as base:
        initial(base, data)
        transaction(base, [add(PRICE, "number", "单价", DATE), add(TOTAL, "template", "总计", PRICE),
                           add(LABEL, "template", "说明", TOTAL)])
        for row, value in [(FIRST, 12.5), (SECOND, 0), (THIRD, 30)]:
            price(base, row, value)
        transaction(base, [formula(TOTAL, "template", "total"), formula(LABEL, "template", "label"),
                           formula(PRICE, "number", "price"), formula(DATE, "date", "date")])
        settings(base)
        copy_pair(data, root / "source", False)
        report = rust(root, True)
        projection(base, report["before"])
        assert (root / "snapshot" / AVFILE).read_bytes() == (root / "source" / AVFILE).read_bytes()
        item = report["new"]
        # addAttrViewCol resolves the block's currently selected layout.
        # settings() left this block on its calendar.
        prior = raw(data)["views"][-1]["calendar"]["columns"][-1]["id"]
        transaction(base, [add(item, "template", "复核", prior), formula(item, "template", "new"),
                           formula(TOTAL, "template", "changed", ACTIONS["total"])])
        actual, expected = raw(root / "edited"), raw(data)
        compare("keys", [k["key"] for k in expected["keyValues"]], [k["key"] for k in actual["keyValues"]])
        for a, b in zip(actual["views"], expected["views"], strict=True):
            compare(a["type"], b[b["type"]], a[a["type"]])
        assert all(not f.get("values") for f in actual["keyValues"] if f["key"]["type"] == "template")
        assert all("renderedContent" not in cell and "hasRenderTemplate" not in cell
                   for field in actual["keyValues"] for cell in field.get("values") or [])
        price(base, FIRST, 19.25)
        projection(base, report["after"])
        version = api(base, "system/getWorkspaceInfo")["siyuanVer"]
    folder = root / "reopen"
    data = folder / "workspace/data"
    copy_pair(root / "added", data, False)
    with kernel_api(folder, app, kernel) as base:
        projection(base, report["after"])
        price(base, FIRST, 20)
        copy_pair(data, folder / "source", False)
        reread = rust(folder)["before"]
        projection(base, reread)
        assert reread["table"][FIRST][TOTAL] == "23.25"
    return dict(version=version, zone=os.environ["TZ"], actions=ACTIONS,
                before=report["before"]["table"], after=report["after"]["table"],
                reread=reread["table"], dates=reread["events"], checked=["table","gallery","kanban","calendar"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    os.environ["TZ"] = "America/New_York"
    time.tzset()
    with tempfile.TemporaryDirectory() as tmp:
        result = run(Path(tmp), args.app.resolve(), args.kernel.resolve())
        if args.report:
            with args.report.open("x", encoding="utf-8") as f:
                json.dump(result, f, ensure_ascii=False, indent=2)
                f.write("\n")
        print("SiYuan formulas, display templates and calendar projections verified.")


if __name__ == "__main__":
    main()
