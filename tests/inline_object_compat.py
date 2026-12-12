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

FILE = ROOT / "tests/fixtures/objects.sy"
ORIGINAL = json.loads(FILE.read_bytes())
PATH = Path(BOX) / (ORIGINAL["ID"] + ".sy")


def marks(block):
    return [n for n in block["Children"] if n["Type"]=="NodeTextMark"]


def check(doc, native):
    import html
    line, heading, quote=doc["Children"]
    assert [b["ID"] for b in (line, heading, quote)]==[b["ID"] for b in ORIGINAL["Children"]]
    assert line["Properties"]["custom-safe"]=="保留"
    dates=json.loads(html.unescape(line["Properties"]["custom-sy-tag-created"]))
    assert list(dates)==["项目/进度"] and dates["项目/进度"]>0
    dynamic, fixed, tag, link=marks(line)
    assert dynamic["TextMarkBlockRefID"]==fixed["TextMarkBlockRefID"]==heading["ID"]
    assert dynamic["TextMarkBlockRefSubtype"]=="d" and fixed["TextMarkBlockRefSubtype"]=="s"
    assert fixed["TextMarkTextContent"]=="固定 &amp; 引用", fixed
    assert tag["TextMarkType"]=="tag" and tag["TextMarkTextContent"]=="项目/进度"
    assert link["TextMarkAHref"]=="https://example.org/?a=1&amp;b=2", link
    assert link["TextMarkATitle"]=="A &amp; B"
    assert quote["Children"][0]["Type"]=="NodeBlockquoteMarker"
    added=marks(quote["Children"][1])
    assert added[0]["TextMarkTextContent"]=="标签"
    if native:
        assert added[-1]["TextMarkBlockRefID"]==heading["ID"]
        assert added[-1]["TextMarkTextContent"]=="原版补充"
        assert added[-1]["TextMarkBlockRefSubtype"]=="s"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    cargo = ["cargo", "run", "--locked", "--offline", "--no-default-features",
             "--example", "live_interop", "--"]
    trace = subprocess.check_output(["node", "tests/inline_object_trace.mjs"], cwd=ROOT)
    with tempfile.TemporaryDirectory(dir=ROOT, prefix=".objects-") as tmp:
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

            line,heading,quote=doc["Children"]
            key=line["ID"]
            dom=api("block/getBlockDOM",id=key)["dom"]
            for expected in ['data-type="block-ref"','data-subtype="d"','data-subtype="s"','项目/进度','data-title="A &amp; B"']:
                assert expected in dom,dom
            api("block/updateBlock",id=key,dataType="dom",data=dom)
            api("sqlite/flushTransaction")
            nested=quote["Children"][1]["ID"]
            text=f'#标签# (({heading["ID"]} "原版补充"))'
            api("block/updateBlock",id=nested,dataType="markdown",data=text)
            api("sqlite/flushTransaction")
            assert "原版补充" in api("block/getBlockDOM",id=nested)["dom"]
            refs=api("block/getBlockDefIDsByRefText",anchor="原版补充")
            assert any(r["refID"]==heading["ID"] for r in refs["refDefs"]), refs
        check(json.loads((data / PATH).read_bytes()), True)
        shutil.copytree(data / BOX, folder / "saved" / BOX)
        check(json.loads(subprocess.check_output([*cargo, folder / "saved"], cwd=ROOT)), True)
        print("Verified inline references, dates, labels, link escaping, Rust history, native BlockDOM writeback and Rust reimport.")


if __name__ == "__main__":
    main()
