"""Compare a disposable BlockDOM workspace with an original SiYuan kernel."""
from pathlib import Path
import json
from dom_tokens import DOM
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from api_native import BOX, ROOT, MISSING, kernel_api, post


def key(i):
    return f"2026122014{i:04d}-bdom{i:03d}"


def block(i, kind, *parts, **attrs):
    return {"ID": key(i), "Type": "Node" + kind,
            "Properties": {"id": key(i), "updated": key(i)[:14]},
            "Children": [{"Type": "NodeText", "Data": part} if isinstance(part, str) else part for part in parts],
            **attrs}


def mark(kind, text="", **attrs):
    result = {"Type": "NodeTextMark", "TextMarkType": kind, **attrs}
    if text:
        result["TextMarkTextContent"] = text
    return result


def source():
    heading = block(1,"Heading","第 1 章",HeadingLevel=2)
    heading["Properties"].update({"name": "章", "alias":"A,B", "bookmark":"星标", "memo":"备注", "custom-key":"值"})
    bullet = {"BulletChar":45, "Marker":"LQ=="}
    ordered = {"Typ":1,"Num":3,"Delimiter":46,"Marker":"My4="}
    task = dict(bullet, Typ=3)
    root = block(0,"Document",
        heading,
        block(2,"Paragraph",'中文 A < B & "C"\'\n换行 ',mark("strong em","甲 &amp; 乙"),
            mark("u","下划线"),mark("s","删除"),mark("mark","高亮"),mark("code","x &lt; y"),
            mark("tag","标签"), mark("a","网站",TextMarkAHref="https://example.org/?a=1&amp;b=2",TextMarkATitle="链接"),
            mark("block-ref","第一章",TextMarkBlockRefID=key(1),TextMarkBlockRefSubtype="s"),
            mark("inline-math",TextMarkInlineMathContent="x &lt; 2")),
        block(3,"Paragraph","前",{"Type":"NodeBr","Data":"<br />"},"中",{"Type":"NodeSoftBreak"},"下",{"Type":"NodeHardBreak"},"后"),
        block(4,"MathBlock",{"Type":"NodeMathBlockOpenMarker"},{"Type":"NodeMathBlockContent","Data":"x < 2\n\\alpha & b"},{"Type":"NodeMathBlockCloseMarker"}),
        block(5,"CodeBlock",{"Type":"NodeCodeBlockFenceOpenMarker","Data":"```","CodeBlockFenceLen":3},
              {"Type":"NodeCodeBlockFenceInfoMarker","CodeBlockInfo":"cnVzdA=="},
              {"Type":"NodeCodeBlockCode","Data":"if x < y {\n    go(\"&\");\n}"},
              {"Type":"NodeCodeBlockFenceCloseMarker","Data":"```","CodeBlockFenceLen":3},IsFencedCodeBlock=True),
        block(6,"Blockquote",{"Type":"NodeBlockquoteMarker","Data":">"},block(7,"Paragraph","引用")),
        block(8,"List",block(9,"ListItem",block(10,"Paragraph","无序"),ListData=bullet),ListData=bullet),
        block(11,"List",block(12,"ListItem",block(13,"Paragraph","有序"),ListData=ordered),ListData=ordered),
        block(14,"List",block(15,"ListItem",{"Type":"NodeTaskListItemMarker","TaskListItemChecked":True,"Data":"[X]"},
              block(16,"Paragraph","任务"),ListData=dict(task,Checked=True)),ListData=task),
        block(17,"Paragraph",mark("block-ref","原锚",TextMarkBlockRefID=key(7),TextMarkBlockRefSubtype="d")),
        block(18,"Paragraph"),
        block(20,"ThematicBreak"),
        block(21,"Paragraph",mark("kbd","X"),mark("sup","上"),mark("sub","下"),
              mark("tag","甲"),mark("tag","乙"),mark("strong","格式",Properties={"style":"color: var(--b3-font-color1);"}),
              {"Type":"NodeKramdownSpanIAL","Data":'{: style="color: var(--b3-font-color1);"}'}),
        block(22,"Heading","折叠标题",HeadingLevel=3),
        block(23,"Paragraph","折叠段落"),
        Spec="2")
    root["Children"][-2]["Properties"]["fold"]="1"
    root["Properties"]["title"]="BlockDOM 测试"
    return root


def seed(data):
    conf = data / BOX / ".siyuan"
    conf.mkdir(parents=True)
    (conf / "conf.json").write_text(json.dumps({"name": "BlockDOM", "closed":False}))
    doc = data / BOX / (key(0)+".sy")
    doc.write_text(json.dumps(source(), ensure_ascii=False))
    return doc


def equivalent(actual, expected, context, ignore_updated=False):
    if actual == expected:
        return
    if isinstance(actual, str) and isinstance(expected, str) and expected.startswith("<div "):
        from itertools import zip_longest
        for a,b in zip_longest(DOM(actual,ignore_updated).parts, DOM(expected,ignore_updated).parts):
            assert a == b, (context, a, b)
        return
    if isinstance(actual, dict) and isinstance(expected,dict):
        assert actual.keys()==expected.keys(), (context,actual.keys(),expected.keys())
        for k in actual:
            equivalent(actual[k],expected[k],f"{context}.{k}")
        return
    raise AssertionError((context,str(actual)[:300],str(expected)[:300]))


def compare(base, box, edit, driver):
    def native(i):
        result = post(base, "block/getBlockDOM", {"id":key(i)})
        assert result["code"] == 0, result
        return result["data"]["dom"]

    indices = [i for i in range(24) if i!=19 or not edit]
    blocks = [native(i) for i in indices]
    queries = []
    for suffix in ["", "WithEmbed"]:
        single = "block/getBlockDOM" + suffix
        batch = "block/getBlockDOMs" + suffix
        queries += [(single, {"id":key(i)}) for i in indices]
        queries += [(single, body) for body in (
            {}, {"id":None}, {"id":15}, {"id":"?"}, {"id":""}, {"id":MISSING},
            {"id":key(7),"ids":[MISSING]}, {"id":key(1),"notebook":BOX})]
        queries += [(batch, body) for body in (
            {}, {"ids":None}, {"ids":[]}, {"ids":[key(2),key(2),"?",key(10)]},
            {"ids":[3]}, {"ids":[None]}, {"ids":[key(1),MISSING]},
            {"ids":[key(1)], "id":MISSING}, {"ids":[key(i) for i in indices]})]
    queries += [("lute/spinBlockDOM",body) for body in
                [{},{"dom":None},{"dom":1},{"dom":""}] + [{"dom":blocks[i]} for i in [1,2,3,4,5,6,8,11,14,17,18]]]
    shortcuts = [
        "### 标题 *斜体* **加粗** ~~删除~~", "[文字](https://example.org)",
        "行内 `code` 和 $x^2$", "#子/孙#", f"(({key(1)}))",
        f"(({key(7)} '动态'))", f"(({key(1)} &quot;静态&quot;))",
    ]
    queries += [("lute/spinBlockDOM", {"dom":blocks[7].replace(
        "引用已修改" if not edit else "引用", text)}) for text in shortcuts]
    requests = [{"path":"/api/"+p,"body":b} for p,b in queries]
    expected = [post(base,p,b) for p,b in queries]
    args = [driver, str(box)]
    result = json.loads(subprocess.check_output(args, cwd=ROOT, input=json.dumps({
        "queries": requests, "native": blocks, "edit":edit}).encode()))
    for q,a,b in zip(queries,result["results"],expected,strict=True):
        equivalent(a,b,str(q)[:100])
    for i,(a,b) in enumerate(zip(result["normalized"],blocks,strict=True)):
        # A detached paragraph lacks the preceding folded heading. Never
        # persist its derived attribute, which was checked on the API above.
        if indices[i] == 23:
            b = b.replace(f' parent-heading="{key(22)}"', '')
        equivalent(a,b,f"normalized {i}")
    if not edit:
        equivalent(result["dom"],blocks[0],"readback")
    print(f"{len(queries)} requests and {len(blocks)} native DOM round trips passed")
    return result


def main():
    command = ["cargo", "build", "--offline", "--locked", "--no-default-features",
               "--example", "block_dom_interop", "--message-format=json-render-diagnostics"]
    artifacts = subprocess.check_output(command, cwd=ROOT, text=True).splitlines()
    driver, = [event["executable"] for event in map(json.loads, artifacts)
               if event.get("executable") and event["target"]["name"] == "block_dom_interop"]
    with tempfile.TemporaryDirectory(dir=ROOT,prefix=".dom-") as tmp:
        folder = Path(tmp)
        path = seed(folder/"workspace/data")
        app = ROOT.parent/"siyuanVIP/app"
        kernel = ROOT.parent/".siyuan-dev/SiYuan-Kernel"
        with kernel_api(folder,app,kernel) as base:
            result = compare(base,path.parent,True,driver)
            # Native updates refresh dynamic block references in the same transaction.
            result["dom"] = result["dom"].replace(">原锚<",">引用已修改<")
            for update in result["updates"]:
                if update["id"] == key(19):
                    endpoint, target = "block/insertBlock", {"nextID":key(1)}
                else:
                    endpoint, target = "block/updateBlock", {"id":update["id"]}
                response = post(base,endpoint,dict(target,dataType="dom",data=update["dom"]))
                assert response["code"]==0, (endpoint,target,response)
                assert response["data"][0]["doOperations"][0]["id"]==update["id"]
            assert post(base,"sqlite/flushTransaction",{})["code"]==0
            actual = post(base,"block/getBlockDOM",{"id":key(0)})["data"]["dom"]
            equivalent(actual,result["dom"],"kernel accepted edits",True)
        # Restart from the actual .sy the Go kernel persisted. Do not rely
        # on a successful response or an in-memory rendering of the updates.
        other = folder/"again"
        box = other/"workspace/data"/BOX
        shutil.copytree(path.parent,box)
        with kernel_api(other,app,kernel) as base:
            saved = compare(base,box,False,driver)
            equivalent(saved["dom"],result["dom"],"disk readback",True)
    print("native update, insert, restart and fresh Rust import passed")


if __name__ == "__main__":
    main()
