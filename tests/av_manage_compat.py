"""Compare native view duplication, reordering, rename, removal and every mirror."""
import argparse
from copy import deepcopy
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from av_group_compat import ROOT, AV, AVFILE, TB, BOX, DOC, GB, TABLE, GALLERY, api, render, kernel_api
from av_visual_compat import BOARD, MONTH, initial, settings, cards, dates
from av_option_links import stage, copy_pair, AUTHOR_FILE
from av_option_compat import raw, transaction, compare

NOTE = Path(BOX) / f"{DOC}.sy"
VIEW = "custom-sy-av-view"
VISIBLE = "custom-sy-av-visible-views"


def rust(root, *args):
    return json.loads(subprocess.check_output([
        "cargo", "run", "--offline", "--locked", "--no-default-features", "--example",
        "av_manage_interop", "--", root, *args], cwd=ROOT))


def run_step(base, step):
    action, view = step["action"], step["view"]
    op = dict(avID=AV, blockID=TB, id=view)
    match action["kind"]:
        case "duplicate":
            op.update(action="duplicateAttrViewView", id=step["next"], previousID=view, name=action["name"])
            undo = dict(op, action="removeAttrViewView")
        case "move":
            op.update(action="sortAttrViewView", previousID=action["after"] or "")
            undo = dict(op, previousID=TABLE)
        case "rename":
            op.update(action="setAttrViewViewName", data=action["name"])
            undo = dict(op, data="副本1")
        case "delete":
            op.update(action="removeAttrViewView")
            undo = dict(op, action="duplicateAttrViewView", previousID=MONTH)
    transaction(base, [(op, undo)])


def blocks(data):
    result = {}
    for node in json.loads((data / NOTE).read_bytes())["Children"]:
        if node.get("AttributeViewID") == AV:
            props = node["Properties"]
            result[node["ID"]] = [node["AttributeViewType"], props.get(VIEW), props.get(VISIBLE)]
    return result


def projection(data, copies):
    doc = raw(data)
    result = []
    for view in doc["views"]:
        if view["id"] not in copies:
            continue
        projected = deepcopy(view)
        for kind in ["table", "gallery", "kanban", "calendar", "list"]:
            if projected.get(kind):
                projected[kind].pop("id", None)
        if projected.get("groups"):
            projected.pop("groupCreated", None)
            # Kernel regeneration gives group caches new IDs and timestamps.
            # Compare group contents, folding and order plus rendered membership below.
            projected["groups"] = sorted([
                [g["groupSort"], g["groupFolded"], g["groupVal"], g["groupItemIds"]]
                for g in projected["groups"]
            ], key=lambda g: json.dumps(g[2], sort_keys=True))
        result.append(projected)
    return dict(order=[view["id"] for view in doc["views"]], copies=result, mirrors=blocks(data))


def run(tmp, app, kernel):
    folder = tmp / "native"
    data = folder / "workspace/data"
    stage(data, app)
    with kernel_api(folder, app, kernel) as base:
        initial(base, data)
        settings(base)
        copy_pair(data, tmp / "source", False)
        result = rust(tmp)
        copies = result["copies"]
        for original in [AVFILE, NOTE, AUTHOR_FILE]:
            assert (tmp / "snapshot" / original).read_bytes() == (tmp / "source" / original).read_bytes()
        assert [step["view"] for step in result["steps"][:4]] == [TABLE, GALLERY, BOARD, MONTH]
        for i, step in enumerate(result["steps"], 1):
            run_step(base, step)
            current = tmp / f"step{i}"
            assert raw(current)["keyValues"] == raw(tmp / "source")["keyValues"]
            compare("step"+str(i), projection(data,copies), projection(current,copies))
            if i == 4:
                duplicate_dates = dates(base, copies[3])
                duplicate_cards = cards(base, copies[2])
        final = projection(data, copies)
        version = api(base, "system/getWorkspaceInfo")["siyuanVer"]
    # Load the Rust copies in clean workspaces to avoid reusing the first
    # kernel's view index or cached block attributes.
    for i in [4,8]:
        folder = tmp / f"reopen{i}"
        data = folder / "workspace/data"
        copy_pair(tmp / f"step{i}", data, False)
        with kernel_api(folder, app, kernel) as base:
            for block in (TB,GB):
                current = api(base, "av/renderAttributeView", id=AV, blockID=block,
                              createIfNotExist=False, deferHTTPTemplates=True)
                assert current["view"]["id"] == blocks(data)[block][1]
            assert cards(base, copies[2]) == duplicate_cards
            if i == 4:
                assert dates(base, copies[3]) == duplicate_dates
            else:
                for view in copies[:2]:
                    assert render(base,TB,view)["view"]["id"] == view
                run_step(base, dict(view=copies[0], action=dict(kind="rename", name="内核改名")))
                copy_pair(data, folder / "source", False)
                reread = rust(folder,"read")
                assert reread["order"] == final["order"]
                assert reread["view"] == final["mirrors"][TB][1]
                assert "内核改名" in reread["names"]
    return dict(version=version, steps=result["steps"], order=final["order"], mirrors=final["mirrors"],
                board=duplicate_cards, dates=duplicate_dates, reread=reread)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    os.environ["TZ"] = "America/New_York"
    time.tzset()
    with tempfile.TemporaryDirectory() as tmp:
        report = run(Path(tmp), args.app.resolve(), args.kernel.resolve())
    if args.report:
        with args.report.open("x",encoding="utf-8") as out:
            json.dump(report,out,ensure_ascii=False,indent=2)
            out.write("\n")
    print("SiYuan view settings and mirror defaults verified.")
