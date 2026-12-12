"""Compare read-only CLI queries with the local SiYuan kernel on a fresh workspace.

Build with cargo build --locked --offline --no-default-features --bin obobsang-cli
and run python3 tests/api_native.py [path/to/obobsang-cli]. Use --go-only to
inspect the native responses as JSON lines without invoking Cargo or the CLI.
With --features server on the build command, add --http to test the same
binary over authenticated loopback. CLI and HTTP responses must agree in full.
SiYuan and Rust can create different default notebooks. Only the explicitly
seeded notebook is compared for notebook/lsNotebooks and empty searchDocs.
Check stable directory revisions in each engine and derive the public reader
digest from the native listing (admin revisions include private paths).

The loopback kernel has administrator privileges. For the reader-only
includeEmbed=true contract, see tests/api_counts.rs and the upstream Go test
TestContractBlockPublishResponses/ContractTreeStatReaderBodyOnly.
For getNotebookConf, apply the native reader's redaction to the Go result.
For getNotebookInfo, use the SQLite import timestamps as temporary document
mtimes so the two backends compare the same file metadata.
"""

import argparse
from contextlib import closing, contextmanager, nullcontext
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import select
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
BOX = "20261027110000-box0001"
DOC = "20261027110100-doc0001"
P1 = "20261027110101-para001"
H1 = "20261027110102-head001"
P2 = "20261027110103-para002"
H2 = "20261027110104-head002"
P3 = "20261027110105-para003"
H3 = "20261027110106-head003"
P4 = "20261027110107-para004"
H1B = "20261027110108-head004"
P5 = "20261027110109-para005"
CHILD = "20261027110200-doc0002"
CP = "20261027110201-para006"
GRAND = "20261027110300-doc0003"
GP = "20261027110301-para007"
SIBLING = "20261027110400-doc0004"
HIDDEN = "20261027110500-doc0005"
LIST = "20261027110502-list001"
ITEM = "20261027110503-item001"
LEAF = "20261027110504-para010"
MISSING = "20261027110300-missing"
PATH, CHILD_PATH = f"/{DOC}.sy", f"/{DOC}/{CHILD}.sy"
GRAND_PATH = f"/{DOC}/{CHILD}/{GRAND}.sy"
GRAND_TITLE = "周报 / 计划"
HPATH, CHILD_HPATH = "/父文档", "/父文档/子文档"
BOOK_NAME = "接口测试"
ANCHOR = "A &amp; B"
PARAGRAPH_DOM = (
    f'<div data-node-id="{CP}" data-type="NodeParagraph" class="p">'
    '<div contenteditable="true" spellcheck="false">子文档引用 '
    f'<span data-type="block-ref" data-id="{P2}" data-subtype="s">{ANCHOR}</span>'
    '</div><div class="protyle-attr" contenteditable="false"></div></div>'
)


def by_id(endpoint, *ids):
    return [(endpoint, {"id": i}) for i in ids]


def resolve_path(*segments, parent=None):
    start = {"kind": "root"} if parent is None else {"kind": "document", "id": parent}
    return "filetree/resolveDocPath", {"notebook": BOX, "start": start, "segments": list(segments)}


CASES = [
    ("notebook/lsNotebooks", {}),
    ("filetree/getPinnedDocs", {}),
    ("notebook/getNotebookInfo", {"notebook": BOX}),
    ("notebook/getNotebookConf", {"notebook": BOX}),
    ("outline/getDocOutline", {}),
    *by_id("outline/getDocOutline", DOC, CHILD, H2, P3),
    ("outline/getDocOutline", {"id": DOC, "notebook": BOX, "preview": True}),
    ("outline/getDocOutline", {"id": CHILD, "preview": True}),
    ("outline/getDocHeadingNumbers", {}),
    *by_id("outline/getDocHeadingNumbers", DOC, CHILD, P3),
    ("outline/getDocHeadingNumbers", {"id": H2, "notebook": BOX}),
    ("bookmark/getBookmark", {}),
    ("attr/getBookmarkLabels", {}),
    ("filetree/getDailyNoteInfo", {"notebook": BOX, "date": "2024-02-29"}),
    ("filetree/getDailyNoteInfo", {"notebook": BOX, "date": "2024-03-01"}),
    resolve_path(),
    resolve_path("父文档", "子文档"),
    resolve_path("父文档", "子文档", GRAND_TITLE),
    resolve_path("父文档", "缺失"),
    resolve_path("父文档/子文档"),
    resolve_path("子文档", parent=DOC),
    resolve_path(parent=CHILD),
    *[("filetree/searchDocs", {"k": q}) for q in
      ("", DOC, P2, "接口测试", "子文档", " 父文档  周报 ", "别名", "SeCrEt", "来源段落", "隐藏")],
    ("filetree/searchDocs", {"k": DOC, "excludeIDs": [DOC]}),
    ("filetree/searchDocs", {"k": "父文档", "excludeIDs": [CHILD]}),
    *[("filetree/listDocsByPath", {"notebook": BOX, "path": p})
      for p in ("/", PATH, CHILD_PATH, GRAND_PATH, PATH.removesuffix(".sy"))],
    *[("filetree/listDocsByPath", {"notebook": BOX, "path": "/", "sort": i,
        "maxListCount": 1, "ignoreMaxListHint": True, "showHidden": True}) for i in range(15)],
    *[("filetree/listDocTreeRange", {"notebook": BOX, "parentID": i, "offset": 0})
      for i in ("", DOC, CHILD, GRAND, SIBLING)],
    ("filetree/listDocTreeRange", {"notebook": BOX, "parentID": "", "offset": 1, "limit": 1}),
    ("filetree/listDocTreeRange", {"notebook": BOX, "parentID": DOC, "offset": 42}),
    ("filetree/listDocTreeRange", {"notebook": BOX, "parentID": "", "offset": 0,
                                  "revision": "obsolete"}),
    *[("filetree/locateDocTreeItem", {"notebook": BOX, "id": i})
      for i in (DOC, CHILD, GRAND, SIBLING)],
    ("filetree/listDocTree", {"notebook": BOX, "path": PATH}),
    ("filetree/listDocTree", {"notebook": BOX, "path": PATH.removesuffix(".sy")}),
    ("filetree/listDocTree", {"notebook": BOX, "path": CHILD_PATH}),
    ("tag/getTag", {"sort": 4, "ignoreMaxListHint": True}),
    ("filetree/getHPathByPath", {"notebook": BOX, "path": PATH}),
    ("filetree/getHPathByPath", {"notebook": BOX, "path": CHILD_PATH}),
    ("filetree/getHPathsByPaths", {"paths": [PATH, CHILD_PATH, PATH]}),
    ("filetree/getIDsByHPath", {"notebook": BOX, "path": HPATH}),
    ("filetree/getIDsByHPath", {"notebook": BOX, "path": CHILD_HPATH}),
    ("filetree/getDocPaths", {"notebook": BOX, "ids": [CHILD, DOC]}),
    ("filetree/getDocPaths", {"notebook": BOX, "ids": [DOC, CHILD, MISSING], "includeIcons": True}),
    ("block/getBlockTreeInfos", {"ids": [DOC, P1, H1, H2, H3, P5, CP, DOC, "?"]}),
    ("block/getRecentUpdatedBlocks", {}),
    ("graph/getGraph", {"conf":{"dailyNote":True}}),
    ("graph/getGraph", {"conf":{"type":{"paragraph":True}, "minRefs":1}}),
    ("graph/getLocalGraph", {"id":DOC,"conf":{"dailyNote":True},"reqId":12}),
    ("graph/getLocalGraph", {"id":H1,"conf":{"type":{"heading":True,"paragraph":True}}}),
    ("graph/getLocalGraph", {"id":MISSING,"conf":{}}),
    *[("filetree/getDoc", {"id": key, "mode": mode, "size": 1, "reqId": "page"})
      for key in (DOC, P2, LEAF) for mode in range(5)],
    *[("filetree/getDoc", {"id": DOC, "index": i, "size": 2, "includeDocInfo": True})
      for i in (1, 5, 10, 50)],
    *by_id("filetree/getDoc", H1, H2, P3, CHILD),
    ("filetree/getDoc", {"id": H1, "isBacklink": True}),
    ("filetree/getDoc", {"id": P3, "query": "段落"}),
    ("filetree/getDoc", {"id": P1, "query": "first", "highlight": False}),
    ("ref/getBacklinkDoc", {"defID": P2, "refTreeID": CHILD, "keyword": ""}),
    ("ref/getBacklinkDoc", {"defID": P2, "refTreeID": CHILD, "keyword": "子", "blockSort": 2}),
    ("ref/getBacklinkDoc", {"defID": DOC, "refTreeID": CHILD, "keyword": "", "containChildren": False}),
    ("ref/getBacklinkDoc", {"defID": DOC, "refTreeID": CHILD, "keyword": "", "sourceFilter": {"dailyNote": "exclude"}}),
    ("ref/getBackmentionDoc", {"defID": DOC, "refTreeID": CHILD, "keyword": ""}),
    ("ref/getGlobalBacklinkContexts", {"id": DOC, "sort": 1, "containChildren": True,
                                       "snapshot": "<current>", "ids": [CP, CP]}),
    ("ref/getGlobalBacklinkContexts", {"id": DOC, "sort": 1, "containChildren": True,
                                       "snapshot": "stale", "ids": [CP]}),
    ("ref/getBacklink2", {"id":DOC,"k":"","mk":""}),
    ("ref/getBacklink2", {"id":H1,"k":"","mk":"","containChildren":False}),
    ("ref/getBacklink2", {"id":P2,"k":"子","mk":"","sourceFilter":{"dailyNote":"only"}}),
    ("ref/getGlobalBacklinks", {"id":DOC,"sort":1,"containChildren":True}),
    ("ref/getGlobalBacklinks", {"id":P2,"sort":2,"containChildren":True,"snapshot":"stale"}),
    ("search/searchRefBlock", {"id":P1,"rootID":DOC,"k":"段落","beforeLen":12}),
    ("search/searchRefBlock", {"id":P1,"rootID":DOC,"k":"子文档","beforeLen":12,"exactDocTitle":True}),
    ("search/searchTag", {"k":""}),
    ("search/listInvalidBlockRefs", {}),
    ("search/fullTextSearchBlock", {"query":"段落"}),
    ("search/fullTextSearchBlock", {"query":"折叠 OR 嵌套","method":1,"groupBy":1}),
    ("search/fullTextSearchBlock", {"query":"^来源","method":3}),
    ("block/getBlockTreeInfos", {"ids": []}),
    ("block/getBlockTreeInfos", {"ids": [LIST, ITEM, LEAF]}),
    *by_id("block/getBlockBreadcrumb", LIST, ITEM, LEAF),
    *by_id("block/getBlockRelevantIDs", LIST, ITEM, LEAF),
    *by_id("block/getBlockBreadcrumbChildren", HIDDEN, LIST, ITEM),
    *by_id("block/getBlockRelevantIDs", DOC, H2, P1, P5, CP),
    *by_id("block/getBlockBreadcrumb", DOC, P1, P3, P4, H2, CP, GP, "?"),
    ("block/getBlockBreadcrumb", {"id": P4, "excludeTypes": ["NodeText"]}),
    *by_id("block/getBlockBreadcrumbChildren", DOC, P1, H1, H2, H3, CHILD),
    ("block/getBlockBreadcrumbChildren", {"id": DOC, "limit": 1, "offset": 1}),
    ("block/getBlockBreadcrumbChildren", {"id": CHILD, "excludeTypes": ["NodeTextMark"]}),
    ("block/getBlockBreadcrumbChildren", {"id": CHILD, "excludeTypes": ["NodeTextMark-block-ref"]}),
    *by_id("block/getBlockIndex", DOC, P1, H1, P3, P5, CP),
    ("block/getBlocksIndexes", {"ids": [P1, H1, P2, H2, P3, H3, P4, H1B, P5, CP]}),
    *by_id("block/getDocBlocksOrders", DOC, CHILD),
    *by_id("block/getBlockDOM", H1, P2, P3, H3, "?"),
    *by_id("block/getBlockDOMWithEmbed", H1, P2),
    ("block/getBlockDOMs", {"ids": [P2, H1, H2, H1, "?"]}),
    ("block/getBlockDOMsWithEmbed", {"ids": [H1, P3]}),
    ("lute/spinBlockDOM", {"dom": "from-native-heading"}),
    *by_id("block/getBlockSiblingID", DOC, P1, H2, P3, P5, CP),
    *by_id("block/getHeadingChildrenIDs", H1, H2, H3, H1B),
    *by_id("block/getChildBlocks", DOC, CHILD, H1, H2, P1),
    ("block/getTailChildBlocks", {"id": DOC, "n": 3}),
    *by_id("block/getTailChildBlocks", DOC, H1, CHILD),
    *by_id("block/getUnfoldedParentID", DOC, H2, P3, H3, P4, P5),
    *by_id("block/checkBlockFold", DOC, H2, P3, H3, P4, P5),
    *by_id("block/getDocInfo", DOC, CHILD),
    ("block/getDocsInfo", {"ids": [DOC, CHILD], "refCount": True, "av": False}),
    ("block/getDocsInfo", {"ids": [CHILD, DOC], "refCount": False, "av": True}),
    *by_id("block/getDocTitle", DOC, CHILD),
    ("block/getContentWordCount", {"content": "中文 mixed 123!\nNext line 👋", "reqId": 12}),
    ("block/getContentWordCount", {"content": "汉字 and English"}),
    ("block/getContentWordCount", {"content": PARAGRAPH_DOM, "reqId": "dom"}),
    ("block/getBlocksWordCount", {"ids": [P1, H1, P2, CP], "reqId": "word"}),
    ("block/getBlocksWordCount", {"ids": [DOC]}),
    ("block/getBlocksWordCount", {"ids": [P2, P2, MISSING]}),
    ("block/getTreeStat", {"id": DOC, "reqId": "tree", "includeEmbed": False}),
    # This loopback kernel runs as admin. kernel/api/block.go forces includeEmbed
    # off for readers, so the common comparison does not evaluate embeds.
    ("block/getTreeStat", {"id": CHILD, "includeEmbed": False}),
    *by_id("block/getRefIDs", P2, DOC, CHILD, P1, CP),
    *by_id("block/getRefText", P2, DOC, H2, CP),
    ("block/getBlockDefIDsByRefText", {"anchor": "来源段落"}),
    ("block/getBlockDefIDsByRefText", {"anchor": ANCHOR}),
    ("block/getBlockDefIDsByRefText", {"anchor": "A & B"}),
    ("block/getBlockDefIDsByRefText", {"anchor": "父文档"}),
    *by_id("filetree/getPathByID", CP),
    *by_id("filetree/getHPathByID", P4),
    *by_id("filetree/getFullHPathByID", CHILD),
    *by_id("block/checkBlockExist", P2, MISSING),
    ("block/checkBlocksExist", {"ids": [P1, MISSING, P1, None, "?", CP]}),
    *by_id("block/getBlockInfo", DOC, P1, P3, CP),
    *by_id("block/getBlockKramdown", P1, H2, CP),
    ("block/getBlockKramdowns", {"ids": [P1, H2, CP], "mode": "md"}),
    *by_id("attr/getBlockAttrs", H2),
    ("attr/batchGetBlockAttrs", {"ids": [P1, H2, H2, P2, "?", MISSING]}),
    ("attr/batchGetBlockAttrs", {"ids": []}),
]


ERROR_CASES = [
    *by_id("filetree/getDoc", "?", MISSING),
    ("filetree/getDoc", {"id": DOC, "mode": "1"}),
    ("ref/getBacklinkDoc", {"defID": P2, "refTreeID": CHILD}),
    ("ref/getBacklinkDoc", {"defID": P2, "refTreeID": CHILD, "keyword": "", "blockSort": "2"}),
    ("ref/getBackmentionDoc", {"defID": P2, "refTreeID": 0}),
    ("ref/getGlobalBacklinkContexts", {"id": DOC, "sort": 1, "containChildren": True,
                                       "snapshot": "<current>", "ids": [P1]}),
    ("ref/getGlobalBacklinkContexts", {"id": DOC, "sort": 1, "containChildren": True,
                                       "snapshot": "stale", "ids": [CP] * 21}),
    ("graph/getGraph", {"reqId":12}),
    ("graph/getLocalGraph", {"id":" ","conf":{}}),
    ("ref/getBacklink2", {"id":P2}),
    ("ref/getGlobalBacklinks", {"id":DOC,"sort":0,"containChildren":False}),
    ("search/searchRefBlock", {"id":P1,"rootID":DOC,"k":"x","beforeLen":"0"}),
    ("filetree/listDocsByPath", {"notebook": BOX, "path": "../"}),
    ("filetree/listDocsByPath", {"notebook": BOX, "path": "/", "sort": "6"}),
    ("filetree/searchDocs", {"excludeIDs": []}),
    ("filetree/searchDocs", {"k": "text", "excludeIDs": [1]}),
    *[("filetree/listDocTreeRange", {"notebook": BOX, "parentID": "", **args})
      for args in ({}, {"offset": -1}, {"offset": 0, "limit": 0}, {"offset": 0, "limit": 10241},
                   {"offset": 1.4}, {"offset": 0, "parentID": HIDDEN})],
    *[("filetree/locateDocTreeItem", {"notebook": BOX, "id": i}) for i in (P1, HIDDEN, MISSING)],
    ("block/getBlockTreeInfos", {"ids": [P1, MISSING]}),
    ("block/getBlockTreeInfos", {"ids": [42]}),
    *by_id("block/getBlockRelevantIDs", "?", MISSING),
    *by_id("block/getBlockBreadcrumbChildren", "?", MISSING),
    ("block/getBlockBreadcrumbChildren", {"id": P1, "offset": "0"}),
    ("block/getBlockBreadcrumb", {"id": P1, "excludeTypes": 42}),
]
CASES.extend(ERROR_CASES)


def seed(data):
    def write(path, value):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(value, ensure_ascii=False, indent=2), encoding="utf-8")

    def block(i, text, level=0):
        node = {"ID": i, "Type": "NodeHeading" if level else "NodeParagraph",
                "Properties": {"id": i, "updated": i[:14]},
                "Children": [{"Type": "NodeText", "Data": text}]}
        if level:
            node["HeadingLevel"] = level
        if i == LEAF:
            node["Properties"].update({"memo": "私密备注", "alias": "A &amp; B", "name": "列表段落"})
        if i == H2:
            node["Properties"]["fold"] = "1"
        if i in (P2, P5, H3):
            node["Properties"]["bookmark"] = "A &amp; B" if i == H3 else "跟进"
        return node

    def document(i, title, children):
        properties = {"id": i, "type": "doc", "title": title, "updated": i[:14],
                      "icon": "1f4d8" if i == DOC else "1f4d7"}
        if i == DOC:
            properties["custom-sy-heading-number"] = "true"
            properties["custom-sy-subdoc-sort-mode"] = "9"
        if i == SIBLING:
            properties.update({"alias": "别名,备选", "memo": "secret &amp; test", "name": "命名"})
        if i == HIDDEN:
            properties["custom-hidden"] = "true"
        if i == CHILD:
            properties["custom-dailynote-20240229"] = "20240229"
        # A literal slash in a plain title requires Spec 6. Starting the
        # kernel with a Spec 2 slash title triggers an on-disk migration.
        spec = "6" if "/" in title else "2"
        return {"ID": i, "Type": "NodeDocument", "Spec": spec, "Children": children,
                "Properties": properties}

    box = data / BOX
    write(box / ".siyuan/conf.json", {
        "name": BOOK_NAME, "closed": False, "encrypted": False, "icon": "1f4da",
        "dailyNoteSavePath": '/日记/{{now | date "2006/01"}}/{{now | date "2006-01-02"}}',
        "docCreateTemplatePath": "/templates/笔记.md",
    })
    write(box / f"{SIBLING}.sy", document(SIBLING, "样本10", [block("20261027110401-para008", "同级")]))
    nested = {"ID": LIST, "Properties": {"id": LIST}, "Type": "NodeList", "ListData": {"Typ": 0}, "Children": [
        {"ID": ITEM, "Properties": {"id": ITEM}, "Type": "NodeListItem", "ListData": {"Typ": 0},
         "Children": [block(LEAF, "A & B <C>")]}]}
    write(box / f"{HIDDEN}.sy", document(HIDDEN, "样本2 隐藏", [
        block("20261027110501-para009", "隐藏"), nested]))
    write(data / "storage/pinned-docs.json", {"version": 1,
          "docs": [{"id": i, "notebook": BOX} for i in (CHILD, DOC, HIDDEN, MISSING, P1, SIBLING)]})
    write(box / ".siyuan/sort.json", {DOC: 1, SIBLING: 2, HIDDEN: 3})
    write(box / PATH[1:], document(DOC, "父文档", [
        block(P1, "起始 First paragraph"),
        block(H1, "第一节", 1),
        block(P2, "来源段落"),
        block(H2, "折叠标题", 2),
        block(P3, "折叠中的段落"),
        block(H3, "更深一层", 3),
        block(P4, "嵌套段落"),
        block(H1B, "第二节", 1),
        block(P5, "末段 End"),
    ]))
    child = block(CP, "子文档引用 ")
    child["Children"].append({"Type": "NodeTextMark", "TextMarkType": "block-ref",
                              "TextMarkBlockRefID": P2, "TextMarkBlockRefSubtype": "s",
                              "TextMarkTextContent": ANCHOR})
    write(box / CHILD_PATH[1:], document(CHILD, "子文档", [child]))
    write(box / GRAND_PATH[1:], document(GRAND, GRAND_TITLE, [block(GP, "第三层文档")]))


def reader_blocks(rows):
    for row in rows:
        row["markdown"] = row["memo"] = ""
        if row["ial"] is not None:
            row["ial"].pop("memo", None)
        reader_blocks(row["children"] or [])


def align_file_times(data, db):
    # getNotebookInfo uses file mtimes in Go and notes.updated in Rust.
    # Change only the temporary .sy metadata, never the database or payloads.
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as connection:
        stamps = dict(connection.execute("SELECT source_id,updated FROM notes WHERE trash=0"))
    for i, path in [(HIDDEN, f"/{HIDDEN}.sy"), (SIBLING, f"/{SIBLING}.sy"), (DOC, PATH), (CHILD, CHILD_PATH), (GRAND, GRAND_PATH)]:
        os.utime(data / BOX / path[1:], (stamps[i], stamps[i]))


def reader_conf(payload):
    # kernel/api/notebook.go and kernel/model/conf.go:HideBoxConfSecret.
    data = payload["data"]
    data.pop("documentCapabilities")
    conf = data["conf"]
    conf["boxCrypt"] = None
    for key in ("docCreateTarget", "refCreateTarget", "dailyNoteTarget"):
        conf.pop(key, None)
    for key in ("refCreateSaveBox", "refCreateSavePath", "docCreateSaveBox",
                "docCreateSavePath", "docCreateTemplatePath", "dailyNoteSavePath",
                "dailyNoteTemplatePath"):
        conf[key] = ""


def post(base, endpoint, body):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    request = urllib.request.Request(base + endpoint, json.dumps(body).encode(),
                                     {"Content-Type": "application/json"})
    with opener.open(request, timeout=15) as response:
        return json.load(response)


def query(cli, db, endpoint, body):
    return json.loads(subprocess.check_output(
        [cli, "query", db, "/api/" + endpoint], input=json.dumps(body).encode(), timeout=15))


def stop(process):
    process.terminate()
    try:
        process.wait(timeout=20)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()


@contextmanager
def rust_api(cli, db):
    token = secrets.token_hex(32)
    with subprocess.Popen([cli, "serve", db, "0"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as process:
        try:
            with process.stdin:
                process.stdin.write(token + "\n")
            if not select.select([process.stdout], [], [], 15)[0]:
                raise TimeoutError("CLI did not report a listening address")
            address = re.fullmatch(r"http://127\.0\.0\.1:(\d{1,5})", process.stdout.readline().strip())
            if not address or not 1 <= int(address[1]) <= 65535:
                raise RuntimeError("expected a loopback address from CLI built with --features server")
            port = int(address[1])

            def request(endpoint, body):
                # Connect directly, without following redirects or proxying the token.
                with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=15)) as client:
                    client.request("POST", "/api/" + endpoint, json.dumps(body).encode(),
                                   {"Content-Type": "application/json",
                                    "Authorization": "Token " + token})
                    with client.getresponse() as response:
                        if response.status != 200:
                            raise RuntimeError(f"HTTP {response.status} from CLI for {endpoint}")
                        return json.load(response)

            yield request
        finally:
            stop(process)


@contextmanager
def kernel_api(folder, app, kernel):
    # Keep kernel state, generated app files and the two documents inside the temp directory.
    home, workspace, wd = folder / "home", folder / "workspace", folder / "app"
    home.mkdir()
    for sub in ("appearance", "stage", "guide"):
        shutil.copytree(app / sub, wd / sub)
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    base = f"http://127.0.0.1:{port}/api/"
    with (folder / "kernel.log").open("wb") as log:
        process = subprocess.Popen(
            [kernel, "serve", "--mode=dev", "--fixed-port=false", f"--port={port}",
             f"--home-dir={home}", f"--workspace={workspace}", f"--wd={wd}"],
            cwd=wd, env=dict(os.environ, HOME=str(home)), stdout=log, stderr=subprocess.STDOUT)
        try:
            for _ in range(180):
                if process.poll() is not None:
                    raise RuntimeError("SiYuan kernel stopped during startup")
                try:
                    if post(base, "system/bootProgress", {})["data"]["progress"] == 100:
                        break
                except urllib.error.URLError:
                    pass
                time.sleep(0.5)
            else:
                raise TimeoutError("SiYuan did not finish booting")
            info = post(base, "system/getWorkspaceInfo", {})["data"]
            if Path(info["workspaceDir"]).resolve() != workspace.resolve():
                raise RuntimeError("unexpected SiYuan workspace")
            print("SiYuan", info["siyuanVer"], file=sys.stderr)
            yield base
        finally:
            stop(process)


def differences(expected, actual, key="SiYuan"):
    if type(expected) is not type(actual):
        yield f"{key}={expected!r} CLI={actual!r}"
    elif isinstance(expected, dict):
        for item in sorted(expected.keys() | actual.keys()):
            if item not in expected:
                yield f"{key}.{item} unexpected {actual[item]!r}"
            elif item not in actual:
                yield f"{key}.{item} missing {expected[item]!r}"
            else:
                yield from differences(expected[item], actual[item], f"{key}.{item}")
    elif isinstance(expected, list):
        if len(expected) != len(actual):
            yield f"{key} length={len(expected)} CLI={len(actual)}"
        for index, (a, b) in enumerate(zip(expected, actual)):
            yield from differences(a, b, f"{key}[{index}]")
    elif expected != actual:
        yield f"{key}={expected!r} CLI={actual!r}"


def reader_revision(endpoint, data, versions):
    # Admin tokens include the private Go workspace and cache generations.
    # Use the Go reader's exact public scope and ordered visible IDs instead
    # (model/doc_tree_range.go and cache/doc_tree.go). Check each admin token
    # is stable between paging, stale responses and locate in the same scope.
    for row in data["steps"] if endpoint.endswith("locateDocTreeItem") else [data]:
        scope = (data["box"], row["parentID"], row["path"], row["effectiveSortMode"])
        admin = row["revision"]
        if not re.fullmatch("[0-9a-f]{64}", admin):
            raise AssertionError(f"invalid admin revision {admin!r}")
        if scope not in versions:
            if row["offset"] or row["total"] != len(row["files"]) or row["stale"]:
                raise AssertionError(f"sample full range first: {scope}")
            payload = b"publish:" + json.dumps(scope, separators=(",", ":")).encode() + b"\0"
            payload += b"".join(f["id"].encode() + b"\0" for f in row["files"])
            versions[scope] = (admin, hashlib.sha256(payload).hexdigest())
        if versions[scope][0] != admin:
            raise AssertionError(f"inconsistent admin revision at {scope}")
        row["revision"] = versions[scope][1]


def compare(base, cli, db, request=None):
    versions = {}
    failed = 0
    root_revision = None
    for endpoint, body in CASES:
        # Reuse each engine's actual root token on the next page. An
        # unrelated token is also present in CASES to exercise stale=true.
        resume = endpoint == "filetree/listDocTreeRange" and body.get("offset") == 1
        native_body, rust_body = body, body
        if endpoint == "ref/getGlobalBacklinkContexts" and body["snapshot"] == "<current>":
            # A snapshot belongs to one engine. Only compare the resulting
            # contexts, not a process-specific bearer token.
            top = {k: v for k, v in body.items() if k not in ("ids", "snapshot")}
            page = "ref/getGlobalBacklinks"
            native_body = dict(body, snapshot=post(base, page, top)["data"]["snapshot"])
            if cli is not None:
                rust_body = dict(body, snapshot=query(cli, db, page, top)["data"]["snapshot"])
        if endpoint == "lute/spinBlockDOM" and body["dom"] == "from-native-heading":
            dom = post(base, "block/getBlockDOM", {"id": H1})["data"]["dom"]
            native_body = rust_body = {"dom": dom}
        if resume:
            native_body = dict(body, revision=root_revision[0])
            rust_body = dict(body, revision=root_revision[1])
        # Human-readable notebook times include seconds. If the clock ticks
        # between readers, resample in the same second without changing values.
        for _ in range(3):
            started = int(time.time())
            native = post(base, endpoint, native_body)
            if cli is None:
                break
            result = query(cli, db, endpoint, rust_body)
            if request is not None:
                served = request(endpoint, rust_body)
            if endpoint != "notebook/getNotebookInfo" or int(time.time()) == started:
                break
        if endpoint == "filetree/listDocTreeRange" and root_revision is None:
            root_revision = (native["data"]["revision"], None if cli is None else result["data"]["revision"])
        if cli is None:
            print(json.dumps({"endpoint": endpoint, "body": native_body, "response": native},
                             ensure_ascii=False))
        problems = []
        if resume and native["data"]["stale"]:
            problems.append("unexpected stale token on native continuation")
        if (native.get("code") != 0) != ((endpoint, body) in ERROR_CASES):
            problems.append(f"native request failed {native!r}")
        if cli is not None:
            if endpoint == "ref/getGlobalBacklinks" and native["code"] == 0 and not native["data"]["expired"]:
                # Opaque per-process snapshot. Format is checked before comparison.
                for payload in ([native, result, served] if request is not None else [native, result]):
                    if not re.fullmatch("[0-9a-f]{48}", payload["data"]["snapshot"]):
                        raise AssertionError(payload)
                    payload["data"]["snapshot"] = "<snapshot>"
            if request is not None:
                problems.extend(differences(served, result, "HTTP"))
            if endpoint == "block/getRecentUpdatedBlocks" and native["code"] == 0:
                # kernel/api/contract_search_block.go: searchReaderBlockContracts.
                reader_blocks(native["data"])
            if endpoint in ("search/fullTextSearchBlock", "search/listInvalidBlockRefs", "search/searchRefBlock") and native["code"] == 0:
                reader_blocks(native["data"]["blocks"])
            if endpoint == "notebook/getNotebookConf" and native.get("code") == 0:
                reader_conf(native)
            if endpoint in ("filetree/listDocTreeRange", "filetree/locateDocTreeItem") and native["code"] == 0:
                reader_revision(endpoint, native["data"], versions)
            # As for lsNotebooks, k="" lists every open notebook including
            # each engine's automatically generated local notebook.
            if endpoint == "filetree/searchDocs" and body.get("k") == "":
                for payload in (native, result):
                    payload["data"] = [row for row in payload["data"] if row["box"] == BOX]
            if endpoint == "notebook/lsNotebooks":
                for source, payload in (("SiYuan", native), ("CLI", result)):
                    books = (payload.get("data") or {}).get("notebooks")
                    if not isinstance(books, list):
                        problems.append(f"{source} missing notebooks list")
                        continue
                    selected = [book for book in books if book.get("id") == BOX]
                    if len(selected) != 1:
                        problems.append(f"{source} returned {len(selected)} entries for {BOX}")
                    payload["data"]["notebooks"] = selected
                    print(f"{source} comparing {BOX}, "
                          f"other notebooks excluded: {len(books) - len(selected)}", file=sys.stderr)
            # kernel/model/file.go builds this list by iterating over a Go map.
            if endpoint == "filetree/getHPathsByPaths":
                for payload in (native, result):
                    if isinstance(payload.get("data"), list):
                        payload["data"].sort(key=json.dumps)
            if endpoint.startswith("block/getBlockDOM") or endpoint in ("lute/spinBlockDOM", "filetree/getDoc"):
                # Go iterates attribute maps in arbitrary order. Compare parsed
                # tags, attributes, values and text after the exact CLI/HTTP check.
                from dom_tokens import DOM
                for payload in (native, result):
                    data = payload.get("data")
                    if isinstance(data, dict):
                        for name, value in data.items():
                            if isinstance(value, str) and value.startswith("<div "):
                                data[name] = DOM(value).parts
            problems.extend(differences(native, result))
        if problems:
            failed += 1
            print(endpoint, body, *problems, sep="\n  ", file=sys.stderr)
    label = "native failures" if cli is None else "mismatches"
    modes = "SiYuan only" if cli is None else "SiYuan vs CLI" + (" vs HTTP" if request else "")
    print(f"{modes}, {len(CASES)} requests across {len({e for e, _ in CASES})} endpoints, "
          f"{failed} {label}", file=sys.stderr)
    return failed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    parser.add_argument("cli", type=Path, nargs="?", default=target / "debug/obobsang-cli")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--go-only", action="store_true", help="print native JSON lines")
    modes.add_argument("--http", action="store_true", help="also check the CLI's server feature")
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="obobsang-api-") as tmp:
        folder = Path(tmp)
        data, db = folder / "workspace/data", folder / "test.sqlite"
        seed(data)
        sources = {path: path.read_bytes() for path in (data / BOX).rglob("*.sy")}
        if not args.go_only:
            subprocess.run(["cargo", "run", "--locked", "--offline", "--no-default-features",
                            "--example", "api_fixture", "--", data, db], cwd=ROOT, check=True)
            align_file_times(data, db)
        cli = None if args.go_only else args.cli.resolve()
        with kernel_api(folder, args.app, args.kernel.resolve()) as base:
            for path, original in sources.items():
                if path.read_bytes() != original:
                    raise AssertionError(f"fixture changed during kernel startup: {path.name}")
            with rust_api(cli, db) if args.http else nullcontext() as request:
                return int(compare(base, cli, db, request) != 0)


if __name__ == "__main__":
    sys.exit(main())
