"""Compare synthetic Markdown imports and exports with a disposable kernel."""
import argparse
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import urllib.request
import zipfile
sys.dont_write_bytecode=True
from api_native import ROOT, BOX, kernel_api
from notebook_compat import api, ready

MAIN = "Paper"
DATA = b"Only this file belongs to the article."
def seed(folder):
    (folder / MAIN).mkdir(parents=True)
    (folder / "files").mkdir()
    (folder / "Paper.md").write_text(
        "[详情](Paper/Part.md) · [[Paper/Part#Notes|标题]]\n\n[参考](files/read%20me.txt)\n")
    (folder / "Paper/Part.md").write_text("# Notes\n\n[上页](../Paper.md)\n")
    (folder / "files/read me.txt").write_bytes(DATA)
    (folder / "files/private.txt").write_bytes(b"not linked")

def run(folder, app, kernel):
    source=folder/"source"
    seed(source)
    before={p:p.read_bytes() for p in source.rglob("*") if p.is_file()}
    cargo=["cargo","run","--offline","--locked","--no-default-features","--example","md_tree","--"]
    def rust(*args):
        return json.loads(subprocess.check_output([*cargo,*args],cwd=ROOT,text=True))
    archive=folder/"out.zip"
    native=folder/"native"
    data=native/"workspace/data"
    box=data/BOX
    (box/".siyuan").mkdir(parents=True)
    (box/".siyuan/conf.json").write_text('{"name":"Incoming","closed":false,"encrypted":false}')
    manifest=rust(source,archive,folder/"rust")
    assert len(manifest["input"]["files"])==1 and manifest["input"]["links"]==3,manifest
    imported=native/"workspace/Article"
    with zipfile.ZipFile(archive) as z:
        assert sorted(z.namelist())==["Paper.md","Paper/Part.md","assets/file-0001.txt"]
        assert z.read("assets/file-0001.txt")==DATA
        z.extractall(imported)
    with kernel_api(native,app,kernel) as base:
        ready(base,BOX)
        api(base,"import/importStdMd",notebook=BOX,toPath="/",localPath=str(imported),skipRoot=True)
        docs={d["Properties"]["title"]:d for f in box.rglob("*.sy") for d in [json.loads(f.read_text())]}
        assert set(docs)=={"Paper","Part"},docs
        root,child=docs["Paper"],docs["Part"]
        assert (box/root["ID"]/(child["ID"]+".sy")).is_file()
        assert child["ID"] in str(root["Children"]) and root["ID"] in str(child["Children"]),(root,child)
        assert any(f.read_bytes()==DATA for f in (data/"assets").glob("*.txt"))
        assert not api(base,"asset/getMissingAssets")
        response=api(base,"export/exportMd",id=root["ID"])
        assert response["zip"].startswith("/export/"),response
        client=urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with client.open(base.removesuffix("api/")+response["zip"].lstrip("/"),timeout=15) as result:
            payload=result.read(2**20)
    recovered=folder/"recovered"
    with zipfile.ZipFile(io.BytesIO(payload)) as z:
        assert len(z.namelist())>=3
        for item in z.infolist():
            assert not Path(item.filename).is_absolute() and ".." not in Path(item.filename).parts and item.file_size<1024*1024

        z.extractall(recovered)
    recovered_manifest=rust(recovered,folder/"again.zip")
    plan=recovered_manifest["input"]
    assert len(plan["pages"])==2 and len(plan["files"])==1 and plan["links"]==3 and not plan["omitted"],plan
    with zipfile.ZipFile(folder/"again.zip") as z:
        assert z.read("assets/file-0001.txt")==DATA
        assert b"Paper/Part.md#Notes" in z.read("Paper.md")
    print("Markdown tree, attachments, relative paths and native heading anchors verified.")
    assert {p:p.read_bytes() for p in source.rglob("*") if p.is_file()}==before

if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app",type=Path,default=ROOT.parent/"siyuanVIP/app")
    parser.add_argument("--kernel",type=Path,default=ROOT.parent/".siyuan-dev/SiYuan-Kernel")
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="md-tree-") as tmp:
        run(Path(tmp),args.app,args.kernel.resolve())
