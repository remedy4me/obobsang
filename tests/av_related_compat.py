"""Test native relation, rollup and nested view filters against a temporary kernel."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode=True
from av_rollup_compat import fixture, set_language
from av_group_compat import ROOT, AVFILE, FIRST, SECOND, THIRD, api, kernel_api
from av_option_links import (AUTHORS, AUTHORS_BLOCK, BOOKS_REL, AUTHOR_FILE, author_data, author_rows,
                             copy_pair, field_data)
from av_option_compat import compare
from av_filter_compat import combine

def seed(data,app):
    fields=fixture(data,app)
    authors=author_data(data)
    primary=authors["keyValues"][0]
    for i in (1,2):
        row=f"20261213110000-empty0{i}"
        primary["values"].append(dict(id=f"20261213110100-empty0{i}",blockID=row,keyID=primary["key"]["id"],
            type="block",isDetached=True,block=dict(id=row,content=f"未关联 {i}")))
        authors["views"][0]["table"]["rowIds"].append(row)
        if i==1:
            field_data(authors,BOOKS_REL)["values"].append(dict(id="20261213110200-empty01",keyID=BOOKS_REL,
                blockID=row,type="relation",relation=dict(blockIDs=[],contents=None)))
    (data/AUTHOR_FILE).write_text(json.dumps(authors,ensure_ascii=False),encoding="utf-8")
    return fields

def cases(fields):
    def relation(op,*values):
        value=dict(type="relation")
        if values:
            value["relation"]=dict(blockIDs=list(values),contents=[])
        return dict(column=BOOKS_REL,operator=op,value=value)
    def roll(name,op,q,inner,**kwargs):
        rule=dict(column=fields[name],operator=op,value=dict(type="rollup",rollup=dict(contents=[inner])),**kwargs)
        if q:
            rule["quantifier"]=q
        return rule
    def number(amount):
        return dict(type="number",number=dict(content=amount,isNotEmpty=True,format="",formattedContent=""))
    exact=relation("Contains any item",FIRST,THIRD)
    yield [exact]
    yield [relation("Does not contain any item",FIRST,THIRD)]
    yield [relation("Contains","海底")]
    yield [relation("Does not contains","三体")]
    for op in ["Is empty","Is not empty"]:
        yield [relation(op)]
    for q in ["Any","All","None",""]:
        for name in ["number/Original","number/Sum","currency/Original","text/Original"]:
            for op in ["Is empty","Is not empty"]:
                yield [roll(name,op,q,dict(type="text" if name.startswith("text") else "number"))]
        for name in ["number/Original","number/Sum","filtered/Count all","number/Average","currency/Original"]:
            yield [roll(name,">",q,number(0.15))]
        yield [roll("text/Original","Contains",q,dict(type="text",text=dict(content="a")))]
        yield [roll("check/Original","=",q,dict(type="checkbox",checkbox=dict(checked=False)))]
        yield [roll("date/Original",">",q,dict(type="date",date=dict(content=1767312000000,isNotTime=True,isNotEmpty=True,content2=0,isNotEmpty2=False,hasEndDate=False,formattedContent="")))]
        yield [roll("date/Original","Is between",q,dict(type="date"),dateEndpoint="end",
                    relativeDate=dict(direction=-1,count=8,unit=3),relativeDate2=dict(direction=1,count=8,unit=3))]
        yield [roll("check/Checked",">",q,number(0))]
        yield [roll("check/Unchecked",">",q,number(0))]
        yield [roll("filtered/Sum","=",q,number(0.3))]
    for op in ["Count values","Count empty","Count not empty","Count unique values","Median","Min","Max"]:
        yield [roll("number/"+op,">=", "Any",number(0.2))]
    yield [combine("or",relation("Is empty"),combine("and",exact,roll("number/Sum",">","Any",number(0.3))))]

def state(base,data):
    return dict(rows=[row["id"] for row in author_rows(base)],rules=author_data(data)["views"][0]["filters"])

def rust(tmp,requests):
    (tmp/"cases.json").write_text(json.dumps(requests),encoding="utf-8")
    return json.loads(subprocess.check_output(["cargo","run","--offline","--locked","--no-default-features",
        "--example","av_related_interop","--",tmp],cwd=ROOT))

def run(tmp,app,kernel):
    data=tmp/"workspace/data"
    fields=seed(data,app)
    requests=list(cases(fields))
    set_language(tmp)
    with kernel_api(tmp,app,kernel) as base:
        version=api(base,"system/getWorkspaceInfo")["siyuanVer"]
        all_rows=author_rows(base)
        assert len(all_rows)==4
        results=[]
        for rules in requests:
            api(base,"av/setAttrViewFilters",avID=AUTHORS,blockID=AUTHORS_BLOCK,data=rules)
            results.append(state(base,data))
            if len(results)==1:
                copy_pair(data,tmp/"source",False)
    local=rust(tmp,requests[1:])
    assert len(local)==len(results)
    for i,(native,actual) in enumerate(zip(results,local)):
        compare(str(i)+" "+str(requests[i]),native,actual)
    for path in [AUTHOR_FILE,AVFILE]:
        assert (tmp/"source"/path).read_bytes()==(tmp/"snapshot"/path).read_bytes()
    assert (tmp/"source"/AVFILE).read_bytes()==(tmp/"export"/AVFILE).read_bytes()
    original=author_data(tmp/"source")
    original["views"][0]["filters"]=results[-1]["rules"]
    compare("only filters changed",original,author_data(tmp/"export"))
    reopen=tmp/"reopen"
    data=reopen/"workspace/data"
    copy_pair(tmp/"export",data,False)
    set_language(reopen)
    with kernel_api(reopen,app,kernel) as base:
        compare("reopen",results[-1],state(base,data))
        api(base,"av/setAttrViewFilters",avID=AUTHORS,blockID=AUTHORS_BLOCK,data=requests[1])
        copy_pair(data,reopen/"source",False)
        compare("reimport",state(base,data),rust(reopen,[])[0])
    return dict(version=version,cases=len(results),rows=[item["id"] for item in all_rows],
                matches=[dict(field=req[0].get("column"),op=req[0].get("operator"),q=req[0].get("quantifier"),
                              rows=sample["rows"]) for req,sample in zip(requests,results)],final=results[-1])

if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app",type=Path,default=ROOT.parent/"siyuanVIP/app")
    parser.add_argument("--kernel",type=Path,default=ROOT.parent/".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--report",type=Path)
    args=parser.parse_args()
    os.environ["TZ"]="UTC"
    time.tzset()
    with tempfile.TemporaryDirectory() as tmp:
        report=run(Path(tmp),args.app.resolve(),args.kernel.resolve())
    if args.report:
        with args.report.open("x",encoding="utf-8") as stream:
            json.dump(report,stream,ensure_ascii=False,indent=2)
            stream.write("\n")
    print("Verified",report["cases"],"relation and rollup filters, native reopen and reimport")
