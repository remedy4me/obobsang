"""Clipboard interoperability in isolated disposable workspaces."""
from pathlib import Path
import argparse
import json
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from live_compat import BOX, ROOT, kernel_api, post, FILE, ORIGINAL, PATH


def check(doc, native):
    intro, refs, heading, old_refs, old_heading, quote, *tail = doc["Children"]
    assert len(tail) == (3 if native else 0), tail
    keys = [n["ID"] for n in doc["Children"]]
    assert len(set(keys)) == len(keys)
    assert [n["ID"] for n in [intro, old_refs, old_heading, quote]] == [n["ID"] for n in ORIGINAL["Children"]]
    def text(n):
        return "".join(x.get("Data", x.get("TextMarkTextContent", "")) for x in n["Children"])
    assert text(intro) == "首并行首段样式", intro
    assert intro["Children"][-1]["TextMarkType"] == "strong"
    def rich(r, h):
        ref, formula = r["Children"]
        assert ref["TextMarkBlockRefID"] == intro["ID"], r
        assert ref["TextMarkTextContent"] == "链接"
        assert formula["TextMarkInlineMathContent"] == "x^2"
        assert h["HeadingLevel"] == 2 and text(h) == "第三段"
    rich(refs, heading)
    if native:
        assert text(tail[0]) == "首段样式"
        rich(*tail[1:])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    cargo = ["cargo", "run", "--locked", "--offline", "--no-default-features",
             "--example", "live_interop", "--"]
    trace = subprocess.check_output(["node", "tests/clipboard_trace.mjs"], cwd=ROOT)
    with tempfile.TemporaryDirectory(dir=ROOT, prefix=".clip-") as tmp:
        folder = Path(tmp)
        source, data = folder / "source", folder / "workspace/data"
        data.parent.mkdir()
        conf = source / BOX / ".siyuan"
        conf.mkdir(parents=True)
        (conf / "conf.json").write_text(json.dumps({"name": "正文编辑", "closed": False}))
        shutil.copyfile(FILE, source / PATH)
        subprocess.run([*cargo, source, data], cwd=ROOT, check=True, input=json.dumps(json.loads(trace)["batches"]).encode())
        assert (source / PATH).read_bytes() == FILE.read_bytes()
        doc = json.loads((data / PATH).read_bytes())
        check(doc, False)
        with kernel_api(folder, args.app, args.kernel.resolve()) as base:
            def api(endpoint, **body):
                result = post(base, endpoint, body)
                assert result["code"] == 0, (endpoint, result)
                return result["data"]

            for block, term in zip(doc["Children"][:3], ["样式", "链接", "第三段"], strict=True):
                key = block["ID"]
                dom = api("block/getBlockDOM", id=key)["dom"]
                assert term in dom, dom
                api("block/updateBlock", id=key, dataType="dom", data=dom)
                api("sqlite/flushTransaction")
            payload = json.loads(trace)["clipboard"]["text/siyuan"]
            api("block/appendBlock", parentID=ORIGINAL["ID"], dataType="dom", data=payload)
            api("sqlite/flushTransaction")
        check(json.loads((data / PATH).read_bytes()), True)
        shutil.copytree(data / BOX, folder / "saved" / BOX)
        check(json.loads(subprocess.check_output([*cargo, folder / "saved"], cwd=ROOT)), True)
        print("Verified clipboard exchange, Rust history, native BlockDOM writeback and Rust reimport.")


if __name__ == "__main__":
    main()
