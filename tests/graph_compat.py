"""Disposable Go kernel, Rust HTTP and CLI differential checks for graph navigation."""
from api_native import (ROOT, BOX, DOC, CHILD, P1, reader_blocks, SIBLING, P2, H1, H2, HIDDEN, CP, MISSING,
                        differences, kernel_api, post, query, rust_api, seed)
from pathlib import Path
import json
import re
import os
import tempfile
import subprocess

LIST="ref/getBacklink2"
GLOBAL="ref/getGlobalBacklinks"

def cases():
    ref="search/searchRefBlock"
    base={"id":P1,"rootID":DOC,"beforeLen":12,"reqId":"abc"}
    for k in ("","子文档","父文档","第一节","来源 段落","段落","A & B","别名","折叠","隐藏","嵌套","文档",
              "样本","命名","起始","开发","周报 / 计划","失效候选",P2,"siyuan://blocks/"+P2,"(("+P2+"))"):
        yield ref,dict(base,k=k)
    for k in ("子文档","父文档","周报 / 计划"," 样本10 ","重名标题"):
        yield ref,dict(base,k=k,exactDocTitle=True)
    for fields in ({},{"id":P1},{"id":2,"rootID":DOC},{"id":P1,"rootID":DOC,"k":"x"},
                   dict(base,k="子文档",isSquareBrackets=True),dict(base,k="子文档",isDatabase=True),
                   dict(base,k="段落",beforeLen="2"),dict(base,k="x",exactDocTitle=2),dict(base,k="开发",id=MISSING)):
        yield ref,fields
    for conf in ({},{"dailyNote":True},{"type":{"heading":True}},{"type":{"paragraph":True,"heading":True}},
                 {"dailyNote":True,"type":{"paragraph":True},"minRefs":1,"d3":{"arrow":False}},
                 {"type":{"list":True,"listItem":True}}, {"type":{"tag":True}}):
        yield "graph/getGraph",{"conf":conf,"reqId":7}
        for key in (DOC,H1,P2,CHILD,MISSING):
            yield "graph/getLocalGraph",{"id":key,"conf":conf,"reqId":"test"}
    for k in (DOC, "父", "来源", "命名", "子", "样本", "不存在", "第一节", "样本 10", "#开发#"):
        yield "graph/getGraph",{"conf":{"dailyNote":True,"type":{"paragraph":True,"heading":True}},"k":k}
    for conf in (None, 123, {"dailyNote":1},{"d3":{"nodeSize":"x"}},{"type":{"paragraph":"x"}}):
        yield "graph/getGraph",{"conf":conf}
    for fields in ({},{"id":"  "},{"id":3},{"id":DOC,"k":2},{"id":DOC}):
        yield "graph/getLocalGraph",fields
    for key in (P2,H1,H2,DOC,CHILD,SIBLING,MISSING):
        for children in (True,False):
            yield LIST,dict(id=key,k="",mk="",containChildren=children)
            yield GLOBAL,dict(id=key,sort=1,containChildren=children)
    for fields in ({},{"includeBacklinks":False},{"includeMentions":False},{"sort":"1","mSort":"5"},
                   {"k":"子"},{"k":"A & B"},{"k":"nothing"},{"mk":"开发"},{"mk":"nothing"},
                   {"k":"不存在 子文档"},{"sourceFilter":{"dailyNote":"only"}},
                   {"sourceFilter":{"dailyNote":"exclude"}},{"sourceFilter":{"excludedNotebookIDs":[BOX]}},
                   {"sourceFilter":{"excludedRefDefIDs":[P2]}},{"sourceFilter":{"excludeSelf":True}},
                   {"knownRevision":"stale"},{"includeBacklinks":"x"},{"sort":1},{"containChildren":0}):
        yield LIST,dict({"id":DOC,"k":"","mk":""},**fields)
    for fields in ({},{"id":DOC},{"id":12},{"id":DOC,"k":""}):
        yield LIST,fields
    for fields in ({"sort":2},{"sort":3},{"offset":99},{"anchorID":CP},{"snapshot":"stale"},
                   {"keyword":"引用"},{"keyword":"nothing"},{"id":"bad"},{"sort":"1"},
                   {"keyword":2},{"offset":True},{"snapshot":1},{"anchorID":[]},{"keyword":None}):
        yield GLOBAL,dict({"id":DOC,"sort":1,"containChildren":True},**fields)


def seed_extra(data):
    path=data/BOX/(SIBLING+".sy")
    doc=json.loads(path.read_text())
    doc["Children"][0]["Children"][0]["Data"]="父文档 开发进度"
    doc["Properties"]["tags"]="开发,开发/项目"
    doc["Children"][0]["Children"].append({"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":"开发/工具"})
    path.write_text(json.dumps(doc,ensure_ascii=False))


def normalize(endpoint,result):
    if endpoint==GLOBAL and result["code"]==0 and not result["data"]["expired"]:
        if not re.fullmatch("[0-9a-f]{48}",result["data"]["snapshot"]):
            raise AssertionError(result)
        result["data"]["snapshot"]="<opaque>"


def main():
    target=Path(os.environ.get("CARGO_TARGET_DIR", ROOT/"target"))/"debug"
    cli=target/"obobsang-cli"
    with tempfile.TemporaryDirectory(prefix="obobsang-graph-") as tmp:
        folder=Path(tmp)
        data,db=folder/"workspace/data",folder/"test.sqlite"
        seed(data)
        seed_extra(data)
        sources={p:p.read_bytes() for p in data.rglob("*.sy")}
        subprocess.run([target/"examples/api_fixture",data,db],check=True)
        failed=0
        with kernel_api(folder,ROOT.parent/"siyuanVIP/app",ROOT.parent/".siyuan-dev/SiYuan-Kernel") as base,rust_api(cli,db) as request:
            for i,(endpoint,body) in enumerate(cases(),1):
                native=post(base,endpoint,body)
                if endpoint=="search/searchRefBlock" and native["code"]==0:
                    reader_blocks(native["data"].get("blocks", []))
                actual=request(endpoint,body)
                local=query(cli,db,endpoint,body)
                for result in (native,actual,local):
                    normalize(endpoint,result)
                issues=list(differences(native,actual))+list(differences(actual,local,"HTTP"))
                if issues:
                    failed+=1
                    print(endpoint,body,*(x[:165] for x in issues[:3]))
            assert all(p.read_bytes()==raw for p,raw in sources.items())
        print(f"Graph navigation: {i} requests, {failed} mismatches (Go vs HTTP vs CLI)")
        return int(failed!=0)

if __name__=="__main__":
    raise SystemExit(main())
