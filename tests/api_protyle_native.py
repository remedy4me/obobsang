"""Compare pages with Go and feed the resulting HTML into the original editor's helpers."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

from api_native import BOX, ROOT, differences, kernel_api, post, rust_api
from dom_tokens import DOM


def key(i):
    return f"20261027120100-pag{i:04}"


def node(kind, *children, **attrs):
    return dict(Type="Node" + kind, **({"Children": list(children)} if children else {}), **attrs)


def block(i, kind, *children, props=None, **attrs):
    return node(kind, *children, ID=key(i), Properties={"id": key(i), "updated": key(i)[:14], **(props or {})}, **attrs)


def text(value):
    return node("Text", Data=value)


def fixture():
    doc = json.loads((ROOT / "tests/fixtures/nested.sy").read_text())
    doc["Children"][0]["Children"][0]["Data"] = "-"
    picture = node("Image", node("Bang"), node("OpenBracket"), node("LinkText", Data="图"),
                   node("CloseBracket"), node("OpenParen"), node("LinkDest", Data="assets/图-20261223212315-sample1.png"),
                   node("LinkSpace"), node("LinkTitle", Data="题注"), node("CloseParen"),
                   Data="span", Properties={"style": "width: 128px;"})
    doc["Children"][:0] = [
        block(1, "Heading", node("HeadingC8hMarker", Data="## ", Properties={"id": ""}),
              node("Text", Data="测试", Properties={"id": ""}), HeadingLevel=2),
        block(2, "Paragraph", text("文字 & 引用"), node("TextMark", TextMarkType="strong", TextMarkTextContent="粗体")),
    ]
    doc["Children"].extend([
        block(3, "Paragraph", picture, node("KramdownSpanIAL", Data='{: style="width: 128px;"}')),
        block(4, "Callout", block(5, "Paragraph", text("提示内容")), CalloutIcon="💡", CalloutType="TIP", CalloutTitle="提示"),
        block(6, "Table", node("TableHead", node("TableRow", node("TableCell", text("名称"), TableCellAlign=2),
                                                  node("TableCell", text("值")))),
              node("TableRow", node("TableCell", text("甲"), node("Br", Data="br"), text("乙")),
                   node("TableCell", node("KramdownSpanIAL", Data='{: colspan="1"}'),
                        node("Backslash", text("|"), Data="span"), Properties={"colspan": "1"})),
              TableAligns=[2, 0], props={"colgroup": "min-width: 60px;|"}),
        block(7, "CodeBlock", node("CodeBlockFenceOpenMarker", Data="```"),
              node("CodeBlockFenceInfoMarker", CodeBlockInfo="anM="),
              node("CodeBlockCode", Data='const tag = "<div>";\n'), node("CodeBlockFenceCloseMarker", Data="```"),
              props={"style": "line-height: 22px;"}, IsFencedCodeBlock=True),
        block(8, "Paragraph", text("结尾")),
    ])
    return doc


def blocks(doc):
    if "ID" in doc:
        yield doc
    for child in doc.get("Children", []):
        yield from blocks(child)


def matrix(doc):
    yield "filetree/getDoc", dict(id=doc["ID"], includeDocInfo=True, isBacklink=False, size=192, mode=0)
    for item in blocks(doc):
        yield "block/getBlockDOM", {"id": item["ID"]}
        for mode in range(5):
            for size in (0, 2, 192):
                yield "filetree/getDoc", dict(id=item["ID"], mode=mode, size=size, includeDocInfo=True, reqId="p")
    for index in [1, 3, 5, 11]:
        yield "filetree/getDoc", dict(id=doc["ID"], mode=3, index=index, size=3)
    yield "filetree/getDoc", dict(id=doc["ID"], startID=key(2), endID=key(6), size=192)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--bin-dir", type=Path, default=Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "debug")
    args = parser.parse_args()
    doc = fixture()
    failures = []
    with tempfile.TemporaryDirectory(prefix="protyle-") as tmp:
        folder = Path(tmp)
        data, db = folder / "workspace/data", folder / "example.sqlite"
        settings = data / BOX / ".siyuan"
        settings.mkdir(parents=True)
        (settings / "conf.json").write_text(json.dumps(dict(name="Protyle",closed=False)))
        (data / BOX / (doc["ID"] + ".sy")).write_text(json.dumps(doc, ensure_ascii=False))
        subprocess.run([args.bin_dir / "examples/api_fixture", data, db], check=True)
        with kernel_api(folder, args.app.resolve(), args.kernel.resolve()) as base, \
                rust_api(args.bin_dir / "obobsang-cli", db) as local:
            for total, (endpoint, body) in enumerate(matrix(doc), 1):
                expected = post(base, endpoint, body)
                actual = local(endpoint, body)
                if total == 1:
                    subprocess.run(["node", ROOT / "tests/protyle_consumer.mjs", args.app.resolve()], check=True,
                                   input=json.dumps(dict(doc=doc, page=actual["data"])), text=True)
                field = "content" if endpoint == "filetree/getDoc" else "dom"
                for result in (actual, expected):
                    if result["code"] == 0:
                        result["data"][field] = DOM(result["data"][field]).parts
                if expected != actual or expected["code"] != 0:
                    failures.append((endpoint, body, str(list(differences(expected, actual))[:2])[:400]))
    assert not failures, f"{len(failures)} of {total} failed: {failures[:5]}"
    print(f"{total} mixed Protyle responses matched")


if __name__ == "__main__":
    main()
