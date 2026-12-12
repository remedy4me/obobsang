"""Go and CLI halves of tests/api_write.rs, in throwaway directories only."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

sys.dont_write_bytecode = True
from api_native import BOX, kernel_api, post
from notebook_compat import ready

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
        ready(base, box)
        assert post(base, "filetree/getHPathByID", {"id": kept})["data"] == "/Parent/保留"
        result = post(base, "attr/getBlockAttrs", {"id": kept})["data"]
        assert result["memo"] == "Hello <world>\n测试" and result["custom-info"] == "A & B", result
        assert result["bookmark"] == "交接", result
        assert post(base, "filetree/renameDocByID", {"id": kept, "title": "原版修改"})["code"] == 0
        assert post(base, "sqlite/flushTransaction", {})["code"] == 0
        assert post(base, "filetree/getHPathByID", {"id": kept})["data"] == "/Parent/原版修改"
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
    assert called == set(json.loads(subprocess.check_output([cli, "write-routes"])))
    state.write_text(json.dumps(replace([dest, p, child])))
