use obobsang::{Error, Store, av::CellEdit};
use serde_json::{Value, json};
use std::fs;

fn sample() -> Value {
    json!({"spec": 17, "id":"a", "name":"任务", "custom":{"a":1}, "keyValues":[
        {"key":{"id":"title","type":"block","name":"标题"},"values":[
            {"id":"t1","type":"block","blockID":"r1","isDetached":true,"block":{"content":"One"}},
            {"id":"t2","type":"block","blockID":"r2","isDetached":true,"block":{"content":"Two"}},
            {"id":"t3","type":"block","blockID":"r3","isDetached":true,"block":{"content":"Three"}},
            {"id":"t4","type":"block","blockID":"r4","isDetached":true,"block":{"content":"Four"}}]},
        {"key":{"id":"state","type":"select","name":"状态","options":[
            {"name":"Todo","color":"1"},{"name":"Done","color":"2"},{"name":"Unused","color":"3"}]},
         "values":[
            {"id":"s1","keyID":"state","type":"select","blockID":"r1","mSelect":[{"content":"Todo","color":"1"}]},
            {"id":"s2","keyID":"state","type":"select","blockID":"r2","mSelect":[{"content":"Done","color":"2"}]},
            {"id":"s3","keyID":"state","type":"select","blockID":"r3","mSelect":[{"content":"Todo","color":"1"}]}]},
        {"key":{"id":"tags","type":"mSelect","name":"标签","options":[
            {"name":"红、绿","color":"4"},{"name":"Blue","color":"5"}]},
         "values":[
            {"id":"m1","keyID":"tags","type":"mSelect","blockID":"r1","mSelect":[{"content":"Blue","color":"5"},{"content":"红、绿","color":"4"}]},
            {"id":"m2","keyID":"tags","type":"mSelect","blockID":"r2","mSelect":[{"content":"红、绿","color":"4"}]},
            {"id":"m3","keyID":"tags","type":"mSelect","blockID":"r3","mSelect":[{"content":"Blue","color":"5"}]},
            {"id":"m4","keyID":"tags","type":"mSelect","blockID":"r4","mSelect":[]}]}
    ],"views":[
        {"id":"v","type":"table","table":{"columns":[{"id":"title"},{"id":"state","hidden":true},{"id":"tags"}]},"itemIds":["r3","r2","r1","r4"]},
        {"id":"g","type":"gallery","gallery":{"fields":[{"id":"title"}]},"itemIds":["r4","r1","r2","r3"]},
        {"id":"other","type":"table","table":{},"itemIds":["r1","r2","r3","r4"]}
    ]})
}

fn native() -> Value {
    let mut doc = sample();
    let key = &doc["keyValues"][1]["key"];
    let mut groups = vec![];
    for (id, label, sort, hidden, rows) in [
        ("a1", "Todo", 2, 0, vec!["r1", "r3"]),
        ("a2", "Done", 1, 2, vec!["r2"]),
        ("a3", "Unused", 3, 1, vec![]),
        ("a4", "", 4, 0, vec!["r4"]),
    ] {
        let val = if label.is_empty() {
            json!({"type":"text","text":{"content":"_@default@_"}})
        } else {
            let opt = key["options"]
                .as_array()
                .unwrap()
                .iter()
                .find(|o| o["name"] == label)
                .unwrap();
            json!({"type":"select","mSelect":[{"content":label,"color":opt["color"]}]})
        };
        groups.push(
            json!({"id":id,"type":"table","table":{"columns":[{"id":"title","width":"220px"}]},
            "groupKey":key,"groupVal":val,"groupSort":sort,"groupHidden":hidden,
            "groupFolded":id=="a1","groupItemIds":rows,"extension":{"local":id}}),
        );
    }
    doc["views"][0]["group"] =
        json!({"field":"state","method":0,"valueSource":"stored","order":2,"hideEmpty":true});
    doc["views"][0]["groups"] = json!(groups);
    doc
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

fn edit(column: &str, row: &str, values: &[&str]) -> CellEdit {
    CellEdit {
        column: column.into(),
        row: row.into(),
        text: json!(values).to_string(),
    }
}

fn cached<'a>(view: &'a Value, id: &str) -> &'a Value {
    view["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["id"] == id)
        .unwrap()
}

#[test]
fn native_hidden_field_manual_order_and_per_group_state() {
    let doc = native();
    let (db, book, id) = fixture(&doc);
    let table = db.table_view(id, "v").unwrap();
    assert_eq!(table.rows.len(), 4);
    assert!(!table.columns.iter().any(|c| c.id == "state"));
    assert_eq!(table.group_fields.len(), 2);
    assert!(
        table
            .group_fields
            .iter()
            .any(|c| c.id == "state" && c.name == "状态")
    );
    assert!(table.group_fields.iter().any(|c| c.id == "tags"));
    assert!(table.group_error.is_none());
    let rule = table.grouping.unwrap();
    assert_eq!(rule.field, "state");
    assert_eq!(rule.name, "状态");
    assert!(rule.hide_empty);
    let groups = rule.groups;
    assert_eq!(
        groups.iter().map(|g| g.label.as_str()).collect::<Vec<_>>(),
        ["Done", "Todo", "Unused", ""]
    );
    assert!(groups[0].hidden && !groups[0].folded);
    assert_eq!(groups[0].rows, ["r2"]);
    assert!(groups[1].folded && !groups[1].hidden);
    assert_eq!(groups[1].rows, ["r1", "r3"]);
    assert!(groups[2].hidden && !groups[2].empty && groups[2].rows.is_empty());
    assert!(groups[3].empty && !groups[3].hidden);
    assert_eq!(groups[3].rows, ["r4"]);

    db.fold_table_group(id, 1, "v", "a1", false).unwrap();
    let saved = current(&db, book);
    assert_eq!(saved["keyValues"], doc["keyValues"]);
    let v = &saved["views"][0];
    assert_eq!(v["group"], doc["views"][0]["group"]);
    assert_eq!(cached(v, "a1")["groupFolded"], false);
    for id in ["a1", "a2", "a3", "a4"] {
        let prev = cached(&doc["views"][0], id);
        for key in [
            "table",
            "extension",
            "groupSort",
            "groupHidden",
            "groupItemIds",
        ] {
            assert_eq!(cached(v, id)[key], prev[key], "{id} {key}");
        }
    }
    assert!(db.set_table_group(id, 2, "v", None, false).is_err());
    assert!(db.set_table_group(id, 2, "v", Some("tags"), false).is_err());
    assert_eq!(current(&db, book), saved);
    db.set_table_group(id, 2, "v", Some("state"), false)
        .unwrap();
    let revealed = db.table(id).unwrap().grouping.unwrap();
    assert!(revealed.groups[0].hidden);
    assert!(!revealed.groups[2].hidden);
    assert_eq!(revealed.groups[2].id, "a3");
}

#[test]
fn gallery_multiselect_keeps_whole_labels_and_repeats_cards_in_matching_groups() {
    let doc = sample();
    let (db, book, id) = fixture(&doc);
    db.set_table_group(id, 1, "g", Some("tags"), false).unwrap();
    let view = db.gallery_view(id, "g").unwrap();
    assert_eq!(view.columns.len(), 1);
    assert_eq!(view.rows.len(), 4);
    let groups = view.grouping.unwrap().groups;
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0].label, "红、绿");
    assert_eq!(groups[0].rows, ["r1", "r2"]);
    assert_eq!(groups[1].label, "Blue");
    assert_eq!(groups[1].rows, ["r3", "r1"]);
    assert!(groups[2].empty);
    assert_eq!(groups[2].rows, ["r4"]);
    let saved = current(&db, book);
    let g = &saved["views"][1];
    assert_eq!(g["gallery"], doc["views"][1]["gallery"]);
    assert_eq!(
        g["group"],
        json!({"field":"tags","method":0,"order":3,"hideEmpty":false})
    );
    for group in &groups {
        assert!(!group.id.is_empty());
        let entry = cached(g, &group.id);
        assert_eq!(entry["groupItemIds"], json!(group.rows));
        assert_eq!(entry["groupKey"], doc["keyValues"][2]["key"]);
        if group.empty {
            assert_eq!(entry["groupVal"]["text"]["content"], "_@default@_");
        } else {
            assert_eq!(entry["groupVal"]["mSelect"][0]["content"], group.label);
        }
    }
    assert!(db.table_view(id, "v").unwrap().grouping.is_none());
    db.fold_table_group(id, 2, "g", &groups[0].id, true)
        .unwrap();
    db.save_table(
        id,
        3,
        vec![edit("tags", "r1", &[]), edit("tags", "r4", &["Blue"])],
    )
    .unwrap();
    let after = db.gallery_view(id, "g").unwrap().grouping.unwrap().groups;
    assert_eq!(after[0].id, groups[0].id);
    assert!(after[0].folded);
    assert_eq!(after[0].rows, ["r2"]);
    assert_eq!(after[2].rows, ["r1"]);
    assert_eq!(after[1].rows.len(), 2);
    for row in ["r3", "r4"] {
        assert!(after[1].rows.iter().any(|r| r == row));
    }
    let updated = current(&db, book);
    for group in after {
        assert_eq!(
            cached(&updated["views"][1], &group.id)["groupItemIds"],
            json!(group.rows)
        );
    }
    let (reopened, _, resource) = fixture(&updated);
    let gallery = reopened.gallery_view(resource, "g").unwrap();
    assert!(gallery.grouping.unwrap().groups[0].folded);
}

#[test]
fn category_change_refreshes_all_dependent_caches_and_keeps_original_snapshot() {
    let doc = sample();
    let (db, book, id) = fixture(&doc);
    db.set_table_group(id, 1, "v", Some("state"), true).unwrap();
    db.set_table_group(id, 2, "g", Some("state"), false)
        .unwrap();
    let before = db.table(id).unwrap().grouping.unwrap().groups;
    assert_eq!(before[2].label, "Unused");
    assert!(before[2].hidden);
    let gallery = db.gallery_view(id, "g").unwrap().grouping.unwrap().groups;
    assert!(!gallery[2].hidden);
    assert_ne!(gallery[1].id, before[1].id);
    db.fold_table_group(id, 3, "v", &before[1].id, true)
        .unwrap();
    db.save_table(
        id,
        4,
        vec![
            edit("state", "r2", &["Unused"]),
            edit("state", "r4", &["Done"]),
        ],
    )
    .unwrap();
    let saved = current(&db, book);
    assert_eq!(saved["custom"], doc["custom"]);
    assert_eq!(saved["views"][2], doc["views"][2]);
    for (idx, groups) in [(0, before), (1, gallery)] {
        let view = &saved["views"][idx];
        assert_eq!(cached(view, &groups[1].id)["groupItemIds"], json!(["r4"]));
        assert_eq!(cached(view, &groups[2].id)["groupItemIds"], json!(["r2"]));
        assert_eq!(cached(view, &groups[2].id)["groupHidden"], 0);
        assert_eq!(
            cached(view, &groups[3].id)["groupHidden"],
            if idx == 0 { 1 } else { 0 }
        );
        assert_eq!(cached(view, &groups[1].id)["groupFolded"], idx == 0);
    }
    db.set_table_group(id, 5, "v", Some("tags"), false).unwrap();
    assert_eq!(db.table(id).unwrap().grouping.unwrap().field, "tags");
    db.set_table_group(id, 6, "v", None, false).unwrap();
    let table = db.table(id).unwrap();
    assert!(table.grouping.is_none() && table.group_error.is_none());
    let final_doc = current(&db, book);
    assert_eq!(final_doc["views"][1], saved["views"][1]);
    assert_eq!(final_doc["views"][0]["table"], doc["views"][0]["table"]);
    let root = tempfile::tempdir().unwrap();
    let out = root.path().join("snapshot");
    db.export_snapshot(book, &out).unwrap();
    assert_eq!(
        fs::read_to_string(out.join("storage/av/a.json")).unwrap(),
        doc.to_string()
    );
}

#[test]
fn conflicts_invalid_addresses_and_partial_batches_leave_every_view_unchanged() {
    let (db, book, id) = fixture(&sample());
    db.set_table_group(id, 1, "v", Some("state"), true).unwrap();
    db.set_table_group(id, 2, "g", Some("tags"), false).unwrap();
    let before = current(&db, book);
    let group = &db.table(id).unwrap().grouping.unwrap().groups[0].id;
    assert!(matches!(
        db.fold_table_group(id, 2, "v", group, true),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        db.set_table_group(id, 2, "v", None, false),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        db.save_table(id, 2, vec![edit("state", "r1", &["Done"])]),
        Err(Error::Conflict)
    ));
    assert!(
        db.set_table_group(id, 3, "bad", Some("state"), false)
            .is_err()
    );
    assert!(
        db.set_table_group(id, 3, "v", Some("title"), false)
            .is_err()
    );
    assert!(db.fold_table_group(id, 3, "g", group, true).is_err());
    assert!(db.fold_table_group(id, 3, "v", "missing", true).is_err());
    assert!(
        db.save_table(
            id,
            3,
            vec![
                edit("state", "r1", &["Done"]),
                edit("tags", "r1", &["unknown"])
            ]
        )
        .is_err()
    );
    assert_eq!(db.table(id).unwrap().revision, 3);
    assert_eq!(current(&db, book), before);
}

#[test]
fn unsupported_or_ambiguous_grouping_keeps_flat_rows_without_destructive_rewrites() {
    for (pointer, value) in [
        ("/views/0/group/method", json!(1)),
        ("/views/0/group/valueSource", json!("rendered")),
        ("/views/0/groups/0/groupSort", json!(-2)),
        ("/views/0/group/order", json!(90)),
        ("/views/0/group/field", json!("missing")),
        ("/views/0/groups/0/id", json!("a2")),
        (
            "/views/0/groups/0/groupVal/mSelect/0/content",
            json!("Done"),
        ),
        ("/views/0/groups/0/groupHidden", json!(5)),
    ] {
        let mut doc = native();
        *doc.pointer_mut(pointer).unwrap() = value;
        let (db, book, id) = fixture(&doc);
        let table = db.table(id).unwrap();
        assert_eq!(table.rows.len(), 4);
        assert!(
            table.group_error.is_some() && table.grouping.is_none(),
            "{pointer}"
        );
        assert!(table.group_fields.is_empty());
        assert!(
            db.add_table_row(id, 1, "无效分组禁止增加").is_err(),
            "{pointer}"
        );
        assert!(
            db.fold_table_group(id, 1, "v", "a2", true).is_err(),
            "{pointer}"
        );
        assert!(
            db.set_table_group(id, 1, "v", Some("state"), false)
                .is_err(),
            "{pointer}"
        );
        if pointer != "/views/0/group/field" {
            assert!(
                db.save_table(id, 1, vec![edit("state", "r2", &["Unused"])])
                    .is_err(),
                "{pointer}"
            );
        }
        assert_eq!(db.table(id).unwrap().revision, 1);
        assert_eq!(current(&db, book), doc);
    }
}

#[test]
fn incomplete_and_stale_group_cache_never_loses_rows() {
    let mut doc = native();
    let groups = doc["views"][0]["groups"].as_array_mut().unwrap();
    groups.pop();
    groups[0]["groupItemIds"] = json!(["r2", "ghost", "r1"]);
    groups[1]["groupItemIds"] = json!(["r1"]);
    let (db, book, id) = fixture(&doc);
    let table = db.table(id).unwrap();
    let groups = table.grouping.unwrap().groups;
    assert_eq!(groups.len(), 4);
    assert_eq!(groups[0].rows, ["r2"]);
    assert_eq!(groups[1].rows, ["r3", "r1"]);
    assert_eq!(groups[3].rows, ["r4"]);
    assert!(groups[3].id.is_empty());
    db.save_table(id, 1, vec![edit("state", "r3", &[])])
        .unwrap();
    let updated = current(&db, book);
    let view = &updated["views"][0];
    assert_eq!(cached(view, "a1")["groupItemIds"], json!(["r1"]));
    assert_eq!(cached(view, "a1")["extension"], json!({"local":"a1"}));
    assert_eq!(cached(view, "a2")["groupItemIds"], json!(["r2"]));
    let table = db.table(id).unwrap();
    let unassigned = table
        .grouping
        .unwrap()
        .groups
        .into_iter()
        .find(|g| g.empty)
        .unwrap();
    assert!(!unassigned.id.is_empty());
    assert_eq!(unassigned.rows, ["r3", "r4"]);
    assert_eq!(
        cached(view, &unassigned.id)["groupItemIds"],
        json!(unassigned.rows)
    );
}

#[test]
fn unsupported_filter_blocks_unsafe_hidden_count_and_rolls_back_prior_view_refresh() {
    let mut doc = native();
    let filters = json!([{"column":"title","valueSource":"rendered","operator":"Contains","value":{"type":"block","block":{"content":"One"}}}]);
    doc["views"][1]["filters"] = filters.clone();
    doc["views"][1]["group"] = json!({"field":"state","order":3,"method":0,"hideEmpty":true});
    let (db, book, id) = fixture(&doc);
    assert!(db.gallery_view(id, "g").unwrap().has_filters);
    assert!(!db.table(id).unwrap().can_add_row);
    assert!(db.add_table_row(id, 1, "过滤视图禁止增加").is_err());
    assert!(
        db.save_table(
            id,
            1,
            vec![CellEdit {
                column: "title".into(),
                row: "r1".into(),
                text: "Change".into()
            }]
        )
        .is_err()
    );
    // The first view's cache has already been staged when the second one fails.
    assert!(
        db.save_table(id, 1, vec![edit("state", "r1", &["Done"])])
            .is_err()
    );
    assert_eq!(current(&db, book), doc);
    assert_eq!(db.table(id).unwrap().revision, 1);
    db.set_table_group(id, 1, "g", Some("state"), false)
        .unwrap();
    db.save_table(id, 2, vec![edit("state", "r1", &["Done"])])
        .unwrap();
    let after = current(&db, book);
    assert_eq!(after["views"][1]["filters"], filters);
    assert_eq!(
        cached(&after["views"][0], "a1")["groupItemIds"],
        json!(["r3"])
    );
    assert_eq!(cached(&after["views"][0], "a2")["groupHidden"], 2);
    assert_eq!(cached(&after["views"][0], "a1")["groupFolded"], true);
}

#[test]
fn detached_row_enters_both_unassigned_groups_until_its_choices_are_set() {
    let (db, book, id) = fixture(&sample());
    db.save_table(
        id,
        1,
        vec![
            edit("state", "r4", &["Todo"]),
            edit("tags", "r4", &["Blue"]),
        ],
    )
    .unwrap();
    db.set_table_group(id, 2, "v", Some("state"), true).unwrap();
    db.set_table_group(id, 3, "g", Some("tags"), true).unwrap();
    let table = db.table(id).unwrap();
    assert!(table.can_add_row);
    let table_groups = table.grouping.unwrap().groups;
    let gallery_groups = db.gallery_view(id, "g").unwrap().grouping.unwrap().groups;
    let unassigned = [&table_groups[3], &gallery_groups[2]];
    for group in unassigned {
        assert!(group.empty && group.hidden && group.rows.is_empty());
    }
    let row = db.add_table_row(id, 4, "新行").unwrap();
    assert!(matches!(
        db.add_table_row(id, 4, "过期"),
        Err(Error::Conflict)
    ));
    let added = current(&db, book);
    let primary = &added["keyValues"][0]["values"][4];
    assert_eq!(primary["blockID"], row);
    assert_eq!(primary["isDetached"], true);
    assert_eq!(primary["block"]["content"], "新行");
    for view in added["views"].as_array().unwrap() {
        assert_eq!(view["itemIds"][4], row);
    }
    for (i, group) in unassigned.iter().enumerate() {
        let entry = cached(&added["views"][i], &group.id);
        assert_eq!(entry["groupHidden"], 0);
        assert_eq!(entry["groupItemIds"], json!([row]));
    }
    db.save_table(
        id,
        5,
        vec![
            edit("state", &row, &["Unused"]),
            edit("tags", &row, &["Blue", "红、绿"]),
        ],
    )
    .unwrap();
    let classified = current(&db, book);
    for (i, group) in unassigned.iter().enumerate() {
        let entry = cached(&classified["views"][i], &group.id);
        assert_eq!(entry["groupHidden"], 1);
        assert_eq!(entry["groupItemIds"], json!([]));
    }
    let unused = cached(&classified["views"][0], &table_groups[2].id);
    assert_eq!(unused["groupHidden"], 0);
    assert_eq!(unused["groupItemIds"], json!([row]));
    for group in &gallery_groups[..2] {
        let entry = cached(&classified["views"][1], &group.id);
        assert_eq!(
            entry["groupItemIds"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| **v == row)
                .count(),
            1
        );
    }
    assert_eq!(db.gallery_view(id, "g").unwrap().rows.len(), 5);
}
