"""Compare read-only CLI queries with the local SiYuan kernel on a fresh workspace.

Build with cargo build --locked --offline --no-default-features --bin obobsang-cli
and run python3 tests/api_native.py [path/to/obobsang-cli]. Use --go-only to
inspect the native responses as JSON lines without invoking Cargo or the CLI.
With --features server on the build command, add --http to test the same
binary over authenticated loopback. CLI and HTTP responses must agree in full.
SiYuan and Rust can create different default notebooks. Only the explicitly
seeded notebook is compared between engines for notebook/lsNotebooks.

The loopback kernel has administrator privileges. For the reader-only
includeEmbed=true contract, see tests/api_counts.rs and the upstream Go test
TestContractBlockPublishResponses/ContractTreeStatReaderBodyOnly.
"""

import argparse
from contextlib import closing, contextmanager, nullcontext
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import select
import shutil
import socket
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
MISSING = "20261027110300-missing"
PATH, CHILD_PATH = f"/{DOC}.sy", f"/{DOC}/{CHILD}.sy"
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


CASES = [
    ("notebook/lsNotebooks", {}),
    ("tag/getTag", {"sort": 4, "ignoreMaxListHint": True}),
    ("filetree/getHPathByPath", {"notebook": BOX, "path": PATH}),
    ("filetree/getHPathByPath", {"notebook": BOX, "path": CHILD_PATH}),
    ("filetree/getHPathsByPaths", {"paths": [PATH, CHILD_PATH, PATH]}),
    ("filetree/getIDsByHPath", {"notebook": BOX, "path": HPATH}),
    ("filetree/getIDsByHPath", {"notebook": BOX, "path": CHILD_HPATH}),
    ("filetree/getDocPaths", {"notebook": BOX, "ids": [CHILD, DOC]}),
    ("filetree/getDocPaths", {"notebook": BOX, "ids": [DOC, CHILD, MISSING], "includeIcons": True}),
    *by_id("block/getBlockIndex", DOC, P1, H1, P3, P5, CP),
    ("block/getBlocksIndexes", {"ids": [P1, H1, P2, H2, P3, H3, P4, H1B, P5, CP]}),
    *by_id("block/getDocBlocksOrders", DOC, CHILD),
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
]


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
        if i == H2:
            node["Properties"]["fold"] = "1"
        return node

    def document(i, title, children):
        return {"ID": i, "Type": "NodeDocument", "Spec": "2", "Children": children,
                "Properties": {"id": i, "type": "doc", "title": title, "updated": i[:14],
                               "icon": "1f4d8" if i == DOC else "1f4d7"}}

    box = data / BOX
    write(box / ".siyuan/conf.json", {"name": BOOK_NAME, "closed": False, "encrypted": False})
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


def compare(base, cli, db, request=None):
    failed = 0
    for endpoint, body in CASES:
        native = post(base, endpoint, body)
        if cli is None:
            print(json.dumps({"endpoint": endpoint, "body": body, "response": native},
                             ensure_ascii=False))
        problems = []
        if native.get("code") != 0:
            problems.append(f"native request failed {native!r}")
        if cli is not None:
            result = query(cli, db, endpoint, body)
            if request is not None:
                served = request(endpoint, body)
                problems.extend(differences(served, result, "HTTP"))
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
        if not args.go_only:
            subprocess.run(["cargo", "run", "--locked", "--offline", "--no-default-features",
                            "--example", "api_fixture", "--", data, db], cwd=ROOT, check=True)
        cli = None if args.go_only else args.cli.resolve()
        with kernel_api(folder, args.app, args.kernel.resolve()) as base:
            with rust_api(cli, db) if args.http else nullcontext() as request:
                return int(compare(base, cli, db, request) != 0)


if __name__ == "__main__":
    sys.exit(main())
