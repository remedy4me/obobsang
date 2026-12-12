use obobsang::{Draft, Error, Store, blocks::Edit, md_import::TextFile};
use serde_json::{Value, json};

fn toggle(id: &str, checked: bool) -> Edit {
    Edit::ToggleTask {
        block: id.to_owned(),
        checked,
    }
}

fn list(items: Vec<Value>) -> String {
    json!({
        "Type":"NodeDocument","ID":"20250416121212-abcdefg","Spec":"5",
        "Properties":{"title":"任务","custom-day":"星期三"},
        "Children":[{"Type":"NodeList","ID":"list","ListData":{"Typ":3},"Children":items}]
    })
    .to_string()
}

fn item(id: &str, marker: Value) -> Value {
    let mut children = vec![];
    if !marker.is_null() {
        children.push(marker);
    }
    children.push(json!({"Type":"NodeParagraph","ID":format!("{id}-p"),"Children":[{"Type":"NodeText","Data":"完成计划"}]}));
    json!({"Type":"NodeListItem","ID":id,
           "ListData":{"Typ":3,"Marker":"Kg==","BulletChar":42},
           "Properties":{"id":id,"custom-note":"保留"},"Children":children})
}

fn check(item: &Value, done: bool) {
    let marker = &item["Children"][0];
    assert_eq!(marker["Type"], "NodeTaskListItemMarker");
    assert_eq!(marker["TaskListItemChecked"], done);
    assert_eq!(marker["TaskListItemMarker"], if done { 88 } else { 32 });
    assert_eq!(marker["Data"], if done { "[X]" } else { "[ ]" });
    assert_eq!(item["ListData"]["Checked"], done);
}

#[test]
fn legacy_markers_round_trip_with_metadata_and_history() {
    let mut db = Store::open(":memory:").unwrap();
    // Original guide files include both the older empty marker and a
    // marker containing only TaskListItemChecked, without Data.
    let raw = list(vec![
        item("a", json!({"Type":"NodeTaskListItemMarker","unknown":7})),
        item(
            "b",
            json!({"Type":"NodeTaskListItemMarker","TaskListItemChecked":true}),
        ),
        item("c", Value::Null),
    ]);
    let id = db.import(1, vec![raw.clone()]).unwrap()[0];
    let before = db.document(id, 1).unwrap();
    let ipc: Edit =
        serde_json::from_value(json!({"kind":"toggle_task","block":"a","checked":true})).unwrap();
    let rev = db
        .edit(id, 1, vec![ipc, toggle("b", false), toggle("c", true)])
        .unwrap();
    let updated = db.document(id, rev).unwrap();
    let items = &updated["Children"][0]["Children"];
    check(&items[0], true);
    check(&items[1], false);
    check(&items[2], true);
    assert_eq!(items[0]["Children"][0]["unknown"], 7);
    assert_eq!(items[0]["Properties"]["custom-note"], "保留");
    assert_eq!(items[0]["ListData"]["Marker"], "Kg==");
    assert_eq!(
        items[2]["Children"][1],
        before["Children"][0]["Children"][2]["Children"][0]
    );
    assert_eq!(db.original(id).unwrap(), raw);
    assert_eq!(db.history(id).unwrap().len(), 1);
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("data");
    db.export_current(1, &dest).unwrap();
    let mut copy = Store::open(":memory:").unwrap();
    let report = copy.import_workspace(&dest).unwrap();
    let reopened = copy.tree(report.books[0]).unwrap()[0].id;
    assert_eq!(copy.document(reopened, 1).unwrap(), updated);
    let rev = db.restore(id, rev, 1).unwrap();
    assert_eq!(db.document(id, rev).unwrap(), before);
}

#[test]
fn nested_tasks_change_independently_and_reject_conflicts() {
    let db = Store::open(":memory:").unwrap();
    let id = db
        .import_text(
            1,
            vec![TextFile {
                name: "tasks.md".into(),
                content: "- [x] 母任务\n  - [ ] 子任务\n- [ ] 另一项".into(),
            }],
        )
        .unwrap()[0];
    let before = db.document(id, 2).unwrap();
    let outer = &before["Children"][0]["Children"][0];
    let child = outer["Children"][2]["Children"][0]["ID"].as_str().unwrap();
    let rev = db.edit(id, 2, vec![toggle(child, true)]).unwrap();
    let after = db.document(id, rev).unwrap();
    let updated = &after["Children"][0]["Children"][0];
    check(&updated["Children"][2]["Children"][0], true);
    assert_eq!(outer["Children"][0], updated["Children"][0]);
    assert_eq!(
        after["Children"][0]["Children"][1],
        before["Children"][0]["Children"][1]
    );
    assert!(db.markdown(id).unwrap().contains("- [x] 子任务"));
    assert!(matches!(
        db.edit(id, 2, vec![toggle(child, false)]),
        Err(Error::Conflict)
    ));
    assert_eq!(after, db.document(id, rev).unwrap());
    db.trash(id, rev, true).unwrap();
    assert!(matches!(
        db.edit(id, rev + 1, vec![toggle(child, false)]),
        Err(Error::Conflict)
    ));
    assert_eq!(after, db.document(id, rev + 1).unwrap());
    db.trash(id, rev + 1, false).unwrap();
    db.edit(id, rev + 2, vec![toggle(child, false)]).unwrap();
    assert!(db.markdown(id).unwrap().contains("- [ ] 子任务"));
    let response = db.api("/api/block/getBlockKramdown", &json!({"id":child}));
    assert!(
        response["data"]["kramdown"]
            .as_str()
            .unwrap()
            .contains("[ ] 子任务")
    );
}

#[test]
fn rejects_non_task_duplicate_or_custom_targets_without_partial_updates() {
    let mut db = Store::open(":memory:").unwrap();
    let mut ordinary = item("normal", Value::Null);
    ordinary["ListData"] = json!({"BulletChar":45});
    let raw = list(vec![
        item(
            "ok",
            json!({"Type":"NodeTaskListItemMarker","TaskListItemMarker":120}),
        ),
        item(
            "special",
            json!({"Type":"NodeTaskListItemMarker","TaskListItemMarker":45,"Data":"[-]"}),
        ),
        ordinary,
        item("duplicate", Value::Null),
        item("duplicate", Value::Null),
    ]);
    let id = db.import(1, vec![raw]).unwrap()[0];
    let before = db.document(id, 1).unwrap();
    for invalid in [
        "",
        "missing",
        "normal",
        "special",
        "duplicate",
        "list",
        "ok-p",
    ] {
        assert!(
            db.edit(id, 1, vec![toggle("ok", false), toggle(invalid, true)])
                .is_err()
        );
        assert_eq!(db.document(id, 1).unwrap(), before);
        assert!(db.history(id).unwrap().is_empty());
    }
    let other = db
        .create(
            1,
            Draft {
                title: "plain".into(),
                body: "hello".into(),
            },
        )
        .unwrap();
    assert!(db.edit(other, 1, vec![toggle("ok", false)]).is_err());
    assert!(!db.get(other).unwrap().structured);
    let rev = db.edit(id, 1, vec![toggle("ok", false)]).unwrap();
    check(
        &db.document(id, rev).unwrap()["Children"][0]["Children"][0],
        false,
    );
}

#[test]
#[ignore = "requires the reference SiYuan app/guide directory"]
fn all_reference_guide_tasks_can_be_toggled_and_restored() {
    fn tasks(node: &Value, out: &mut Vec<(String, bool)>) {
        if let Some(children) = node["Children"].as_array() {
            for child in children {
                if child["Type"] == "NodeTaskListItemMarker" {
                    let id = node["ID"].as_str().unwrap().to_owned();
                    let checked = child["TaskListItemChecked"] == true || child["Data"] == "[X]";
                    out.push((id, checked));
                } else {
                    tasks(child, out);
                }
            }
        }
    }
    let mut db = Store::open(":memory:").unwrap();
    let guide = std::fs::canonicalize("../siyuanVIP/app/guide").unwrap();
    let report = db.import_workspace(&guide).unwrap();
    let mut total = 0;
    for book in report.books {
        for entry in db.tree(book).unwrap() {
            let id = entry.id;
            let before = db.document(id, 1).unwrap();
            let mut found = Vec::new();
            tasks(&before, &mut found);
            if found.is_empty() {
                continue;
            }
            total += found.len();
            let edits = found
                .iter()
                .map(|(block, done)| toggle(block, !done))
                .collect();
            let rev = db.edit(id, 1, edits).unwrap();
            let mut updated = Vec::new();
            tasks(&db.document(id, rev).unwrap(), &mut updated);
            let expected = found
                .into_iter()
                .map(|(block, done)| (block, !done))
                .collect::<Vec<_>>();
            assert_eq!(updated, expected);
            let restored = db.restore(id, rev, 1).unwrap();
            assert_eq!(db.document(id, restored).unwrap(), before);
        }
    }
    assert_eq!(total, 20);
}

#[test]
fn markdown_and_api_keep_custom_states_and_prefer_native_marker_bytes() {
    let mut db = Store::open(":memory:").unwrap();
    let id=db.import(1, vec![list(vec![
        item("checked",json!({"Type":"NodeTaskListItemMarker","TaskListItemMarker":88,"TaskListItemChecked":false})),
        item("open",json!({"Type":"NodeTaskListItemMarker","TaskListItemMarker":32,"TaskListItemChecked":true})),
        item("defer",json!({"Type":"NodeTaskListItemMarker","TaskListItemMarker":45})),
    ])]).unwrap()[0];
    let markdown = db.markdown(id).unwrap();
    assert!(
        markdown.contains("[x] 完成计划\n- [ ] 完成计划\n- [-] 完成计划"),
        "{markdown}"
    );
    let md = db.api(
        "/api/block/getBlockKramdown",
        &json!({"id":"20250416121212-abcdefg"}),
    );
    let content = md["data"]["kramdown"].as_str().unwrap();
    assert!(
        content.contains("[X] ") && content.contains("[ ] ") && content.contains("[-] "),
        "{content}"
    );
}
