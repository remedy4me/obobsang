use obobsang::Store;
use serde_json::{Value, json};
use std::{fs, path::Path};
const A: &str = "20251229084023-rendera";
const B: &str = "20251229084023-renderb";
const C: &str = "20251229084023-renderc";
const D: &str = "20251229084023-renderd";
const BOX: &str = "20251229084023-rendert";
const OUT: &str = "20251229084023-renderu";
const PIN: &str = "filetree/updatePinnedDocs";
const PINS: &str = "storage/pinned-docs.json";
const RESTORE: &str = "history/rollbackDocHistory";
const DELETE: &str = "filetree/removeDoc";
const DAILY: &str = "filetree/createDailyNote";
const REORDER: &str = "filetree/reorderDocs";

fn call(db: &Store, path: &str, body: &Value, allow: bool) -> Value {
    db.renderer_tree(&format!("/api/{path}"), body, allow)
        .unwrap()
}
fn ok(db: &Store, path: &str, body: Value) -> Value {
    let mut output = call(db, path, &body, true);
    assert_eq!(output["code"], 0, "{path}: {output}");
    output["data"].take()
}
fn fail(db: &Store, path: &str, body: Value) {
    let result = call(db, path, &body, true);
    assert_ne!(result["code"], 0, "{path}: {result}");
}
fn pins(db: &Store) -> Vec<Value> {
    ok(db, "filetree/getPinnedDocs", json!({}))
        .as_array()
        .unwrap()
        .clone()
}
fn create(db: &Store, book: &str, id: &str, parent: Option<&str>, title: &str) {
    ok(
        db,
        "filetree/createDocByParent",
        json!({"id":id,"notebook":book,"parentID":parent,"title":{"format":"plain","text":title},"markdown":"text"}),
    );
}
fn import(db: &mut Store, root: &Path, raw: Option<Value>) -> i64 {
    for (id, name) in [(BOX, "Home"), (OUT, "Destination")] {
        let dir = root.join(id).join(".siyuan");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("conf.json"),json!({"name":name,"sortMode":6,"dailyNoteSavePath":"/Journal/{{now | date \"2006/01/02\"}}"}).to_string()).unwrap();
    }
    if let Some(data) = raw {
        fs::create_dir_all(root.join("storage")).unwrap();
        fs::write(root.join(PINS), data.to_string()).unwrap();
    }
    db.import_workspace(root).unwrap().books[0]
}
fn token(path: &Path, id: &str) -> Value {
    let db = rusqlite::Connection::open(path).unwrap();
    let path: String = db
        .query_row(
            "SELECT path FROM renderer_doc_bin WHERE doc=? AND note=root",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    json!({"historyPath":path})
}
fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn pinned_order_moves_closed_placeholder_unpin_and_independent_export() {
    let t = tempfile::tempdir().unwrap();
    let db = Store::open(":memory:").unwrap();
    let a = ok(&db, "notebook/lsNotebooks", json!({}))["notebooks"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let b = ok(&db, "notebook/createNotebook", json!({"name":"Other"}))["notebook"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    create(&db, &a, A, None, "父");
    create(&db, &a, B, Some(A), "子");
    create(&db, &b, C, None, "独立");
    let first = json!({"ids":[A,B,C,A],"action":"pin","targetID":"","after":false});
    assert_ne!(call(&db, PIN, &first, false)["code"], 0);
    ok(&db, PIN, first);
    ok(
        &db,
        PIN,
        json!({"ids":[A],"action":"pin","targetID":B,"after":true}),
    );
    fail(&db, PIN, json!({"ids":[A],"action":"pin","targetID":D}));
    assert_eq!(
        pins(&db)
            .into_iter()
            .map(|v| v["id"].clone())
            .collect::<Vec<_>>(),
        vec![B, A, C]
    );
    let current = t.path().join("out");
    db.export_current(1, &current).unwrap();
    assert_eq!(
        read(&current.join(PINS))["docs"],
        json!([{"id":B,"notebook":a},{"id":A,"notebook":a}])
    );
    ok(&db, "notebook/closeNotebook", json!({"notebook":a}));
    assert_eq!(pins(&db)[0]["unavailable"], true);
    ok(&db, PIN, json!({"action":"unpin","ids":[A,B]}));
    assert_eq!(pins(&db).len(), 1);
    ok(&db, "notebook/openNotebook", json!({"notebook":a}));
    ok(&db, "notebook/removeNotebook", json!({"notebook":b}));
    assert!(pins(&db).is_empty());
}

#[test]
fn nested_drag_preview_and_real_move_preserve_raw_snapshot() {
    let t = tempfile::tempdir().unwrap();
    let source = t.path().join("source");
    let mut db = Store::open(":memory:").unwrap();
    let raw = json!({"version":1,"docs":[{"notebook":BOX,"id":B}]});
    let row = import(&mut db, &source, Some(raw.clone()));
    create(&db, BOX, A, None, "父");
    create(&db, BOX, B, Some(A), "子");
    create(&db, OUT, C, None, "目标");
    let mut request =
        json!({"sourceIDs":[A],"targetID":C,"respectSort":true,"position":"before","preview":true});
    assert_eq!(ok(&db, REORDER, request.clone())["changed"], true);
    assert_eq!(pins(&db)[0]["notebook"], BOX);
    request["preview"] = false.into();
    ok(&db, REORDER, request);
    assert_eq!(pins(&db)[0]["notebook"], OUT);
    let files = ok(
        &db,
        "filetree/listDocTreeRange",
        json!({"notebook":OUT,"parentID":"","offset":0}),
    );
    assert_eq!(files["files"][0]["id"], A);
    let out = t.path().join("out");
    db.export_current(row, &out).unwrap();
    assert_eq!(read(&out.join(PINS))["docs"][0]["notebook"], OUT);
    let snapshot = t.path().join("snapshot");
    db.export_snapshot(row, &snapshot).unwrap();
    assert_eq!(read(&snapshot.join(PINS)), raw);
    assert_eq!(read(&source.join(PINS)), raw);
}

#[test]
fn subtree_recovery_is_atomic_path_bound_and_rejects_replay() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("profile");
    let mut db = Store::open(&path).unwrap();
    import(&mut db, &t.path().join("source"), None);
    create(&db, BOX, A, None, "父");
    create(&db, BOX, B, Some(A), "子");
    create(&db, BOX, C, None, "另一个");
    ok(&db, PIN, json!({"ids":[A,B],"action":"pin"}));
    let batch = json!({"paths":[format!("/{A}.sy"),format!("/{C}.sy")]});
    ok(&db, "filetree/removeDocs", batch);
    assert!(pins(&db).is_empty());
    assert_eq!(db.list(None, true, "", 0).unwrap().len(), 3);
    let restore = token(&path, A);
    fail(&db, RESTORE, json!({"historyPath":"../../other"}));
    create(&db, BOX, D, None, "父");
    fail(&db, RESTORE, restore.clone());
    assert_eq!(db.list(None, true, "", 0).unwrap().len(), 3);
    ok(
        &db,
        DELETE,
        json!({"notebook":BOX,"path":format!("/{D}.sy")}),
    );
    ok(&db, RESTORE, restore.clone());
    fail(&db, RESTORE, restore);
    assert_eq!(
        ok(&db, "filetree/getPathByID", json!({"id":B}))["path"],
        format!("/{A}/{B}.sy")
    );
    assert_eq!(db.list(None, true, "", 0).unwrap().len(), 2);
    ok(&db, RESTORE, token(&path, C));
    assert!(pins(&db).is_empty());
}

#[test]
fn restore_local_history_preserves_latest_revision_and_checks_folder() {
    let t = tempfile::tempdir().unwrap();
    let mut db = Store::open(":memory:").unwrap();
    import(&mut db, &t.path().join("source"), None);
    create(&db, BOX, A, None, "before");
    let row = db.list(None, false, "", 0).unwrap()[0].id;
    ok(
        &db,
        "filetree/renameDoc",
        json!({"notebook":BOX,"path":format!("/{A}.sy"),"title":"after"}),
    );
    let key = |folder: &str| json!({"historyPath":format!("/history/local-{row}-1-update/{folder}/{A}.sy")});
    fail(&db, RESTORE, key(OUT));
    ok(&db, RESTORE, key(BOX));
    assert_eq!(db.get(row).unwrap().title, "before");
    assert_eq!(db.history(row).unwrap()[0].title, "after");
}

#[test]
fn daily_idempotence_invalid_inputs_and_pin_extension_protection() {
    let t = tempfile::tempdir().unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let row = import(
        &mut db,
        &t.path().join("source"),
        Some(json!({"version":1,"docs":[],"extra":12})),
    );
    let request = json!({"notebook":BOX,"date":"2024-02-29","app":"test"});
    let result = ok(&db, DAILY, request.clone());
    assert_eq!(ok(&db, DAILY, request.clone()), result);
    assert_eq!(
        ok(&db, "filetree/getDailyNoteInfo", request)["hPath"],
        "/Journal/2024/02/29"
    );
    let current = ok(&db, DAILY, json!({"notebook":BOX,"app":"test"}));
    assert_eq!(ok(&db, DAILY, json!({"notebook":BOX,"date":null})), current);
    fail(&db, DAILY, json!({"notebook":BOX,"date":"2023-02-29"}));
    fail(&db, PIN, json!({"ids":[result["id"]],"action":"pin"}));
    let out = t.path().join("out");
    db.export_current(row, &out).unwrap();
    assert_eq!(read(&out.join(PINS))["extra"], 12);
}

#[test]
fn child_sort_inheritance_and_rejected_preview_leave_no_changes() {
    let t = tempfile::tempdir().unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let row = import(&mut db, &t.path().join("source"), None);
    create(&db, BOX, A, None, "父");
    create(&db, BOX, B, Some(A), "子");
    create(&db, BOX, C, None, "兄弟");
    let mode = "filetree/setDocSortMode";
    fail(&db, mode, json!({"id":A,"sortMode":15}));
    let first = ok(&db, mode, json!({"id":A,"sortMode":1}));
    assert_eq!(first["effectiveSortMode"], 1);
    let root = db
        .tree(row)
        .unwrap()
        .into_iter()
        .find(|n| n.title == "父")
        .unwrap()
        .id;
    let revision = db.get(root).unwrap().revision;
    ok(&db, mode, json!({"id":A,"sortMode":1}));
    assert_eq!(db.get(root).unwrap().revision, revision);
    fail(
        &db,
        REORDER,
        json!({"sourceIDs":[C],"targetID":B,"position":"before","respectSort":true,"preview":true}),
    );
    assert_eq!(
        ok(&db, "filetree/getPathByID", json!({"id":C}))["path"],
        format!("/{C}.sy")
    );
    assert_eq!(
        ok(&db, mode, json!({"id":A,"sortMode":null}))["effectiveSortMode"],
        6
    );
}

#[test]
fn existing_rich_title_and_unknown_fields_survive_trash_and_restore() {
    let t = tempfile::tempdir().unwrap();
    let source = t.path().join("source");
    let path = t.path().join("profile");
    let folder = source.join(BOX);
    fs::create_dir_all(folder.join(".siyuan")).unwrap();
    fs::write(folder.join(".siyuan/conf.json"), r#"{"name":"富标题"}"#).unwrap();
    let mut root: Value = serde_json::from_str(include_str!("fixtures/rich-title.sy")).unwrap();
    root["Properties"]["custom-renderer"] = json!("A &amp; B");
    let id = root["ID"].as_str().unwrap();
    let file = format!("{id}.sy");
    fs::write(folder.join(&file), root.to_string()).unwrap();
    let mut db = Store::open(&path).unwrap();
    let row = db.import_workspace(&source).unwrap().books[0];
    ok(
        &db,
        DELETE,
        json!({"notebook":BOX,"path":format!("/{file}")}),
    );
    ok(&db, RESTORE, token(&path, id));
    let current = t.path().join("current");
    db.export_current(row, &current).unwrap();
    let result = read(&current.join(BOX).join(file));
    assert_eq!(result["DocumentTitle"], root["DocumentTitle"]);
    assert_eq!(result["Properties"]["custom-renderer"], "A &amp; B");
}

#[test]
fn unnamed_siblings_can_be_restored_without_colliding_with_display_fallback() {
    let t = tempfile::tempdir().unwrap();
    let profile = t.path().join("profile");
    let mut db = Store::open(&profile).unwrap();
    import(&mut db, &t.path().join("source"), None);
    create(&db, BOX, A, None, "");
    create(&db, BOX, B, None, "");
    ok(
        &db,
        DELETE,
        json!({"notebook":BOX,"path":format!("/{A}.sy")}),
    );
    ok(&db, RESTORE, token(&profile, A));
    let range = ok(
        &db,
        "filetree/listDocTreeRange",
        json!({"notebook":BOX,"parentID":"","offset":0}),
    );
    assert_eq!(range["total"], 2);
    assert!(
        range["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["titleEmpty"] == true)
    );
}
