"""Companion to the ignored test in notebook_lifecycle.rs. Disposable kernel only."""
import json
import os
from pathlib import Path
import sys

sys.dont_write_bytecode = True
from api_native import BOX, kernel_api
from notebook_compat import api, configs, create, ready

folder = Path(sys.argv[1]).resolve()
mode = sys.argv[2]
data = folder / "workspace/data"
state = folder.parent / "ids.json"
if mode == "seed":
    conf = data / BOX / ".siyuan/conf.json"
    conf.parent.mkdir(parents=True)
    conf.write_text(json.dumps({"name": "Seed", "sort": 1, "closed": False, "icon": "1f4da"}))
else:
    assert mode == "verify"
    other, doc, third = json.loads(state.read_text())
    assert configs(data)[BOX]["closed"] and not configs(data)[other]["closed"]

with kernel_api(folder, Path(os.environ["OBOBSANG_BOOK_APP"]).resolve(),
                Path(os.environ["OBOBSANG_BOOK_KERNEL"]).resolve()) as base:
    if mode == "seed":
        other = create(base, "Study")["id"]
        third = create(base, "Archive")["id"]
        ready(base, other)
        doc = api(base, "filetree/createDocWithMd", notebook=other, path="/Sun", markdown="SUN")
        api(base, "sqlite/flushTransaction")
        api(base, "notebook/changeSortNotebook", notebooks=[BOX, other, third])
        api(base, "notebook/closeNotebook", notebook=other)
        state.write_text(json.dumps([other, doc, third]))
        expected = [(BOX, 1, False), (other, 2, True), (third, 3, False)]
    else:
        expected = [(other, 1, False), (BOX, 2, True), (third, 3, False)]
    books = api(base, "notebook/lsNotebooks")["notebooks"]
    actual = [(b["id"], b["sort"], b["closed"]) for b in books]
    assert actual == expected, (actual, expected)
    for book, sort, closed in expected:
        conf = api(base, "notebook/getNotebookConf", notebook=book)["conf"]
        assert conf["sort"] == sort and conf["closed"] == closed
    if mode == "verify":
        ready(base, other)
        assert api(base, "filetree/getHPathByID", id=doc) == "/Sun"
        api(base, "notebook/openNotebook", notebook=BOX)
        assert ready(base, BOX)["icon"] == "1f4da"
        api(base, "notebook/reorder", sourceIDs=[BOX], targetID=other, position="before")
        assert [b["id"] for b in api(base, "notebook/lsNotebooks")["notebooks"]] == [BOX, other, third]
