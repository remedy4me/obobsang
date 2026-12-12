use obobsang::{Error, Store, av::CellEdit};
use serde_json::json;
use std::fs;

fn change(column: &str, text: &str) -> CellEdit {
    CellEdit {
        row: "row1".into(),
        column: column.into(),
        text: text.into(),
    }
}
#[test]
fn edits_are_atomic_versioned_and_separate_from_original() {
    let tmp = tempfile::tempdir().unwrap();
    let doc = json!({"id":"a","name":"test","keyValues":[
 {"key":{"type":"block","name":"item","id":"a"},"values":[{"type":"block","blockID":"row1","isDetached":true,"block":{"id":"row1","content":"old"}}]},
 {"key":{"type":"number","name":"amount","id":"b"},"values":[{"type":"number","blockID":"row1","number":{"content":2,"isNotEmpty":true}}]}
 ],"custom":{"keep":true}});
    let (db, book, id) = av_fixture(&doc);
    assert!(
        db.save_table(id, 1, vec![change("a", "new"), change("b", "not a number")])
            .is_err()
    );
    assert_eq!(db.table(id).unwrap().rows[0].cells[0].text, "old");
    db.save_table(id, 1, vec![change("a", "new"), change("b", "12.5")])
        .unwrap();
    assert!(matches!(
        db.save_table(id, 1, vec![change("a", "stale")]),
        Err(Error::Conflict)
    ));
    let t = db.table(id).unwrap();
    assert_eq!(t.rows[0].cells[1].text, "12.5");
    assert_eq!(t.rows[0].cells[0].text, "new");
    db.export_snapshot(book, &tmp.path().join("before"))
        .unwrap();
    db.export_current(book, &tmp.path().join("after")).unwrap();
    assert_eq!(
        fs::read_to_string(tmp.path().join("before/storage/av/a.json")).unwrap(),
        doc.to_string()
    );
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(tmp.path().join("after/storage/av/a.json")).unwrap())
            .unwrap();
    assert_eq!(saved["custom"], doc["custom"]);
    assert_eq!(
        saved["keyValues"][1]["values"][0]["number"]["content"],
        12.5
    );
}

fn av_fixture(doc: &serde_json::Value) -> (Store, i64, i64) {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    fs::create_dir_all(data.join("book/.siyuan")).unwrap();
    fs::write(data.join("book/.siyuan/conf.json"), r#"{"name":"db"}"#).unwrap();
    fs::create_dir_all(data.join("storage/av")).unwrap();
    fs::write(data.join("storage/av/a.json"), doc.to_string()).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&data).unwrap().books[0];
    let id = db
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path.ends_with("a.json"))
        .unwrap()
        .id;
    (db, book, id)
}

#[test]
fn detached_rows_keep_native_order_and_legacy_layouts() {
    let doc = json!({"spec":3,"id":"a","name":"test","keyValues":[
        {"key":{"id":"primary","type":"block"},"values":[
            {"type":"block","isDetached":true,"blockID":"r1","block":{"id":"r1","content":"one"}},
            {"type":"block","isDetached":true,"blockID":"r2","block":{"id":"r2","content":"two"}}]},
        {"key":{"id":"n","type":"number","numberFormat":"commas"}},
        {"key":{"id":"t","type":"text"},"values":null},
        {"key":{"id":"r","type":"relation","relation":{"avID":"other"}}}],
        "views":[{"type":"table","itemIds":["r2","r1"],"table":{"rowIds":["r1","r2"]}},
        {"type":"gallery","itemIds":["r1","r2"],"gallery":{}}]});
    let (db, book, id) = av_fixture(&doc);
    assert!(db.table(id).unwrap().can_add_row);
    assert!(db.add_table_row(id, 1, "  ").is_err());
    let row = db.add_table_row(id, 1, "新行").unwrap();
    assert!(matches!(
        db.add_table_row(id, 1, "过期"),
        Err(Error::Conflict)
    ));
    let table = db.table(id).unwrap();
    assert_eq!(table.revision, 2);
    assert_eq!(table.rows.len(), 3);
    assert_eq!(table.rows[0].id, "r2");
    let last = &table.rows[2];
    assert_eq!(last.id, row);
    assert_eq!(last.cells[0].text, "新行");
    assert_eq!(last.cells[1].text, "");
    assert!(last.cells[1].editable && last.cells[2].editable && !last.cells[3].editable);
    db.save_table(
        id,
        2,
        vec![CellEdit {
            column: "n".into(),
            row: row.clone(),
            text: "42".into(),
        }],
    )
    .unwrap();
    let output = tempfile::tempdir().unwrap();
    let out = output.path().join("out");
    db.export_current(book, &out).unwrap();
    let data: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("storage/av/a.json")).unwrap()).unwrap();
    assert_eq!(data["views"][0]["itemIds"], json!(["r2", "r1", row]));
    assert_eq!(data["views"][1]["itemIds"], json!(["r1", "r2", row]));
    assert_eq!(
        data["views"][0]["table"]["rowIds"],
        data["views"][0]["itemIds"]
    );
    let primary = &data["keyValues"][0]["values"][2];
    assert_eq!(primary["isDetached"], true);
    assert_eq!(primary["block"]["id"], row);
    assert_eq!(primary["keyID"], "primary");
    assert_ne!(primary["id"], row);
    assert_eq!(
        data["keyValues"][1]["values"][0]["number"]["format"],
        "commas"
    );
    assert_eq!(data["keyValues"][3], doc["keyValues"][3]);
    let mut reopened = Store::open(":memory:").unwrap();
    let b = reopened.import_workspace(&out).unwrap().books[0];
    let new_id = reopened
        .resources(b)
        .unwrap()
        .into_iter()
        .find(|r| r.path.ends_with("a.json"))
        .unwrap()
        .id;
    assert_eq!(
        reopened.table(new_id).unwrap().rows[2].cells[1].text,
        "42.0"
    );
}

#[test]
fn empty_tables_and_unsupported_layouts() {
    let mut doc = json!({"spec":8,"id":"a","keyValues":[{"key":{"id":"c","type":"block"}}],"views":[{"type":"table","table":{}}]});
    let (db, _, id) = av_fixture(&doc);
    let row = db.add_table_row(id, 1, "首行").unwrap();
    assert_eq!(db.table(id).unwrap().rows[0].id, row);
    doc["views"][0]["filters"] =
        json!([{"column":"","operator":"","filters":[{"column":"c","operator":"Is empty"}]}]);
    let (db, _, id) = av_fixture(&doc);
    assert!(!db.table(id).unwrap().can_add_row);
    assert!(db.add_table_row(id, 1, "不该写入").is_err());
    assert_eq!(db.table(id).unwrap().revision, 1);
}

#[test]
fn legacy_order_and_rich_sources_are_preserved() {
    let doc = json!({"spec":1,"id":"a","keyValues":[
        {"key":{"id":"primary","type":"block"},"values":[{"type":"block","isDetached":true,"blockID":"row1","block":{"id":"row1","content":"old"}}]}],
        "views":[{"type":"table","table":{"rowIds":["row1"]}}]});
    let (db, book, id) = av_fixture(&doc);
    let row = db.add_table_row(id, 1, "legacy").unwrap();
    let output = tempfile::tempdir().unwrap();
    let out = output.path().join("out");
    db.export_current(book, &out).unwrap();
    let data: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("storage/av/a.json")).unwrap()).unwrap();
    let view = &data["views"][0];
    assert!(view.get("itemIds").is_none());
    assert_eq!(view["table"]["rowIds"], json!(["row1", row]));
    let mut rich = doc;
    rich["spec"] = json!(17);
    rich["keyValues"][0]["values"][0]["block"]["rich"] = json!({"content":"**old**"});
    let (db, _, id) = av_fixture(&rich);
    assert!(!db.table(id).unwrap().rows[0].cells[0].editable);
    assert!(
        db.save_table(id, 1, vec![change("primary", "replace")])
            .is_err()
    );
}
