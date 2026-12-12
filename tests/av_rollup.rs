use obobsang::{
    Store,
    av::{CellEdit, Table},
};
use serde_json::{Value, json};
use std::fs;

fn state(value: &str) -> Value {
    json!([{"combination":"and","column":"","operator":"","value":null,"filters":[
        {"column":"state","operator":"=","value":{"type":"text","text":{"content":value}}}
    ]}])
}

fn target() -> Value {
    json!({"spec":17,"id":"b","keyValues":[
        {"key":{"id":"title","type":"block"},"values":[
            {"id":"t1","type":"block","blockID":"r1","block":{"content":"One"}},
            {"id":"t2","type":"block","blockID":"r2","block":{"content":"Two"}},
            {"id":"t3","type":"block","blockID":"r3","block":{"content":"Three"}}]},
        {"key":{"id":"state","type":"text"},"values":[
            {"id":"v1","type":"text","keyID":"state","blockID":"r1","text":{"content":"open"}},
            {"id":"v2","type":"text","keyID":"state","blockID":"r2","text":{"content":"closed"}},
            {"id":"v3","type":"text","keyID":"state","blockID":"r3","text":{"content":"open"}}]}
    ],"views":[{"id":"other","type":"table","filters":state("closed"),
        "table":{"columns":[{"id":"title"},{"id":"state","hidden":true}]}}]})
}

fn source() -> Value {
    let columns = json!([{"id":"title","hidden":true},{"id":"links","hidden":true},{"id":"state","hidden":true},
        {"id":"open"},{"id":"closed"},{"id":"all"}]);
    // Overlap row and field IDs with the target. The local "state" must
    // never be used for an external rollup.
    let mut doc = target();
    doc["id"] = json!("a");
    doc["keyValues"][1]["values"][0]["text"]["content"] = json!("closed");
    let fields = doc["keyValues"].as_array_mut().unwrap();
    fields.push(json!({"key":{"id":"links","type":"relation","relation":{"avID":"b","candidateFilters":state("closed")}},
        "values":[
            {"type":"relation","blockID":"r1","relation":{"blockIDs":["r1","r2","r3"]}},
            {"type":"relation","blockID":"r2","relation":{"blockIDs":["r1"]}}]}));
    for id in ["open", "closed", "all"] {
        let mut rule =
            json!({"relationKeyID":"links","keyID":"title","calc":{"operator":"Count all"}});
        if id != "all" {
            rule["filters"] = state(id);
        }
        fields.push(json!({"key":{"id":id,"type":"rollup","rollup":rule}}));
    }
    doc["views"] = json!([
        {"id":"table","type":"table","table":{"columns":columns},"itemIds":["r1","r2","r3"],"filters":state("closed")},
        {"id":"gallery","type":"gallery","gallery":{"fields":columns},"itemIds":["r3","r2","r1"]}
    ]);
    doc
}

fn import(db: &mut Store, doc: &Value, targets: &[(&str, Value)]) -> (i64, i64) {
    let root = tempfile::tempdir().unwrap();
    let data = root.path();
    fs::create_dir_all(data.join("book/.siyuan")).unwrap();
    fs::write(data.join("book/.siyuan/conf.json"), r#"{"name":"book"}"#).unwrap();
    fs::create_dir_all(data.join("storage/av")).unwrap();
    fs::write(data.join("storage/av/a.json"), doc.to_string()).unwrap();
    for (name, other) in targets {
        let file = data.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, other.to_string()).unwrap();
    }
    let book = db.import_workspace(data).unwrap().books[0];
    let id = db
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path == "storage/av/a.json")
        .unwrap()
        .id;
    (book, id)
}

fn counts<'a>(table: &'a Table, row: &str) -> Vec<&'a str> {
    assert_eq!(
        table
            .columns
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        ["open", "closed", "all"]
    );
    let r = table.rows.iter().find(|r| r.id == row).unwrap();
    assert!(r.cells.iter().all(|c| !c.editable));
    r.cells.iter().map(|c| c.text.as_str()).collect()
}

#[test]
fn hidden_keys_and_independent_rollup_rules_use_all_stored_target_rows() {
    let mut db = Store::open(":memory:").unwrap();
    let (book, id) = import(&mut db, &source(), &[("storage/av/b.json", target())]);
    let table = db.table(id).unwrap();
    assert_eq!(table.rows.len(), 2);
    assert_eq!(counts(&table, "r1"), ["2", "1", "3"]);
    assert_eq!(counts(&table, "r2"), ["1", "0", "1"]);
    let gallery = db.gallery_view(id, "gallery").unwrap();
    assert_eq!(gallery.rows.len(), 3);
    assert_eq!(counts(&gallery, "r3"), ["0", "0", "0"]);
    assert_eq!(counts(&gallery, "r1"), ["2", "1", "3"]);
    assert_eq!(counts(&gallery, "r2"), ["1", "0", "1"]);

    let linked = db
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path == "storage/av/b.json")
        .unwrap()
        .id;
    assert_eq!(db.table(linked).unwrap().rows.len(), 1);
    db.save_table(
        linked,
        1,
        vec![CellEdit {
            column: "state".into(),
            row: "r1".into(),
            text: "closed".into(),
        }],
    )
    .unwrap();
    let refreshed = db.table(id).unwrap();
    assert_eq!(refreshed.revision, 1);
    assert_eq!(counts(&refreshed, "r1"), ["1", "2", "3"]);
    assert_eq!(
        counts(&db.gallery_view(id, "gallery").unwrap(), "r2"),
        ["0", "1", "1"]
    );
}

#[test]
fn self_relation_uses_rows_excluded_by_the_selected_view() {
    let mut doc = source();
    doc["keyValues"][2]["key"]["relation"]["avID"] = json!("a");
    let mut db = Store::open(":memory:").unwrap();
    let (_, id) = import(&mut db, &doc, &[]);
    let table = db.table(id).unwrap();
    assert!(table.rows.iter().all(|row| row.id != "r3"));
    assert_eq!(counts(&table, "r1"), ["1", "2", "3"]);
    assert_eq!(counts(&table, "r2"), ["0", "1", "1"]);
}

#[test]
fn duplicate_database_ids_are_scoped_to_the_imported_workspace() {
    let mut db = Store::open(":memory:").unwrap();
    let doc = source();
    let (_, a) = import(&mut db, &doc, &[("storage/av/b.json", target())]);
    let mut other = target();
    other["keyValues"][1]["values"][1]["text"]["content"] = json!("open");
    let (_, b) = import(&mut db, &doc, &[("book/storage/av/b.json", other)]);
    let (_, missing) = import(&mut db, &doc, &[]);
    let (_, ambiguous) = import(
        &mut db,
        &doc,
        &[
            ("storage/av/b.json", target()),
            ("book/storage/av/b.json", target()),
        ],
    );
    assert_eq!(counts(&db.table(a).unwrap(), "r1"), ["2", "1", "3"]);
    assert_eq!(counts(&db.table(b).unwrap(), "r1"), ["3", "0", "3"]);
    for id in [missing, ambiguous] {
        assert_eq!(
            counts(&db.table(id).unwrap(), "r1"),
            ["无法计算", "无法计算", "3"]
        );
    }
}

#[test]
fn a_bad_rollup_filter_never_becomes_an_unfiltered_count_or_breaks_other_columns() {
    for bad in [
        json!([{"column":"unknown","operator":"Is empty","value":{"type":"text"}}]),
        json!([{"column":"state","operator":"unsupported","value":{"type":"text","text":{"content":"open"}}}]),
        json!({"not":"an array"}),
    ] {
        let mut doc = source();
        doc["keyValues"][3]["key"]["rollup"]["filters"] = bad;
        let mut db = Store::open(":memory:").unwrap();
        let (_, id) = import(&mut db, &doc, &[("storage/av/b.json", target())]);
        assert_eq!(counts(&db.table(id).unwrap(), "r1"), ["无法计算", "1", "3"]);
    }
}

#[test]
fn unfiltered_rollups_keep_raw_relation_counts_even_without_a_target() {
    let mut doc = source();
    doc["keyValues"][2]["key"]["relation"] = json!({});
    doc["keyValues"][3]["key"]["rollup"]["filters"] = json!([]);
    doc["keyValues"][4]["key"]["rollup"]["filters"] =
        json!([{"column":"","operator":"","value":null,"combination":"and"}]);
    let mut db = Store::open(":memory:").unwrap();
    let (_, id) = import(&mut db, &doc, &[]);
    assert_eq!(counts(&db.table(id).unwrap(), "r1"), ["3", "3", "3"]);
    assert_eq!(
        counts(&db.gallery_view(id, "gallery").unwrap(), "r3"),
        ["0", "0", "0"]
    );
}

#[test]
fn unusable_target_only_disables_its_filtered_rollups() {
    let mut mismatched = target();
    mismatched["id"] = json!("c");
    let mut duplicate = target();
    duplicate["keyValues"][1]["key"]["id"] = json!("title");
    for broken in [mismatched, duplicate, json!("not a database")] {
        let mut doc = source();
        doc["keyValues"].as_array_mut().unwrap().extend([
            json!({"key":{"id":"self","type":"relation","relation":{"avID":"a"}},"values":[
                {"type":"relation","blockID":"r1","relation":{"blockIDs":["r1","r2","r3"]}}]}),
            json!({"key":{"id":"working","type":"rollup","rollup":{
                "relationKeyID":"self","keyID":"title","calc":{"operator":"Count all"},"filters":state("closed")}}}),
        ]);
        let mut db = Store::open(":memory:").unwrap();
        let (_, id) = import(&mut db, &doc, &[("storage/av/b.json", broken)]);
        let table = db.table(id).unwrap();
        let working = table
            .columns
            .iter()
            .position(|c| c.id == "working")
            .unwrap();
        assert_eq!(table.rows[0].cells[working].text, "2");
        let gallery = db.gallery_view(id, "gallery").unwrap();
        assert_eq!(counts(&gallery, "r1"), ["无法计算", "无法计算", "3"]);
    }
}
