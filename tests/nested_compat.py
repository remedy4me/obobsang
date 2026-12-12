"""Verify nested editing against the real local SiYuan kernel, using disposable workspaces."""

import argparse
from html import unescape
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from api_native import BOX, CHILD, CHILD_PATH, P1, P3, ROOT, kernel_api, post
from paragraph_compat import EditorText, runs, seed

STAGES = ("split", "joined", "restored")
SOURCE = ROOT / "tests/fixtures/nested.sy"
MARKER = "custom-nested-stage"


def projection(node):
    """Compare semantic children. Lute can coalesce equal adjacent inline marks."""
    if node["Type"] in {"NodeParagraph", "NodeHeading"}:
        text = []
        for part in node["Children"]:
            if part["Type"] == "NodeText":
                text.append((part["Data"], "", ""))
            else:
                assert part["Type"] == "NodeTextMark"
                text.append((unescape(part["TextMarkTextContent"]), part["TextMarkType"],
                             part.get("TextMarkBlockRefID", "")))
        return node["ID"], node["Type"], node.get("HeadingLevel"), runs(text)
    return (node.get("ID"), node["Type"], node.get("Data"),
            [projection(child) for child in node.get("Children", [])])


def check(doc, stage, right, saved=False):
    tasks, quote, layout, ref = doc["Children"]
    item, second = tasks["Children"]
    marker, *lines, sublist = item["Children"]
    assert marker["Type"] == "NodeTaskListItemMarker" and marker["TaskListItemChecked"]
    assert item["ListData"]["Typ"] == 3 and item["Properties"]["custom-task"] == "keep"
    assert second["Children"][0]["Type"] == "NodeTaskListItemMarker"
    assert sublist["ListData"]["Typ"] == 1
    qmark, *quoted = quote["Children"]
    assert qmark["Type"] == "NodeBlockquoteMarker" and qmark["Data"] == ">"
    opening, direction, *columns, closing = layout["Children"]
    assert opening["Type"] == "NodeSuperBlockOpenMarker" and closing["Type"] == "NodeSuperBlockCloseMarker"
    assert direction["Type"] == "NodeSuperBlockLayoutMarker" and direction["Data"] == "col"
    assert columns[0]["HeadingLevel"] == 2 and columns[0]["Properties"]["bookmark"] == "保留标题"
    assert ref["Children"][0]["TextMarkBlockRefID"] == quoted[-1]["ID"] == P3
    if saved:
        assert quoted[-1]["Properties"][MARKER] == stage
    assert [len(group) for group in (lines, quoted, columns)] == [3 if stage == "split" else 2] * 3
    if stage == "split":
        assert [group[1]["ID"] for group in (lines, quoted, columns)] == right
    strong = "" if stage == "restored" else "strong"
    expected = [
        [("甲", "", ""), ("🌱乙", strong, ""), ("接", strong, ""), ("续", "", "")],
        [("前段", "", ""), ("中段", "", "")],
        [("甲&乙", "em", ""), ("结尾", "", "")],
    ]
    blocks = {}
    for group, parts in zip((lines, quoted, columns), expected, strict=True):
        actual = []
        for block in group:
            blocks[block["ID"]] = projection(block)[-1]
            actual.extend(blocks[block["ID"]])
        assert runs(actual) == runs(parts), (stage, actual, parts)
    return blocks


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    cargo = ["cargo", "run", "--locked", "--offline", "--no-default-features", "--example", "nested_interop", "--"]
    with tempfile.TemporaryDirectory(dir=ROOT, prefix=".nested-") as tmp:
        tmp = Path(tmp)
        data, exports = tmp / "data", tmp / "exports"
        seed(data)
        relative = Path(BOX) / CHILD_PATH[1:]
        shutil.copyfile(SOURCE, data / relative)
        subprocess.run([*cargo, data, exports], cwd=ROOT, check=True)
        assert (data / relative).read_bytes() == SOURCE.read_bytes()
        task, quote, layout, _ = json.loads((exports / "split" / relative).read_bytes())["Children"]
        right = [task["Children"][0]["Children"][2]["ID"], quote["Children"][2]["ID"], layout["Children"][3]["ID"]]
        assert len(set(right)) == 3 and all(re.fullmatch(r"\d{14}-[a-z0-9]{7}", key) for key in right)
        folders, expected = [], []
        for stage in STAGES:
            folder = tmp / stage
            workspace = folder / "workspace/data"
            shutil.copytree(exports / stage, workspace)
            path = workspace / relative
            original = json.loads(path.read_bytes())
            blocks = check(original, stage, right)
            expected.append(projection(original))
            with kernel_api(folder, args.app, args.kernel.resolve()) as base:
                def api(endpoint, **body):
                    result = post(base, endpoint, body)
                    assert result["code"] == 0, result
                    return result["data"]

                for key, want in blocks.items():
                    dom = api("block/getBlockDOM", id=key)
                    assert dom["id"] == key and runs(EditorText(dom["dom"]).parts) == want, (stage, key, dom)
                    assert api("block/getBlockInfo", id=key)["rootID"] == CHILD
                for key in right:
                    assert api("block/checkBlockExist", id=key) is (stage == "split")
                refs = api("block/getRefIDs", id=P3)["refDefs"]
                assert any(r["refID"] == P1 and P3 in r["defIDs"] for r in refs)
                api("attr/setBlockAttrs", id=P3, attrs={MARKER: stage})
                api("sqlite/flushTransaction")
                assert api("attr/getBlockAttrs", id=P3)[MARKER] == stage
            written = json.loads(path.read_bytes())
            check(written, stage, right, True)
            assert projection(written) == expected[-1]
            saved = tmp / "native" / stage
            shutil.copytree(workspace / BOX, saved / BOX)
            folders.append(saved)
        results = json.loads(subprocess.check_output([*cargo, "--readback", *folders], cwd=ROOT))
        for stage, doc, want in zip(STAGES, results, expected, strict=True):
            check(doc, stage, right, True)
            assert projection(doc) == want
            print(stage, "verified native nested block IDs, text, styles, references and marker order")


if __name__ == "__main__":
    main()
