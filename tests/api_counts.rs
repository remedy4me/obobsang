use obobsang::Store;
use serde_json::{Value, json};
use std::fs;

const DOC: &str = "20261201000000-root001";
const P: &str = "20261201000001-para001";
const MISSING: &str = "20261201000002-missing";
const CONTENT: &str = "/api/block/getContentWordCount";
const TREE: &str = "/api/block/getTreeStat";
const BLOCKS: &str = "/api/block/getBlocksWordCount";

fn query(db: &Store, path: &str, body: Value) -> Value {
    let res = db.api(path, &body);
    assert_eq!(res["code"], 0, "{res}");
    res["data"].clone()
}
fn stat(r: usize, w: usize, l: usize, i: usize, f: usize, b: usize) -> Value {
    json!({"runeCount":r,"wordCount":w,"linkCount":l,"imageCount":i,"refCount":f,"blockCount":b})
}
fn document(children: Value) -> String {
    json!({"ID":DOC,"Spec":"2","Type":"NodeDocument","Properties":{"title":"不计标题"},"Children":children}).to_string()
}

#[test]
fn content_matches_blockdom_rather_than_markdown_or_rendered_html() {
    let db = Store::open(":memory:").unwrap();
    // Native Lute BlockDOM2Tree + Node.Stat output.
    for (text, expected) in [
        ("中文 mixed 123!\nNext line 👋", stat(20, 7, 0, 0, 0, 0)),
        ("a &lt; b &amp; c", stat(5, 5, 0, 0, 0, 0)),
        ("<p>Hello World</p>", stat(0, 0, 0, 0, 0, 0)),
        (
            "<span data-type='a'>hello</span><span data-type='block-ref'>aaa</span>",
            stat(8, 1, 1, 0, 1, 0),
        ),
        (
            "<strong>a&amp;b</strong><em> c</em>",
            stat(8, 2, 0, 0, 0, 0),
        ),
        (
            "<span data-type='inline-math' data-content='x &lt; y'>rendered</span>",
            stat(3, 3, 0, 0, 0, 0),
        ),
        (
            "<span data-type='img'><img alt='alt' src='x'></span>",
            stat(3, 1, 0, 1, 0, 0),
        ),
        (
            "<div data-type='NodeParagraph'><div contenteditable='true'>abc<br>def</div></div>",
            stat(6, 2, 0, 0, 0, 0),
        ),
        (
            "<div data-type='NodeParagraph'>one</div><div data-type='NodeParagraph'>two</div>",
            stat(6, 2, 0, 0, 0, 0),
        ),
        (
            "<span data-type='a' data-href='x'>A</span><span data-type='a' data-href='x'>B</span>",
            stat(2, 1, 1, 0, 0, 0),
        ),
        ("[text](url) ![img](x)", stat(20, 2, 0, 0, 0, 0)),
    ] {
        assert_eq!(
            query(&db, CONTENT, json!({"content":text,"reqId":{"key":42}})),
            json!({"stat":expected,"reqId":{"key":42}}),
            "{text}"
        );
    }
}

#[test]
fn invalid_parameters_and_content_bounds() {
    let db = Store::open(":memory:").unwrap();
    for (path, body) in [
        (CONTENT, json!({})),
        (CONTENT, json!({"content":0})),
        (BLOCKS, json!({"ids":[42]})),
        (BLOCKS, json!({"ids":null})),
        (TREE, json!({"id":"oops"})),
        (TREE, json!({"id":DOC,"includeEmbed":"true"})),
    ] {
        assert_eq!(db.api(path, &body)["code"], -1, "{body}");
    }
    for (text, msg) in [
        ("<span>".repeat(257), "content is too deeply nested"),
        ("🚀".repeat(2097153), "content is too large"),
    ] {
        let r = db.api(CONTENT, &json!({"content":text}));
        assert_eq!(r["code"], -1);
        assert_eq!(r["msg"], msg);
    }
    assert_eq!(
        query(
            &db,
            CONTENT,
            json!({"content":format!("{}{}hi","<span>".repeat(256),"<br>".repeat(500))})
        )["stat"],
        stat(2, 1, 0, 0, 0, 0)
    );
}

#[test]
fn blocks_preserve_repeated_and_overlapping_subtrees_tree_is_always_read_only() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("db");
    let mut db = Store::open(&path).unwrap();
    let id=db.import(1,vec![document(json!([
        {"Type":"NodeParagraph","ID":P,"Children":[
            {"Type":"NodeText","Data":"ab"},
            {"Type":"NodeTextMark","TextMarkType":"strong a","TextMarkTextContent":"cd 中"},
            {"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkTextContent":"文"},
            {"Type":"NodeImage","Children":[{"Type":"NodeLinkText","Data":"alt"},{"Type":"NodeLinkDest","Data":"assets/x.png"}]}
        ]},
        {"Type":"NodeBlockQueryEmbed","ID":"20261201000003-query01","Children":[{"Type":"NodeBlockQueryEmbedScript","Data":"select * from blocks"}]}
    ]))]).unwrap()[0];
    let reader = Store::read_only(&path).unwrap();
    assert_eq!(
        query(&reader, BLOCKS, json!({"ids":[P,DOC,MISSING,P,"bad"]})),
        json!({"reqId":null,"stat":stat(27,12,3,3,3,3)})
    );
    assert_eq!(
        query(
            &reader,
            TREE,
            json!({"id":format!(" {P} "),"includeEmbed":true,"reqId":"key"})
        ),
        json!({"reqId":"key","stat":stat(9,4,1,1,1,2),"containsEmbed":true})
    );
    db.trash(id, 1, true).unwrap();
    assert_eq!(
        query(&reader, TREE, json!({"id":DOC})),
        json!({"reqId":null,"stat":null})
    );
    assert_eq!(
        query(&reader, BLOCKS, json!({"ids":[P,DOC]}))["stat"],
        stat(0, 0, 0, 0, 0, 0)
    );
}

#[test]
fn av_contributes_only_to_document_statistics() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("a/.siyuan")).unwrap();
    fs::write(tmp.path().join("a/.siyuan/conf.json"), r#"{"name":"a"}"#).unwrap();
    fs::create_dir_all(tmp.path().join("storage/av")).unwrap();
    let av = json!({"id":"db","keyValues":[
        {"key":{"type":"block"},"values":[{"block":{"content":"甲"}},{"isDetached":true,"block":{"content":"乙"}}]},
        {"key":{"type":"text"},"values":[{"text":{"content":"ab"}}]},
        {"key":{"type":"url"},"values":[{"url":{"content":"cd"}}]},
        {"key":{"type":"mAsset"},"values":[{"mAsset":[{"type":"image"},{"type":"file"}]}]}
    ]});
    fs::write(tmp.path().join("storage/av/db.json"), av.to_string()).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(tmp.path()).unwrap().books[0];
    db.import(
        book,
        vec![document(
            json!([{"Type":"NodeAttributeView","ID":P,"AttributeViewID":"db"}]),
        )],
    )
    .unwrap();
    assert_eq!(
        query(&db, TREE, json!({"id":DOC}))["stat"],
        stat(6, 3, 1, 1, 1, 1)
    );
    assert_eq!(
        query(&db, BLOCKS, json!({"ids":[P]}))["stat"],
        stat(0, 0, 0, 0, 0, 1)
    );
}
