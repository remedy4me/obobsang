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

FILE = ROOT / "tests/fixtures/slash.sy"
ORIGINAL = json.loads(FILE.read_bytes())
PATH = Path(BOX) / (ORIGINAL["ID"] + ".sy")


def check(doc):
    import base64
    first, code, math, rule, anchor, quote, number, task, heading, nested = doc["Children"]
    assert first["Type"] == "NodeHeading" and first["HeadingLevel"] == 2
    assert first["Properties"]["custom-safe"] == "保留"
    strong, ref = [n for n in first["Children"] if n["Type"] == "NodeTextMark"]
    assert strong["TextMarkType"] == "strong" and strong["TextMarkTextContent"] == "格式"
    assert ref["TextMarkBlockRefID"] == anchor["ID"]
    assert code["Type"] == "NodeCodeBlock"
    assert base64.b64decode(code["Children"][1]["CodeBlockInfo"]) == b"rust"
    assert code["Children"][2]["Data"] == 'let x = "<&>";\nprintln!("{x}");', code
    assert math["Type"] == "NodeMathBlock"
    assert math["Children"][1]["Data"] == r"x < y \le 2", math
    assert anchor["Children"][0]["Data"] == "继续正文"
    assert heading["Type"] == "NodeParagraph" and not heading.get("HeadingLevel")
    assert quote["Children"][0]["Type"] == nested["Children"][0]["Type"] == "NodeBlockquoteMarker"
    assert rule["Type"] == nested["Children"][1]["Type"] == "NodeThematicBreak"
    assert number["ListData"]["Typ"] == 1 and task["ListData"]["Typ"] == 3
    assert task["Children"][0]["Children"][0]["Type"] == "NodeTaskListItemMarker"
    assert task["Children"][0]["Children"][1]["Children"][2]["Data"] == "plain text", task
    rows = [first, anchor, quote["Children"][1], number["Children"][0]["Children"][0],
            task["Children"][0]["Children"][2], heading, nested]
    assert [n["ID"] for n in rows] == [n["ID"] for n in ORIGINAL["Children"]]
    assert nested["Children"][2]["ID"] == ORIGINAL["Children"][6]["Children"][1]["ID"]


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
    trace = subprocess.check_output(["node", "tests/slash_trace.mjs"], cwd=ROOT)
    with tempfile.TemporaryDirectory(dir=ROOT, prefix=".slash-") as tmp:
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
                api("block/updateBlock", id=key, dataType="dom", data=dom)
                api("sqlite/flushTransaction")
        saved = json.loads((data / PATH).read_bytes())
        check(saved)
        assert list(ids(doc)) == list(ids(saved))
        shutil.copytree(data / BOX, folder / "saved" / BOX)
        again = json.loads(subprocess.check_output([*cargo, folder / "saved"], cwd=ROOT))
        check(again)
        assert list(ids(saved)) == list(ids(again))
        print("Verified slash commands, native IDs, attributes, code, math, dividers, lists and quotes.")


if __name__ == "__main__":
    main()
