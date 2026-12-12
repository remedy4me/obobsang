"""Compare the renderer tree bridge with the SiYuan kernel using temporary data."""
from pathlib import Path
import json
import tempfile
import subprocess
import os
from api_native import kernel_api, post

BOOK = "20251229084023-rendert"
A = "20251229084023-rendera"
B = "20251229084023-renderb"
C = "20251229084023-renderc"
D = "20251229084023-renderd"

def scenario(call):
    results=[]
    def run(route, **body):
        result = call("filetree/" + route, body)
        results.append((route, result))
        return result["data"]
    def create(doc, title, parent=None):
        return run("createDocByParent", notebook=BOOK, parentID=parent, id=doc, title={"format":"plain", "text":title}, markdown="")
    args = dict(notebook=BOOK, purpose="document", id=A, title="")
    plan = run("planDocCreate", **args)
    run("createDocByParent", **plan["steps"][0])
    create(A, "")
    run("renameDoc", notebook=BOOK, path=f"/{A}.sy", title="一级 / A & B")
    create(B, "子文档", A)
    create(C, "待删")
    run("createDocByParent",notebook=BOOK,parentID=None,id=D,title={"format":"plain","text":"待删 2"},
        markdown="",listDocTree=True,sortTargetID=C,sortPosition="before")
    pair=dict(sourceIDs=[C],targetID=D,position="before",respectSort=True)
    run("reorderDocs",**pair,preview=True)
    run("reorderDocs",**pair,removeSorts=False)
    siblings=run("listDocTreeRange",notebook=BOOK,parentID="",offset=0)
    ids=[file["id"] for file in siblings["files"]]
    assert ids.index(C)+1==ids.index(D),ids
    run("listDocTreeRange", notebook=BOOK, parentID=A, offset=0)
    run("locateDocTreeItem", notebook=BOOK, id=B)
    run("getPathByID", id=B)
    run("moveDocs", toNotebook=BOOK, fromPaths=[f"/{A}/{B}.sy"], toPath="/")
    run("removeDocs", paths=[f"/{C}.sy", f"/{D}.sy"])
    run("listDocsByPath", notebook=BOOK, path="/")
    return results

def projection(route, result):
    # Host timestamps, raw serialized size and user-specific manual sort
    # ranks are intentionally not part of this comparison.
    if route in ("listDocsByPath","listDocTreeRange"):
        fields=("name","path","id","subFileCount","titleFormat","titleRevision","titleEmpty")
        return sorted(tuple(f.get(k) for k in fields) for f in result["data"]["files"])
    if route=="locateDocTreeItem":
        return [(s["id"], s["parentID"], s["path"],s["total"]) for s in result["data"]["steps"]]
    return result


def main():
    app=Path("../siyuanVIP/app").resolve()
    kernel=Path("../.siyuan-dev/SiYuan-Kernel").resolve()
    harness=Path(os.environ["CARGO_TARGET_DIR"])/"debug/examples/renderer_tree_interop"
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        for root in (folder/"workspace/data",folder/"source"):
            conf=root/BOOK/".siyuan/conf.json"
            conf.parent.mkdir(parents=True)
            conf.write_text(json.dumps(dict(name="文件树",sortMode=6,closed=False)))
        with kernel_api(folder, app, kernel) as base:
            def call(route, body):
                data=post(base,route,body)
                post(base,"sqlite/flushTransaction",{})
                return data
            native=scenario(call)
        exported=folder/"second/workspace/data"
        exported.parent.mkdir(parents=True)
        with subprocess.Popen([harness,folder/"source",exported], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, text=True) as proc:
            def bridge(route, body):
                print(json.dumps([route,body]), file=proc.stdin, flush=True)
                result=json.loads(proc.stdout.readline())
                if result["code"] and (result["data"] or {}).get("reason")!="documentIDConflict":
                    raise AssertionError((route,result))
                return result
            actual=scenario(bridge)
            proc.stdin.close()
            assert proc.wait(timeout=10)==0
        for (route,expected),(key,value) in zip(native,actual,strict=True):
            assert route==key and projection(route,expected)==projection(key,value), (route,expected,value)
        with kernel_api(folder/"second", app, kernel) as base:
            loaded=post(base,"filetree/listDocsByPath",{"notebook":BOOK,"path":"/"})
            assert projection("listDocsByPath",loaded)==projection(*native[-1]),loaded
        print("Renderer tree protocol and kernel export readback verified.")


if __name__ == "__main__":
    main()
