"""Compare document scope, headings, Chinese content, formulas and image references
with the native HTML endpoint. No file is loaded into a browser or executed.
"""
import argparse
import base64
from html.parser import HTMLParser
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
sys.dont_write_bytecode = True
from api_native import BOX, ROOT, kernel_api, post

DOC = "20261025000000-math004"
CHILD = "20261026000000-copy001"
IMAGE = "assets/scan-20261028000000-test001.png"
HEADING = "导出目录"
TITLE = "数学样本"
SUBTITLE = "附录示例"
TEXT = "附录的正文"


def seed(source):
    book = source / BOX
    (book / ".siyuan").mkdir(parents=True)
    (book / ".siyuan/conf.json").write_text(json.dumps({"name":"离线阅读","closed":False}))
    (book / DOC).mkdir()
    (source/"assets").mkdir()
    shutil.copyfile(ROOT/"tests/fixtures/ocr-eng.png", source/IMAGE)
    (source/"assets/unrelated.png").write_bytes(b"private unreferenced")
    raw = json.loads((ROOT/"tests/fixtures/math-import.sy").read_bytes())
    def block(kind, identity, nodes, **props):
        return {"Type":kind, "ID":identity, "Children":nodes,
                "Properties":{"id":identity,"updated":identity[:14]},**props}
    raw["Children"].insert(0,block("NodeHeading","20261025110000-head001",
                                  [{"Type":"NodeText","Data":HEADING}],HeadingLevel=1))
    raw["Children"].append(block("NodeParagraph","20261025110001-para001",[
        {"Type":"NodeImage","Data":"span","Children":[
            {"Type":"NodeBang"},{"Type":"NodeOpenBracket"},{"Type":"NodeLinkText","Data":"插图"},
            {"Type":"NodeCloseBracket"},{"Type":"NodeOpenParen"},{"Type":"NodeLinkDest","Data":IMAGE},
            {"Type":"NodeCloseParen"}]},
        {"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefSubtype":"s",
         "TextMarkBlockRefID":CHILD,"TextMarkTextContent":"查阅附录"}]))
    (book/(DOC+".sy")).write_text(json.dumps(raw,ensure_ascii=False))
    child = block("NodeDocument",CHILD,[block("NodeParagraph","20261026000001-copy002",
                    [{"Type":"NodeText","Data":TEXT}])],Spec="2")
    child["Properties"]["title"]=SUBTITLE
    (book/DOC/(CHILD+".sy")).write_text(json.dumps(child,ensure_ascii=False))


class Markup(HTMLParser):
    def __init__(self, data):
        super().__init__()
        self.elements=[]
        self.text=""
        self.feed(data)
        self.close()

    def handle_starttag(self, tag, attributes):
        self.elements.append((tag,dict(attributes)))

    def handle_data(self, text):
        self.text+=text


def check_output(path,tree):
    data=path.read_text()
    doc=Markup(data)
    tags=[t for t,_ in doc.elements]
    assert all(word in doc.text for word in (HEADING,TITLE,"普通文字 A < B & C > 0","粗斜体","查阅附录")), doc.text[-1000:]
    assert (TEXT in doc.text)==tree and (SUBTITLE in doc.text)==tree
    assert tags.count("article")==1+tree and tags.count("math")==2 and "mfrac" in tags, data[-1600:]
    assert "strong" in tags and "nav" in tags and "h2" in tags and "@media print" in data
    assert {a["display"] for t,a in doc.elements if t=="math"}=={"inline","block"}
    ids={a["id"] for _,a in doc.elements if "id" in a}
    links=[a["href"] for _,a in doc.elements if "href" in a]
    assert all(v.startswith("#") and v[1:] in ids for v in links)
    assert not set(tags).intersection({"iframe","script","object","embed","form","link"})
    assert not any(k.startswith("on") for _,a in doc.elements for k in a)
    css=data.split("<style>",1)[1].split("</style>",1)[0]
    digest=base64.b64encode(hashlib.sha256(css.encode()).digest()).decode()
    assert f"style-src 'sha256-{digest}'" in data and "unsafe-inline" not in data
    assert "default-src 'none'" in data and "assets/" not in data
    sources=[a["src"] for _,a in doc.elements if "src" in a]
    assert len(sources)==int(tree)
    if tree:
        assert sources[0].startswith("data:image/png;base64,")
        assert base64.b64decode(sources[0].split(",",1)[1],validate=True).startswith(b"\x89PNG")
        child = [a["id"] for t,a in doc.elements if t=="article"][1]
        assert links.count("#"+child)>=2
    return doc


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app",type=Path,default=ROOT.parent/"siyuanVIP/app")
    parser.add_argument("--kernel",type=Path,default=ROOT.parent/".siyuan-dev/SiYuan-Kernel")
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="web-export-") as temp:
        root=Path(temp)
        seed(root/"source")
        shutil.copytree(root/"source",root/"workspace/data")
        subprocess.run(["cargo","run","--offline","--locked","--no-default-features","--example",
                        "web_export_interop","--",root],cwd=ROOT,check=True)
        with kernel_api(root,args.app,args.kernel.resolve()) as base:
            # Source checkouts can omit the built export JS. The kernel only
            # copies this directory. We compare DOM, never load its resources.
            (root/"app/stage/build/export").mkdir(parents=True,exist_ok=True)
            for tree in (False,True):
                exported,=(root/("tree" if tree else "single")).glob("*.html")
                check_output(exported,tree)
                payload=post(base,"export/exportHTML",{"id":DOC,"pdf":False,"merge":tree,"addTitle":True})
                assert payload["code"]==0,payload
                result=payload["data"]
                native=Markup(result["content"])
                assert all(word in native.text for word in (HEADING,TITLE,"普通文字","粗斜体")),native.text[:500]
                # Native default block-reference mode pulls referenced content into
                # footnotes even without merge. Offline exports intentionally omit it.
                assert TEXT in native.text and SUBTITLE in native.text
                assert any(tag=="li" for tag,_ in native.elements)==(not tree)
                assert IMAGE in result["content"]
                assert "frac" in result["content"]
                print("Native and offline HTML verified", "tree" if tree else "single")


if __name__=="__main__":
    main()
