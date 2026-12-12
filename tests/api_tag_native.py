"""Compare local tag and attribute APIs against a disposable SiYuan workspace."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

from api_native import BOX, DOC, H2, LEAF, MISSING, P1, P2, P3, P5, ROOT, SIBLING, differences, kernel_api, post, query, seed


def steps():
    batch = "attr/batchGetBlockAttrs"
    for body in ({"ids": [P1, P1, DOC, H2, P2, SIBLING, LEAF, MISSING, "invalid"]},
                 {"ids": []}, {}, {"ids": None}, {"ids": 1}, {"ids": [P1, 5]}):
        yield batch, body, False
    yield "tag/getTag", {"sort": 6}, False
    for endpoint, body in [
        ("previewTagRemoval", {"labels": ["alpha", "alpha", "delta"]}),
        ("previewTagRemoval", {"label": "missing"}),
        ("reorderTag", {"label": "gamma", "target": "alpha", "position": "before"}),
        ("renameTag", {"oldLabel": "alpha", "newLabel": "updated"}),
        ("removeTag", {"label": "updated"}),
        ("removeTagWithCollections", {"label": "beta", "collections": []}),
        ("batchRemoveTag", {"labels": ["delta", "gamma", "delta"], "collections": []}),
        ("removeTag", {"label": "updated/child"}),
    ]:
        yield "tag/" + endpoint, body, True
        yield "tag/getTag", {"sort": 6}, False
        yield "tag/getTag", {"sort": 0}, False

    for keyword, replacement, ids, method in [
        ("段落", "改后", [P2, P2, P3], 0),
        ("END", "完成", [P5], 1),
        ("折叠", "标题", [H2], 0),
        ("改后", "", [P3], 0),
        ("不存在", "无变化", [P2], 0),
    ]:
        yield "search/findReplace", {"k": keyword, "r": replacement, "ids": ids,
                                     "replaceTypes": {"text": True}, "method": method}, True
        for block in (P2, P3, P5, H2):
            yield "block/getRefText", {"id": block}, False


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--bin-dir", type=Path, default=Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "debug")
    args = parser.parse_args()
    cli = args.bin_dir / "obobsang-cli"
    with tempfile.TemporaryDirectory(prefix="tag-api-") as tmp:
        folder = Path(tmp)
        data = folder / "workspace/data"
        db = folder / "example.sqlite"
        seed(data)
        path = data / BOX / (DOC + ".sy")
        doc = json.loads(path.read_text())
        doc["Properties"]["tags"] = "alpha,beta,gamma,delta"
        doc["Children"][0]["Children"].append({
            "Type": "NodeTextMark", "TextMarkType": "tag", "TextMarkTextContent": "alpha/child"})
        path.write_text(json.dumps(doc, ensure_ascii=False))
        subprocess.run([args.bin_dir / "examples/api_fixture", data, db], check=True, timeout=15)
        with kernel_api(folder, args.app.resolve(), args.kernel.resolve()) as base:
            for n, (endpoint, body, write) in enumerate(steps(), 1):
                expected = post(base, endpoint, body)
                if write:
                    assert expected["code"] == 0, (endpoint, body, expected)
                    raw = subprocess.check_output([cli, "write", db, "/api/" + endpoint],
                                                  input=json.dumps(body).encode(), timeout=15)
                    actual = json.loads(raw)
                else:
                    actual = query(cli, db, endpoint, body)
                assert expected == actual, (n, endpoint, body, list(differences(expected, actual))[:5])
            print(f"{n} native responses matched")


if __name__ == "__main__":
    main()
