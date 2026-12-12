"""Node WebView model -> Rust -> native BlockDOM -> Rust, in disposable copies."""
from pathlib import Path
import argparse
import json
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from api_native import BOX, ROOT, kernel_api, post

FILE = ROOT / "tests/fixtures/outline.sy"
ORIGINAL = json.loads(FILE.read_bytes())
PATH = Path(BOX) / (ORIGINAL["ID"] + ".sy")


def check(doc):
    def text(n):
        return "".join(x.get("Data", x.get("TextMarkTextContent", "")) for x in n.get("Children", []))
    def line(item):
        return next(c for c in item["Children"] if c["Type"] == "NodeParagraph")
    def ids(block):
        if block.get("ID"):
            yield block["ID"]
        for n in block.get("Children", []):
            yield from ids(n)
    before = set(ids(ORIGINAL))
    after = list(ids(doc))
    assert set(after) >= before and len(after) == len(set(after)), (before-set(after), after)
    ordered, tasks, outside, quote, after_quote, shortcut, ref = doc["Children"]
    one, two, split = ordered["Children"]
    assert [n["ListData"]["Num"] for n in [one, two, split]] == [3, 4, 5]
    assert two["Properties"]["custom-safe"] == "保留"
    assert text(line(two)) == "中文🌱" and text(line(split)) == "继续段"
    assert line(split)["Children"][0]["TextMarkType"] == "strong"
    nested = split["Children"][1]["Children"][0]
    assert nested["ListData"]["Num"] == 1 and text(line(nested)) == "第三"
    assert ref["Children"][0]["TextMarkBlockRefID"] == two["ID"]
    first, todo = tasks["Children"]
    child = first["Children"][-1]["Children"][0]
    quick = shortcut["Children"][0]
    for item, checked, value in [(first, True, "完成"), (child, False, "新任务"),
                                 (todo, False, "待办"), (quick, False, "快捷任务")]:
        # Current Lute writes task state to the marker. Older trees also
        # have ListData.Checked, which must agree when present.
        assert item["ListData"]["Typ"] == 3
        if "Checked" in item["ListData"]:
            assert item["ListData"]["Checked"] == checked
        marker = item["Children"][0]
        assert marker["Type"] == "NodeTaskListItemMarker"
        assert marker.get("TaskListItemChecked",False) == checked
        assert marker.get("TaskListItemMarker", 32) == (88 if checked else 32)
        assert text(line(item)) == value
    assert text(outside) == "已退出"
    assert quote["Children"][0]["Type"] == "NodeBlockquoteMarker"
    assert text(quote["Children"][1]) == "引述" and text(after_quote) == "引述外"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    cargo = ["cargo", "run", "--locked", "--offline", "--no-default-features",
             "--example", "live_interop", "--"]
    trace = subprocess.check_output(["node", "tests/outline_trace.mjs"], cwd=ROOT)
    with tempfile.TemporaryDirectory(dir=ROOT, prefix=".outline-") as tmp:
        folder = Path(tmp)
        source, data = folder / "source", folder / "workspace/data"
        data.parent.mkdir()
        conf = source / BOX / ".siyuan"
        conf.mkdir(parents=True)
        (conf / "conf.json").write_text(json.dumps({"name": "正文编辑", "closed": False}))
        shutil.copyfile(FILE, source / PATH)
        subprocess.run([*cargo, source, data], cwd=ROOT, check=True, input=trace)
        assert (source / PATH).read_bytes() == FILE.read_bytes()
        doc = json.loads((data / PATH).read_bytes())
        check(doc)
        with kernel_api(folder, args.app, args.kernel.resolve()) as base:
            def api(endpoint, **body):
                result = post(base, endpoint, body)
                assert result["code"] == 0, (endpoint, result)
                return result["data"]

            for block, term in zip(doc["Children"], ["继续段", "新任务", "已退出", "引述", "引述外", "快捷任务", "第二"], strict=True):
                key = block["ID"]
                dom = api("block/getBlockDOM", id=key)["dom"]
                assert term in dom, dom
                if term == "新任务":
                    assert dom.count('data-task="X"') == 1 and dom.count('data-task=" "') == 2, dom
                api("block/updateBlock", id=key, dataType="dom", data=dom)
                api("sqlite/flushTransaction")
        check(json.loads((data / PATH).read_bytes()))
        shutil.copytree(data / BOX, folder / "saved" / BOX)
        check(json.loads(subprocess.check_output([*cargo, folder / "saved"], cwd=ROOT)))
        print("Verified nested lists, task markers, quote exit, history and SiYuan BlockDOM round trips.")


if __name__ == "__main__":
    main()
