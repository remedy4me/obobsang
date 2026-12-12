"""Exercise ordinary block search against a disposable original SiYuan kernel.

Build obobsang-cli and examples/api_fixture with --features server first.
Run python3 tests/search_compat.py [path-to-obobsang-cli]. No source workspace
is opened. Reader fields are projected per contract_search_block.go. Only use
queries whose candidate set does not depend on private fields in admin mode.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
from api_native import (ROOT, BOX, DOC, CHILD, H1, H2, CP, PATH, CHILD_PATH, P2, MISSING,
                        differences, reader_blocks, kernel_api, post, query, rust_api, seed)

FULL = "search/fullTextSearchBlock"


def cases():
    for q in ("", "段落", "父文档", "子", "来源段落", "测试", "样本", "隐藏", "计划", "折叠",
              "别名", "命名", "First", "paragraph", "arag", "A", "A & B", "A &amp; B", "第一节 嵌套",
              "First paragraph", "段落 来源", "父文档 子文档", "折叠 段落", "子文档 引用", "父文档/子",
              DOC, H1, P2, CP, MISSING):
        yield {"query": q}
    for q in ("来源 OR 子文档", "段落 NOT 来源", "(折叠 OR 嵌套) AND 段落", "para", "arag",
              "first*", "First paragraph", '"First paragraph"', '"A & B"', "来源 AND 段落",
              "content:段落", "hpath:父文档", "name:段落", "NEAR(来源 段落, 1)", "第一节 嵌套",
              "子文档", "始", "-name:段落", "{content name}:段落", "^first", "^来源", "源 + 段",
              "alias:别名", "((text", "*", P2):
        yield {"query": q, "method": 1}
    for q in ("段落", "(?i)first", "段.$", "[", "A", r"^起始", "周报|嵌套", "样本[0-9]+"):
        yield {"query": q, "method": 3}
    for order in range(8):
        yield {"query": "段落", "orderBy": order}
        yield {"query": "折叠", "groupBy": 1, "orderBy": order}
        yield {"query": "子文档", "orderBy": order}
    for options in ({"pageSize": 2}, {"pageSize": 2, "page": 2}, {"page": 55}, {"page": -1},
                    {"paths": [BOX]}, {"paths": [BOX+PATH]}, {"paths": [BOX+CHILD_PATH]},
                    {"paths": [BOX+"/"+DOC]}, {"types": {}}, {"types": {"paragraph": True}},
                    {"groupBy": 1}, {"groupBy": 1, "orderBy": 5}):
        yield {"query": "段落", **options}
    for q in ("子文档", "父文档", "文档", "段落", "隐藏"):
        yield {"query": q, "searchHPath": False}
    for subtype in ("h1", "h2", "h3"):
        yield {"query": "节 OR 折叠 OR 更深", "method": 1, "types": {"heading": True},
               "subTypes": {"heading": {subtype: True}}}
    for ty in ("list", "listItem"):
        yield {"query": "A", "types": {ty: True}, "subTypes": {ty: {"u": True}}}
    for options in ({"types": ["heading"]}, {"types": {"heading": 1}}, {"paths": [123]},
                    {"page": "1"}, {"query": 2}, {"searchHPath": "false"}, {"notebook": 12},
                    {"paths":[None]}, {"types":{"heading":None}}, {"orderBy":"3"}, {"pageSize":{}},
                    {"mergeDatabaseMirrors":"x"}, {"method":None}, {"query":None},
                    {"page":2.9,"pageSize":1.8,"orderBy":2.1,"method":3.9,"groupBy":1.8}):
        yield {"query": "折叠", **options}


def seed_extra(data):
    doc_id = "20261027110900-doc0099"
    nodes = []
    for i, attrs in enumerate([
        {"TextMarkType":"block-ref", "TextMarkBlockRefID":MISSING, "TextMarkBlockRefSubtype":"s"},
        {"TextMarkType":"a", "TextMarkAHref":"siyuan://blocks/"+MISSING+"?focus=1"},
        {"TextMarkType":"a", "TextMarkAHref":"siyuan://blocks/"+H1+"?focus=1"},
        {"TextMarkType":"tag"},
    ], 1):
        key = f"2026102711090{i}-para09{i}"
        nodes.append({"ID": key, "Type":"NodeParagraph", "Properties":{"id":key,"updated":key[:14]},
                      "Children":[{"Type":"NodeTextMark","TextMarkTextContent":"失效" if i<4 else "开发/框架", **attrs}]})
    doc = {"ID":doc_id,"Type":"NodeDocument","Spec":"2","Children":nodes,
           "Properties":{"id":doc_id,"type":"doc","title":"注释","updated":doc_id[:14],"tags":"开发/规划, Doc, 开发 &amp; 调试"}}
    (data / BOX / (doc_id+".sy")).write_text(json.dumps(doc,ensure_ascii=False))


def requests():
    for body in cases():
        yield FULL, body
    for k in ("", "开发", "开 框", " / ", "DOC", "规划", "&", "%", "无结果", 123):
        yield "search/searchTag", {"k": k}
    yield "search/searchTag", {}
    for body in ({}, {"pageSize":1}, {"pageSize":1,"page":2}, {"pageSize":"2"}):
        yield "search/listInvalidBlockRefs", body
    for q in ("失效","框架","规划","开发","tag:开发"):
        yield FULL, {"query":q,"method":int(":" in q)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    parser.add_argument("cli", nargs="?", type=Path, default=target / "debug/obobsang-cli")
    parser.add_argument("--fixture", type=Path, default=target / "debug/examples/api_fixture")
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="obobsang-ft-") as tmp:
        folder = Path(tmp)
        data, db = folder / "workspace/data", folder / "test.sqlite"
        seed(data)
        seed_extra(data)
        sources = {p: p.read_bytes() for p in data.rglob("*.sy")}
        subprocess.run([args.fixture, data, db], check=True)
        failed = 0
        with kernel_api(folder, args.app, args.kernel.resolve()) as base, rust_api(args.cli, db) as request:
            for i, (endpoint,body) in enumerate(requests(), 1):
                native = post(base, endpoint, body)
                if native["code"] == 0 and "blocks" in native["data"]:
                    reader_blocks(native["data"]["blocks"])
                actual = request(endpoint, body)
                cli = query(args.cli, db, endpoint, body)
                issues = list(differences(native, actual)) + list(differences(actual, cli, "HTTP"))
                if issues:
                    failed += 1
                    print(endpoint,json.dumps(body, ensure_ascii=False), *(x[:190] for x in issues[:3]))
            if any(p.read_bytes() != raw for p, raw in sources.items()):
                raise AssertionError("kernel migrated test data")
        print(f"Full-text search: {i} requests, {failed} mismatches (Go reader vs HTTP vs CLI)")
        return int(failed != 0)


if __name__ == "__main__":
    raise SystemExit(main())
