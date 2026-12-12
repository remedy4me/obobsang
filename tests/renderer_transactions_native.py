"""Replay synthetic Protyle dispatches against the original Go kernel and Rust store."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
from api_native import ROOT, BOX, P1, DOC, seed, kernel_api, post

NEW = "20261027110420-add0001"
PRE = "20261027110421-add0002"


def paragraph(key, value):
    return (f'<div data-node-id="{key}" data-type="NodeParagraph" class="p">'
            f'<div contenteditable="true" spellcheck="false">{value}</div>'
            '<div class="protyle-attr" contenteditable="false">\u200b</div></div>')


def sample(base):
    cases = []

    def read(key):
        response = post(base, "block/getBlockDOM", {"id": key})
        assert response["code"] == 0 and response["data"]["dom"], response
        return response["data"]["dom"]

    def history(action, keys=()):
        body = {"rootID": DOC}
        if action != "undoState":
            body.update(app="fixture", session="protyle")
        response = post(base, "transactions/" + action, body)
        assert response["code"] == 0 and not (response.get("data") or {}).get("failed"), response
        assert post(base, "sqlite/flushTransaction", {})["code"] == 0
        cases.append({"path": "/api/transactions/" + action, "body": body,
                      "response": response, "dom": {key: read(key) for key in keys}})

    def dispatch(do, undo, keys):
        body = {"app": "fixture", "session": "protyle", "reqId": 1721192242354 + len(cases),
                "transactions": [{"doOperations": do, "undoOperations": undo}]}
        if undo is None:
            del body["transactions"][0]["undoOperations"]
        response = post(base, "transactions", body)
        assert response["code"] == 0, response
        assert post(base, "sqlite/flushTransaction", {})["code"] == 0
        cases.append({"body": body, "response": response, "dom": {key: read(key) for key in keys}})

    for _ in range(60):
        if (post(base, "block/getBlockDOM", {"id": P1}).get("data") or {}).get("dom"):
            break
        time.sleep(.1)
    start = read(P1)
    assert "起始 First paragraph" in start

    def update(dom):
        return {"action": "update", "id": P1, "data": dom}

    typed = start.replace("起始 First paragraph", "中文 &amp; 😀 右侧").replace(
        'class="p"', 'class="p" data-editing="true"')
    initial = update(start.replace("起始", "起始<wbr>"))
    history("undoState")
    history("undo")
    dispatch([update(typed)], [initial], [P1])
    assert "中文" in read(P1)
    history("undoState")
    history("undo", [P1])
    history("undoState")
    history("redo", [P1])
    left = update(typed.replace(" 右侧", ""))
    right = {"action": "insert", "id": NEW, "previousID": P1, "data": paragraph(NEW, "<wbr>右侧")}
    focus = {"undoFocusId": P1, "undoFocusIndex": "0", "undoFocusEndIndex": "0",
             "undoFocusStart": "7", "undoFocusEnd": "7", "undoFocusStartAtEnd": "false",
             "undoFocusIgnoreZWSP": "false", "undoFocusEndId": P1}
    reverse = [{"action": "delete", "id": NEW}, dict(update(typed), context=focus)]
    dispatch([left, right], reverse, [P1, NEW])
    assert "右侧" not in read(P1) and "右侧" in read(NEW)
    history("undo", [P1])
    history("redo", [P1, NEW])
    dispatch(reverse, [left, right], [P1])
    assert "右侧" in read(P1)
    dispatch([left, right], reverse, [P1, NEW])
    prior = {"action": "insert", "id": PRE, "nextID": P1, "data": paragraph(PRE, "<wbr>")}
    dispatch([prior], [{"action": "delete", "id": PRE}], [PRE, P1, NEW])
    dispatch([{"action": "delete", "id": PRE}], [prior], [P1, NEW])
    dispatch([{"action": "update", "id": NEW, "data": paragraph(NEW, "下一行")}], None, [NEW])
    empty = dict(prior, data=paragraph(PRE, "\u200b<wbr>"))
    dispatch([empty], [{"action": "delete", "id": PRE}], [PRE])
    dispatch([{"action": "update", "id": PRE, "data": paragraph(PRE, "a&nbsp;b<br>c<wbr>")}],
             [{"action": "update", "id": PRE, "data": empty["data"]}], [PRE])
    history("undo", [PRE])
    history("redo", [PRE])
    history("clearHistory")
    history("undoState")
    for title in ("新标题 &amp; Again", "新标题 &amp; Again",
                  '<span data-type="strong">新标题</span> &amp; 今天',
                  '<span data-type="strong">A &amp; B</span>', 'a<span data-type="backslash">.</span>b',
                  '<span data-type="strong">a</span><span data-type="strong">b</span>',
                  ' a b ', "   ", ""):
        current = post(base, "block/getDocTitle", {"id": DOC})["data"]
        dom = (f'<div data-node-id="{NEW}" data-node-index="1" data-type="NodeParagraph" class="p">'
               f'<div contenteditable="true" spellcheck="false" class="protyle-title__input">{title}</div></div>')
        dispatch([{"action": "setDocTitle", "id": DOC,
                   "data": {"expectedRevision": current["revision"], "blockDOM": dom}}], None, [P1])
        cases[-1]["title"] = post(base, "block/getDocTitle", {"id": DOC})["data"]
    history("undoState")
    history("undo", [P1])
    history("redo", [P1])
    return cases


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="protyle-tx-") as temporary:
        folder = Path(temporary)
        data = folder / "workspace/data"
        seed(data)
        original = json.loads((data / BOX / f"{DOC}.sy").read_text(encoding="utf-8"))
        with kernel_api(folder, args.app.resolve(), args.kernel.resolve()) as base:
            cases = sample(base)
        trace = folder / "tx.json"
        trace.write_text(json.dumps({"doc": original, "cases": cases}), encoding="utf-8")
        subprocess.run(["cargo", "test", "--offline", "--locked", "--no-default-features",
                        "--features", "server", "--test", "renderer_transactions", "native_replay",
                        "--", "--ignored", "--exact"], cwd=ROOT, check=True,
                       env=dict(os.environ, OBOBSANG_PROTYLE_TRACE=str(trace)))
        print(f"Matched {len(cases)} full renderer replies and {sum(len(c['dom']) for c in cases)} DOM readbacks")


if __name__ == "__main__":
    main()
