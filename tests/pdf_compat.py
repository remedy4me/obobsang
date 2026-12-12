"""Native .sya and backlink round trip. Run python3 -B tests/pdf_compat.py."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

from notebook_compat import api, ready, files
from api_native import BOX, ROOT, kernel_api

DOC = "20261027110000-docp001"
PDF = "assets/paper-20261027110000-pdfx001.pdf"
OLD = "20261027110000-ann0001"
ENTRY = {"pages": [{"index": 0, "positions": [[60, 324, 97, 308]]}],
         "content": "A &lt; B", "color": "var(--b3-pdf-background1)",
         "mode": "text", "type": "text", "ids": []}


def rust(action, target):
    return subprocess.check_output(
        ["cargo", "run", "--offline", "--locked", "--no-default-features",
         "--example", "pdf_interop", "--", action, target], cwd=ROOT, text=True)


def seed(data, fixture=None):
    (data / BOX / ".siyuan").mkdir(parents=True)
    (data / BOX / ".siyuan/conf.json").write_text(json.dumps({"name": "PDF", "closed": False, "encrypted": False}))
    (data / BOX / f"{DOC}.sy").write_text(json.dumps({
        "ID": DOC, "Type": "NodeDocument", "Spec": "2", "Properties": {"title": "PDF book"},
        "Children": [{"ID": "20261027110000-pgh0001", "Type": "NodeParagraph", "Children": [
            {"Type": "NodeTextMark", "TextMarkType": "a",
             "TextMarkAHref": PDF, "TextMarkTextContent": "Open PDF"}]}]}))
    (data / "assets").mkdir()
    if fixture:
        shutil.copyfile(fixture, data / PDF)
    else:
        rust("fixture", data / PDF)


def run(root, app, kernel, boxed):
    source = root / "source"
    seed(source)
    suffix = f"?box={BOX}" if boxed else ""
    physical = Path(BOX) if boxed else Path()
    if boxed:
        (source / BOX / "assets").mkdir()
        shutil.copyfile(source / PDF, source / BOX / PDF)
        (source / (PDF + ".sya")).write_text("{}")
    native = root / "native"
    data = native / "workspace/data"
    shutil.copytree(source, data)
    sidecar = physical / (PDF + ".sya")
    url = PDF + suffix + ".sya"
    with kernel_api(native, app, kernel) as base:
        ready(base, BOX)
        api(base, "asset/setFileAnnotation", path=url, data=json.dumps({OLD: ENTRY}))
        original = api(base, "asset/getFileAnnotation", path=url)["data"]
        assert json.loads(original)[OLD] == ENTRY
        shutil.copyfile(data / sidecar, source / sidecar)
    initial = files(source)
    (root / "verify/workspace").mkdir(parents=True)
    result = json.loads(rust("edit", root))
    assert initial == files(source) == files(root / "snapshot")
    assert (root / "verify/workspace/data" / PDF).read_bytes() == initial[Path(PDF)]
    if boxed:
        assert (root / "verify/workspace/data" / (PDF + ".sya")).read_text() == "{}"
    with kernel_api(root / "verify", app, kernel) as base:
        ready(base, BOX)
        raw = api(base, "asset/getFileAnnotation", path=url)["data"]
        entries = json.loads(raw)
        assert entries[OLD] == ENTRY
        new = entries[result["annotation"]]
        assert new["content"] == "Rotated" and new["pages"][0]["index"] == 1, new
        crossing = entries[result["crossing"]]
        assert crossing["type"] == "border" and crossing["mode"] == "text"
        assert crossing["color"] == "var(--b3-pdf-background7)"
        assert crossing["content"] == "book &lt; Rotated &amp; more"
        assert [p["index"] for p in crossing["pages"]] == [0, 1]
        assert all(len(p["positions"]) == 1 for p in crossing["pages"])
        assert crossing["pages"][1] == new["pages"][0]
        # Exercise the native Go decoder and three-way merge, not only its file reader.
        api(base, "asset/setFileAnnotation", path=url, baseData=raw, data=raw)
        assert json.loads(api(base, "asset/getFileAnnotation", path=url)["data"]) == entries
        cross_refs = api(base, "block/getRefIDsByFileAnnotationID", id=result["crossing"], notebook=BOX)
        assert result["cross_block"] in json.dumps(cross_refs), cross_refs
        cross_md = api(base, "block/getBlockKramdown", id=result["cross_block"])["kramdown"]
        assert f'{PDF}/{result["crossing"]}{suffix}' in cross_md and "双页" in cross_md, cross_md
        refs = api(base, "block/getRefIDsByFileAnnotationID", id=result["annotation"], notebook=BOX)
        assert result["block"] in json.dumps(refs), refs
        markdown = api(base, "block/getBlockKramdown", id=result["block"])["kramdown"]
        assert f'<<{PDF}/{result["annotation"]}{suffix} "Rotated">>' in markdown and "批注回读" in markdown, markdown
    print("SiYuan PDF sidecar merge, citation, backlink and unmodified snapshot passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="obobsang-pdf-") as folder:
        for boxed in (False, True):
            run(Path(folder) / str(boxed), options.app.resolve(), options.kernel.resolve(), boxed)
