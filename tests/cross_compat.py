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

FILE = ROOT / "tests/fixtures/nested.sy"
ORIGINAL = json.loads(FILE.read_bytes())
PATH = Path(BOX) / (ORIGINAL["ID"] + ".sy")


def check(doc, changed=False):
    def text(n):
        return "".join(c.get("Data", c.get("TextMarkTextContent", "")) for c in n.get("Children", []))

    tasks, quote, superblock, link = doc["Children"]
    first, second = tasks["Children"]
    marker, start, more, ordered = first["Children"]
    assert first["Properties"]["custom-task"] == "keep"
    assert marker["Type"] == "NodeTaskListItemMarker" and marker["TaskListItemChecked"]
    assert text(start) == "甲春🌱" and text(more) == "承接"
    assert more["Children"][-1]["TextMarkType"] == "strong"
    nested = ordered["Children"][0]["Children"][0]
    assert text(nested) == "层级", nested
    assert any(c.get("TextMarkType") == "u" for c in nested["Children"])
    marker, title = second["Children"]
    assert marker["Type"] == "NodeTaskListItemMarker" and not marker.get("TaskListItemChecked")
    assert text(title) == "第一条" and title["HeadingLevel"] == 3, title
    assert quote["Children"][0]["Type"] == "NodeBlockquoteMarker"
    heading, para = quote["Children"][1:]
    assert heading["HeadingLevel"] == 3 and text(heading) == ("原版" if changed else "引述")
    assert text(para) == "中段" and link["Children"][0]["TextMarkBlockRefID"] == para["ID"]
    assert superblock["Children"][1]["Data"] == "col"
    h = superblock["Children"][2]
    assert h["Properties"]["bookmark"] == "保留标题"
    assert text(h) == "甲&amp;乙" and set(h["Children"][0]["TextMarkType"].split()) == {"em","strong"}, h


def ids(doc):
    if doc.get("ID"):
        yield doc["ID"]
    for child in doc.get("Children", []):
        yield from ids(child)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    cargo = ["cargo", "run", "--locked", "--offline", "--no-default-features",
             "--example", "live_interop", "--"]
    trace = subprocess.check_output(["node", "tests/cross_trace.mjs"], cwd=ROOT)
    with tempfile.TemporaryDirectory(dir=ROOT, prefix=".cross-range-") as tmp:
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

            blocks = doc["Children"]
            for block in blocks:
                key = block["ID"]
                dom = api("block/getBlockDOM", id=key)["dom"]
                assert key in dom and block["Type"] in dom, dom
                if block == blocks[1]:
                    assert "引述" in dom
                    dom = dom.replace("引述", "原版")
                api("block/updateBlock", id=key, dataType="dom", data=dom)
                api("sqlite/flushTransaction")
        saved = json.loads((data / PATH).read_bytes())
        check(saved, True)
        assert list(ids(doc)) == list(ids(saved))
        shutil.copytree(data / BOX, folder / "saved" / BOX)
        again = json.loads(subprocess.check_output([*cargo, folder / "saved"], cwd=ROOT))
        check(again, True)
        assert list(ids(saved)) == list(ids(again))
        print("Verified cross-container range edits, native BlockDOM saves and Rust reimport.")


if __name__ == "__main__":
    main()
