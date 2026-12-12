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

FILE = ROOT / "tests/fixtures/source.sy"
ORIGINAL = json.loads(FILE.read_bytes())
PATH = Path(BOX) / (ORIGINAL["ID"] + ".sy")


def check(doc, changed=False):
    import base64
    code, quote, second, equation, anchor = doc["Children"]
    assert code["Properties"]["custom-keep"] == "保留"
    old = ORIGINAL["Children"]
    assert [code["ID"], quote["ID"], anchor["ID"]] == [b["ID"] for b in old]
    assert code["Children"][2]["Data"] == 'println!("<&>");\n// 中文 & emoji 🌱', code
    assert base64.b64decode(code["Children"][1]["CodeBlockInfo"]) == b"rust"
    assert quote["Children"][0]["Type"] == "NodeBlockquoteMarker"
    math = quote["Children"][1]
    assert math["ID"] == old[1]["Children"][1]["ID"]
    assert math["Children"][1]["Data"] == r"\sqrt{x} < y \le 5"
    assert base64.b64decode(second["Children"][1]["CodeBlockInfo"]) == b"python"
    assert second["Children"][2]["Data"] == ("print('原版')" if changed else "print('保留')")
    assert equation["Children"][1]["Data"] == ("y^3" if changed else "y^2")
    assert anchor["Children"][0]["Data"] == "补充正文"
    assert next(n for n in anchor["Children"] if n.get("TextMarkType") == "block-ref")["TextMarkBlockRefID"] == code["ID"]
    inline = next(n for n in anchor["Children"] if n.get("TextMarkType") == "inline-math")
    assert inline["TextMarkInlineMathContent"] == ("a < b" if changed else "a &lt; b"), inline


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
    trace = subprocess.check_output(["node", "tests/source_trace.mjs"], cwd=ROOT)
    with tempfile.TemporaryDirectory(dir=ROOT, prefix=".source-") as tmp:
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
                if block == blocks[2]:
                    dom = dom.replace("保留", "原版")
                if block == blocks[3]:
                    dom = dom.replace("y^2", "y^3")
                api("block/updateBlock", id=key, dataType="dom", data=dom)
                api("sqlite/flushTransaction")
        saved = json.loads((data / PATH).read_bytes())
        check(saved, True)
        assert list(ids(doc)) == list(ids(saved))
        shutil.copytree(data / BOX, folder / "saved" / BOX)
        again = json.loads(subprocess.check_output([*cargo, folder / "saved"], cwd=ROOT))
        check(again, True)
        assert list(ids(saved)) == list(ids(again))
        print("Verified source editing, syntax metadata, nested math, native BlockDOM updates and Rust reimport.")


if __name__ == "__main__":
    main()
