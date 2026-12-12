"""Check creation, native movement, date ranges and writes in isolated kernel copies."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from av_group_compat import AV, AVFILE, TABLE, TB, GENRE, STATUS, FIRST, SECOND, THIRD, ROOT, api, render, kernel_api, group
from av_option_links import stage, copy_pair
from av_option_compat import compare, transaction, raw, field_data
from av_date_compat import DATE, apply_cells, cell, millis

BOARD = "20261205000000-board01"
MONTH = "20261205000000-dates01"


def initial(base, data):
    render(base, TB, TABLE)
    op = dict(action="addAttrViewCol", avID=AV, viewID=TABLE, blockID=TB,
              id=DATE, name="日期", type="date", previousID=STATUS)
    transaction(base, [(op, dict(op, action="removeAttrViewCol"))])
    apply_cells(base, {
        FIRST: cell("2026-03-07", "2026-03-08"),
        SECOND: cell("2026-03-07T23:30", "2026-03-08T00:00", False),
    })
    assert len(field_data(raw(data), DATE)["values"]) == 2


def settings(base):
    def add(view, layout, name):
        op = dict(action="addAttrViewView", avID=AV, blockID=TB, id=view, layout=layout, name=name)
        transaction(base, [(op, dict(op, action="removeAttrViewView"))])
    add(BOARD, "kanban", "进度")
    group(base, TB, GENRE, False)
    edits = []
    for action, value, previous in [("CardWidth", 304, 260), ("FillColBackgroundColor", True, False),
                                    ("DisplayFieldName", True, False)]:
        op = dict(action="setAttrView" + action, avID=AV, blockID=TB, id=BOARD, viewID=BOARD, data=value)
        edits.append((op, dict(op, data=previous)))
    transaction(base, edits)
    add(MONTH, "calendar", "计划")
    config = dict(dateKeyID=DATE, colorKeyID=STATUS, weekStart=0, rowLimit=5, displayFieldName=True)
    op = dict(action="setAttrViewCalendar", avID=AV, viewID=MONTH, id=MONTH, blockID=TB, data=config)
    transaction(base, [(op, dict(op, data=dict(config, weekStart=1)))])


def cards(base, view):
    groups = render(base, TB, view)["view"]["groups"]
    return [[g["groupValue"].get("mSelect", [{"content": ""}])[0]["content"],
             [row["id"] for row in g["cards"] or []]] for g in groups]


def dates(base, view):
    def day(start, end):
        when = dict(start=millis(start), end=millis(end), timeZone=os.environ["TZ"])
        result = api(base, "av/renderAttributeView", id=AV, blockID=TB, viewID=view,
                     calendarRange=when, createIfNotExist=False, deferHTTPTemplates=True)
        return sorted(r["id"] for r in result["view"]["rows"] or [])
    return [day("2026-03-07", "2026-03-08"), day("2026-03-08", "2026-03-09"), day("2026-03-09", "2026-03-10")]


def move(base, data, src, dest, view=BOARD, row=FIRST):
    board = next(v for v in raw(data)["views"] if v["id"] == view)
    groups = {g["groupVal"].get("mSelect", [{"content": ""}])[0]["content"]: g["id"]
              for g in board["groups"]}
    op = dict(action="sortAttrViewRow", avID=AV, id=row, blockID=TB, viewID=view, groupID=groups[src],
              targetGroupID=groups[dest], previousID="")
    transaction(base, [(op, dict(op, groupID=groups[dest], targetGroupID=groups[src]))])


def normalized(doc):
    # Only independently generated view, layout and group identities may differ.
    board, month = doc["views"][-2:]
    for view in [board, month] + board["groups"]:
        assert view.pop("id") and view[view["type"]].pop("id")
    assert board.pop("groupCreated") > 0
    return doc


def modified(doc):
    # Retain all existing IDs including the cell IDs. Independent clocks differ.
    board = next(v for v in doc["views"] if v["id"] == BOARD)
    assert board.pop("groupCreated") > 0
    for field in doc["keyValues"]:
        # Rendering in the native kernel populates relation.contents (display
        # cache). The authoritative IDs and Rust's unchanged caches are checked.
        if field["key"]["type"] == "relation":
            for item in field["values"]:
                item["relation"].pop("contents", None)
        if field["key"]["type"] == "block" or field["key"]["id"] == GENRE:
            item = next(v for v in field["values"] if v["blockID"] == FIRST)
            assert item.pop("updatedAt") > 0
            if "block" in item:
                assert item["block"].pop("updated") > 0
    return doc


def run(root, app, kernel):
    folder = root / "go"
    data = folder / "workspace/data"
    stage(data, app)
    date = cell("2026-03-08T03:30", "2026-03-09T00:00", False)
    (root / "date.json").write_text(json.dumps(date))
    (root / "day").write_text(str(millis("2026-03-08")))
    with kernel_api(folder, app, kernel) as base:
        initial(base, data)
        copy_pair(data, root / "plain", False)
        settings(base)
        copy_pair(data, root / "native", False)
        result = json.loads(subprocess.check_output(["cargo", "run", "--offline", "--locked", "--no-default-features",
                            "--example", "av_visual_interop", "--", root], cwd=ROOT))
        assert (root / "native" / AVFILE).read_bytes() == (root / "snapshot" / AVFILE).read_bytes()
        compare("creation", normalized(raw(root / "native")), normalized(raw(root / "created")))
        compare("original board", cards(base, BOARD), result["initial"])
        compare("board creation", result["initial"], result["created"])
        compare("calendar creation", result["native_calendar"], result["calendar"])
        before = dates(base, MONTH)
        assert before == [sorted([FIRST, SECOND]), [FIRST], []], before
        for key, a, b in [("rank", "科幻", "科幻"), ("cross", "获奖", "改编"),
                          ("clear", "改编", ""), ("restore", "", "改编")]:
            move(base, data, a, b)
            compare(key, cards(base, BOARD), result[key])
            relations = lambda doc: [f for f in doc["keyValues"] if f["key"]["type"] == "relation"]
            compare("unrelated links", relations(raw(root / "native")), relations(raw(root / key)))
            compare(key + " file", modified(raw(data)), modified(raw(root / key)))
        apply_cells(base, {SECOND: date})
        after = dates(base, MONTH)
        assert after == [[FIRST], sorted([FIRST, SECOND]), []], after
        compare("date", field_data(raw(data), DATE)["values"][1]["date"],
                field_data(raw(root / "changed"), DATE)["values"][1]["date"])
        version = api(base, "system/getWorkspaceInfo")["siyuanVer"]
    for state in ["created", "added"]:
        reopen = root / ("reopen-" + state)
        export = reopen / "workspace/data"
        copy_pair(root / state, export, False)
        board, month = raw(export)["views"][-2:]
        with kernel_api(reopen, app, kernel) as base:
            compare("calendar", before if state == "created" else after, dates(base, month["id"]))
            groups = cards(base, board["id"])
            if state == "created":
                compare("reopen", result["created"], groups)
            else:
                assert result["added"] in dict(groups)["改编"]
                move(base, export, "改编", "获奖")
                assert FIRST in dict(cards(base, BOARD))["获奖"]
    auto = result["automatic"]
    folder = root / "reopen-automatic"
    data = folder / "workspace/data"
    copy_pair(root / "automatic", data, False)
    with kernel_api(folder, app, kernel) as base:
        assert dates(base, auto["calendar"]) == [[], [auto["event"]], []]
        assert dict(cards(base, auto["board"]))["进行中"] == [auto["task"]]
        move(base, data, "进行中", "已完成", auto["board"], auto["task"])
        assert dict(cards(base, auto["board"]))["已完成"] == [auto["task"]]
        assert dates(base, auto["calendar"]) == [[], [auto["event"]], []]
        # Native item rules take priority over the old calendar palette.
        rules = [
            dict(id="20261030000000-color01", target="item", matchOption=True,
                 filter=dict(column=GENRE, operator="Is not empty", value=dict(type="mSelect"))),
            dict(id="20261030000000-color02", target="item", matchOption=False,
                 filter=dict(column=GENRE, operator="Is empty", value=dict(type="mSelect")),
                 color=dict(content="", color="7"))
        ]
        op = dict(action="setAttrViewConditionalColors", avID=AV, blockID=TB, viewID=auto["board"],
                  id=GENRE, data=rules)
        transaction(base, [(op, dict(op, data=[]))])
        groups = render(base, TB, auto["board"])["view"]["groups"]
        native = {card["id"]: card["conditionalColors"]["background"]["color"]
                  for group in groups for card in group["cards"] or []}
        copy_pair(data, root / "colored", False)
        rust = json.loads(subprocess.check_output(["cargo", "run", "--offline", "--locked", "--no-default-features",
                          "--example", "av_visual_interop", "--", root / "colored", auto["board"]], cwd=ROOT))
        compare("conditional colors", native, rust)
    return dict(automatic=auto, colors=native, version=version, zone=os.environ["TZ"], before=before, after=after,
                groups={k:result[k] for k in ["created","rank","cross","clear","restore"]}, added=result["added"])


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
            with args.report.open("x", encoding="utf-8") as out:
                json.dump(result, out, ensure_ascii=False, indent=2)
                out.write("\n")
        print("Kanban and Calendar layouts, moves and DST dates round-tripped.")


if __name__ == "__main__":
    main()
