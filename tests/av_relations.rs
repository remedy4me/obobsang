use obobsang::{Error, Store, av::CellEdit};
use serde_json::{Value, json};
use std::fs;

fn database(id: &str, n: usize) -> Value {
    let rows = (1..=n).map(|i| format!("{id}{i}")).collect::<Vec<_>>();
    let title = format!("title-{id}");
    let values = rows
        .iter()
        .map(|row| {
            json!({"id":format!("cell-{row}"),"blockID":row,
        "keyID":title,"type":"block","isDetached":true,"createdAt":10,"updatedAt":11,
        "block":{"content":format!("项目 {row}"),"created":10,"updated":11}})
        })
        .collect::<Vec<_>>();
    json!({"spec":17,"name":format!("库{id}"),"id":id,"extension":{"keep":1},
        "keyValues":[{"key":{"type":"block","name":"项目","id":title},"values":values}],
        "views":[{"id":format!("view-{id}"),"type":"table","table":{},"itemIds":rows}]})
}

fn relation(field: &str, target: &str, back: &str, pairs: &[(&str, &str)]) -> Value {
    let values = pairs
        .iter()
        .map(|(row, linked)| {
            json!({"type":"relation","id":format!("{field}-{row}"),
        "keyID":field,"blockID":row,"createdAt":12,"updatedAt":13,"extra":42,
        "relation":{"blockIDs":[linked],"contents":null}})
        })
        .collect::<Vec<_>>();
    json!({"key":{"type":"relation","name":field,"id":field,
        "relation":{"avID":target,"isTwoWay":!back.is_empty(),"backKeyID":back}},"values":values})
}

fn pair(two_way: bool) -> (Value, Value) {
    let mut a = database("a", 3);
    let mut b = database("b", 4);
    let forward = relation(
        "links",
        "b",
        if two_way { "back" } else { "" },
        &[("a1", "b1"), ("a2", "b2")],
    );
    a["keyValues"].as_array_mut().unwrap().push(forward);
    if two_way {
        b["keyValues"].as_array_mut().unwrap().push(relation(
            "back",
            "a",
            "links",
            &[("b1", "a1"), ("b2", "a2")],
        ));
    }
    (a, b)
}

fn import(db: &mut Store, a: &Value, targets: &[(&str, &Value)]) -> (i64, i64) {
    let root = tempfile::tempdir().unwrap();
    let data = root.path();
    fs::create_dir_all(data.join("book/.siyuan")).unwrap();
    fs::write(data.join("book/.siyuan/conf.json"), r#"{"name":"book"}"#).unwrap();
    fs::create_dir_all(data.join("storage/av")).unwrap();
    fs::write(data.join("storage/av/a.json"), a.to_string()).unwrap();
    for (path, doc) in targets {
        let path = data.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, doc.to_string()).unwrap();
    }
    let book = db.import_workspace(data).unwrap().books[0];
    let id = resource(db, book, "a");
    (book, id)
}

fn resource(db: &Store, book: i64, id: &str) -> i64 {
    let path = format!("storage/av/{id}.json");
    db.resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path == path)
        .unwrap()
        .id
}

fn current(db: &Store, book: i64, id: &str) -> Value {
    let root = tempfile::tempdir().unwrap();
    let out = root.path().join("export");
    db.export_current(book, &out).unwrap();
    serde_json::from_slice(&fs::read(out.join(format!("storage/av/{id}.json"))).unwrap()).unwrap()
}

fn cell<'a>(doc: &'a Value, key: &str, row: &str) -> &'a Value {
    let field = doc["keyValues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"]["id"] == key)
        .unwrap();
    field["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["blockID"] == row)
        .unwrap()
}

fn items(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn one_way_create_order_clear_and_noop_leave_target_unchanged() {
    let (source, target) = pair(false);
    let mut db = Store::open(":memory:").unwrap();
    let (book, a) = import(&mut db, &source, &[("storage/av/b.json", &target)]);
    let b = resource(&db, book, "b");
    let initial = db.relation_candidates(a, 1, "links", "a3", "", 1).unwrap();
    assert_eq!(initial.target_name, "库b");
    assert_eq!(initial.target_revision, 1);
    assert!(!initial.two_way && initial.selected.is_empty());
    db.set_table_relation(a, 1, "links", "a3", 1, items(&["b3", "b1"]))
        .unwrap();
    let saved = current(&db, book, "a");
    let created = cell(&saved, "links", "a3");
    assert_eq!(created["type"], "relation");
    assert!(!created["id"].as_str().unwrap().is_empty());
    assert_eq!(created["keyID"], "links");
    assert_eq!(created["relation"]["blockIDs"], json!(["b3", "b1"]));
    assert_eq!(
        db.table(a).unwrap().rows[2].cells[1].text,
        "项目 b3、项目 b1"
    );
    assert_eq!(cell(&saved, "links", "a1"), cell(&source, "links", "a1"));
    assert_eq!(saved["views"], source["views"]);
    assert_eq!(saved["extension"], source["extension"]);
    db.set_table_relation(a, 2, "links", "a3", 1, items(&["b3", "b1"]))
        .unwrap();
    assert_eq!(db.table(a).unwrap().revision, 2);
    assert_eq!(current(&db, book, "a"), saved);
    db.set_table_relation(a, 2, "links", "a3", 1, vec![])
        .unwrap();
    let cleared = current(&db, book, "a");
    let empty = cell(&cleared, "links", "a3");
    assert_eq!(empty["id"], created["id"]);
    assert_eq!(empty["relation"].get("blockIDs"), Some(&Value::Null));
    assert!(
        db.relation_candidates(a, 3, "links", "a3", "", 1)
            .unwrap()
            .selected
            .is_empty()
    );
    assert_eq!(db.table(b).unwrap().revision, 1);
    assert_eq!(current(&db, book, "b"), target);
}

#[test]
fn two_way_add_reorder_remove_and_clear_preserve_unrelated_links_and_snapshot() {
    let (source, target) = pair(true);
    let mut db = Store::open(":memory:").unwrap();
    let (book, a) = import(&mut db, &source, &[("storage/av/b.json", &target)]);
    let b = resource(&db, book, "b");
    let info = db.relation_candidates(a, 1, "links", "a1", "", 1).unwrap();
    assert!(info.two_way);
    assert_eq!(info.selected[0].id, "b1");
    assert_eq!(info.selected[0].label, "项目 b1");
    db.set_table_relation(a, 1, "links", "a1", 1, items(&["b2", "b3", "b1"]))
        .unwrap();
    let saved = current(&db, book, "a");
    let changed = cell(&saved, "links", "a1");
    for key in ["id", "keyID", "createdAt", "extra"] {
        assert_eq!(changed[key], cell(&source, "links", "a1")[key]);
    }
    assert_eq!(changed["relation"]["blockIDs"], json!(["b2", "b3", "b1"]));
    assert_ne!(cell(&saved, "title-a", "a1")["updatedAt"], 11);
    assert_eq!(
        cell(&saved, "title-a", "a2"),
        cell(&source, "title-a", "a2")
    );
    let back = current(&db, book, "b");
    assert_eq!(back["keyValues"][0], target["keyValues"][0]);
    assert_eq!(cell(&back, "back", "b1"), cell(&target, "back", "b1"));
    assert_eq!(
        cell(&back, "back", "b2")["relation"]["blockIDs"],
        json!(["a2", "a1"])
    );
    assert_eq!(cell(&back, "back", "b2")["extra"], 42);
    assert_eq!(
        cell(&back, "back", "b3")["relation"]["blockIDs"],
        json!(["a1"])
    );
    assert_eq!(db.table(b).unwrap().revision, 2);

    db.set_table_relation(a, 2, "links", "a1", 2, items(&["b1", "b3", "b2"]))
        .unwrap();
    assert_eq!(current(&db, book, "b"), back);
    assert_eq!(db.table(b).unwrap().revision, 2);
    let reordered = db.relation_candidates(a, 3, "links", "a1", "", 1).unwrap();
    assert_eq!(
        reordered
            .selected
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["b1", "b3", "b2"]
    );
    db.set_table_relation(a, 3, "links", "a1", 2, items(&["b3"]))
        .unwrap();
    let reduced = current(&db, book, "b");
    assert_eq!(
        cell(&reduced, "back", "b1")["relation"]["blockIDs"],
        json!([])
    );
    assert_eq!(
        cell(&reduced, "back", "b2")["relation"]["blockIDs"],
        json!(["a2"])
    );
    assert_eq!(cell(&reduced, "back", "b3"), cell(&back, "back", "b3"));
    db.set_table_relation(a, 4, "links", "a1", 3, vec![])
        .unwrap();
    assert_eq!(
        cell(&current(&db, book, "b"), "back", "b3")["relation"]["blockIDs"],
        json!([])
    );
    assert_eq!(db.table(b).unwrap().revision, 4);
    assert_eq!(db.table(a).unwrap().revision, 5);
    let root = tempfile::tempdir().unwrap();
    let out = root.path().join("snapshot");
    db.export_snapshot(book, &out).unwrap();
    for (name, original) in [("a", source), ("b", target)] {
        assert_eq!(
            fs::read_to_string(out.join(format!("storage/av/{name}.json"))).unwrap(),
            original.to_string()
        );
    }
}

#[test]
fn self_relation_with_two_distinct_keys_updates_both_directions_in_one_revision() {
    let mut doc = database("a", 3);
    doc["keyValues"].as_array_mut().unwrap().extend([
        relation("links", "a", "back", &[]),
        relation("back", "a", "links", &[]),
    ]);
    let mut db = Store::open(":memory:").unwrap();
    let (book, a) = import(&mut db, &doc, &[]);
    db.set_table_relation(a, 1, "links", "a1", 1, items(&["a3", "a2"]))
        .unwrap();
    let saved = current(&db, book, "a");
    assert_eq!(db.table(a).unwrap().revision, 2);
    assert_eq!(
        cell(&saved, "links", "a1")["relation"]["blockIDs"],
        json!(["a3", "a2"])
    );
    for row in ["a2", "a3"] {
        assert_eq!(
            cell(&saved, "back", row)["relation"]["blockIDs"],
            json!(["a1"])
        );
    }
    let reverse = db.relation_candidates(a, 2, "back", "a2", "", 1).unwrap();
    assert_eq!(reverse.target_revision, 2);
    assert_eq!(reverse.selected[0].id, "a1");
    db.set_table_relation(a, 2, "back", "a2", 2, items(&["a3"]))
        .unwrap();
    let after = current(&db, book, "a");
    assert_eq!(db.table(a).unwrap().revision, 3);
    assert_eq!(
        cell(&after, "links", "a1")["relation"]["blockIDs"],
        json!(["a3"])
    );
    assert_eq!(
        cell(&after, "links", "a3")["relation"]["blockIDs"],
        json!(["a2"])
    );
    assert_eq!(
        cell(&after, "back", "a2")["relation"]["blockIDs"],
        json!(["a3"])
    );
    assert_eq!(cell(&after, "back", "a3"), cell(&saved, "back", "a3"));
}

#[test]
fn candidate_filters_allow_retention_but_not_new_or_reintroduced_ineligible_items() {
    let (mut doc, mut target) = pair(true);
    doc["keyValues"][1]["key"]["relation"]["candidateFilters"] = json!([{"combination":"or","filters":[
        {"column":"title-b","operator":"=","value":{"type":"block","block":{"content":"项目 b2"}}},
        {"column":"title-b","operator":"=","value":{"type":"block","block":{"content":"项目 b3"}}}
    ]}]);
    target["views"][0]["filters"] = json!([{"column":"title-b","operator":"=","value":{"type":"block","block":{"content":"项目 b4"}}}]);
    let mut db = Store::open(":memory:").unwrap();
    let (book, a) = import(&mut db, &doc, &[("storage/av/b.json", &target)]);
    let p = db.relation_candidates(a, 1, "links", "a1", "", 1).unwrap();
    assert_eq!(p.selected.len(), 1);
    assert_eq!(p.selected[0].id, "b1");
    assert_eq!(p.total, 2);
    assert!(
        p.items
            .iter()
            .all(|item| matches!(item.id.as_str(), "b2" | "b3"))
    );
    assert!(
        db.set_table_relation(a, 1, "links", "a1", 1, items(&["b1", "b3", "b4"]))
            .is_err()
    );
    assert_eq!(current(&db, book, "a"), doc);
    assert_eq!(current(&db, book, "b"), target);
    db.set_table_relation(a, 1, "links", "a1", 1, items(&["b3", "b1"]))
        .unwrap();
    let p = db
        .relation_candidates(a, 2, "links", "a1", "项目 B3", 1)
        .unwrap();
    assert_eq!(p.total, 1);
    assert_eq!(p.items[0].id, "b3");
    assert_eq!(p.selected.len(), 2);
    db.set_table_relation(a, 2, "links", "a1", 2, items(&["b3"]))
        .unwrap();
    assert!(
        db.set_table_relation(a, 3, "links", "a1", 3, items(&["b3", "b1"]))
            .is_err()
    );
    assert_eq!(
        cell(&current(&db, book, "b"), "back", "b1")["relation"]["blockIDs"],
        json!([])
    );
    assert_eq!(
        cell(&current(&db, book, "a"), "links", "a1")["relation"]["blockIDs"],
        json!(["b3"])
    );
}

#[test]
fn pages_do_not_repeat_candidates_or_truncate_selections() {
    let (source, _) = pair(false);
    let target = database("b", 53);
    let mut db = Store::open(":memory:").unwrap();
    let (_, a) = import(&mut db, &source, &[("storage/av/b.json", &target)]);
    let first = db.relation_candidates(a, 1, "links", "a1", "", 1).unwrap();
    let second = db.relation_candidates(a, 1, "links", "a1", "", 2).unwrap();
    assert_eq!(
        (first.page, first.total, first.items.len(), first.has_more),
        (1, 53, 50, true)
    );
    assert_eq!(
        (
            second.page,
            second.total,
            second.items.len(),
            second.has_more
        ),
        (2, 53, 3, false)
    );
    assert_eq!(first.selected[0].id, "b1");
    assert_eq!(second.selected[0].id, "b1");
    let ids = first
        .items
        .iter()
        .chain(&second.items)
        .map(|v| v.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(ids.len(), 53);
    assert!(ids.contains("b1"));
    let none = db
        .relation_candidates(a, 1, "links", "a1", "无匹配", 1)
        .unwrap();
    assert_eq!(none.total, 0);
    assert!(none.items.is_empty() && !none.has_more);
    assert_eq!(none.selected[0].id, "b1");
}

#[test]
fn stale_source_or_target_never_overwrites_either_side() {
    for two_way in [false, true] {
        let (source, target) = pair(two_way);
        let mut db = Store::open(":memory:").unwrap();
        let (book, a) = import(&mut db, &source, &[("storage/av/b.json", &target)]);
        let b = resource(&db, book, "b");
        db.save_table(
            b,
            1,
            vec![CellEdit {
                column: "title-b".into(),
                row: "b3".into(),
                text: "新名称".into(),
            }],
        )
        .unwrap();
        for values in [items(&["b1"]), items(&["b3"])] {
            assert!(matches!(
                db.set_table_relation(a, 1, "links", "a1", 1, values),
                Err(Error::Conflict)
            ));
        }
        let latest = db
            .relation_candidates(a, 1, "links", "a1", "新名称", 1)
            .unwrap();
        assert_eq!(latest.target_revision, 2);
        assert_eq!(latest.items[0].id, "b3");
        db.set_table_relation(a, 1, "links", "a1", 2, items(&["b3"]))
            .unwrap();
        let saved_a = current(&db, book, "a");
        let saved_b = current(&db, book, "b");
        let revision = db.table(b).unwrap().revision;
        assert!(matches!(
            db.relation_candidates(a, 1, "links", "a1", "", 1),
            Err(Error::Conflict)
        ));
        assert!(matches!(
            db.set_table_relation(a, 1, "links", "a1", revision, vec![]),
            Err(Error::Conflict)
        ));
        assert_eq!(current(&db, book, "a"), saved_a);
        assert_eq!(current(&db, book, "b"), saved_b);
    }
}

#[test]
fn workspace_scope_excludes_external_missing_and_ambiguous_targets() {
    let (doc, target) = pair(true);
    let mut db = Store::open(":memory:").unwrap();
    let (first, a) = import(&mut db, &doc, &[("storage/av/b.json", &target)]);
    let (other, _) = import(&mut db, &doc, &[("storage/av/b.json", &target)]);
    let (missing, m) = import(&mut db, &doc, &[]);
    let (ambiguous, x) = import(
        &mut db,
        &doc,
        &[
            ("storage/av/b.json", &target),
            ("book/storage/av/b.json", &target),
        ],
    );
    for id in [m, x] {
        assert!(db.relation_candidates(id, 1, "links", "a1", "", 1).is_err());
        assert!(
            db.set_table_relation(id, 1, "links", "a1", 1, items(&["b2"]))
                .is_err()
        );
        assert_eq!(db.table(id).unwrap().revision, 1);
    }
    assert_eq!(current(&db, missing, "a"), doc);
    db.set_table_relation(a, 1, "links", "a1", 1, items(&["b2"]))
        .unwrap();
    assert_ne!(current(&db, first, "b"), target);
    assert_eq!(current(&db, other, "a"), doc);
    assert_eq!(current(&db, other, "b"), target);
    // Current export flattens both paths. Check the source resources directly.
    let targets: Vec<_> = db
        .resources(ambiguous)
        .unwrap()
        .into_iter()
        .filter(|r| r.path.ends_with("storage/av/b.json"))
        .collect();
    assert_eq!(targets.len(), 2);
    for target in targets {
        assert_eq!(db.table(target.id).unwrap().revision, 1);
    }
}

#[test]
fn invalid_addresses_duplicates_and_missing_rows_cannot_partially_change_links() {
    let (doc, target) = pair(true);
    let mut db = Store::open(":memory:").unwrap();
    let (book, a) = import(&mut db, &doc, &[("storage/av/b.json", &target)]);
    for (field, row, ids) in [
        ("title-a", "a1", items(&["b3"])),
        ("links", "missing", items(&["b3"])),
        ("missing", "a1", items(&["b3"])),
        ("links", "a1", items(&["b3", "missing"])),
        ("links", "a1", items(&["b3", "b3"])),
        ("links", "a1", items(&[""])),
    ] {
        assert!(db.set_table_relation(a, 1, field, row, 1, ids).is_err());
    }
    assert_eq!(current(&db, book, "a"), doc);
    assert_eq!(current(&db, book, "b"), target);
}

#[test]
fn invalid_reverse_bindings_and_unresolvable_candidate_rules_do_not_enable_unchecked_writes() {
    for (key, value) in [
        ("avID", json!("c")),
        ("isTwoWay", json!(false)),
        ("backKeyID", json!("other")),
        (
            "candidateFilters",
            json!([{"column":"removed","operator":"Is empty","value":{"type":"text"}}]),
        ),
    ] {
        let (mut doc, mut target) = pair(true);
        if key == "candidateFilters" {
            doc["keyValues"][1]["key"]["relation"][key] = value;
        } else {
            target["keyValues"][1]["key"]["relation"][key] = value;
        }
        let mut db = Store::open(":memory:").unwrap();
        let (book, a) = import(&mut db, &doc, &[("storage/av/b.json", &target)]);
        assert!(
            db.set_table_relation(a, 1, "links", "a1", 1, items(&["b3"]))
                .is_err(),
            "{key}"
        );
        assert_eq!(current(&db, book, "a"), doc);
        assert_eq!(current(&db, book, "b"), target);
    }
}

#[test]
fn a_missing_forward_or_reverse_link_cannot_be_overwritten_by_editing_the_other_side() {
    for missing_reverse in [true, false] {
        let (mut doc, mut target) = pair(true);
        let broken = if missing_reverse {
            &mut target
        } else {
            &mut doc
        };
        broken["keyValues"][1]["values"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        let mut db = Store::open(":memory:").unwrap();
        let (book, a) = import(&mut db, &doc, &[("storage/av/b.json", &target)]);
        let b = resource(&db, book, "b");
        for (id, field, row, new) in [(a, "links", "a1", "b3"), (b, "back", "b1", "a3")] {
            assert!(
                db.set_table_relation(id, 1, field, row, 1, items(&[new]))
                    .is_err()
            );
            assert_eq!(db.table(id).unwrap().revision, 1);
        }
        assert_eq!(current(&db, book, "a"), doc);
        assert_eq!(current(&db, book, "b"), target);
    }
}
