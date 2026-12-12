use obobsang::{
    Error, Store,
    av::{CellEdit, OptionEdit, Table},
};
use serde_json::{Value, json};
use std::fs;

fn sample() -> Value {
    json!({"spec":17,"id":"a","name":"任务","extension":{"keep":true},"keyValues":[
        {"key":{"id":"title","type":"block","name":"标题"},"values":[
            {"id":"t1","type":"block","blockID":"r1","isDetached":true,"block":{"content":"One"}},
            {"id":"t2","type":"block","blockID":"r2","isDetached":true,"block":{"content":"Two"}},
            {"id":"t3","type":"block","blockID":"r3","isDetached":true,"block":{"content":"Three"}}]},
        {"key":{"id":"status","type":"select","name":"状态","extra":"keep","options":[
            {"name":"A","color":"1","desc":"待办","extension":7},{"name":"B","color":"2"}]},
         "values":[
            {"id":"s1","type":"select","keyID":"status","blockID":"r1","createdAt":123,"updatedAt":456,"custom":9,"mSelect":[{"content":"A","color":"1","extension":8}]},
            {"id":"s2","type":"select","keyID":"status","blockID":"r2","mSelect":[{"content":"B","color":"2"}]}]},
        {"key":{"id":"tags","type":"mSelect","name":"标签","options":[
            {"name":"A","color":"15","desc":"custom"},{"name":"B","color":"4"}]},
         "values":[
            {"id":"m1","type":"mSelect","keyID":"tags","blockID":"r1","mSelect":[{"content":"B","color":"4","extra":"unchanged"},{"content":"A","color":"15","custom":5}]},
            {"id":"m2","type":"mSelect","keyID":"tags","blockID":"r2","mSelect":[{"content":"A","color":"15"}]}]},
        {"key":{"id":"empty","type":"select","name":"空列","options":[]},"values":null}
    ],"views":[
        {"id":"v","type":"table","table":{"columns":[{"id":"title"},{"id":"status","hidden":true}]},"itemIds":["r3","r2","r1"]},
        {"id":"g","type":"gallery","gallery":{"fields":[{"id":"title"}]},"itemIds":["r1","r2","r3"]},
        {"id":"other","type":"table","table":{},"itemIds":["r1","r2","r3"]}
    ]})
}

fn import(db: &mut Store, doc: &Value) -> (i64, i64) {
    let root = tempfile::tempdir().unwrap();
    let data = root.path();
    fs::create_dir_all(data.join("book/.siyuan")).unwrap();
    fs::write(data.join("book/.siyuan/conf.json"), r#"{"name":"book"}"#).unwrap();
    fs::create_dir_all(data.join("storage/av")).unwrap();
    fs::write(data.join("storage/av/a.json"), doc.to_string()).unwrap();
    let book = db.import_workspace(data).unwrap().books[0];
    let id = db
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path.ends_with("a.json"))
        .unwrap()
        .id;
    (book, id)
}

fn fixture(doc: &Value) -> (Store, i64, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let (book, id) = import(&mut db, doc);
    (db, book, id)
}

fn current(db: &Store, book: i64) -> Value {
    let root = tempfile::tempdir().unwrap();
    let out = root.path().join("export");
    db.export_current(book, &out).unwrap();
    serde_json::from_slice(&fs::read(out.join("storage/av/a.json")).unwrap()).unwrap()
}

fn add(name: &str, color: &str) -> OptionEdit {
    OptionEdit::Add {
        name: name.into(),
        color: color.into(),
        desc: "说明".into(),
    }
}
fn update(old: &str, name: &str, color: &str, desc: &str) -> OptionEdit {
    OptionEdit::Update {
        old: old.into(),
        name: name.into(),
        color: color.into(),
        desc: desc.into(),
    }
}
fn remove(old: &str) -> OptionEdit {
    OptionEdit::Remove { old: old.into() }
}
fn rows(table: &Table) -> Vec<&str> {
    table.rows.iter().map(|r| r.id.as_str()).collect()
}

#[test]
fn hidden_choice_catalog_counts_all_rows_and_changes_only_its_workspace() {
    let doc = sample();
    let (mut db, book, id) = fixture(&doc);
    let (other, other_id) = import(&mut db, &doc);
    assert_ne!(book, other);
    let table = db.table(id).unwrap();
    assert!(!table.columns.iter().any(|c| c.id == "status"));
    assert!(!table.option_fields.iter().any(|f| f.id == "title"));
    let status = table
        .option_fields
        .iter()
        .find(|f| f.id == "status")
        .unwrap();
    assert_eq!(status.name, "状态");
    assert_eq!(status.kind, "select");
    assert_eq!(status.options.len(), 2);
    let first = &status.options[0];
    assert_eq!(first.name, "A");
    assert_eq!(first.color, "1");
    assert_eq!(first.desc, "待办");
    assert_eq!(first.uses, 1);
    let tags = table.option_fields.iter().find(|f| f.id == "tags").unwrap();
    assert_eq!(tags.options[0].uses, 2);
    db.edit_table_option(id, 1, "status", update("A", "改名", "14", "新说明"))
        .unwrap();
    let saved = current(&db, book);
    let field = &saved["keyValues"][1];
    assert_eq!(field["key"]["extra"], "keep");
    assert_eq!(
        field["key"]["options"][0],
        json!({"name":"改名","color":"14","desc":"新说明","extension":7})
    );
    assert_eq!(
        field["key"]["options"][1],
        doc["keyValues"][1]["key"]["options"][1]
    );
    let cell = &field["values"][0];
    for key in [
        "id",
        "blockID",
        "keyID",
        "createdAt",
        "updatedAt",
        "custom",
        "type",
    ] {
        assert_eq!(cell[key], doc["keyValues"][1]["values"][0][key]);
    }
    assert_eq!(
        cell["mSelect"],
        json!([{"content":"改名","color":"14","extension":8}])
    );
    assert_eq!(field["values"][1], doc["keyValues"][1]["values"][1]);
    assert_eq!(saved["keyValues"][2], doc["keyValues"][2]);
    assert_eq!(saved["views"], doc["views"]);
    assert_eq!(saved["extension"], doc["extension"]);
    assert_eq!(current(&db, other), doc);
    assert_eq!(db.table(other_id).unwrap().revision, 1);
    let root = tempfile::tempdir().unwrap();
    let out = root.path().join("before");
    db.export_snapshot(book, &out).unwrap();
    assert_eq!(
        fs::read_to_string(out.join("storage/av/a.json")).unwrap(),
        doc.to_string()
    );
}

#[test]
fn multiselect_retains_custom_color_and_preserves_other_selections_on_delete() {
    let doc = sample();
    let (db, book, id) = fixture(&doc);
    db.edit_table_option(id, 1, "tags", update("A", "红、绿", "15", "说明变更"))
        .unwrap();
    let saved = current(&db, book);
    let tags = &saved["keyValues"][2];
    let other = &doc["keyValues"][2]["values"][0]["mSelect"][0];
    assert_eq!(tags["values"][0]["mSelect"][0], *other);
    assert_eq!(
        tags["values"][0]["mSelect"][1],
        json!({"content":"红、绿","color":"15","custom":5})
    );
    assert_eq!(tags["values"][1]["mSelect"][0]["content"], "红、绿");
    db.edit_table_option(id, 2, "tags", update("红、绿", "红、绿", "3", ""))
        .unwrap();
    let recolored = current(&db, book);
    assert_eq!(
        recolored["keyValues"][2]["values"][0]["mSelect"][1]["color"],
        "3"
    );
    assert_eq!(
        recolored["keyValues"][2]["values"][1]["mSelect"][0]["color"],
        "3"
    );
    let table = db.table(id).unwrap();
    let tags = table.option_fields.iter().find(|f| f.id == "tags").unwrap();
    assert_eq!(tags.options[0].desc, "");
    db.edit_table_option(id, 3, "tags", remove("红、绿"))
        .unwrap();
    let after = current(&db, book);
    let tags = &after["keyValues"][2];
    assert_eq!(tags["values"][0]["mSelect"], json!([other]));
    assert_eq!(tags["values"][1]["id"], "m2");
    assert!(
        tags["values"][1]["mSelect"]
            .as_array()
            .is_none_or(Vec::is_empty)
    );
    assert_eq!(tags["key"]["options"], json!([{"name":"B","color":"4"}]));
    assert_eq!(after["keyValues"][1], doc["keyValues"][1]);
}

#[test]
fn create_first_remove_last_and_reuse_empty_field() {
    let (db, book, id) = fixture(&sample());
    let table = db.table(id).unwrap();
    assert!(
        table
            .option_fields
            .iter()
            .any(|f| f.id == "empty" && f.options.is_empty())
    );
    db.edit_table_option(id, 1, "empty", add("First", "14"))
        .unwrap();
    let saved = current(&db, book);
    assert_eq!(
        saved["keyValues"][3]["key"]["options"],
        json!([{"name":"First","color":"14","desc":"说明"}])
    );
    db.save_table(
        id,
        2,
        vec![CellEdit {
            column: "empty".into(),
            row: "r1".into(),
            text: json!(["First"]).to_string(),
        }],
    )
    .unwrap();
    let selected = current(&db, book);
    db.edit_table_option(id, 3, "empty", remove("First"))
        .unwrap();
    let after = current(&db, book);
    assert_eq!(
        after["keyValues"][3]["values"][0]["id"],
        selected["keyValues"][3]["values"][0]["id"]
    );
    assert!(
        db.table(id)
            .unwrap()
            .option_fields
            .iter()
            .any(|f| f.id == "empty" && f.options.is_empty())
    );
    db.edit_table_option(id, 4, "empty", add("Again", "1"))
        .unwrap();
    let table = db.table_view(id, "other").unwrap();
    assert_eq!(table.columns[3].options, ["Again"]);
    assert!(table.rows[0].cells[3].selected.is_empty());
}

fn filter(field: &str, kind: &str, values: Value) -> Value {
    json!({"column":field,"operator":"Contains","value":{"type":kind,"mSelect":values}})
}

#[test]
fn nested_filters_static_templates_and_colors_only_follow_the_edited_field() {
    let mut doc = sample();
    let status = filter(
        "status",
        "select",
        json!([{"content":"A","color":"1","ext":"keep"}]),
    );
    let tags = filter("tags", "mSelect", json!([{"content":"A","color":"15"}]));
    let both = filter(
        "status",
        "select",
        json!([{"content":"A","color":"1"},{"content":"B","color":"2"}]),
    );
    doc["views"][0]["filters"] =
        json!([{"combination":"and","filters":[tags,{"combination":"or","filters":[status]}]}]);
    doc["views"][1]["filters"] = json!([{"combination":"and","filters":[status]}]);
    doc["views"][2]["filters"] = json!([both]);
    doc["views"][0]["conditionalColors"] = json!([{"filter":status,"description":"keep"}]);
    doc["newItemTemplates"] = json!([{"name":"新条目","fieldValues":{
        "status":{"mode":"static","value":status["value"]},"tags":{"mode":"static","value":tags["value"]}}}]);
    let (db, book, id) = fixture(&doc);
    let filtered = db.table(id).unwrap();
    assert_eq!(rows(&filtered), ["r1"]);
    let tags_field = filtered
        .option_fields
        .iter()
        .find(|f| f.id == "tags")
        .unwrap();
    assert_eq!(tags_field.options[0].uses, 2);
    db.edit_table_option(id, 1, "status", update("A", "Changed", "6", "新"))
        .unwrap();
    let saved = current(&db, book);
    let selected = json!([{"content":"Changed","color":"6","ext":"keep"}]);
    let children = &saved["views"][0]["filters"][0]["filters"];
    assert_eq!(children[0], tags);
    assert_eq!(children[1]["filters"][0]["value"]["mSelect"], selected);
    assert_eq!(
        saved["views"][0]["conditionalColors"][0]["filter"]["value"]["mSelect"],
        selected
    );
    assert_eq!(
        saved["newItemTemplates"][0]["fieldValues"]["status"]["value"]["mSelect"],
        selected
    );
    assert_eq!(rows(&db.table(id).unwrap()), ["r1"]);
    assert_eq!(rows(&db.gallery_view(id, "g").unwrap()), ["r1"]);
    db.edit_table_option(id, 2, "status", remove("Changed"))
        .unwrap();
    let after = current(&db, book);
    assert_eq!(after["views"][0]["filters"][0]["filters"], json!([tags]));
    assert_eq!(rows(&db.table(id).unwrap()), ["r2", "r1"]);
    let gallery = db.gallery_view(id, "g").unwrap();
    assert!(!gallery.has_filters);
    assert_eq!(gallery.rows.len(), 3);
    assert_eq!(rows(&db.table_view(id, "other").unwrap()), ["r2"]);
    let template = &after["newItemTemplates"][0]["fieldValues"];
    assert!(template.get("status").is_none());
    assert_eq!(
        template["tags"],
        doc["newItemTemplates"][0]["fieldValues"]["tags"]
    );
    let color = &after["views"][0]["conditionalColors"][0];
    assert_eq!(color["description"], "keep");
    assert!(color["filter"]["value"].get("mSelect").is_none());
}

#[test]
fn group_rename_keeps_identity_and_fold_then_delete_recomputes_all_memberships() {
    let (db, book, id) = fixture(&sample());
    db.set_table_group(id, 1, "v", Some("tags"), true).unwrap();
    db.set_table_group(id, 2, "g", Some("tags"), false).unwrap();
    let before = db.table(id).unwrap().grouping.unwrap().groups;
    db.fold_table_group(id, 3, "v", &before[0].id, true)
        .unwrap();
    db.edit_table_option(id, 4, "tags", update("A", "Active", "11", "重命名"))
        .unwrap();
    let renamed = db.table(id).unwrap().grouping.unwrap().groups;
    assert!(renamed[0].folded);
    assert_eq!(renamed[0].id, before[0].id);
    assert_eq!(renamed[0].rows, before[0].rows);
    assert_eq!(renamed[0].label, "Active");
    let saved = current(&db, book);
    for view in &saved["views"].as_array().unwrap()[..2] {
        let groups = view["groups"].as_array().unwrap();
        for g in groups {
            assert_eq!(
                g["groupKey"]["options"],
                saved["keyValues"][2]["key"]["options"]
            );
        }
        let active = groups
            .iter()
            .find(|g| g["groupVal"]["mSelect"][0]["content"] == "Active")
            .unwrap();
        assert_eq!(active["groupVal"]["mSelect"][0]["color"], "11");
    }
    db.edit_table_option(id, 5, "tags", add("Empty", "9"))
        .unwrap();
    let table = db.table(id).unwrap().grouping.unwrap().groups;
    let cards = db.gallery_view(id, "g").unwrap().grouping.unwrap().groups;
    assert!(
        table
            .iter()
            .any(|g| g.label == "Empty" && g.hidden && g.rows.is_empty())
    );
    assert!(
        cards
            .iter()
            .any(|g| g.label == "Empty" && !g.hidden && g.rows.is_empty())
    );
    db.edit_table_option(id, 6, "tags", remove("Active"))
        .unwrap();
    for grouping in [
        db.table(id).unwrap().grouping,
        db.gallery_view(id, "g").unwrap().grouping,
    ] {
        let groups = grouping.unwrap().groups;
        assert!(groups.iter().all(|g| g.label != "Active"));
        assert_eq!(groups.iter().find(|g| g.label == "B").unwrap().rows, ["r1"]);
        let empty = groups.iter().find(|g| g.empty).unwrap();
        assert_eq!(empty.rows.len(), 2);
        assert!(empty.rows.iter().any(|r| r == "r2"));
        assert!(empty.rows.iter().any(|r| r == "r3"));
    }
    db.edit_table_option(id, 7, "tags", remove("Empty"))
        .unwrap();
    db.set_table_group(id, 8, "v", None, false).unwrap();
    let saved = current(&db, book);
    assert!(db.edit_table_option(id, 9, "tags", remove("B")).is_err());
    assert_eq!(current(&db, book), saved);
    db.set_table_group(id, 9, "g", None, false).unwrap();
    db.edit_table_option(id, 10, "tags", remove("B")).unwrap();
    assert!(
        db.table(id)
            .unwrap()
            .option_fields
            .iter()
            .any(|f| f.id == "tags" && f.options.is_empty())
    );
}

#[test]
fn stale_invalid_or_duplicate_requests_leave_the_catalog_unchanged() {
    let (db, book, id) = fixture(&sample());
    let edit: OptionEdit =
        serde_json::from_value(json!({"action":"add","name":"C","color":"1","desc":"说明"}))
            .unwrap();
    db.edit_table_option(id, 1, "status", edit).unwrap();
    let saved = current(&db, book);
    assert!(matches!(
        db.edit_table_option(id, 1, "status", remove("B")),
        Err(Error::Conflict)
    ));
    assert!(
        db.edit_table_option(id, 2, "missing", add("New", "2"))
            .is_err()
    );
    assert!(
        db.edit_table_option(id, 2, "title", add("New", "2"))
            .is_err()
    );
    for invalid in [
        add("A", "3"),
        add(" A ", "1"),
        add("bad\nname", "2"),
        add(&"a".repeat(4097), "2"),
        update("B", "B", "2", "bad\0desc"),
        update("B", "B", "2", &"d".repeat(65537)),
        add("C2", "01"),
        add("", "1"),
        add("  ", "1"),
        add("_@default@_", "1"),
        add("bad\0name", "1"),
        add("C2", "15"),
        add("C2", "0"),
        add("C2", ""),
        add("C2", "blue"),
        update("A", "B", "1", ""),
        update("B", "Blue", "15", ""),
        update("missing", "C2", "1", ""),
        remove("missing"),
    ] {
        let description = format!("{invalid:?}");
        assert!(
            db.edit_table_option(id, 2, "status", invalid).is_err(),
            "{description}"
        );
    }
    assert_eq!(db.table(id).unwrap().revision, 2);
    assert_eq!(current(&db, book), saved);
}

#[test]
fn malformed_option_sources_and_references_block_the_whole_write() {
    for (path, value) in [
        ("/keyValues/1/key/options/1/name", json!("A")),
        ("/keyValues/1/values/1/id", json!("s1")),
        ("/keyValues/1/values/0/mSelect/0/color", json!(2)),
        ("/keyValues/1/key/options/0/desc", json!(123)),
        ("/keyValues/1/key/options/0/color", json!("invalid")),
        (
            "/keyValues/1/values/0/mSelect",
            json!([{"content":"A"},{"content":"B"}]),
        ),
        (
            "/keyValues/1/values/1/mSelect",
            json!([{"content":"unknown"}]),
        ),
        ("/keyValues/1/values/0/mSelect", json!("A")),
        (
            "/views/1/filters",
            json!([filter(
                "status",
                "select",
                json!([{"content":"A"},{"content":"A"}])
            )]),
        ),
    ] {
        let mut doc = sample();
        doc["views"][1]["filters"] = json!([]);
        *doc.pointer_mut(path).unwrap() = value;
        let (db, book, id) = fixture(&doc);
        assert!(
            db.edit_table_option(id, 1, "status", update("A", "new", "4", "新"))
                .is_err(),
            "{path}"
        );
        assert_eq!(db.table(id).unwrap().revision, 1);
        assert_eq!(current(&db, book), doc);
    }
}

#[test]
fn option_payload_requires_an_explicit_action_and_expected_fields() {
    for request in [
        json!({"name":"A","color":"1","desc":""}),
        json!({"action":"update","name":"A","color":"1","desc":""}),
        json!({"action":"add","name":"A","color":1,"desc":""}),
        json!({"action":"remove","old":"A","unexpected":true}),
        json!({"action":"delete","old":"A"}),
    ] {
        assert!(serde_json::from_value::<OptionEdit>(request).is_err());
    }
    assert!(matches!(
        serde_json::from_value::<OptionEdit>(
            json!({"action":"update","old":"A","name":"B","color":"3","desc":"test"})
        ),
        Ok(OptionEdit::Update { .. })
    ));
    assert!(matches!(
        serde_json::from_value::<OptionEdit>(json!({"action":"remove","old":"A"})),
        Ok(OptionEdit::Remove { .. })
    ));
}

#[test]
fn description_only_edit_keeps_resolved_palette_until_the_color_changes() {
    let mut doc = sample();
    doc["keyValues"][2]["key"]["options"][0]["resolvedColor"] = json!("#ff1111");
    doc["keyValues"][2]["values"][0]["mSelect"][1]["resolvedColor"] = json!("#ff1111");
    let (db, book, id) = fixture(&doc);
    db.edit_table_option(id, 1, "tags", update("A", "A", "15", "介绍\n第二行"))
        .unwrap();
    let mut expected = doc;
    expected["keyValues"][2]["key"]["options"][0]["desc"] = json!("介绍\n第二行");
    assert_eq!(current(&db, book), expected);
    db.edit_table_option(id, 2, "tags", update("A", "A", "2", "介绍\n第二行"))
        .unwrap();
    let saved = current(&db, book);
    let tags = &saved["keyValues"][2];
    assert!(tags["key"]["options"][0].get("resolvedColor").is_none());
    assert!(
        tags["values"][0]["mSelect"][1]
            .get("resolvedColor")
            .is_none()
    );
    assert_eq!(tags["values"][0]["mSelect"][1]["custom"], 5);
}

fn reorder(names: &[&str]) -> OptionEdit {
    OptionEdit::Reorder {
        names: names.iter().map(|name| (*name).to_owned()).collect(),
    }
}

#[test]
fn reorder_requires_a_complete_permutation_and_current_revision_even_for_a_noop() {
    let mut doc = sample();
    doc["keyValues"][1]["key"]["options"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"红、绿","color":"15","desc":"自定义","custom":{"x":1}}));
    let (db, book, id) = fixture(&doc);
    for names in [
        &[][..],
        &["A", "B"],
        &["A", "A", "红、绿"],
        &["A", "unknown", "红、绿"],
        &["A", "B", "红、绿", "A"],
    ] {
        assert!(
            db.edit_table_option(id, 1, "status", reorder(names))
                .is_err(),
            "{names:?}"
        );
    }
    assert!(db.edit_table_option(id, 1, "empty", reorder(&[])).is_err());
    db.edit_table_option(id, 1, "status", reorder(&["A", "B", "红、绿"]))
        .unwrap();
    assert_eq!(db.table(id).unwrap().revision, 1);
    assert_eq!(current(&db, book), doc);

    let request: OptionEdit =
        serde_json::from_value(json!({"action":"reorder","names":["红、绿","A","B"]})).unwrap();
    db.edit_table_option(id, 1, "status", request).unwrap();
    let mut expected = doc;
    expected["keyValues"][1]["key"]["options"]
        .as_array_mut()
        .unwrap()
        .rotate_right(1);
    assert_eq!(current(&db, book), expected);
    assert_eq!(
        db.table_view(id, "other").unwrap().columns[1].options,
        ["红、绿", "A", "B"]
    );
    for names in [["A", "B", "红、绿"], ["红、绿", "A", "B"]] {
        assert!(matches!(
            db.edit_table_option(id, 1, "status", reorder(&names)),
            Err(Error::Conflict)
        ));
    }
    db.edit_table_option(id, 2, "status", reorder(&["红、绿", "A", "B"]))
        .unwrap();
    assert_eq!(db.table(id).unwrap().revision, 2);
    assert_eq!(current(&db, book), expected);
}

#[test]
fn reorder_moves_existing_groups_by_label_without_changing_row_selection_order() {
    let mut doc = sample();
    // Reverse the option order later, leaving this row intentionally out of sync.
    doc["keyValues"][2]["values"][0]["mSelect"]
        .as_array_mut()
        .unwrap()
        .reverse();
    let (db, book, id) = fixture(&doc);
    db.set_table_group(id, 1, "v", Some("tags"), true).unwrap();
    db.set_table_group(id, 2, "g", Some("tags"), false).unwrap();
    let table = db.table(id).unwrap().grouping.unwrap().groups;
    let gallery = db.gallery_view(id, "g").unwrap().grouping.unwrap().groups;
    db.fold_table_group(id, 3, "v", &table[0].id, true).unwrap();
    let before = current(&db, book);
    db.edit_table_option(id, 4, "tags", reorder(&["B", "A"]))
        .unwrap();
    let saved = current(&db, book);
    assert_eq!(
        saved["keyValues"][2]["values"],
        before["keyValues"][2]["values"]
    );
    assert_eq!(saved["views"][2], before["views"][2]);
    let options = &saved["keyValues"][2]["key"]["options"];
    let old = &before["keyValues"][2]["key"]["options"];
    assert_eq!(*options, json!([old[1], old[0]]));
    let (reopened, _, resource) = fixture(&saved);
    let views = [
        reopened.table(resource).unwrap(),
        reopened.gallery_view(resource, "g").unwrap(),
    ];
    for (index, (view, original)) in views.into_iter().zip([table, gallery]).enumerate() {
        let groups = view.grouping.unwrap().groups;
        assert_eq!(
            groups.iter().map(|g| g.label.as_str()).collect::<Vec<_>>(),
            ["B", "A", ""]
        );
        for (group, previous) in groups
            .iter()
            .zip([&original[1], &original[0], &original[2]])
        {
            assert_eq!(group.id, previous.id);
            assert_eq!(group.rows, previous.rows);
        }
        assert_eq!(groups[1].folded, index == 0);
        for cached in saved["views"][index]["groups"].as_array().unwrap() {
            assert_eq!(cached["groupKey"]["options"], *options);
        }
    }
}
