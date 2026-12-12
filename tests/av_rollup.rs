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

fn prices() -> Value {
    let mut data = target();
    let prices:Vec<_> = [0.1,0.2,0.4].into_iter().enumerate().map(|(i,n)|json!({
        "id":format!("price{i}"),"type":"number","keyID":"price","blockID":format!("r{}",i+1),
        "number":{"content":n,"formattedContent":"stale","isNotEmpty":true}
    })).collect();
    data["keyValues"]
        .as_array_mut()
        .unwrap()
        .push(json!({"key":{"id":"price","name":"价格","type":"number"},"values":prices}));
    data
}

fn totals() -> Value {
    let mut doc = source();
    for i in 3..6 {
        let cfg = &mut doc["keyValues"][i]["key"]["rollup"];
        cfg["keyID"] = json!("price");
        cfg["extension"] = json!({"preserve":true});
        cfg["calc"] = json!({"operator":"Sum","result":{"type":"number","content":999},"ext":7});
    }
    let rel = &mut doc["keyValues"][2];
    rel["key"]["relation"]
        .as_object_mut()
        .unwrap()
        .remove("candidateFilters");
    for (i, link) in rel["values"].as_array_mut().unwrap().iter_mut().enumerate() {
        link["id"] = json!(format!("link-{i}"));
        link["keyID"] = json!("links");
    }
    doc
}

fn file_id(db: &Store, book: i64, name: &str) -> i64 {
    db.resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path == format!("storage/av/{name}.json"))
        .unwrap()
        .id
}

#[test]
fn filtered_numbers_follow_destination_edits_and_source_relation_order() {
    let mut db = Store::open(":memory:").unwrap();
    let (book, id) = import(&mut db, &totals(), &[("storage/av/b.json", prices())]);
    let linked = file_id(&db, book, "b");
    let t = db.table(id).unwrap();
    assert_eq!(counts(&t, "r1"), ["0.5", "0.2", "0.7"]);
    let settings = t.columns[0].rollup.as_ref().unwrap();
    assert_eq!(settings.target_field, "价格");
    assert!(settings.filtered && settings.operators.contains(&"Average"));
    db.save_table(
        linked,
        1,
        vec![CellEdit {
            column: "price".into(),
            row: "r3".into(),
            text: "0.9".into(),
        }],
    )
    .unwrap();
    assert!(matches!(
        db.set_table_rollup(id, 1, "open", 1, "Average"),
        Err(obobsang::Error::Conflict)
    ));
    assert_eq!(counts(&db.table(id).unwrap(), "r1"), ["1", "0.2", "1.2"]);
    db.set_table_rollup(id, 1, "open", 2, "Average").unwrap();
    assert_eq!(
        counts(&db.gallery_view(id, "gallery").unwrap(), "r1"),
        ["0.5", "0.2", "1.2"]
    );
    db.set_table_rollup(id, 2, "all", 2, "").unwrap();
    assert_eq!(
        counts(&db.table(id).unwrap(), "r1"),
        ["0.5", "0.2", "0.1, 0.2, 0.9"]
    );
    db.set_table_relation(id, 3, "links", "r1", 2, vec!["r3".into(), "r1".into()])
        .unwrap();
    assert_eq!(
        counts(&db.table(id).unwrap(), "r1"),
        ["0.5", "0", "0.9, 0.1"]
    );
    assert_eq!(
        counts(&db.gallery_view(id, "gallery").unwrap(), "r3"),
        ["", "0", ""]
    );
}

#[test]
fn switching_an_operator_only_changes_the_selected_calc_and_clears_cached_output() {
    let mut doc = totals();
    let mut db = Store::open(":memory:").unwrap();
    let (book, id) = import(&mut db, &doc, &[("storage/av/b.json", prices())]);
    db.set_table_rollup(id, 1, "open", 1, "Sum").unwrap();
    assert_eq!(db.table(id).unwrap().revision, 1);
    for (field, op) in [
        ("open", "Earliest"),
        ("missing", "Sum"),
        ("links", "Count values"),
        ("all", "unknown"),
    ] {
        assert!(db.set_table_rollup(id, 1, field, 1, op).is_err());
    }
    db.set_table_rollup(id, 1, "open", 1, "Median").unwrap();
    assert!(matches!(
        db.set_table_rollup(id, 1, "all", 1, "Max"),
        Err(obobsang::Error::Conflict)
    ));
    let tmp = tempfile::tempdir().unwrap();
    let initial = tmp.path().join("initial");
    let current = tmp.path().join("current");
    db.export_snapshot(book, &initial).unwrap();
    db.export_current(book, &current).unwrap();
    let read = |path: std::path::PathBuf| -> Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    };
    assert_eq!(read(initial.join("storage/av/a.json")), doc);
    doc["keyValues"][3]["key"]["rollup"]["calc"] =
        json!({"operator":"Median","result":null,"ext":7});
    assert_eq!(read(current.join("storage/av/a.json")), doc);
    assert_eq!(read(current.join("storage/av/b.json")), prices());
    assert_eq!(db.table(id).unwrap().revision, 2);
}

#[test]
fn ambiguous_or_unsupported_definitions_do_not_enable_writes() {
    for (key, val) in [
        ("calc", json!({"operator":"Sum","Operator":"Average"})),
        ("calc", json!({"operator":"Template"})),
        ("calc", json!("Sum")),
        ("keyID", json!("absent")),
        ("relationKeyID", json!("title")),
        ("filters", json!([{"column":"lost","operator":"="}])),
    ] {
        let mut doc = totals();
        doc["keyValues"][3]["key"]["rollup"][key] = val;
        let mut db = Store::open(":memory:").unwrap();
        let (_, id) = import(&mut db, &doc, &[("storage/av/b.json", prices())]);
        let before = db.table(id).unwrap();
        assert!(before.columns[0].rollup.is_none());
        assert!(db.set_table_rollup(id, 1, "open", 1, "Min").is_err());
        assert_eq!(db.table(id).unwrap().revision, 1);
        assert_eq!(counts(&before, "r1")[1..], ["0.2", "0.7"]);
    }
    let mut db = Store::open(":memory:").unwrap();
    let (_, id) = import(
        &mut db,
        &totals(),
        &[
            ("storage/av/b.json", prices()),
            ("book/storage/av/b.json", prices()),
        ],
    );
    let t = db.table(id).unwrap();
    assert_eq!(counts(&t, "r1"), ["无法计算"; 3]);
    assert!(db.set_table_rollup(id, 1, "open", 1, "Min").is_err());
}

#[test]
fn sparse_cells_and_checkbox_defaults_follow_native_render_context() {
    let mut doc = totals();
    let mut target = prices();
    target["keyValues"][2]["values"]
        .as_array_mut()
        .unwrap()
        .pop();
    target["keyValues"][2]["values"][0]["number"] = json!({"content":0,"isNotEmpty":false});
    target["keyValues"].as_array_mut().unwrap().push(json!({
        "key":{"id":"done","type":"checkbox"},"values":[
            {"id":"yes","blockID":"r1","type":"checkbox","checkbox":{"checked":true}}]
    }));
    for (i, op) in ["Count empty", "Count values", "Percent unchecked"]
        .iter()
        .enumerate()
    {
        let cfg = &mut doc["keyValues"][i + 3]["key"]["rollup"];
        cfg["calc"]["operator"] = json!(op);
        cfg.as_object_mut().unwrap().remove("filters");
    }
    doc["keyValues"][5]["key"]["rollup"]["keyID"] = json!("done");
    let mut db = Store::open(":memory:").unwrap();
    let (_, id) = import(&mut db, &doc, &[("storage/av/b.json", target.clone())]);
    assert_eq!(counts(&db.table(id).unwrap(), "r1"), ["1", "2", "66.67%"]);
    assert_eq!(
        counts(&db.gallery_view(id, "gallery").unwrap(), "r3"),
        ["0", "0", ""]
    );
    doc["keyValues"][5]["key"]["rollup"]["filters"] = state("open");
    let (_, id) = import(&mut db, &doc, &[("storage/av/b.json", target)]);
    assert_eq!(counts(&db.table(id).unwrap(), "r1"), ["2", "3", "50%"]);
}

#[test]
fn dates_use_start_times_and_multi_select_unique_values_keep_first_seen_order() {
    let mut doc = totals();
    let mut target = prices();
    let cells: Vec<_> = [1767268800000i64, 1767355200000, 1767528000000]
        .iter()
        .enumerate()
        .map(|(i, start)| {
            json!({
                "type":"date","blockID":format!("r{}",i+1),
                "date":{"content":start,"isNotEmpty":true,"hasEndDate":true,
                        "content2":1768737600000i64,"isNotEmpty2":true,"isNotTime":true}
            })
        })
        .collect();
    target["keyValues"].as_array_mut().unwrap().extend([
        json!({"key":{"id":"day","type":"date"},"values":cells}),
        json!({"key":{"id":"tags","type":"mSelect"},"values":[
            {"type":"mSelect","blockID":"r1","mSelect":[{"content":"甲"},{"content":"乙"}]},
            {"type":"mSelect","blockID":"r2","mSelect":[{"content":"乙"},{"content":"丙"}]},
            {"type":"mSelect","blockID":"r3","mSelect":[{"content":"甲"},{"content":"乙"}]}
        ]}),
    ]);
    for (i, (field, op)) in [
        ("day", "Range"),
        ("tags", "Unique values"),
        ("tags", "Count unique values"),
    ]
    .iter()
    .enumerate()
    {
        let cfg = &mut doc["keyValues"][i + 3]["key"]["rollup"];
        cfg["calc"]["operator"] = json!(op);
        cfg["keyID"] = json!(field);
        cfg.as_object_mut().unwrap().remove("filters");
    }
    let mut db = Store::open(":memory:").unwrap();
    let (_, id) = import(&mut db, &doc, &[("storage/av/b.json", target)]);
    assert_eq!(
        counts(&db.table(id).unwrap(), "r1"),
        ["3 天", "甲 乙, 丙", "2"]
    );
    db.set_table_rollup(id, 1, "open", 1, "Latest").unwrap();
    let expected = chrono::DateTime::from_timestamp_millis(1767528000000)
        .unwrap()
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d")
        .to_string();
    assert_eq!(counts(&db.table(id).unwrap(), "r1")[0], expected);
}

#[test]
fn overflowing_sum_preserves_the_previous_operator_and_revision() {
    let mut doc = totals();
    let mut target = prices();
    doc["keyValues"][3]["key"]["rollup"]["calc"]["operator"] = json!("Count all");
    for cell in target["keyValues"][2]["values"].as_array_mut().unwrap() {
        cell["number"]["content"] = json!(1e308);
    }
    let mut db = Store::open(":memory:").unwrap();
    let (_, id) = import(&mut db, &doc, &[("storage/av/b.json", target)]);
    let before = db.table(id).unwrap();
    assert_eq!(counts(&before, "r1")[0], "2");
    assert!(db.set_table_rollup(id, 1, "open", 1, "Sum").is_err());
    let after = db.table(id).unwrap();
    assert_eq!(after.revision, before.revision);
    assert_eq!(counts(&after, "r1"), counts(&before, "r1"));
    assert_eq!(
        after.columns[0].rollup.as_ref().unwrap().operator,
        "Count all"
    );
    db.set_table_rollup(id, 1, "open", 1, "Average").unwrap();
    assert_eq!(
        counts(&db.table(id).unwrap(), "r1")[0],
        1e308f64.to_string()
    );
}
