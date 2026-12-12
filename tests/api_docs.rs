use obobsang::Store;
use serde_json::{Value, json};
use std::fs;

const TITLE: &str = "/api/block/getDocTitle";
const INFO: &str = "/api/block/getDocInfo";
const MANY: &str = "/api/block/getDocsInfo";
const DOC: &str = "20261105000000-abcdef1";
const CHILD: &str = "20261105000000-abcdef2";
const OTHER: &str = "20261105000000-abcdef3";
const REF: &str = "20261105000000-abcdef4";
const BOOK: &str = "20261105000000-abcdef0";
const MISSING: &str = "20261105000000-abcdef5";
const AV: &str = "20261105000000-abcdef6";
const RICH: &str = "20261025000000-title01";

fn query(db: &Store, path: &str, args: Value) -> Value {
    let v = db.api(path, &args);
    assert_eq!(v["code"], 0, "{path} {v}");
    v["data"].clone()
}

fn doc() -> Value {
    json!({"Type":"NodeDocument","ID":DOC,"Spec":"2","Properties":{"id":DOC,
        "title":"A &amp; B &lt;3 &quot;hi&quot;","icon":"1f4d6","custom-state":"a &gt; b"},
        "Children":[{"Type":"NodeParagraph","ID":CHILD,"Properties":{"id":CHILD},"Children":[{"Type":"NodeText","Data":"test"}]}]})
}

#[test]
fn plain_and_inline_titles_match_native_revisions_and_block_dom() {
    // Captured from the original 3.9.0-beta.11 kernel with these exact sources.
    let mut db = Store::open(":memory:").unwrap();
    let raw = include_str!("fixtures/rich-title.sy");
    db.import(1, vec![doc().to_string(), raw.into()]).unwrap();
    let plain = query(&db, TITLE, json!({"id":DOC}));
    assert_eq!(plain["format"], "plain");
    assert_eq!(plain["text"], r#"A & B <3 "hi""#);
    assert_eq!(plain["source"], Value::Null);
    assert_eq!(plain["empty"], false);
    assert_eq!(
        plain["revision"],
        "1:fc10f546f2265ffa002eafd5979f7bd5abcd1435302d922c074c4a09f22f4bb3"
    );
    assert_eq!(
        plain["blockDOM"],
        format!(
            "<div data-document-title=\"true\" data-node-id=\"{DOC}\" data-node-index=\"1\" data-type=\"NodeParagraph\" class=\"p\"><div contenteditable=\"true\" spellcheck=\"false\">A &amp; B &lt;3 &quot;hi&quot;</div><div class=\"protyle-attr\" contenteditable=\"false\">\u{200b}</div></div>"
        )
    );
    let rich = query(&db, TITLE, json!({"id":RICH}));
    assert_eq!(rich["format"], "inline-ast");
    assert_eq!(rich["text"], "计划 A/B & 预算x+y注正文");
    assert_eq!(
        rich["revision"],
        "1:58c568af62277bf73576ec2c0ac9011f114a70d843d64242640266bbbe2531dd"
    );
    assert_eq!(
        rich["source"],
        serde_json::from_str::<Value>(raw).unwrap()["DocumentTitle"]
    );
    let dom = rich["blockDOM"].as_str().unwrap();
    assert!(dom.contains(r#"计划 A/B &amp; <span data-type="strong em">预算</span>"#));
    assert!(dom.contains(r#"data-type="inline-math" data-subtype="math" data-content="x+y""#));
    assert!(dom.contains(r#"data-inline-memo-content="仅备注可见""#));
    assert!(dom.contains(r#"data-subtype="s" data-id="20261025000001-title02""#));
    assert_eq!(
        query(&db, INFO, json!({"id":RICH}))["refIDs"],
        json!([RICH])
    );
    assert_eq!(db.api(TITLE, &json!({"id":CHILD}))["code"], -1);
}

#[test]
fn read_only_workspace_resolves_root_backlinks_child_counts_and_databases() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let folder = data.join(BOOK);
    fs::create_dir_all(folder.join(".siyuan")).unwrap();
    fs::create_dir(folder.join(DOC)).unwrap();
    fs::write(folder.join(".siyuan/conf.json"), r#"{"name":"sample"}"#).unwrap();
    let mut incoming = doc();
    incoming["Properties"]["custom-avs"] = json!(format!("{AV},{MISSING}"));
    incoming["Properties"]["OnClick"] = json!("hidden");
    incoming["Properties"]["scroll"] = Value::String(json!({"startId":MISSING}).to_string());
    fs::write(folder.join(format!("{DOC}.sy")), incoming.to_string()).unwrap();
    let reference = |target: &str| {
        json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":target,
        "TextMarkBlockRefSubtype":"s","TextMarkTextContent":"anchor"})
    };
    fs::write(folder.join(DOC).join(format!("{OTHER}.sy")),json!({"Type":"NodeDocument","ID":OTHER,"Spec":"2","Properties":{"id":OTHER,"title":"nested"},
        "Children":[{"Type":"NodeParagraph","ID":REF,"Children":[reference(DOC),reference(CHILD),reference(CHILD)]}]}).to_string()).unwrap();
    fs::create_dir_all(data.join("storage/av")).unwrap();
    fs::write(
        data.join(format!("storage/av/{AV}.json")),
        json!({"id":AV,"name":"阅读清单"}).to_string(),
    )
    .unwrap();
    let profile = tmp.path().join("notes.sqlite");
    let mut store = Store::open(&profile).unwrap();
    let book = store.import_workspace(&data).unwrap().books[0];
    let child = store
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|n| n.parent.is_some())
        .unwrap()
        .id;
    let db = Store::read_only(&profile).unwrap();
    let root = query(&db, INFO, json!({"id":DOC,"notebook":BOOK}));
    assert_eq!(root["id"], DOC);
    assert_eq!(root["rootID"], DOC);
    assert_eq!(root["name"], r#"A & B <3 "hi""#);
    assert_eq!(root["ial"]["custom-state"], "a > b");
    assert_eq!(root["ial"]["updated"], "20261105000000");
    assert_eq!(root["ial"]["type"], "doc");
    assert!(root["ial"].get("OnClick").is_none());
    assert!(root["ial"].get("scroll").is_none());
    assert_eq!(root["icon"], "1f4d6");
    assert_eq!(root["attrViews"], json!([{"id":AV,"name":"阅读清单"}]));
    assert_eq!(root["refCount"], 1);
    assert_eq!(root["refIDs"], json!([REF]));
    assert_eq!(root["subFileCount"], 1);
    let block = query(&db, INFO, json!({"id":CHILD}));
    assert_eq!(block["id"], CHILD);
    assert_eq!(block["rootID"], DOC);
    assert_eq!(block["refIDs"], json!([REF]));
    assert_eq!(
        query(&db, TITLE, json!({"id":DOC,"notebook":BOOK}))["notebook"],
        BOOK
    );
    let set = query(
        &db,
        MANY,
        json!({"ids":[OTHER,MISSING,DOC,CHILD,DOC],"refCount":true,"av":true}),
    );
    assert_eq!(set.as_array().unwrap().len(), 4);
    assert_eq!(set[0]["id"], OTHER);
    assert_eq!(set[0]["refIDs"], json!([]));
    assert_eq!(set[1], root);
    assert_eq!(set[2], block);
    assert_eq!(set[3], root);
    let shallow = query(&db, MANY, json!({"ids":[DOC],"refCount":false,"av":false}));
    assert_eq!(shallow[0]["refIDs"], Value::Null);
    assert_eq!(shallow[0]["refCount"], 0);
    assert_eq!(shallow[0]["attrViews"], Value::Null);
    assert_eq!(shallow[0]["subFileCount"], 1);
    store.trash(child, 1, true).unwrap();
    let after = query(&db, INFO, json!({"id":DOC}));
    assert_eq!(after["subFileCount"], 0);
    assert_eq!(after["refIDs"], json!([]));
    assert_eq!(db.api(INFO, &json!({"id":OTHER}))["code"], -1);
}

#[test]
fn dynamic_anchor_text_is_not_part_of_title_revision() {
    fn rev(text: &str, subtype: &str) -> Value {
        let mut db = Store::open(":memory:").unwrap();
        let mut root = doc();
        root["Spec"] = json!("7");
        let content = json!([{"TextMarkTextContent":text,"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefSubtype":subtype,"TextMarkBlockRefID":CHILD}]);
        root["DocumentTitle"] =
            json!({"spec":1,"format":"inline-ast","content":content.to_string()});
        db.import(1, vec![root.to_string()]).unwrap();
        query(&db, TITLE, json!({"id":DOC}))["revision"].clone()
    }
    assert_eq!(rev("old", "d"), rev("new", "d"));
    assert_ne!(rev("old", "s"), rev("new", "s"));
    assert_ne!(rev("old", "d"), rev("old", "s"));
}

#[test]
fn rejects_invalid_missing_and_ambiguous_requests_without_materializing_notes() {
    let mut db = Store::open(":memory:").unwrap();
    let copy = doc().to_string().replace(DOC, OTHER);
    db.import(1, vec![doc().to_string(), copy]).unwrap();
    for (path, body) in [
        (INFO, json!({})),
        (INFO, json!({"id":null})),
        (INFO, json!({"id":CHILD})),
        (TITLE, json!({"id":DOC,"notebook":null})),
        (TITLE, json!({"id":MISSING})),
        (MANY, json!({"ids":[DOC]})),
        (MANY, json!({"ids":[],"av":true,"refCount":true})),
        (MANY, json!({"ids":[MISSING],"av":true,"refCount":true})),
        (MANY, json!({"ids":[DOC,2],"av":true,"refCount":true})),
        (MANY, json!({"ids":[DOC],"av":false,"refCount":null})),
        (
            MANY,
            json!({"ids":vec![DOC;501],"av":false,"refCount":true}),
        ),
    ] {
        let reply = db.api(path, &body);
        assert_eq!(reply["code"], -1, "{reply}");
        assert_eq!(reply["data"], Value::Null);
    }
    for item in db.tree(1).unwrap() {
        assert_eq!(db.get(item.id).unwrap().revision, 1);
        assert!(db.history(item.id).unwrap().is_empty());
    }
}
