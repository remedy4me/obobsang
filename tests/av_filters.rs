use obobsang::{
    Error, Store,
    av::{CellEdit, Table},
};
use serde_json::{Value, json};
use std::fs;

fn sample() -> Value {
    let mut fields = vec![];
    for (kind, data) in [
        ("block", json!(["Alpha", "Beta", "Gamma", "Delta"])),
        ("text", json!(["重要", "普通", "重要", ""])),
        ("phone", json!(["1001", "1002", "2003", "2004"])),
        ("email", json!(["a@a.cn", "b@b.cn", "c@c.cn", "d@d.cn"])),
        (
            "url",
            json!([
                "https://a.cn",
                "https://b.cn",
                "https://c.cn",
                "https://d.cn"
            ]),
        ),
        ("number", json!([0, 20, 30.5, null])),
        ("checkbox", json!([true, false, true, false])),
        ("select", json!([["A"], ["A"], ["B"], ["B"]])),
        ("mSelect", json!([["A", "B"], ["A"], ["B"], []])),
    ] {
        let mut key = json!({"id":kind,"type":kind,"name":format!("{kind}列")});
        if matches!(kind, "select" | "mSelect") {
            key["options"] = json!([{"name":"A","color":"1"},{"name":"B","color":"2"}]);
        }
        let mut values = vec![];
        for (i, data) in data.as_array().unwrap().iter().enumerate() {
            let mut cell = json!({"id":format!("{kind}{i}"),"keyID":kind,"blockID":format!("r{}",i+1),"type":kind});
            match kind {
                "select" | "mSelect" => {
                    cell["mSelect"] = json!(
                        data.as_array()
                            .unwrap()
                            .iter()
                            .map(
                                |label| json!({"content":label,"color":if label=="A"{"1"}else{"2"}})
                            )
                            .collect::<Vec<_>>()
                    )
                }
                "number" => {
                    cell["number"] = json!({"content":if data.is_null(){json!(0)}else{data.clone()},"isNotEmpty":!data.is_null()})
                }
                "checkbox" => cell["checkbox"] = json!({"checked":data}),
                "block" => {
                    cell["isDetached"] = json!(true);
                    cell["block"] = json!({"content":data});
                }
                _ => cell[kind] = json!({"content":data}),
            }
            values.push(cell);
        }
        fields.push(json!({"key":key,"values":values}));
    }
    json!({"spec":17,"id":"a","name":"查询","keyValues":fields,"extra":123,"views":[
        {"id":"v","type":"table","table":{"columns":[{"id":"block"},{"id":"number","hidden":true}]},"itemIds":["r3","r2","r1","r4"],"icon":"📚"},
        {"id":"g","type":"gallery","gallery":{"fields":[{"id":"block"}]},"itemIds":["r4","r1","r2","r3"]},
        {"id":"other","type":"table","table":{},"itemIds":["r1","r2","r3","r4"]}
    ]})
}

fn fixture(doc: &Value) -> (Store, i64, i64) {
    let root = tempfile::tempdir().unwrap();
    let data = root.path();
    fs::create_dir_all(data.join("book/.siyuan")).unwrap();
    fs::write(data.join("book/.siyuan/conf.json"), r#"{"name":"book"}"#).unwrap();
    fs::create_dir_all(data.join("storage/av")).unwrap();
    fs::write(data.join("storage/av/a.json"), doc.to_string()).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(data).unwrap().books[0];
    let id = db
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path.ends_with("a.json"))
        .unwrap()
        .id;
    (db, book, id)
}

fn current(db: &Store, book: i64) -> Value {
    let root = tempfile::tempdir().unwrap();
    let out = root.path().join("export");
    db.export_current(book, &out).unwrap();
    serde_json::from_slice(&fs::read(out.join("storage/av/a.json")).unwrap()).unwrap()
}

fn rules(combination: &str, conditions: Vec<Value>) -> Value {
    json!([{"column":"","operator":"","value":null,"combination":combination,"filters":conditions}])
}
fn leaf(kind: &str, operator: &str, content: Value) -> Value {
    let value = match kind {
        "checkbox" => json!({"type":"checkbox","checkbox":{"checked":operator=="Is true"}}),
        _ if content.is_null() => json!({"type":kind,(kind):{}}),
        "number" => json!({"type":kind,"number":{"content":content,"isNotEmpty":true}}),
        "select" | "mSelect" => json!({"type":kind,"mSelect":content}),
        _ => json!({"type":kind,(kind):{"content":content}}),
    };
    json!({"column":kind,"operator":operator,"value":value})
}
fn ids(table: &Table) -> Vec<&str> {
    table.rows.iter().map(|row| row.id.as_str()).collect()
}

#[test]
fn hidden_columns_round_trip_with_independent_table_and_gallery_filters() {
    let original = sample();
    let (db, book, id) = fixture(&original);
    let view = db.table(id).unwrap();
    assert!(view.can_edit_filters && !view.has_filters);
    assert!(
        view.filter_fields
            .iter()
            .any(|c| c.id == "number" && c.name == "number列")
    );
    assert!(!view.columns.iter().any(|c| c.id == "number"));
    let and = rules(
        "and",
        vec![
            leaf("number", ">=", json!(20)),
            leaf("text", "=", json!("重要")),
        ],
    );
    let or = rules(
        "or",
        vec![
            leaf("number", "=", json!(0)),
            leaf("text", "Is empty", Value::Null),
        ],
    );
    db.set_table_filters(id, 1, "v", and.clone()).unwrap();
    db.set_table_filters(id, 2, "g", or.clone()).unwrap();
    let view = db.table(id).unwrap();
    assert!(view.can_edit_filters && view.has_filters && view.filter_error.is_none());
    assert_eq!(view.total_rows, 4);
    assert_eq!(view.filters, and);
    assert_eq!(ids(&view), ["r3"]);
    let gallery = db.gallery_view(id, "g").unwrap();
    assert_eq!(gallery.columns.len(), 1);
    assert_eq!(gallery.total_rows, 4);
    assert!(gallery.filter_fields.iter().any(|c| c.id == "text"));
    assert_eq!(ids(&gallery), ["r4", "r1"]);
    assert_eq!(gallery.filters, or);
    let other = db.table_view(id, "other").unwrap();
    assert_eq!(ids(&other), ["r1", "r2", "r3", "r4"]);
    assert!(!other.has_filters);
    let saved = current(&db, book);
    assert_eq!(saved["keyValues"], original["keyValues"]);
    assert_eq!(saved["views"][0]["filters"], and);
    assert_eq!(saved["views"][1]["filters"], or);
    assert_eq!(saved["views"][2], original["views"][2]);
    assert_eq!(saved["views"][0]["icon"], "📚");
    let (reopened, _, resource) = fixture(&saved);
    assert_eq!(ids(&reopened.table(resource).unwrap()), ["r3"]);
    assert_eq!(
        ids(&reopened.gallery_view(resource, "g").unwrap()),
        ["r4", "r1"]
    );
    db.set_table_filters(id, 3, "v", json!([])).unwrap();
    let cleared = db.table(id).unwrap();
    assert!(!cleared.has_filters);
    assert_eq!(ids(&cleared), ["r3", "r2", "r1", "r4"]);
    assert_eq!(current(&db, book)["views"][1], saved["views"][1]);
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("snapshot");
    db.export_snapshot(book, &out).unwrap();
    assert_eq!(
        fs::read_to_string(out.join("storage/av/a.json")).unwrap(),
        original.to_string()
    );
}

#[test]
fn native_operators_match_typed_values_and_distinguish_empty_from_zero() {
    let (db, _, id) = fixture(&sample());
    for (i, (condition, expected)) in [
        (leaf("block", "Starts with", json!("Al")), vec!["r1"]),
        (leaf("text", "Contains", json!("重")), vec!["r3", "r1"]),
        (leaf("email", "Ends with", json!("@d.cn")), vec!["r4"]),
        (leaf("url", "=", json!("https://b.cn")), vec!["r2"]),
        (leaf("phone", "Starts with", json!("20")), vec!["r3", "r4"]),
        (leaf("number", "=", json!(0)), vec!["r1"]),
        (leaf("number", "Is empty", Value::Null), vec!["r4"]),
        (leaf("number", ">", json!(30.25)), vec!["r3"]),
        (leaf("checkbox", "Is true", Value::Null), vec!["r3", "r1"]),
        (
            leaf("select", "=", json!([{"content":"B","color":"2"}])),
            vec!["r3", "r4"],
        ),
        (
            leaf("mSelect", "Contains", json!([{"content":"A","color":"1"}])),
            vec!["r2", "r1"],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let filters = rules("and", vec![condition]);
        db.set_table_filters(id, i as i64 + 1, "v", filters.clone())
            .unwrap_or_else(|e| panic!("{filters} {e}"));
        let view = db.table(id).unwrap();
        assert_eq!(ids(&view), expected, "{filters}");
        assert!(view.filter_error.is_none());
    }
}

fn group<'a>(view: &'a Value, id: &str) -> &'a Value {
    view["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["id"] == id)
        .unwrap()
}

#[test]
fn matching_rows_change_after_edits_but_group_cache_preserves_filtered_members() {
    let (db, book, id) = fixture(&sample());
    db.set_table_group(id, 1, "v", Some("select"), true)
        .unwrap();
    let before = current(&db, book);
    let filters = rules("and", vec![leaf("number", ">=", json!(20))]);
    db.set_table_filters(id, 2, "v", filters.clone()).unwrap();
    let view = db.table(id).unwrap();
    assert_eq!(ids(&view), ["r3", "r2"]);
    let groups = view.grouping.unwrap().groups;
    assert_eq!(groups[0].rows, ["r2"]);
    assert_eq!(groups[1].rows, ["r3"]);
    assert!(!groups[0].hidden);
    let a = &groups[0].id;
    let b = &groups[1].id;
    let saved = current(&db, book);
    assert_eq!(saved["views"][0]["groups"], before["views"][0]["groups"]);
    assert_eq!(
        saved["views"][0]["groupCreated"],
        before["views"][0]["groupCreated"]
    );
    db.save_table(
        id,
        3,
        vec![CellEdit {
            column: "number".into(),
            row: "r2".into(),
            text: "1".into(),
        }],
    )
    .unwrap();
    let view = db.table(id).unwrap();
    assert_eq!(ids(&view), ["r3"]);
    assert_eq!(view.total_rows, 4);
    assert_eq!(view.filters, filters);
    let refreshed = view.grouping.unwrap().groups;
    assert!(refreshed[0].hidden && refreshed[0].rows.is_empty());
    assert_eq!(refreshed[1].rows, ["r3"]);
    let updated = current(&db, book);
    let v = &updated["views"][0];
    assert_eq!(group(v, a)["groupItemIds"], json!(["r2", "r1"]));
    assert_eq!(group(v, a)["groupHidden"], 1);
    assert_eq!(group(v, b)["groupItemIds"], json!(["r3", "r4"]));
    db.save_table(
        id,
        4,
        vec![CellEdit {
            column: "select".into(),
            row: "r3".into(),
            text: json!(["A"]).to_string(),
        }],
    )
    .unwrap();
    let moved = db.table(id).unwrap().grouping.unwrap().groups;
    assert_eq!(moved[0].rows, ["r3"]);
    assert!(!moved[0].hidden && moved[1].hidden);
    let after = current(&db, book);
    assert_eq!(group(&after["views"][0], b)["groupItemIds"], json!(["r4"]));
    db.set_table_filters(id, 5, "v", json!([])).unwrap();
    let all = db.table(id).unwrap().grouping.unwrap().groups;
    assert_eq!(all[0].rows.len(), 3);
    assert_eq!(all[1].rows, ["r4"]);
    assert!(!all[0].hidden && !all[1].hidden);
}

#[test]
fn unsupported_condition_disables_the_entire_filter_without_dropping_groups_or_data() {
    let mut doc = sample();
    let valid = leaf("block", "=", json!("Alpha"));
    let mut unknown = leaf("text", "custom operator", json!("重要"));
    unknown["extension"] = json!({"mode":"custom"});
    doc["views"][0]["filters"] = rules("and", vec![valid, unknown]);
    doc["views"][0]["group"] = json!({"field":"select","order":3,"method":0,"hideEmpty":false});
    let (db, book, id) = fixture(&doc);
    let view = db.table(id).unwrap();
    assert!(view.has_filters && view.filter_error.is_some() && !view.can_edit_filters);
    assert_eq!(view.total_rows, 4);
    assert_eq!(ids(&view), ["r3", "r2", "r1", "r4"]);
    let groups = view.grouping.unwrap().groups;
    assert_eq!(groups[0].rows, ["r2", "r1"]);
    assert_eq!(groups[1].rows, ["r3", "r4"]);
    assert!(db.set_table_filters(id, 1, "v", json!([])).is_err());
    assert_eq!(current(&db, book), doc);
}

#[test]
fn stale_revision_and_invalid_rules_never_replace_a_saved_filter() {
    let (db, book, id) = fixture(&sample());
    let valid = leaf("text", "=", json!("重要"));
    db.set_table_filters(id, 1, "v", rules("or", vec![valid.clone()]))
        .unwrap();
    let before = current(&db, book);
    assert!(matches!(
        db.set_table_filters(id, 1, "v", json!([])),
        Err(Error::Conflict)
    ));
    assert!(db.set_table_filters(id, 2, "missing", json!([])).is_err());
    let mut mismatch = valid.clone();
    mismatch["column"] = json!("number");
    let mut unknown = valid.clone();
    unknown["column"] = json!("unknown");
    let mut extension = valid.clone();
    extension["future"] = json!(true);
    let mut empty = leaf("text", "Is empty", Value::Null);
    empty["value"] = Value::Null;
    for invalid in [
        mismatch,
        unknown,
        extension,
        empty,
        leaf("text", "Is true", json!("abc")),
        leaf("number", ">", json!("NaN")),
        leaf("number", "=", json!("12")),
        leaf("select", "=", json!([{"content":"other","color":"1"}])),
        leaf(
            "mSelect",
            "Contains",
            json!([{"content":"A","color":"1"},{"content":"A","color":"1"}]),
        ),
    ] {
        let filters = rules("and", vec![valid.clone(), invalid]);
        assert!(
            db.set_table_filters(id, 2, "v", filters.clone()).is_err(),
            "{filters}"
        );
    }
    for filters in [
        json!({}),
        rules("xor", vec![valid.clone()]),
        rules("or", vec![rules("xor", vec![valid.clone()])[0].clone()]),
        rules("and", vec![valid; 65]),
    ] {
        assert!(
            db.set_table_filters(id, 2, "v", filters.clone()).is_err(),
            "{filters}"
        );
    }
    assert_eq!(db.table(id).unwrap().revision, 2);
    assert_eq!(current(&db, book), before);
}

#[test]
fn existing_extensions_at_any_depth_are_not_silently_replaced() {
    let valid = leaf("text", "=", json!("重要"));
    let mut extra = rules("and", vec![valid.clone()]);
    extra[0]["filters"][0]["value"]["text"]["extension"] = json!(42);
    let mut nested = rules(
        "and",
        vec![
            valid.clone(),
            rules(
                "or",
                vec![valid.clone(), leaf("block", "=", json!("Alpha"))],
            )[0]
            .clone(),
        ],
    );
    nested[0]["filters"][1]["extension"] = json!({"private":true});
    for filters in [extra, nested] {
        let mut doc = sample();
        doc["views"][0]["filters"] = filters.clone();
        let (db, book, id) = fixture(&doc);
        let view = db.table(id).unwrap();
        assert!(view.has_filters && !view.can_edit_filters, "{filters}");
        assert!(db.set_table_filters(id, 1, "v", json!([])).is_err());
        assert!(
            db.set_table_filters(id, 1, "v", rules("and", vec![valid.clone()]))
                .is_err()
        );
        assert_eq!(current(&db, book), doc);
    }
}

#[test]
fn nested_native_gallery_rules_filter_once_before_multi_select_projection() {
    let mut doc = sample();
    let mut condition = leaf("text", "=", json!("重要"));
    condition["column"] = json!("priority");
    doc["keyValues"][1]["key"]["id"] = json!("priority");
    for cell in doc["keyValues"][1]["values"].as_array_mut().unwrap() {
        cell["keyID"] = json!("priority");
    }
    let alternatives = rules(
        "or",
        vec![
            leaf("number", "=", json!(0)),
            leaf("block", "=", json!("Gamma")),
        ],
    );
    doc["views"][1]["filters"] = rules("and", vec![condition, alternatives[0].clone()]);
    doc["views"][1]["group"] = json!({"field":"mSelect","method":0,"order":3,"hideEmpty":true});
    let (db, book, id) = fixture(&doc);
    let gallery = db.gallery_view(id, "g").unwrap();
    assert!(gallery.has_filters && gallery.filter_error.is_none());
    assert!(gallery.can_edit_filters);
    assert_eq!(gallery.total_rows, 4);
    assert_eq!(ids(&gallery), ["r1", "r3"]);
    let groups = gallery.grouping.unwrap().groups;
    assert_eq!(groups[0].rows, ["r1"]);
    assert_eq!(groups[1].rows, ["r1", "r3"]);
    assert!(groups[2].rows.is_empty() && groups[2].hidden);
    assert_eq!(current(&db, book), doc);
}

#[test]
fn placeholder_is_inactive_and_sparse_cells_still_participate_in_empty_checks() {
    let mut doc = sample();
    doc["views"][0]["filters"] =
        json!([{"column":"","operator":"","value":null,"combination":"and"}]);
    doc["keyValues"][1]["values"]
        .as_array_mut()
        .unwrap()
        .remove(1);
    let (db, _, id) = fixture(&doc);
    let view = db.table(id).unwrap();
    assert!(view.can_edit_filters && !view.has_filters);
    assert_eq!(ids(&view), ["r3", "r2", "r1", "r4"]);
    db.set_table_filters(id, 1, "v", json!([leaf("text", "Is empty", Value::Null)]))
        .unwrap();
    assert_eq!(ids(&db.table(id).unwrap()), ["r2", "r4"]);
    db.set_table_filters(id, 2, "v", json!([leaf("number", ">", json!(100))]))
        .unwrap();
    let none = db.table(id).unwrap();
    assert!(none.has_filters && none.filter_error.is_none());
    assert_eq!(none.total_rows, 4);
    assert!(none.rows.is_empty());
}

#[test]
fn native_choice_colors_come_from_the_catalog_and_reapplying_is_idempotent() {
    let (db, book, id) = fixture(&sample());
    let mut condition = leaf(
        "select",
        "=",
        json!([{"content":"B","color":"13"},{"content":"A"}]),
    );
    condition["valueSource"] = json!("stored");
    let flat = json!([condition]);
    db.set_table_filters(id, 1, "v", flat.clone()).unwrap();
    let table = db.table(id).unwrap();
    assert_eq!(table.revision, 2);
    assert_eq!(table.filters[0]["combination"], "and");
    let item = &table.filters[0]["filters"][0];
    assert_eq!(item["valueSource"], "stored");
    assert_eq!(
        item["value"]["mSelect"],
        json!([{"content":"B","color":"2"},{"content":"A","color":"1"}])
    );
    let after = current(&db, book);
    db.set_table_filters(id, 2, "v", flat).unwrap();
    assert_eq!(db.table(id).unwrap().revision, 2);
    assert_eq!(current(&db, book), after);
}

#[test]
fn read_only_legacy_rules_and_unrepresentable_trees_remain_intact() {
    let mut legacy = sample();
    legacy["spec"] = json!(1);
    let condition = leaf("block", "=", json!("Alpha"));
    legacy["views"][0]["table"]["filters"] = json!([condition.clone()]);
    let (db, book, id) = fixture(&legacy);
    let view = db.table(id).unwrap();
    assert!(view.has_filters && !view.can_edit_filters && view.filter_error.is_none());
    assert_eq!(ids(&view), ["r1"]);
    assert!(db.set_table_filters(id, 1, "v", json!([])).is_err());
    assert_eq!(current(&db, book), legacy);

    let mut tree = sample();
    tree["subItems"] = json!({"enabled":true});
    tree["views"][0]["filters"] = json!([condition]);
    let (db, book, id) = fixture(&tree);
    let view = db.table(id).unwrap();
    assert!(view.has_filters && !view.can_edit_filters && view.filter_error.is_some());
    assert_eq!(view.rows.len(), 4);
    assert!(db.set_table_filters(id, 1, "v", json!([])).is_err());
    assert_eq!(current(&db, book), tree);
}

#[test]
fn unsupported_writes_never_clear_an_existing_rule_by_accident() {
    let (db, book, id) = fixture(&sample());
    let condition = leaf("text", "=", json!("重要"));
    db.set_table_filters(id, 1, "v", json!([condition.clone()]))
        .unwrap();
    let saved = current(&db, book);
    for replacement in [
        Value::Null,
        json!({"filters":[]}),
        json!([{"combination":"or","filters":[]}]),
        json!([{"combination":"and","filters":"bad"}]),
        rules("and", vec![condition; 65]),
        json!([leaf("text", "=", json!("x".repeat(4097)))]),
        json!([leaf("text", "Contains", json!("x\u{0}"))]),
    ] {
        assert!(db.set_table_filters(id, 2, "v", replacement).is_err());
    }
    assert_eq!(db.table(id).unwrap().revision, 2);
    assert_eq!(current(&db, book), saved);
}

fn branch(mode: &str, items: Vec<Value>) -> Value {
    rules(mode, items)[0].clone()
}
fn depth_four() -> Value {
    branch(
        "and",
        vec![
            branch(
                "or",
                vec![
                    leaf("block", "=", json!("Beta")),
                    branch(
                        "and",
                        vec![
                            leaf("text", "=", json!("重要")),
                            branch(
                                "or",
                                vec![
                                    leaf("number", "=", json!(0)),
                                    leaf("select", "=", json!([{"content":"B","color":"2"}])),
                                ],
                            ),
                        ],
                    ),
                ],
            ),
            leaf("checkbox", "Is true", Value::Null),
        ],
    )
}

#[test]
fn all_four_group_levels_are_editable_and_preview_is_non_mutating() {
    let mut source = sample();
    let first = depth_four();
    source["views"][0]["filters"] = json!([first]);
    source["views"][1]["filters"] = rules("or", vec![leaf("phone", "Starts with", json!("2"))]);
    let (db, book, id) = fixture(&source);
    let view = db.table(id).unwrap();
    assert!(view.can_edit_filters);
    assert_eq!(ids(&view), ["r3", "r1"]);
    let mut edit = first;
    edit["filters"].as_array_mut().unwrap().reverse();
    edit["combination"] = json!("or");
    let filters = json!([edit]);
    assert_eq!(
        db.preview_table_filters(id, 1, "v", filters.clone())
            .unwrap(),
        3
    );
    assert_eq!(db.preview_table_filters(id, 1, "v", json!([])).unwrap(), 4);
    assert_eq!(current(&db, book), source);
    db.set_table_filters(id, 1, "v", filters.clone()).unwrap();
    assert_eq!(ids(&db.table(id).unwrap()), ["r3", "r2", "r1"]);
    assert_eq!(ids(&db.gallery_view(id, "g").unwrap()), ["r4", "r3"]);
    assert!(matches!(
        db.preview_table_filters(id, 1, "v", json!([])),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        db.set_table_filters(id, 1, "v", json!([])),
        Err(Error::Conflict)
    ));
    db.set_table_filters(id, 2, "v", filters.clone()).unwrap();
    assert_eq!(db.table(id).unwrap().revision, 2);
    source["views"][0]["filters"] = filters;
    let exported = current(&db, book);
    assert_eq!(exported, source);
    let (reopened, _, file) = fixture(&exported);
    assert_eq!(ids(&reopened.table(file).unwrap()), ["r3", "r2", "r1"]);
    reopened.set_table_filters(file, 1, "v", json!([])).unwrap();
    assert_eq!(reopened.table(file).unwrap().rows.len(), 4);
}

#[test]
fn implicit_root_is_counted_and_a_broken_branch_cannot_hide_behind_a_match() {
    let (db, book, id) = fixture(&sample());
    let yes = leaf("block", "Is not empty", Value::Null);
    let one = leaf("number", "=", json!(0));
    let two = leaf("select", "=", json!([{"content":"A","color":"99"}]));
    let children = vec![branch("or", vec![one, two]), yes.clone()];
    db.set_table_filters(id, 1, "v", json!(children)).unwrap();
    let before = current(&db, book);
    let saved = &before["views"][0]["filters"][0];
    assert_eq!(saved["combination"], "and");
    assert_eq!(
        saved["filters"][0]["filters"][1]["value"]["mSelect"][0]["color"],
        "1"
    );
    assert_eq!(ids(&db.table(id).unwrap()), ["r2", "r1"]);
    let groups = vec![
        branch("and", vec![yes.clone(); 32]),
        branch("or", vec![yes.clone(); 32]),
    ];
    assert_eq!(
        db.preview_table_filters(id, 2, "v", json!(groups)).unwrap(),
        4
    );
    for invalid in [
        json!([depth_four(), yes.clone()]),
        rules(
            "and",
            vec![
                branch("or", vec![yes.clone(); 33]),
                branch("or", vec![yes.clone(); 32]),
            ],
        ),
        rules("and", vec![branch("and", vec![yes.clone()]); 64]),
        rules("or", vec![yes.clone(), branch("or", vec![])]),
        rules("or", vec![yes.clone(), branch("and", vec![])]),
        rules("or", vec![yes.clone(), branch("xor", vec![yes.clone()])]),
        rules(
            "or",
            vec![yes.clone(), json!({"combination":"and","filters":false})],
        ),
        rules(
            "or",
            vec![
                yes.clone(),
                json!({"combination":"and","column":"number","filters":[yes]}),
            ],
        ),
        rules("or", vec![yes.clone(), branch("and", vec![Value::Null])]),
        rules(
            "or",
            vec![
                yes.clone(),
                branch(
                    "or",
                    vec![json!({"column":"missing","operator":"=","value":{}})],
                ),
            ],
        ),
    ] {
        assert!(
            db.preview_table_filters(id, 2, "v", invalid.clone())
                .is_err(),
            "{invalid}"
        );
        assert!(
            db.set_table_filters(id, 2, "v", invalid.clone()).is_err(),
            "{invalid}"
        );
    }
    assert_eq!(db.table(id).unwrap().revision, 2);
    assert_eq!(current(&db, book), before);
}

#[test]
fn nested_date_filters_and_repeated_columns_remain_independent() {
    let mut source = sample();
    let start = 1_777_777_777_000_i64;
    source["keyValues"].as_array_mut().unwrap().push(json!({
        "key":{"id":"when","type":"date","name":"起止"},"values":[
        {"id":"d1","blockID":"r1","keyID":"when","type":"date","date":{"content":start,"isNotEmpty":true,"content2":start+604800000,"hasEndDate":true,"isNotEmpty2":true,"isNotTime":true}},
        {"id":"d2","blockID":"r2","keyID":"when","type":"date","date":{"content":start,"isNotEmpty":true,"isNotTime":true}}]
    }));
    let (db, book, id) = fixture(&source);
    let at = |side: &str| json!({"column":"when","operator":"=","valueSource":"stored","dateEndpoint":side,"value":{"type":"date","date":{"content":start,"isNotEmpty":true,"isNotTime":true}}});
    let dynamic = json!({"column":"when","operator":"Is between","dateEndpoint":"end","relativeDate":{"direction":-1,"count":2,"unit":1},"relativeDate2":{"direction":1,"count":3,"unit":2},"value":{"type":"date"}});
    let tree = rules(
        "and",
        vec![
            at("start"),
            branch(
                "or",
                vec![
                    at("end"),
                    branch("and", vec![dynamic, leaf("block", "=", json!("missing"))]),
                ],
            ),
        ],
    );
    assert_eq!(
        db.preview_table_filters(id, 1, "v", tree.clone()).unwrap(),
        1
    );
    db.set_table_filters(id, 1, "v", tree.clone()).unwrap();
    assert_eq!(ids(&db.table(id).unwrap()), ["r2"]);
    source["views"][0]["filters"] = tree.clone();
    let mut broken = tree;
    broken[0]["filters"][1]["filters"][1]["filters"][0]["relativeDate2"]["count"] = json!(1000);
    assert!(db.set_table_filters(id, 2, "v", broken).is_err());
    assert_eq!(current(&db, book), source);
}
