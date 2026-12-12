"""Go and CLI halves of tests/api_write.rs, in throwaway directories only."""
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import sys

sys.dont_write_bytecode = True
from api_native import BOX, DOC, kernel_api, post
from notebook_compat import ready
from block_dom_compat import equivalent

BLOCK = "20261027110200-blk0001"

folder, cli = map(lambda s: Path(s).resolve(), sys.argv[1:3])
mode = sys.argv[3]
db = folder.parent / "profile.sqlite"
state = folder.parent / "ids.json"
data = folder / "workspace/data"
if mode == "compare":
    shutil.copytree(folder.parent / "seed", data)
else:
    assert mode == "verify"


def rust(cmd, endpoint, body):
    return json.loads(subprocess.check_output(
        [cli, cmd, db, "/api/" + endpoint], input=json.dumps(body).encode(), timeout=20))


with kernel_api(folder, Path(os.environ["OBOBSANG_WRITE_APP"]).resolve(),
                Path(os.environ["OBOBSANG_WRITE_KERNEL"]).resolve()) as base:
    ready(base, BOX)
    if mode == "verify":
        box, parent, kept = json.loads(state.read_text())
        assert post(base, "attr/getBlockAttrs", {"id": DOC})["data"]["tags"] == "Renamed"
        assert post(base, "block/getRefText", {"id": BLOCK})["data"] == "DOM 更新 · Replaced text"
        ready(base, box)
        assert post(base, "filetree/getHPathByID", {"id": kept})["data"] == "/Parent/保留"
        result = post(base, "attr/getBlockAttrs", {"id": kept})["data"]
        assert result["memo"] == "Hello <world>\n测试" and result["custom-info"] == "A & B", result
        assert result["bookmark"] == "交接", result
        assert post(base, "filetree/renameDocByID", {"id": kept, "title": "原版修改"})["code"] == 0
        assert post(base, "sqlite/flushTransaction", {})["code"] == 0
        assert post(base, "filetree/getHPathByID", {"id": kept})["data"] == "/Parent/原版修改"
        # The Go kernel reopens the actual Rust export, then edits the
        # same paragraph before the final Rust re-import.
        tree = post(base, "block/getBlockDOM", {"id": DOC})["data"]["dom"]
        assert all(v in tree for v in ("DOM 更新", "操作结束", "插入任务", "原生标签")), tree
        changed = post(base, "block/updateBlock", {
            "id": BLOCK, "dataType": "markdown", "data": "内核回写段落"})
        assert changed["code"] == 0, changed
        assert post(base, "sqlite/flushTransaction", {})["code"] == 0
        sys.exit()

    called = set()
    ids = {}

    def replace(value):
        if isinstance(value, str):
            for a, b in ids.items():
                value = value.replace(a, b)
        elif isinstance(value, dict):
            return {k: replace(v) for k, v in value.items()}
        elif isinstance(value, list):
            return [replace(v) for v in value]
        return value

    def write(endpoint, **body):
        called.add("/api/" + endpoint)
        request = replace(body)
        if endpoint == "notebook/createNotebook":
            request["workspaceNotebook"] = BOX
        native = post(base, endpoint, body)
        local = rust("write", endpoint, request)
        assert native["code"] == 0 and local["code"] == 0, (endpoint, native, local)
        if endpoint == "notebook/createNotebook":
            ids[native["data"]["notebook"]["id"]] = local["data"]["notebook"]["id"]
        if endpoint == "filetree/createDocWithMd":
            ids[native["data"]] = local["data"]
        assert replace(native) == local, (endpoint, native, local)
        assert post(base, "sqlite/flushTransaction", {})["code"] == 0
        return native["data"]

    def compare(endpoint, **body):
        left = post(base, endpoint, body)
        right = rust("query", endpoint, replace(body))
        if endpoint == "attr/getBlockAttrs":
            for value in (left, right):
                value["data"].pop("updated", None)
        assert left["code"] == 0 and replace(left) == right, (endpoint, left, right)

    def check_books():
        native = post(base, "notebook/lsNotebooks", {})["data"]["notebooks"]
        local = rust("query", "notebook/lsNotebooks", {})["data"]["notebooks"]
        def metadata(books):
            return [(b["id"], b["closed"], b["name"], b["sort"]) for b in books]
        expected = metadata(replace(native))
        actual = metadata([b for b in local if b["id"] in {i[0] for i in expected}])
        assert expected == actual, (expected, actual)

    def edit_block(action, content, kind="markdown", **address):
        endpoint = "block/" + action + "Block"
        called.add("/api/" + endpoint)
        body = dict(address, data=content, dataType=kind)
        left = post(base, endpoint, body)
        right = rust("write", endpoint, replace(body))
        assert left["code"] == right["code"] == 0, (endpoint, left, right)
        native = left["data"][0]["doOperations"][0]
        local = right["data"][0]["doOperations"][0]
        # Map all freshly generated IDs, including nested lists, by
        # structural order. Caller-provided DOM IDs must survive exactly.
        pattern = r'data-node-id="([^"]+)"'
        if kind == "markdown" and action != "update":
            for a, b in zip(re.findall(pattern, native["data"]),
                            re.findall(pattern, local["data"]), strict=True):
                assert a not in ids and b not in ids.values()
                ids[a] = b
        native_dom, local_dom = native.pop("data"), local.pop("data")
        assert replace(left) == right, (endpoint, left, right)
        equivalent(local_dom, replace(native_dom), endpoint, True)
        assert post(base, "sqlite/flushTransaction", {})["code"] == 0
        # Compare all sibling IDs, content and metadata after each edit.
        original = post(base, "block/getBlockDOM", {"id": DOC})["data"]["dom"]
        current = rust("query", "block/getBlockDOM", {"id": DOC})["data"]["dom"]
        def normalize_dates(tree):
            # Keep each tag name and verify an actual Unix millisecond value.
            return re.sub(r'(?<=&quot;:)\d{13}(?=&#125;|,|})', "DATE", tree)
        equivalent(normalize_dates(current), normalize_dates(replace(original)),
                   endpoint + " tree", True)
        return native["id"]

    seed_dom = post(base, "block/getBlockDOM", {"id": BLOCK})["data"]["dom"]
    edit_block("update", seed_dom.replace("Seed text", "DOM 更新 · Seed text"), "dom", id=BLOCK)
    first = edit_block("prepend", "## 文档头", parentID=DOC)
    last = edit_block("append", "末尾", parentID=DOC)
    edit_block("update", "### 操作结束", id=last)
    edit_block("insert", f'**粗体** #原生标签# (({BLOCK} "静态"))', previousID=first, nextID=BLOCK)
    edit_block("insert", "一段\n\n二段", nextID=last)
    edit_block("insert", "父块定位", parentID=DOC)
    task_list = edit_block("append", "- [ ] 插入任务\n- [X] 已完成", parentID=DOC)
    tasks = post(base, "block/getBlockDOM", {"id": task_list})["data"]["dom"]
    task_item = re.findall(r'data-node-id="([^"]+)"', tasks)[1]
    edit_block("insert", "任务首行", parentID=task_item)
    edit_block("append", "任务末行", parentID=task_item)
    quote = edit_block("append", "> 原生引用", parentID=DOC)
    edit_block("prepend", "引述开头", parentID=quote)
    edit_block("append", "引述末尾", parentID=quote)
    edit_block("append", "```rust\nlet x = 1;\n```", parentID=DOC)
    edit_block("append", "$$\nx < 1\n$$", parentID=DOC)
    for n, op in enumerate(("append", "prepend", "insert")):
        assigned = f"2026102711100{n}-new000{n}"
        dom = seed_dom.replace(BLOCK, assigned).replace("Seed text", f"DOM {op}")
        edit_block(op, dom, "dom", **({"previousID": BLOCK} if op == "insert" else {"parentID": DOC}))

    # Check rejection envelopes for a locked conversion, missing position,
    # unsupported format and invalid ID without touching user data.
    for endpoint, body in [
        ("block/updateBlock", dict(id=BLOCK, dataType="markdown", data="# 不可转换", lockType=True)),
        ("block/insertBlock", dict(dataType="markdown", data="无位置")),
        ("block/appendBlock", dict(parentID=DOC, dataType="html", data="无效")),
        ("block/prependBlock", dict(parentID="invalid", dataType="markdown", data="无效")),
    ]:
        native = post(base, endpoint, body)
        local = rust("write", endpoint, replace(body))
        assert native["code"] == -1 and replace(native) == local, (endpoint, native, local)

    # The sole notebook has live documents and a hidden same-ID notebook document.
    write("notebook/closeNotebook", notebook=BOX)
    check_books()
    write("notebook/openNotebook", notebook=BOX)
    ready(base, BOX)
    check_books()
    write("notebook/renameNotebook", notebook=BOX, name="根文档联动")
    check_books()
    for props in (post(base, "attr/getBlockAttrs", {"id": BOX}), rust("query", "attr/getBlockAttrs", {"id": BOX})):
        assert props["data"]["title"] == "根文档联动", props
    dest = write("notebook/createNotebook", name="写入校验")["notebook"]["id"]
    write("notebook/renameNotebook", notebook=dest, name="第二本")
    write("notebook/closeNotebook", notebook=dest)
    write("notebook/openNotebook", notebook=dest)
    ready(base, dest)
    write("notebook/reorder", sourceIDs=[dest], targetID=BOX, position="before")
    check_books()
    write("notebook/reorder", sourceIDs=[dest], targetID=BOX, position="before")
    write("notebook/changeSortNotebook", notebooks=[BOX, dest])
    check_books()
    p = write("filetree/createDocWithMd", notebook=BOX, path="/Root", markdown="A & B")
    child = write("filetree/createDocWithMd", notebook=BOX, path="/Root/child", markdown="Child")
    write("filetree/renameDocByID", id=child, title="保留")
    write("filetree/renameDoc", notebook=BOX, path=f"/{p}.sy", title="Parent")
    compare("filetree/getHPathByID", id=child)
    write("attr/setBlockAttrs", id=child, attrs={"name": " First ", "alias": "a, b, a", "memo": "Hello <world>\n测试",
                                                "bookmark": "A & B", "custom-info": "A & B"})
    compare("attr/getBlockAttrs", id=child)
    write("attr/batchSetBlockAttrs", blockAttrs=[{"id": child, "attrs": {"name": None}},
                                                {"id": p, "attrs": {"bookmark": "A & B"}}])
    write("bookmark/renameBookmark", oldBookmark="A & B", newBookmark="Next")
    compare("attr/getBlockAttrs", id=child)
    compare("attr/getBlockAttrs", id=p)
    write("bookmark/removeBookmark", bookmark="Next")
    compare("attr/getBlockAttrs", id=child)
    write("filetree/moveDocsByID", fromIDs=[child], toID=dest)
    compare("filetree/getPathByID", id=child)
    write("filetree/moveDocs", fromPaths=[f"/{child}.sy"], toNotebook=BOX, toPath=f"/{p}.sy")
    compare("filetree/getPathByID", id=child)
    write("attr/setBlockAttrs", id=child, attrs={"bookmark": "交接"})
    for i in range(2):
        deleted = write("filetree/createDocWithMd", notebook=BOX, path=f"/disposable{i}", markdown="test")
        if i == 0:
            write("filetree/removeDocByID", id=deleted)
        else:
            write("filetree/removeDoc", notebook=BOX, path=f"/{deleted}.sy")
        compare("block/checkBlockExist", id=deleted)
    write("tag/reorderTag", label="Delta", target="Alpha", position="before")
    compare("tag/getTag", sort=6)
    write("tag/renameTag", oldLabel="Alpha", newLabel="Renamed")
    write("tag/previewTagRemoval", label="Beta")
    write("tag/removeTag", label="Beta")
    write("tag/removeTagWithCollections", label="Gamma", collections=[])
    write("tag/batchRemoveTag", labels=["Delta", "Epsilon"], collections=[])
    compare("tag/getTag", sort=6)
    write("search/findReplace", ids=[BLOCK], method=0, k="SEED", r="Replaced", replaceTypes={"text": True})
    compare("block/getRefText", id=BLOCK)
    assert called == set(json.loads(subprocess.check_output([cli, "write-routes"])))
    state.write_text(json.dumps(replace([dest, p, child])))
