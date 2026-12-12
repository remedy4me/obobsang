"""Compare rich editing, tab/outdent, fold and drag actions with SiYuan."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

from api_native import ROOT, BOX, P1, DOC, H1, P2, P3, H1B, seed, kernel_api, post

LIST = "20261027110720-list010"
ITEM = "20261027110721-item010"
LEAF = "20261027110722-leaf010"
SECOND = "20261027110731-item002"
SECOND_LEAF = "20261027110732-leaf002"
NESTED = "20261027110733-list002"
GROUP = "20261027110734-move001"
FOOTER = '<div class="protyle-attr" contenteditable="false">\u200b</div>'


def node(key, kind, children, **kwargs):
    return dict(ID=key, Type="Node" + kind, Properties=dict(id=key, updated=key[:14]),
                Children=children, **kwargs)


def paragraph(key, value, heading=False):
    children = [{"Type": "NodeText", "Data": value}]
    if heading:
        return node(key, "Heading", children, HeadingLevel=1)
    return node(key, "Paragraph", children)


def fixture(data):
    seed(data)
    path = data / BOX / f"{DOC}.sy"
    doc = json.loads(path.read_text(encoding="utf-8"))
    doc["Properties"].pop("custom-sy-heading-number")
    doc["Children"] = [
        paragraph(P1, "输入"), paragraph(H1, "一", True), paragraph(P3, "第三段"),
        paragraph(H1B, "二", True), paragraph(P2, "第二段"),
        node(LIST, "List", [
            node(ITEM, "ListItem", [paragraph(LEAF, "甲")], ListData={"Typ": 0}),
            node(SECOND, "ListItem", [paragraph(SECOND_LEAF, "乙")], ListData={"Typ": 0}),
        ], ListData={"Typ": 0})
    ]
    path.write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")
    return doc


def exercise(base, verbose):
    cases = []

    def read(key):
        return post(base, "block/getBlockDOM", {"id": key})["data"]["dom"]

    for _ in range(80):
        if (post(base, "block/getBlockDOM", {"id": P1}).get("data") or {}).get("dom"):
            break
        time.sleep(.1)

    def tx(forward, reverse=None, observe=()):
        body = dict(app="fixture", session="test")
        path = "transactions"
        if isinstance(forward, str):
            path += "/" + forward
            body.update(rootID=DOC)
        else:
            tx = dict(doOperations=forward, undoOperations=reverse)
            body.update(reqId=1721192242354 + len(cases) * 1000, transactions=[tx])
        response = post(base, path, body)
        assert response["code"] == 0, response
        if isinstance(response["data"], dict):
            assert not response["data"].get("failed"), response
        assert post(base, "sqlite/flushTransaction", {})["code"] == 0
        dom = read(DOC)
        case = dict(body=body, response=response, dom=dom)
        if path != "transactions":
            case["path"] = "/api/" + path
        cases.append(case)
        if verbose:
            print(len(cases)-1, path)
            entry = response["data"] if path != "transactions" else response["data"][0]
            for op in entry["doOperations"]:
                print({k: v for k, v in op.items() if v and (k != "data" or op["action"] != "update")})
            for key in observe:
                print(read(key))

    def update(key, dom):
        return dict(action="update", id=key, data=dom)

    def move(key, **kwargs):
        return dict(action="move", id=key, context={"moveGroupID": GROUP}, **kwargs)

    initial = read(P1)
    for fragment in [
            '<span data-type="strong">加粗</span>',
            '<span data-type="strong em">斜体</span>',
            '<span data-type="s">删除</span><span data-type="mark">高亮</span>',
            '<span data-type="code">内联</span>',
            '<span data-type="a" data-href="https://example.org/" data-title="链接">外链</span>',
            f'<span data-type="block-ref" data-id="{P2}" data-subtype="s">来源</span>',
            f'<span data-type="block-ref" data-id="{P2}" data-subtype="d">第二段</span>',
            '<span data-type="a" data-href="https://example.org/" data-title="">链接</span>',
            '<span data-type="u">下划线</span>',
            '<span data-type="text" style="color: var(--b3-font-color1);">颜色</span>',
            '<span data-type="strong">甲</span><span data-type="strong">乙</span>',
            '<span data-type="em"> 选区 </span>']:
        tx([update(P1, initial.replace("输入", f"前{fragment}<wbr>后"))], [update(P1, read(P1))], [P1])
    tx([update(P1, initial), update(P2, read(P2).replace("第二段", '<span data-type="em">乙</span>'))],
       [update(P1, read(P1)), update(P2, read(P2))])
    tx("undo")
    tx("redo")
    fold = dict(action="foldHeading", id=H1)
    unfold = dict(action="unfoldHeading", id=H1)
    tx([fold], [unfold], [H1])
    tx("undo")
    tx("redo")
    tx([unfold], [fold], [H1])
    tx([move(P1, previousID=P2, parentID=DOC)], [move(P1, nextID=H1, parentID=DOC)], [P1])
    tx("undo")
    tx("redo")
    tx([fold], [unfold])
    tx([move(H1, previousID=P2, parentID=DOC)], [move(H1, nextID=H1B, parentID=DOC)])
    tx("undo")
    tx("redo")
    tx([unfold], [fold])
    orig = read(LIST)
    if verbose:
        print(orig)
    start = orig.rindex("<div ", 0, orig.index(SECOND))
    right = orig[start:-len(FOOTER)-6]
    prefix = orig[:start]
    empty = f'<div data-node-id="{NESTED}" data-type="NodeList" class="list" data-subtype="u">{FOOTER}</div>'
    suffix = FOOTER + "</div>"
    assert prefix.endswith(suffix)
    nested = prefix[:-len(suffix)] + empty[:-len(suffix)] + right + suffix * 3
    tx([update(LIST, nested)], [update(LIST, orig)], [LIST])
    tx("undo")
    tx("redo")
    def attrs(value):
        return dict(action="setAttrs", id=ITEM, data=json.dumps({"fold": value}, separators=(",", ":")))
    tx([attrs("1")], [attrs("")], [ITEM])
    tx([attrs("")], [attrs("1")], [ITEM])
    tx([update(LIST, orig)], [update(LIST, read(LIST))], [LIST])
    insert = dict(action="insert", context={"ignoreProcess": "false"}, data=empty, id=NESTED, previousID=LEAF)
    indent = dict(action="move", id=SECOND, parentID=NESTED)
    outdent = dict(action="move", id=SECOND, previousID=ITEM)
    delete = dict(action="delete", id=NESTED)
    tx([insert, indent], [outdent, delete], [LIST])
    tx("undo")
    tx("redo")
    a, b = "20261027110735-paste01", "20261027110736-paste02"
    pasted = initial.replace(P1, a).replace("输入", "第一段") + initial.replace(P1, b).replace("输入", "第二段")
    tx([dict(action="insert", id=a, previousID=P1, data=pasted)],
       [dict(action="delete", id=b), dict(action="delete", id=a)])
    tx("undo")
    tx("redo")
    return cases


def recorded(base, original, log, verbose):
    key = original["ID"]
    cases = []
    for _ in range(80):
        if (post(base, "block/getBlockDOM", {"id": key}).get("data") or {}).get("dom"):
            break
        time.sleep(.1)
    for line in log.read_text(encoding="utf-8").splitlines():
        if not line.startswith("BODY /api/transactions "):
            continue
        request = json.loads(line.split(" ", 2)[2])
        for transaction in request["transactions"]:
            for op in transaction["doOperations"] + (transaction.get("undoOperations") or []):
                if op["action"] not in {"insert", "update", "delete", "move", "foldHeading", "unfoldHeading", "setAttrs"}:
                    raise ValueError(op["action"])
        response = post(base, "transactions", request)
        assert response["code"] == 0, response
        assert post(base, "sqlite/flushTransaction", {})["code"] == 0
        dom = post(base, "block/getBlockDOM", {"id": key})["data"]["dom"]
        cases.append(dict(body=request, response=response, dom=dom))
        if verbose:
            print(len(cases)-1, re.findall(r'<div [^>]*data-node-id="[^"]+"[^>]*>', dom)[:11])
    assert cases
    return cases


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--probe", action="store_true")
    parser.add_argument("--doc", type=Path)
    parser.add_argument("--trace", type=Path)
    args = parser.parse_args()
    if bool(args.doc) != bool(args.trace):
        parser.error("supply both --doc and --trace, or neither")
    with tempfile.TemporaryDirectory(prefix="protyle-rich-") as temporary:
        folder = Path(temporary)
        original = fixture(folder / "workspace/data")
        if args.doc:
            original = json.loads(args.doc.read_text(encoding="utf-8"))
            if not re.fullmatch(r"[0-9]{14}-[a-z0-9]{7}", original["ID"]):
                raise ValueError("invalid fixture ID")
            (folder / "workspace/data" / BOX / (original["ID"] + ".sy")).write_text(
                json.dumps(original, ensure_ascii=False), encoding="utf-8")
        with kernel_api(folder, args.app.resolve(), args.kernel.resolve()) as base:
            cases = recorded(base, original, args.trace, args.probe) if args.trace else exercise(base, args.probe)
        if args.probe:
            return
        trace = folder / "rich.json"
        trace.write_text(json.dumps({"doc": original, "cases": cases}), encoding="utf-8")
        subprocess.run(["cargo", "test", "--offline", "--locked", "--no-default-features",
                        "--features", "server", "--test", "renderer_edit", "native_replay",
                        "--", "--ignored", "--exact"], cwd=ROOT, check=True,
                       env=dict(os.environ, OBOBSANG_EDIT_TRACE=str(trace)))
        print(f"Matched {len(cases)} edit replies and full document DOM readbacks")


if __name__ == "__main__":
    main()
