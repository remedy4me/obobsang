use obobsang::Store;
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;

const BOX: &str = "20261027110000-box0001";
const DOC: &str = "20261027110100-doc0001";
const BLOCK: &str = "20261027110200-blk0001";
const BATCH: &str = "/api/attr/batchGetBlockAttrs";
const REMOVE: &str = "/api/tag/batchRemoveTag";
const PREVIEW: &str = "/api/tag/previewTagRemoval";
const RENAME: &str = "/api/tag/renameTag";
const ORDER: &str = "/api/tag/reorderTag";

fn seed(root: &Path, suffix: &str) {
    let folder = root.join(BOX.replace("0001", suffix));
    fs::create_dir_all(folder.join(".siyuan")).unwrap();
    fs::write(folder.join(".siyuan/conf.json"), r#"{"name":"test"}"#).unwrap();
    let id = DOC.replace("0001", suffix);
    let block = BLOCK.replace("0001", suffix);
    fs::write(folder.join(format!("{id}.sy")),json!({
        "ID":id,"Type":"NodeDocument","Spec":"2","Properties":{"id":id,"title":"Test","type":"doc","tags":"A,AB,B,C"},
        "Children":[{"ID":block,"Type":"NodeParagraph","Properties":{"id":block,"memo":"A &amp; B","custom-key":"也保留"},
        "Children":[{"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":"A/child"}]}]
    }).to_string()).unwrap();
}

fn ok(db: &Store, path: &str, body: Value) -> Value {
    let response = db.write_api(path, &body);
    assert_eq!(response["code"], 0, "{response}");
    response["data"].clone()
}

fn read(db: &Store) -> Value {
    let result = db.api(
        BATCH,
        &json!({"ids":[DOC,BLOCK,BLOCK,"invalid","20261027110200-missing"]}),
    );
    assert_eq!(result["code"], 0, "{result}");
    result["data"].clone()
}

#[test]
fn attributes_match_single_and_do_not_leak_inactive_books() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("db");
    let root = tmp.path().join("input");
    seed(&root, "0001");
    let mut db = Store::open(&path).unwrap();
    let book = db.import_workspace(&root).unwrap().books[0];
    let reader = Store::read_only(&path).unwrap();
    let batch = read(&reader);
    assert_eq!(batch.as_object().unwrap().len(), 2);
    for id in [DOC, BLOCK] {
        assert_eq!(
            batch[id],
            reader.api("/api/attr/getBlockAttrs", &json!({"id":id}))["data"]
        );
    }
    assert_eq!(batch[BLOCK]["memo"], "A & B");
    assert_eq!(batch[BLOCK]["custom-key"], "也保留");
    for bad in [
        json!({}),
        json!({"ids":[DOC,2]}),
        json!({"ids":vec![DOC;501]}),
    ] {
        assert_ne!(reader.api(BATCH, &bad)["code"], 0);
    }
    ok(&db, "/api/notebook/closeNotebook", json!({"notebook":BOX}));
    assert_eq!(read(&reader), json!({}));
    assert_ne!(
        db.write_api(RENAME, &json!({"oldLabel":"A","newLabel":"X"}))["code"],
        0
    );
    ok(&db, "/api/notebook/openNotebook", json!({"notebook":BOX}));
    assert_eq!(read(&reader), batch);
    db.trash(db.tree(book).unwrap()[0].id, 1, true).unwrap();
    assert_eq!(read(&reader), json!({}));
}

#[test]
fn history_reordering_exact_removal_and_conflict() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("db");
    let root = tmp.path().join("input");
    seed(&root, "0001");
    let mut db = Store::open(&path).unwrap();
    let book = db.import_workspace(&root).unwrap().books[0];
    let id = db.tree(book).unwrap()[0].id;
    assert_eq!(ok(&db, PREVIEW, json!({"label":"A"})), json!([]));
    ok(
        &db,
        ORDER,
        json!({"label":"C","target":"A","position":"before"}),
    );
    assert!(db.history(id).unwrap().is_empty());
    ok(
        &db,
        RENAME,
        json!({"oldLabel":"A","newLabel":"X","ifRevision":1}),
    );
    let before = read(&db);
    for (route, body) in [
        (
            REMOVE,
            json!({"labels":["X"],"collections":[],"ifRevision":1}),
        ),
        (REMOVE, json!({"labels":["X"]})),
        (REMOVE, json!({"labels":vec!["X";101],"collections":[]})),
        (
            REMOVE,
            json!({"labels":["X"],"collections":[{"avID":"unknown"}]}),
        ),
        (PREVIEW, json!({"label":"X","labels":["B"]})),
        (PREVIEW, json!({"changes":[{"id":DOC,"tags":["X"]}]})),
        (RENAME, json!({"oldLabel":"X","newLabel":"/Y"})),
        (RENAME, json!({"oldLabel":"X","newLabel":"Y","extra":1})),
        (
            ORDER,
            json!({"label":"C","target":"X/child","position":"after"}),
        ),
    ] {
        assert_ne!(db.write_api(route, &body)["code"], 0, "{body}");
    }
    assert_eq!(read(&db), before);
    assert_eq!(
        db.tag_order(None).unwrap().labels,
        ["C", "X", "X/child", "AB", "B"]
    );
    ok(
        &db,
        REMOVE,
        json!({"labels":["X","C","X"],"collections":[],"ifRevision":2}),
    );
    drop(db);
    let db = Store::open(&path).unwrap();
    assert_eq!(db.history(id).unwrap().len(), 2);
    assert_eq!(read(&db)[DOC]["tags"], "AB,B");
    assert_eq!(
        db.tag_order(None).unwrap().labels,
        ["AB", "B", "X", "X/child"]
    );
    assert!(
        fs::read_to_string(root.join(BOX).join(format!("{DOC}.sy")))
            .unwrap()
            .contains("A/child")
    );
}

#[test]
fn untrusted_or_automatic_collections_block_even_empty_cleanup() {
    for fixture in [
        r#"{"id":"a","keyValues":[],"automations":{"rules":[{"trigger":"block"}]}}"#,
        r#"{"id":"a","keyValues":[{"values":[{"block":{"collectionRuleID":"rule"}}]}]}"#,
        r#"{"id":"a","keyValues":[],"automations":{},"automations":null}"#,
        r#"{"id":"a","keyValues":[],"Automations":{"rules":[{}]}}"#,
        r#"{"id":"unrelated","keyValues":[]}"#,
        "bad",
    ] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        seed(root, "0001");
        fs::create_dir_all(root.join("storage/av")).unwrap();
        fs::write(root.join("storage/av/a.json"), fixture).unwrap();
        let mut db = Store::open(":memory:").unwrap();
        db.import_workspace(root).unwrap();
        let before = read(&db);
        for route in [PREVIEW, "/api/tag/removeTag"] {
            let result = db.write_api(route, &json!({"label":"A"}));
            assert_ne!(result["code"], 0, "{fixture} {result}");
        }
        assert_eq!(before, read(&db));
    }
}

#[test]
fn cross_workspace_ambiguity_and_late_failure_leave_both_documents_intact() {
    for split in [true, false] {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("db");
        let root = tmp.path().join("input");
        let other = if split {
            tmp.path().join("other")
        } else {
            root.clone()
        };
        seed(&root, "0001");
        seed(&other, "0002");
        let mut db = Store::open(&path).unwrap();
        db.import_workspace(&root).unwrap();
        if split {
            db.import_workspace(&other).unwrap();
        }
        let sql = rusqlite::Connection::open(&path).unwrap();
        let body = json!({"oldLabel":"A","newLabel":"Z"});
        if !split {
            sql.execute_batch("CREATE TRIGGER fail_second BEFORE UPDATE OF revision ON notes WHEN old.id=(SELECT max(id) FROM notes) BEGIN SELECT RAISE(ABORT,'stop'); END;").unwrap();
        }
        assert_ne!(db.write_api(RENAME, &body)["code"], 0);
        let count: i64 = sql
            .query_row("SELECT count(*) FROM notes WHERE revision=1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(count, 2);
        if !split {
            sql.execute_batch("DROP TRIGGER fail_second").unwrap();
            ok(&db, RENAME, body);
            assert_eq!(read(&db)[DOC]["tags"], "Z,AB,B,C");
        }
    }
}

#[test]
fn selected_plain_blocks_replace_once_with_preview_and_rollback() {
    const FIND: &str = "/api/search/findReplace";
    const P: &str = "20261027110300-blk0002";
    const H: &str = "20261027110400-head001";
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    seed(root, "0001");
    let path = root.join(BOX).join(format!("{DOC}.sy"));
    let mut doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    doc["Children"].as_array_mut().unwrap().extend([
        json!({"Type":"NodeParagraph","ID":P,"Properties":{"id":P,"bookmark":"元数据"},"Children":[{"Type":"NodeText","Data":"C++ 和 c++"}]}),
        json!({"Type":"NodeHeading","ID":H,"HeadingLevel":1,"Properties":{"id":H},"Children":[{"Type":"NodeText","Data":"学习 C++"}]})
    ]);
    fs::write(path, doc.to_string()).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(root).unwrap().books[0];
    let id = db.tree(book).unwrap()[0].id;
    let mut request = json!({"k":"c++","r":"Rust $1","method":0,"replaceTypes":{"text":true},"ids":[H,P,P],"preview":true,"ifRevision":1});
    assert_eq!(
        ok(&db, FIND, request.clone()),
        json!({"rootID":DOC,"revision":1,"blocks":[{"id":P,"count":2},{"id":H,"count":1}]})
    );
    assert!(db.history(id).unwrap().is_empty());
    request["preview"] = json!(false);
    for (key, value) in [
        ("ids", json!([])),
        ("ids", json!([P, DOC])),
        ("ids", json!([P, BLOCK])),
        ("ids", json!([P, "20261027110200-missing"])),
        ("method", json!(2)),
        ("method", json!(3)),
        ("replaceTypes", json!({"text":true,"code":true})),
        ("k", json!("")),
        ("r", json!("x".repeat(8193))),
        ("preview", json!("false")),
        ("query", json!("SELECT 1")),
    ] {
        let mut bad = request.clone();
        bad[key] = value;
        assert_ne!(db.write_api(FIND, &bad)["code"], 0, "{key}");
    }
    assert!(db.history(id).unwrap().is_empty());
    assert_eq!(ok(&db, FIND, request.clone()), Value::Null);
    assert_ne!(db.write_api(FIND, &request)["code"], 0);
    request["ifRevision"] = json!(2);
    ok(&db, FIND, request);
    let current = db.document(id, 2).unwrap();
    assert_eq!(
        current["Children"][1]["Children"][0]["Data"],
        "Rust $1 和 Rust $1"
    );
    assert_eq!(
        current["Children"][2]["Children"][0]["Data"],
        "学习 Rust $1"
    );
    assert_eq!(current["Children"][1]["Properties"]["bookmark"], "元数据");
    assert_eq!(current["Children"][0], doc["Children"][0]);
    assert_eq!(db.history(id).unwrap().len(), 1);
}
