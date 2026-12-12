"""Round-trip paragraph edits and history through the original SiYuan editor.

Run python3 tests/paragraph_compat.py. Only disposable copies of the synthetic
documents are opened and written by the native kernel.
"""

import argparse
from html import unescape
from html.parser import HTMLParser
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from api_native import BOX, CHILD, DOC, H1, P1, P2, P3, P4, ROOT, kernel_api, post

STAGES = ("formatted", "split", "joined", "undo-join", "undo-split", "restored")
PARENT_PATH = f"/{DOC}.sy"
CHILD_PATH = f"/{DOC}/{CHILD}.sy"
MARKER = "custom-paragraph-check"


def seed(data):
    def block(i, *leaves):
        return {"ID": i, "Type": "NodeParagraph", "Properties": {"id": i, "updated": i[:14]},
                "Children": [{"Type": "NodeText", "Data": n} if isinstance(n, str) else n
                             for n in leaves]}

    def ref(target, label):
        return {"Type": "NodeTextMark", "TextMarkType": "block-ref",
                "TextMarkBlockRefID": target, "TextMarkBlockRefSubtype": "s",
                "TextMarkTextContent": label}

    def document(path, title, blocks):
        i = path.stem
        path.write_text(json.dumps({
            "ID": i, "Spec": "2", "Type": "NodeDocument", "Children": blocks,
            "Properties": {"id": i, "title": title, "updated": i[:14], "type": "doc"},
        }, ensure_ascii=False), encoding="utf-8")

    book = data / BOX
    (book / ".siyuan").mkdir(parents=True)
    (book / DOC).mkdir()
    (book / ".siyuan/conf.json").write_text(
        json.dumps({"name": "段落测试", "closed": False, "encrypted": False}), encoding="utf-8")
    heading = dict(block(H1, "父级标题"), Type="NodeHeading", HeadingLevel=1)
    document(book / PARENT_PATH[1:], "父文档", [
        heading, block(P1, "请看", ref(P3, "中段")),
    ])
    document(book / CHILD_PATH[1:], "子文档", [
        block(P2, "前", ref(H1, "上文 &amp; A"), "甲🌱A < B"),
        block(P3, {"Type": "NodeTextMark", "TextMarkType": "em",
                   "TextMarkTextContent": "中🌏&amp;间"}),
        block(P4, "末🌙尾", ref(P1, "回看"), "后"),
    ])


def runs(parts):
    # The editor may coalesce adjacent identical spans after a join.
    result = []
    for text, styles, target in parts:
        kind = " ".join(sorted(styles.split()))
        if result and not target and result[-1][1:] == (kind, target):
            result[-1] = (result[-1][0] + text, kind, target)
        else:
            result.append((text, kind, target))
    return result


def expected(stage, right):
    strong = "" if stage == "restored" else "strong"
    middle = ("em " + strong).strip()
    divided = stage in {"split", "undo-join"}
    paragraphs = {
        P2: runs([("前", "", ""), ("上文 & A", "block-ref", H1),
                  ("甲🌱", "", ""), ("A < B", strong, "")]),
        P3: [("中🌏" if divided else "中🌏&间", middle, "")],
    }
    if divided:
        paragraphs[right] = [("&间", middle, "")]
    paragraphs[P4] = runs([("末🌙", strong, ""), ("尾", "", ""),
                           ("回看", "block-ref", P1), ("后", "", "")])
    return paragraphs


def check_source(root, want, marker=None):
    assert root["Type"] == "NodeDocument" and root["ID"] == CHILD
    assert [b["ID"] for b in root["Children"]] == list(want)
    for block in root["Children"]:
        i = block["ID"]
        assert block["Type"] == "NodeParagraph" and block["Properties"]["id"] == i
        if i == P3:
            assert block["Properties"].get(MARKER) == marker
        parts = []
        for leaf in block["Children"]:
            if leaf["Type"] == "NodeText":
                parts.append((leaf["Data"], "", ""))
            else:
                assert leaf["Type"] == "NodeTextMark", leaf
                target = leaf.get("TextMarkBlockRefID", "")
                if target:
                    assert leaf["TextMarkBlockRefSubtype"] == "s"
                parts.append((unescape(leaf["TextMarkTextContent"]), leaf["TextMarkType"], target))
        assert runs(parts) == want[i], (i, parts, want[i])


class EditorText(HTMLParser):
    """Collect displayed text and marks only inside the editable body."""

    def __init__(self, source):
        super().__init__()
        self.parts = []
        self.active = False
        self.style = self.target = ""
        self.feed(source)
        self.close()

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "div" and attrs.get("contenteditable") == "true":
            self.active = True
        if self.active and tag == "span":
            self.style = attrs["data-type"]
            self.target = attrs.get("data-id", "")
            if self.target:
                assert attrs["data-subtype"] == "s"

    def handle_endtag(self, tag):
        if tag == "div":
            self.active = False
        if tag == "span":
            self.style = self.target = ""

    def handle_data(self, text):
        if self.active:
            self.parts.append((text, self.style, self.target))


def check_kernel(base, want, right, stage):
    def api(endpoint, **body):
        payload = post(base, endpoint, body)
        assert payload["code"] == 0, (stage, endpoint, payload)
        return payload["data"]

    for doc, path, ids in [(DOC, PARENT_PATH, [H1, P1]), (CHILD, CHILD_PATH, list(want))]:
        children = api("block/getChildBlocks", id=doc)
        assert [b["id"] for b in children] == ids, (stage, children)
        for i in ids:
            info = api("block/getBlockInfo", id=i)
            assert (info["box"], info["rootID"], info["path"]) == (BOX, doc, path), info
    assert api("block/checkBlockExist", id=right) is (right in want)
    for i, parts in {P1: [("请看", "", ""), ("中段", "block-ref", P3)], **want}.items():
        dom = api("block/getBlockDOM", id=i)
        actual = runs(EditorText(dom["dom"]).parts)
        assert dom["id"] == i and actual == parts, (stage, i, actual, parts, dom)
    for origin, target in ((P1, P3), (P2, H1), (P4, P1)):
        refs = api("block/getRefIDs", id=target)["refDefs"]
        assert any(r["refID"] == origin and target in r["defIDs"] for r in refs), (stage, refs)

    # Force a genuine native save, then verify its on-disk representation in both languages.
    api("attr/setBlockAttrs", id=P3, attrs={MARKER: stage})
    api("sqlite/flushTransaction")
    assert api("attr/getBlockAttrs", id=P3)[MARKER] == stage


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    cargo = ["cargo", "run", "--locked", "--offline", "--no-default-features",
             "--example", "paragraph_interop", "--"]
    with tempfile.TemporaryDirectory(prefix="obobsang-paragraph-") as tmp:
        source, exports = Path(tmp) / "data", Path(tmp) / "exports"
        seed(source)
        original = source / BOX / CHILD_PATH[1:]
        before = original.read_bytes()
        subprocess.run([*cargo, source, exports], cwd=ROOT, check=True)
        assert original.read_bytes() == before
        split = exports / "split" / BOX / CHILD_PATH[1:]
        right = json.loads(split.read_bytes())["Children"][2]["ID"]
        assert re.fullmatch(r"[0-9]{14}-[0-9a-z]{7}", right) and right not in {
            BOX, DOC, CHILD, H1, P1, P2, P3, P4}
        readback = []
        for stage in STAGES:
            want = expected(stage, right)
            saved = Path(tmp) / "saved" / stage
            with tempfile.TemporaryDirectory(dir=tmp) as folder:
                folder = Path(folder)
                data = folder / "workspace/data"
                shutil.copytree(exports / stage, data)
                path = data / BOX / CHILD_PATH[1:]
                check_source(json.loads(path.read_bytes()), want)
                with kernel_api(folder, args.app, args.kernel.resolve()) as base:
                    check_kernel(base, want, right, stage)
                check_source(json.loads(path.read_bytes()), want, stage)
                shutil.copytree(data / BOX, saved / BOX)
                readback.append(saved)
            print(f"{stage} verified native order, IDs, styled text, references and writeback.")
        children = json.loads(subprocess.check_output([*cargo, "--readback", *readback], cwd=ROOT))
        for stage, child in zip(STAGES, children, strict=True):
            check_source(child, expected(stage, right), stage)
        print("Rust reimported all six SiYuan saves.")


if __name__ == "__main__":
    main()
