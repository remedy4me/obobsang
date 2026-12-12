"""Verify both copy modes against an isolated SiYuan kernel."""
import argparse
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]

def check_kernel(folder, app, kernel, ids, port):
    # tests/interop.py executes its scenarios on import. Use its loopback
    # protocol here with a temporary app, home and fresh kernel process.
    home, workspace = folder / "home", folder / "workspace"
    home.mkdir()
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", port))
        port = probe.getsockname()[1]
    base = f"http://127.0.0.1:{port}/api/"
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def post(endpoint, **values):
        request = urllib.request.Request(base + endpoint, json.dumps(values).encode(),
                                         {"Content-Type": "application/json"})
        with opener.open(request, timeout=10) as response:
            payload = json.load(response)
        if payload["code"] != 0:
            raise AssertionError(f"{endpoint}: {payload}")
        return payload["data"]

    with (folder / "kernel.log").open("wb") as log:
        process = subprocess.Popen(
            [kernel, "serve", "--mode=dev", "--fixed-port=false", f"--port={port}",
             f"--home-dir={home}", f"--workspace={workspace}", f"--wd={app}"],
            cwd=app, env=dict(os.environ, HOME=str(home)), stdout=log, stderr=subprocess.STDOUT)
        try:
            for _ in range(180):
                if process.poll() is not None:
                    raise RuntimeError("isolated SiYuan kernel stopped during startup")
                try:
                    if post("system/bootProgress")["progress"] == 100:
                        break
                except urllib.error.URLError:
                    pass
                time.sleep(0.5)
            else:
                raise TimeoutError("SiYuan did not finish booting")
            info = post("system/getWorkspaceInfo")
            if Path(info["workspaceDir"]).resolve() != workspace.resolve():
                raise RuntimeError("unexpected SiYuan workspace")
            check_documents(post, ids)
            print(f"SiYuan {info['siyuanVer']} read both copy modes and created new copies.")
        finally:
            process.terminate()
            try:
                process.wait(timeout=20)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


BOX = "20261027110000-book001"
PARENT = "20261027110100-doc0001"
CHILD = "20261027110200-child01"
P = "20261027110101-para001"
C = "20261027110201-para002"


def seed(source):
    book = source / BOX
    (book / ".siyuan").mkdir(parents=True)
    (book / ".siyuan/conf.json").write_text(json.dumps({"name":"副本测试","closed":False}))
    (book / ".siyuan/sort.json").write_text(json.dumps({PARENT:1,CHILD:1}))
    (book / PARENT).mkdir()
    for parent, doc, block, title, label, target in [
        (book, PARENT, P, "原始标题", "子段落", C),
        (book / PARENT, CHILD, C, "子文档", "父段落", P),
    ]:
        raw = {
            "ID":doc, "Spec":"2", "Type":"NodeDocument",
            "Properties":{"title":title,"id":doc,"type":"doc","updated":doc[:14]},
            "Children":[{"ID":block, "Type":"NodeParagraph",
                         "Properties":{"id":block,"updated":block[:14],"custom-riff-decks":"abc"},
                         "Children":[{"Type":"NodeText","Data":"引用 "},
                                     {"Type":"NodeTextMark","TextMarkType":"block-ref",
                                      "TextMarkBlockRefID":target,"TextMarkBlockRefSubtype":"s",
                                      "TextMarkTextContent":label}]}]
        }
        (parent / (doc+".sy")).write_text(json.dumps(raw,ensure_ascii=False))


def check_documents(post, ids):
    for name, item in ids.items():
        parent = {"child":PARENT,"sub":ids["tree"]["doc"]}.get(name)
        path = "/" + (parent+"/" if parent else "") + item["doc"] + ".sy"
        for key in ("doc","block"):
            assert post("block/getBlockInfo",id=item[key])["path"] == path
        assert post("attr/getBlockAttrs",id=item["doc"])["title"] == item["title"]
        target = {"single":C, "child":P, "parent":C,
                  "tree":ids["sub"]["block"], "sub":ids["tree"]["block"]}[name]
        assert target in post("block/getBlockKramdown",id=item["block"])["kramdown"]
        refs = post("block/getRefIDs",id=target)["refDefs"]
        assert any(r["refID"]==item["block"] and target in r["defIDs"] for r in refs)
    for endpoint, key in (("duplicateDoc","single"),("duplicateDocTree","tree")):
        data = post("filetree/"+endpoint,id=ids[key]["doc"])
        assert data["id"] not in [item["doc"] for item in ids.values()]
        assert data["path"] == "/"+data["id"]+".sy" and data["notebook"]==BOX, data
        assert post("attr/getBlockAttrs",id=data["id"])["title"].startswith(ids[key]["title"]+" (Duplicated ")


def files(root):
    return {f.relative_to(root):f.read_bytes() for f in root.rglob("*") if f.is_file()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app",type=Path,nargs="?",default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("kernel",type=Path,nargs="?",default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="obobsang-copy-") as tmp:
        folder=Path(tmp)
        seed(folder/"source")
        (folder/"workspace").mkdir()
        original=files(folder/"source")
        ids=json.loads(subprocess.check_output(["cargo","run","--offline","--locked","--no-default-features",
                    "--example","duplicate_interop","--",folder],cwd=ROOT))
        assert original==files(folder/"source")==files(folder/"snapshot")
        for name in ("single","tree"):
            doc=ids[name]["doc"]
            raw=json.loads((folder/"workspace/data"/BOX/(doc+".sy")).read_text())
            assert "custom-riff-decks" not in raw["Children"][0]["Properties"]
        app=folder/"app"
        for sub in ("appearance","stage","guide"):
            shutil.copytree(args.app/sub,app/sub)
        check_kernel(folder,app,args.kernel.resolve(),ids,0)


if __name__=="__main__":
    main()
