"""Exercise Protyle code, math, tables, tasks and references against a synthetic Go workspace."""
import argparse
import base64
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

from api_native import ROOT, BOX, DOC, P1, P2, seed, kernel_api, post
from renderer_edit_native import node, paragraph, LIST, ITEM, LEAF

CODE = "20261027110700-code001"
MATH = "20261027110701-math001"
TABLE = "20261027110702-tabl001"
EMPTY = "20261027110703-empt001"


def fixture(folder):
    seed(folder)
    path = folder / BOX / (DOC + ".sy")
    doc = json.loads(path.read_text(encoding="utf-8"))
    doc["Properties"].pop("custom-sy-heading-number")

    def row(*texts):
        return dict(Type="NodeTableRow", Children=[
            dict(Type="NodeTableCell", Children=[dict(Type="NodeText", Data=s)]) for s in texts
        ])

    doc["Children"] = [
        paragraph(P1, "编辑"), paragraph(P2, "锚文本"),
        node(CODE, "CodeBlock", [
            dict(Type="NodeCodeBlockFenceOpenMarker", Data="```"),
            dict(Type="NodeCodeBlockFenceInfoMarker", CodeBlockInfo=base64.b64encode(b"rust").decode()),
            dict(Type="NodeCodeBlockCode", Data="let a = 1;\n"),
            dict(Type="NodeCodeBlockFenceCloseMarker", Data="```"),
        ], IsFencedCodeBlock=True),
        node(MATH, "MathBlock", [
            dict(Type="NodeMathBlockOpenMarker", Data="$$"),
            dict(Type="NodeMathBlockContent", Data="x^2"),
            dict(Type="NodeMathBlockCloseMarker", Data="$$"),
        ]),
        node(LIST, "List", [
            node(ITEM, "ListItem", [
                dict(Type="NodeTaskListItemMarker", TaskListItemMarker=32),
                paragraph(LEAF, "检查")
            ], ListData={"Typ": 3})
        ], ListData={"Typ": 3}),
        node(TABLE, "Table", [
            dict(Type="NodeTableHead", Children=[row("字段", "内容")]),
            row("甲", "条目"), row("乙", "文字")
        ], TableAligns=[0, 0]),
        paragraph(EMPTY, "")
    ]
    doc["Children"][5]["Properties"]["colgroup"] = "|"
    path.write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")
    return doc


def exercise(base, app, verbose):
    cases = []

    def read(key):
        result = post(base, "block/getBlockDOM", {"id": key})
        assert result["code"] == 0 and result["data"]["dom"], result
        return result["data"]["dom"]

    for _ in range(80):
        if (post(base, "block/getBlockDOM", {"id": P1}).get("data") or {}).get("dom"):
            break
        time.sleep(.1)

    def send(key, dom, undo=None):
        body = dict(app="fixture", session="formats")
        if dom in ("undo", "redo"):
            path = "transactions/" + dom
            body.update(rootID=DOC)
        else:
            path = "transactions"
            ops = [dict(action="update", id=key, data=dom)]
            reverse = [dict(action="update", id=key, data=undo or read(key))]
            body.update(reqId=1721192242354 + len(cases) * 1200,
                        transactions=[dict(doOperations=ops, undoOperations=reverse)])
        reply = post(base, path, body)
        assert reply["code"] == 0, reply
        if isinstance(reply["data"], dict):
            assert not reply["data"].get("failed"), reply
        assert post(base, "sqlite/flushTransaction", {})["code"] == 0
        current = read(key)
        if verbose:
            print(len(cases), current)
        cases.append(dict(path="/api/" + path, body=body, response=reply,
                          key=key, dom=current, full=read(DOC)))

    def replay(key):
        send(key, "undo")
        send(key, "redo")

    if verbose:
        for key in (CODE, MATH, ITEM, TABLE):
            print(key, read(key))
    initial = read(CODE)
    send(CODE, initial.replace("let a = 1;", "let b = 2 &lt; 3;").replace(">rust<", ">js<"))
    replay(CODE)
    code = read(CODE).replace('class="hljs"', 'class="hljs" data-render="true" style="display: block;"')
    code = code.replace('<div></div>', '<div class="fn__none"></div>').replace(
        'style="flex: 1"', 'style="flex: 1 1 0%; white-space: pre-wrap; word-break: break-word; font-variant-ligatures: normal;"')
    code = code.replace('let b = 2 &lt; 3;', '<span class="hljs-keyword">let</span> safe = <span class="hljs-number">4</span>;<wbr>')
    send(CODE, code)
    send(MATH, read(MATH).replace("x^2", "x^2+y^2=z^2"))
    replay(MATH)
    native = json.loads(subprocess.check_output(
        ["node", Path(__file__).with_suffix(".cjs"), app], input=read(EMPTY), text=True))
    math_cache = ('<span contenteditable="false">' + native["display"]
                  + '</span><span class="protyle-cursor">\u200b</span>')
    cached = read(MATH).replace('class="render-node"', 'class="render-node" data-render="true"').replace(
        '<div spin="1"></div>', '<div spin="1">' + math_cache + '</div>')
    send(MATH, cached.replace("x^2+y^2=z^2", "a+b"), cached)
    text = read(P1)
    for value in [
            '<span data-type="inline-math" data-subtype="math" data-content="x^2" contenteditable="false" class="render-node"></span>',
            '<span data-type="inline-math" data-subtype="math" data-content="x^2" contenteditable="false" class="render-node" data-render="true">' + native["inline"] + '</span> 后续',
            f'<span data-type="block-ref" data-subtype="s" data-id="{P2}">引用</span>',
            f'<span data-type="block-ref" data-subtype="d" data-id="{P2}">锚文本</span>',
            '<span data-type="a" data-href="https://example.org/?a=1&amp;b=2" data-title="标题">外链</span>',
            '<span data-type="strong a" data-href="https://example.org/" data-title="">链接</span>']:
        send(P1, text.replace("编辑", value))
    for state in ["X", " ", "/", "X", "-", " "]:
        dom = read(ITEM)
        before = re.search('data-task="(.)"', dom).group(1)
        dom = dom.replace(f'data-task="{before}"', f'data-task="{state}"')
        if state != " ":
            dom = dom.replace('class="li"', 'class="li protyle-task--done"').replace("#iconUncheck", "#iconCheck")
        else:
            dom = dom.replace('class="li protyle-task--done"', 'class="li"').replace("#iconCheck", "#iconUncheck")
        send(ITEM, dom)
    replay(ITEM)
    table = read(TABLE)
    send(TABLE, table.replace("<col />", "<col>").replace("条目", "第一项<wbr>"))
    replay(TABLE)
    send(TABLE, read(TABLE).replace("字段", '<span data-type="strong">表头</span>').replace("文字", "文字 &amp; 说明"))
    send(TABLE, read(TABLE).replace("第一项", f'<span data-type="block-ref" data-id="{P2}" data-subtype="s">表格引用</span>'))
    send(TABLE, read(TABLE).replace("表格引用", "引用").replace("乙", "乙<br>下一行"))
    send(TABLE, read(TABLE).replace("</tbody>", "<tr><td>丙</td><td>新增</td></tr></tbody>"))
    replay(TABLE)
    send(TABLE, read(TABLE).replace("</colgroup>", "<col /></colgroup>")
         .replace("</th></tr>", "</th><th>数量</th></tr>").replace("</td></tr>", "</td><td>1</td></tr>"))
    replay(TABLE)
    send(TABLE, read(TABLE).replace("<col />", '<col style="width: 96px;" />', 1))
    replay(TABLE)
    for source in (CODE, MATH, TABLE):
        send(EMPTY, read(source).replace(source, EMPTY).replace(source[:14], EMPTY[:14]))
        replay(EMPTY)
        send(EMPTY, "undo")
    for dom in native["blocks"]:
        assert EMPTY in dom and "NodeParagraph" not in dom, dom
        send(EMPTY, dom)
        replay(EMPTY)
        send(EMPTY, "undo")
    if verbose:
        print(read(DOC))
    return cases


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--probe", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="protyle-formats-") as temporary:
        folder = Path(temporary)
        original = fixture(folder / "workspace/data")
        with kernel_api(folder, args.app.resolve(), args.kernel.resolve()) as base:
            cases = exercise(base, args.app.resolve(), args.probe)
        if args.probe:
            return
        trace = folder / "formats.json"
        trace.write_text(json.dumps({"doc": original, "cases": cases}), encoding="utf-8")
        subprocess.run(["cargo", "test", "--offline", "--locked", "--no-default-features",
                        "--features", "server", "--test", "renderer_formats", "native_replay",
                        "--", "--ignored", "--exact"], cwd=ROOT, check=True,
                       env=dict(os.environ, OBOBSANG_FORMATS_TRACE=str(trace)))
        print(f"Matched {len(cases)} edit replies, block and full document DOM readbacks")


if __name__ == "__main__":
    main()
