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

fn view_fixture() -> serde_json::Value {
    json!({"id":"a","spec":8,"name":"books","keyValues":[
      {"key":{"id":"title","name":"书名","type":"block"},"values":[
          {"type":"block","blockID":"first","isDetached":true,"block":{"content":"A"}},
          {"type":"block","blockID":"second","isDetached":true,"block":{"content":"B"}}]},
      {"key":{"id":"related","type":"relation"},"values":[
          {"type":"relation","blockID":"second","relation":{"blockIDs":["abc","def"]}}]},
      {"key":{"id":"total","type":"rollup","rollup":{"relationKeyID":"related","calc":{"operator":"Count all"}}}}],
      "views":[
          {"id":"overview","name":"概览","type":"table","itemIds":["second","first"],"table":{
             "id":"layout1","columns":[{"id":"title"},{"id":"total","width":"150px","align":"right","pin":true},{"id":"related","hidden":true}]}},
          {"id":"details","name":"详情","type":"table","itemIds":["first","second"],"table":{
             "id":"layout2","columns":[{"id":"title"},{"id":"related"},{"id":"total"}]}},
          {"id":"covers","name":"封面","type":"gallery","itemIds":["second","first"],"gallery":{"id":"layout3"}}],
      "custom":{"keep":true}})
}

#[test]
fn table_views_project_visible_columns_and_keep_dependent_values() {
    let doc = view_fixture();
    let (db, book, id) = av_fixture(&doc);
    let initial = db.table(id).unwrap();
    assert_eq!(initial.view, "overview");
    assert!(initial.can_add_view);
    assert_eq!(initial.views.len(), 2);
    assert_eq!(initial.columns.len(), 2);
    assert_eq!(initial.columns[1].id, "total");
    assert_eq!(initial.rows[0].cells[0].text, "B");
    assert_eq!(initial.rows[0].cells[1].text, "2");
    let details = db.table_view(id, "details").unwrap();
    assert_eq!(details.view, "details");
    assert_eq!(details.rows[0].cells[0].text, "A");
    assert_eq!(details.rows[1].cells[1].text, "abc、def");
    assert_eq!(details.revision, initial.revision);
    assert_eq!(db.table(id).unwrap().view, "overview");
    assert!(db.table_view(id, "covers").is_err());
    assert!(db.table_view(id, "missing").is_err());
    let new = db.add_table_view(id, initial.revision, "  新表  ").unwrap();
    let added = db.table_view(id, &new).unwrap();
    assert_eq!(added.views[2].name, "新表");
    assert_eq!(added.columns.len(), 3);
    assert_eq!(added.rows[0].cells[2].text, "abc、def");
    assert_eq!(added.rows[0].cells[1].text, "2");
    assert!(matches!(
        db.rename_table_view(id, initial.revision, &new, "过期"),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        db.add_table_view(id, initial.revision, "过期"),
        Err(Error::Conflict)
    ));
    assert!(
        db.rename_table_view(id, added.revision, "covers", "不可改")
            .is_err()
    );
    assert!(db.rename_table_view(id, added.revision, &new, " ").is_err());
    db.rename_table_view(id, added.revision, &new, "改名")
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("current");
    db.export_current(book, &out).unwrap();
    let data: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("storage/av/a.json")).unwrap()).unwrap();
    let view = &data["views"][3];
    assert_eq!(view["id"], new);
    assert_eq!(view["name"], "改名");
    assert_eq!(view["itemIds"], doc["views"][0]["itemIds"]);
    assert_eq!(view["pageSize"], 50);
    assert_eq!(view["filters"][0]["combination"], "and");
    assert!(view["table"].get("rowIds").is_none());
    assert_eq!(view["table"]["columns"][1]["width"], "150px");
    assert_eq!(view["table"]["columns"][1]["align"], "right");
    assert_eq!(view["table"]["columns"][1]["pin"], false);
    assert_ne!(view["table"]["id"], view["id"]);
    assert_eq!(data["keyValues"], doc["keyValues"]);
    assert_eq!(data["custom"], doc["custom"]);
    assert!(data.get("viewID").is_none());
    for i in 0..3 {
        assert_eq!(data["views"][i], doc["views"][i]);
    }
    let mut imported = Store::open(":memory:").unwrap();
    let book = imported.import_workspace(&out).unwrap().books[0];
    let resource = imported
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path.ends_with("a.json"))
        .unwrap();
    let table = imported.table_view(resource.id, &new).unwrap();
    assert_eq!(table.views[2].name, "改名");
    assert_eq!(table.rows[0].cells[1].text, "2");
}

#[test]
fn legacy_table_addition_keeps_the_legacy_order_format_and_selection() {
    let mut doc = view_fixture();
    doc["spec"] = json!(1);
    doc["viewID"] = json!("details");
    for view in doc["views"].as_array_mut().unwrap() {
        let rows = view.as_object_mut().unwrap().remove("itemIds").unwrap();
        if view["type"] == "table" {
            view["table"]["rowIds"] = rows;
        } else {
            view["gallery"]["cardIds"] = rows;
        }
    }
    let (db, book, id) = av_fixture(&doc);
    assert_eq!(db.table(id).unwrap().view, "details");
    let new = db.add_table_view(id, 1, "新增").unwrap();
    assert_eq!(db.table_view(id, &new).unwrap().rows[0].id, "second");
    let row = db.add_table_row(id, 2, "C").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("current");
    db.export_current(book, &out).unwrap();
    let data: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("storage/av/a.json")).unwrap()).unwrap();
    assert_eq!(data["viewID"], "details");
    let view = &data["views"][3];
    assert_eq!(view["table"]["pageSize"], 50);
    assert_eq!(view["table"]["rowIds"], json!(["second", "first", row]));
    assert!(view.get("itemIds").is_none());
}

#[test]
fn ambiguous_or_unsupported_views_reject_modifications() {
    let mut doc = view_fixture();
    doc["views"][1]["id"] = json!("overview");
    let (db, _, id) = av_fixture(&doc);
    assert!(!db.table(id).unwrap().can_add_view);
    assert!(db.table_view(id, "overview").is_err());
    assert!(db.rename_table_view(id, 1, "overview", "新名").is_err());
    assert!(db.add_table_view(id, 1, "新表").is_err());
    assert_eq!(db.table(id).unwrap().revision, 1);
    doc["spec"] = json!(99);
    doc["views"][1]["id"] = json!("other");
    let (db, _, id) = av_fixture(&doc);
    assert!(db.rename_table_view(id, 1, "overview", "新名").is_err());
    assert!(db.add_table_view(id, 1, "新表").is_err());
}
