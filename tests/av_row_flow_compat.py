"""Verify live filtered additions and detached row changes in isolated SiYuan workspaces."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode=True
from av_filter_compat import (AV, AVFILE, TABLE, GALLERY, TB, GB, ROOT, FIRST, SECOND, THIRD,
                              leaf, combine, legacy_fixture, api, kernel_api, render)
from av_date_compat import DATE, fixed, relative
from av_option_compat import transaction, compare, raw

def stage(data, app):
    legacy_fixture(data,app)
    d=raw(data)
    d["keyValues"].append({"key":dict(type="date",name="日期",id=DATE)})
    d["keyIDs"]=[f["key"]["id"] for f in d["keyValues"]]
    for v in d["views"]:
        v["filters"]=[]
        k=v["type"]
        v[k]["columns" if k=="table" else "fields"].append({"id":DATE})
    (data/AVFILE).write_text(json.dumps(d,ensure_ascii=False),encoding="utf-8")

def cases():
    pending=leaf("select","=",["待审核"])
    award=leaf("mSelect","Contains",["获奖","科幻"])
    pending["value"]["mSelect"][0]["color"]="3"
    for item,color in zip(award["value"]["mSelect"],["4","1"]):
        item["color"]=color
    conflict=combine("and",leaf("number",">",9),leaf("number","<",2))
    tests=[
        ("simple",combine("and",pending,award,leaf("number",">",2.25),leaf("text","Starts with","ABC"),
            leaf("checkbox","Is true",True),leaf("url","=", "https://example.org"),
            leaf("phone","Ends with","456"),leaf("email","Contains","test"))),
        ("fallback",combine("or",conflict,combine("and",pending,leaf("number","<",8)))),
        ("conflict",combine("and",pending,conflict)),
        ("date",fixed(">","2026-03-08T00:00")),
        ("range",fixed("Is between","2026-03-07","2026-03-10")),
        ("relative",relative(0,0)),
        ("zero",combine("and",leaf("number","Is not empty"),leaf("checkbox","Is false",False))),
        ("title",leaf("block","Contains","原版覆盖")),
        ("gallery",combine("or",award,pending)),
    ]
    return [dict(name=name,view=GALLERY if name=="gallery" else TABLE,title="新增 "+name,filters=[expr]) for name,expr in tests]

def rows(data,view):
    return next(v["itemIds"] for v in raw(data)["views"] if v["id"]==view)

def project(data,row):
    result={}
    for f in raw(data)["keyValues"]:
        kind=f["key"]["type"]
        cell=next((c for c in f.get("values") or [] if c["blockID"]==row),None)
        if not cell:
            continue
        if kind in ["select","mSelect"]:
            if cell.get("mSelect"):
                result[kind]=cell["mSelect"]
        elif kind=="number":
            if cell["number"]["isNotEmpty"]:
                result[kind]=cell["number"]["content"]
        elif kind=="checkbox":
            result[kind]=cell["checkbox"]["checked"]
        elif kind=="date":
            result[kind]=[cell["date"]["content"],cell["date"]["isNotTime"]]
        elif kind in ["block","text","url","phone","email"] and cell[kind]["content"]:
            result[kind]=cell[kind]["content"]
    return result

def rust(tmp,*extra):
    return json.loads(subprocess.check_output(["cargo","run","--offline","--locked","--no-default-features",
        "--example","av_row_flow_interop","--",tmp,*extra],cwd=ROOT))

def filters(base,block,rules):
    api(base,"av/setAttrViewFilters",avID=AV,blockID=block,data=rules)

def run(tmp,app,kernel):
    data=tmp/"workspace/data"
    stage(data,app)
    tests=cases()
    (tmp/"cases.json").write_text(json.dumps(tests,ensure_ascii=False),encoding="utf-8")
    native=[]
    with kernel_api(tmp,app,kernel) as base:
        version=api(base,"system/getWorkspaceInfo")["siyuanVer"]
        filters(base,TB,[])
        filters(base,GB,[])
        shutil.copytree(data,tmp/"source")
        for i,case in enumerate(tests):
            view=case["view"]
            block=TB if view==TABLE else GB
            filters(base,block,case["filters"])
            row=f"20261215103000-row{i:04}"
            previous=rows(data,view)[-1]
            api(base,"av/addAttributeViewBlocks",avID=AV,blockID=block,viewID=view,previousID=previous,
                srcs=[dict(id=row,itemID=row,isDetached=True,content=case["title"])])
            items=render(base,block,view)["view"]["rows" if view==TABLE else "cards"]
            native.append(dict(name=case["name"],values=project(data,row),visible=any(v["id"]==row for v in items)))
    local=rust(tmp)
    added=tmp/"added"
    out=tmp/"export"
    assert (tmp/"snapshot"/AVFILE).read_bytes()==(tmp/"source"/AVFILE).read_bytes()
    for orig,item in zip(native,local["states"],strict=True):
        actual=project(added,item["id"])
        if orig["name"]=="title":
            assert actual["block"]=="新增 title" and not item["visible"]
            assert orig["values"]["block"]=="原版覆盖" and orig["visible"]
            orig["rust"]=dict(values=actual,visible=item["visible"])
        else:
            compare(orig["name"],orig["values"],actual)
            assert orig["visible"]==item["visible"],orig
    source=local["states"][0]["id"]
    removed=local["states"][1]["id"]
    copied=local["copy"]
    compare("copy",project(added,source),project(out,copied))
    assert rows(out,TABLE)[0]==copied and rows(out,GALLERY)[0]==SECOND
    assert rows(out,GALLERY).index(copied)==rows(out,GALLERY).index(source)+1
    for view in [TABLE,GALLERY]:
        assert removed not in rows(out,view)
    reopen=tmp/"reopen"
    data=reopen/"workspace/data"
    shutil.copytree(out,data)
    with kernel_api(reopen,app,kernel) as base:
        for view,block,key in [(TABLE,TB,"rows"),(GALLERY,GB,"cards")]:
            compare("order",rows(out,view),[r["id"] for r in render(base,block,view)["view"][key]])
        op=dict(action="sortAttrViewRow",avID=AV,blockID=TB,viewID=TABLE,id=copied,previousID=FIRST)
        transaction(base,[(op,dict(op,previousID=""))])
        moved=rows(data,TABLE)
        assert moved.index(copied)==moved.index(FIRST)+1
        api(base,"av/removeAttributeViewBlocks",avID=AV,srcIDs=[copied])
        expected=[r["id"] for r in render(base,TB,TABLE)["view"]["rows"]]
        assert copied not in expected
        shutil.copytree(data,reopen/"source")
    compare("kernel edited then Rust reopened",expected,rust(reopen,"read"))
    return dict(version=version,cases=native,copy=True,reorder=True,remove=True,reimport=True)

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--app",type=Path,default=ROOT.parent/"siyuanVIP/app")
    p.add_argument("--kernel",type=Path,default=ROOT.parent/".siyuan-dev/SiYuan-Kernel")
    p.add_argument("--report",type=Path)
    args=p.parse_args()
    os.environ["TZ"]="America/New_York"
    time.tzset()
    with tempfile.TemporaryDirectory() as root:
        result=run(Path(root),args.app.resolve(),args.kernel.resolve())
    if args.report:
        with args.report.open("x",encoding="utf-8") as stream:
            json.dump(result,stream,indent=2,ensure_ascii=False)
            stream.write("\n")
    print("Verified",len(result["cases"]),"native insertions plus copy, reorder, remove and reimport")
