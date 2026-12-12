"""Compare local asset scans and reversible cleanup to a disposable SiYuan kernel."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

from api_native import BOX, ROOT, kernel_api
from notebook_compat import api, files, ready

DOC = "20261027110000-doc0001"
FIRST = "20261027110000-par0001"
LAST = "20261027110000-par0099"
USED = "assets/used.txt"
UNUSED = "assets/loose.txt"
MISSING = "assets/missing item.pdf"


def seed(workspace):
    data = workspace / "data"
    (data / BOX / ".siyuan").mkdir(parents=True)
    (data / BOX / ".siyuan/conf.json").write_text(json.dumps({"name": "Assets", "closed": False, "encrypted": False}))
    (data / "assets").mkdir()
    (data / USED).write_bytes(b"linked content")
    (data / UNUSED).write_bytes(b"unused content")

    def row(i):
        key = f"20261027110000-par{i:04}"
        nodes = [{"Type": "NodeText", "Data": f"Line {i} "}]
        if i in (1, 99):
            target = USED if i == 1 else "assets/missing%20item.pdf?p=3#anchor"
            nodes.append({"Type": "NodeTextMark", "TextMarkType": "a", "TextMarkAHref": target,
                          "TextMarkTextContent": "Used" if i == 1 else "Missing"})
        return {"ID": key, "Type": "NodeParagraph", "Properties": {"id": key}, "Children": nodes}

    doc = {"ID": DOC, "Spec": "2", "Type": "NodeDocument", "Properties": {"id": DOC, "title": "Cleanup", "type": "doc"},
           "Children": [row(i) for i in range(1, 100)]}
    (data / BOX / (DOC + ".sy")).write_text(json.dumps(doc))


def inspect(base, expected, missing):
    ready(base, BOX)
    observed = api(base, "asset/getMissingAssets")
    assert {r["item"]: r["blockIDs"] for r in observed} == missing, observed
    unused = api(base, "asset/getUnusedAssets", all=True)
    assert sorted(r["item"] for r in unused) == expected, unused


def run(root, app, kernel):
    source = root / "source"
    seed(source)
    original = files(source)
    native = root / "native"
    for name in ("clean", "restored"):
        (root / name / "workspace").mkdir(parents=True)
    shutil.copytree(source, native / "workspace")
    result = json.loads(subprocess.check_output(
        ["cargo", "run", "--locked", "--offline", "--no-default-features", "--example",
         "asset_cleanup_interop", "--", root], cwd=ROOT, text=True))
    assert files(source) == original
    assert files(root / "snapshot") == files(source / "data")
    expected = [r["path"] for r in result["files"] if r["status"] == "unused"]
    missing = {r["path"]: [r["block"]] for r in result["missing"]}
    assert missing == {MISSING: [LAST]} and expected == [UNUSED], result
    # Upstream mutation and rollback are confined to the throwaway copy.
    with kernel_api(native, app, kernel) as base:
        inspect(base, expected, missing)
        api(base, "asset/removeUnusedAsset", path=UNUSED)
        workspace = native / "workspace"
        assert not (workspace / "data" / UNUSED).exists()
        assert files(workspace / "data/assets") == files(root / "clean/workspace/data/assets")
        path, = (workspace / "history").glob("*-clean/" + UNUSED)
        assert path.read_bytes() == (source / "data" / UNUSED).read_bytes()
        api(base, "history/rollbackAssetsHistory", historyPath="/" + path.relative_to(workspace).as_posix())
        assert files(workspace / "data/assets") == files(root / "restored/workspace/data/assets")
    for name, unused in (("clean", []), ("restored", expected)):
        with kernel_api(root / name, app, kernel) as base:
            inspect(base, unused, missing)
    print("Native missing paths, block IDs, unused items, clean history, rollback and both Rust exports verified.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="obobsang-asset-clean-") as tmp:
        run(Path(tmp), args.app.resolve(), args.kernel.resolve())
