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

FILE = ROOT / "tests/fixtures/live.sy"
ORIGINAL = json.loads(FILE.read_bytes())
PATH = Path(BOX) / (ORIGINAL["ID"] + ".sy")


def check(doc, native):
    before = ORIGINAL["Children"]
    intro, new, refs, title, quote = doc["Children"]
    assert [n["ID"] for n in [intro, refs, title, quote]] == [n["ID"] for n in before]
    assert len(new["ID"]) == 22 and new["ID"] not in [n["ID"] for n in before]
    assert intro["Children"][0]["Data"] == "首"
    assert intro["Children"][1]["TextMarkType"] == "em"
    assert intro["Children"][1]["TextMarkTextContent"] == "中文🌱"
    assert new["Children"][0]["TextMarkTextContent"] == "新增"
    assert new["Children"][0]["TextMarkType"] == "strong"
    assert new["Children"][-1]["TextMarkTextContent"] == "样式"
    parts = refs["Children"]
    assert [parts[i]["Data"] for i in [0, 2, 4]] == ["前面", "中间", "后面"], parts
    assert parts[1]["TextMarkBlockRefID"] == intro["ID"]
    assert parts[3]["TextMarkInlineMathContent"] == "x^2"
    assert title["HeadingLevel"] == 2 and title["Children"][0]["Data"] == "新三段"
    nested = next(n for n in quote["Children"] if n["Type"] == "NodeParagraph")
    assert nested["ID"] == before[-1]["Children"][-1]["ID"]
    assert "".join(n["Data"] for n in nested["Children"]) == "引文续写述", nested
    if native:
        assert refs["Properties"]["custom-live"] == "verified"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    cargo = ["cargo", "run", "--locked", "--offline", "--no-default-features",
             "--example", "live_interop", "--"]
    trace = subprocess.check_output(["node", "tests/live_trace.mjs"], cwd=ROOT)
    with tempfile.TemporaryDirectory(dir=ROOT, prefix=".live-") as tmp:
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
        check(doc, False)
        with kernel_api(folder, args.app, args.kernel.resolve()) as base:
            def api(endpoint, **body):
                result = post(base, endpoint, body)
                assert result["code"] == 0, (endpoint, result)
                return result["data"]

            for block, term in zip(doc["Children"], ["中文🌱", "新增", "中间", "新三段", "续写"], strict=True):
                key = block["ID"]
                dom = api("block/getBlockDOM", id=key)["dom"]
                assert term in dom, dom
                api("block/updateBlock", id=key, dataType="dom", data=dom)
                api("sqlite/flushTransaction")
            refs = doc["Children"][2]["ID"]
            api("attr/setBlockAttrs", id=refs, attrs={"custom-live": "verified"})
            api("sqlite/flushTransaction")
            assert api("attr/getBlockAttrs", id=refs)["custom-live"] == "verified"
        check(json.loads((data / PATH).read_bytes()), True)
        shutil.copytree(data / BOX, folder / "saved" / BOX)
        check(json.loads(subprocess.check_output([*cargo, folder / "saved"], cwd=ROOT)), True)
        print("Verified inline JS commands, Rust history, native BlockDOM writeback and Rust reimport.")


if __name__ == "__main__":
    main()
