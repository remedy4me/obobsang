"""Disposable Rust -> SiYuan rename -> Rust reuse -> SiYuan readback."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from urllib.parse import quote

sys.dont_write_bytecode = True
from api_native import BOX, ROOT, kernel_api
from notebook_compat import api, files, ready

DOC = "20261027110000-doc0001"
FIRST = "20261027110000-par0001"
OLD = "assets/附件-20261027110000-txt0001.txt"
KEEP = "assets/keep-20261027110000-txt0002.txt"
SAMPLE = Path(BOX) / (DOC + ".sy")
DATA = b"Fixture content"
SUFFIX = "?page=2#position"


def seed(workspace):
    data = workspace / "data"
    (data / BOX / ".siyuan").mkdir(parents=True)
    (data / BOX / ".siyuan/conf.json").write_text(json.dumps({"name": "Assets", "closed": False, "encrypted": False}))
    (data / "assets").mkdir()
    for path in (OLD, KEEP):
        (data / path).write_bytes(DATA)
    marks = [{"Type": "NodeTextMark", "TextMarkType": "a", "TextMarkAHref": href,
              "TextMarkTextContent": href} for href in (OLD + SUFFIX, quote(OLD))]
    row = {"ID": FIRST, "Type": "NodeParagraph", "Properties": {"id": FIRST},
           "Children": [marks[0], {"Type": "NodeText", "Data": " and "}, marks[1]]}
    doc = {"ID": DOC, "Spec": "2", "Type": "NodeDocument",
           "Properties": {"id": DOC, "title": "Resources", "type": "doc"}, "Children": [row]}
    (data / SAMPLE).write_text(json.dumps(doc, ensure_ascii=False))


def check(data, expected):
    row = json.loads((data / SAMPLE).read_text())["Children"][0]
    links = [n for n in row["Children"] if "TextMarkAHref" in n]
    for key in ("TextMarkAHref", "TextMarkTextContent"):
        assert [n[key] for n in links] == [expected + SUFFIX, quote(expected)], links
    assert (data / expected).read_bytes() == DATA


def run(root, app, kernel):
    source = root / "source"
    seed(source)
    before = files(source)
    cargo = ["cargo", "run", "--offline", "--locked", "--no-default-features", "--example", "resource_ops", "--"]
    def rust(*args):
        return subprocess.check_output([*cargo, *args], cwd=ROOT, text=True).strip()
    first = root / "first"
    first_data = first / "workspace/data"
    first_data.parent.mkdir(parents=True)
    new = rust(source, first_data)
    assert new.startswith("assets/归档-") and not (first_data / OLD).exists()
    check(first_data, new)
    with kernel_api(first, app, kernel) as base:
        ready(base, BOX)
        assert api(base, "block/getBlockDOM", id=FIRST)["dom"]
        answer = api(base, "asset/renameAsset", oldPath=new + SUFFIX, newName="再改")
        native = answer["newPath"]
        assert native.startswith("assets/再改-") and native.endswith(SUFFIX), answer
        native = native.removesuffix(SUFFIX)
    check(first_data, native)
    assert not (first_data / new).exists()
    clean = root / "clean"
    for folder in [BOX, "assets"]:
        shutil.copytree(first_data / folder, clean / folder)
    final = root / "final"
    out = final / "workspace/data"
    out.parent.mkdir(parents=True)
    assert rust(clean, out, "reuse") == KEEP
    check(out, KEEP)
    assert not (out / native).exists()
    with kernel_api(final, app, kernel) as base:
        ready(base, BOX)
        assert KEEP in api(base, "block/getBlockDOM", id=FIRST)["dom"]
        assert not api(base, "asset/getMissingAssets")
    assert files(source) == before
    print("Rust rename, SiYuan rename, Rust reuse and native readback passed.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="resource-ops-") as directory:
        run(Path(directory), args.app, args.kernel.resolve())
