use obobsang::Store;
use serde_json::{Value, json};
use std::{fs, path::Path};
const BOOK: &str = "20251229084023-rendert";
const DOC: &str = "20251229084023-rendera";
const HISTORY: &str = "history/getNotebookHistory";
const ROLLBACK: &str = "history/rollbackNotebookHistory";
fn ok(db: &Store, path: &str, body: Value) -> Value {
    let mut response = db
        .renderer_tree(&format!("/api/{path}"), &body, true)
        .unwrap();
    assert_eq!(response["code"], 0, "{path} {response}");
    response["data"].take()
}
fn reject(db: &Store, path: &str, body: Value) {
    let response = db
        .renderer_tree(&format!("/api/{path}"), &body, true)
        .unwrap();
    assert_eq!(response["code"], -1, "{path} {response}");
}
fn books(db: &Store) -> Vec<Value> {
    ok(db, "notebook/lsNotebooks", json!({"flashcard":false}))["notebooks"]
        .as_array()
        .unwrap()
        .clone()
}
fn fixture(dir: &Path) {
    let meta = dir.join(BOOK).join(".siyuan");
    fs::create_dir_all(&meta).unwrap();
    fs::write(
        meta.join("conf.json"),
        r#"{"name":"原本","closed":false,"sort":1,"sortMode":6,"other":1234567890123456789}"#,
    )
    .unwrap();
}
fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn fresh_default_accepts_ctrl_n_and_roundtrips_doc_and_icon() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("profile");
    let db = Store::open(&path).unwrap();
    db.renderer_prepare().unwrap();
    db.renderer_prepare().unwrap();
    let start = books(&db);
    assert_eq!(start.len(), 1);
    let id = start[0]["id"].as_str().unwrap();
    assert_eq!(id.len(), 22);
    assert_eq!(start[0]["name"], "我的笔记");
    reject(&db, "notebook/closeNotebook", json!({"notebook":id}));
    reject(&db, "notebook/removeNotebook", json!({"notebook":id}));
    let plan = ok(
        &db,
        "filetree/planDocCreate",
        json!({"notebook":id,"contextID":null,"purpose":"document","placement":"configured","id":DOC}),
    );
    let created = ok(&db, "filetree/createDocByParent", plan["steps"][0].clone());
    assert_eq!(created["document"]["title"]["empty"], true);
    assert_eq!(ok(&db, "block/getDocInfo", json!({"id":DOC}))["id"], DOC);
    ok(
        &db,
        "notebook/setNotebookIcon",
        json!({"notebook":id,"icon":"1f4d4"}),
    );
    ok(
        &db,
        "attr/setBlockAttrs",
        json!({"id":DOC,"attrs":{"icon":"1f34e"}}),
    );
    assert!(
        db.renderer_tree(
            "/api/attr/setBlockAttrs",
            &json!({"id":DOC,"attrs":{"memo":"demo"}}),
            true
        )
        .is_none()
    );
    reject(
        &db,
        "attr/setBlockAttrs",
        json!({"id":DOC,"attrs":{"icon":"1f4d4","memo":"test"}}),
    );
    db.ensure_notebook_document(1).unwrap();
    drop(db);
    let mut db = Store::open(&path).unwrap();
    db.renderer_prepare().unwrap();
    assert_eq!(books(&db)[0]["icon"], "1f4d4");
    let out = t.path().join("current");
    db.export_current(1, &out).unwrap();
    let root = out.join(id);
    assert_eq!(
        read(&root.join(format!("{DOC}.sy")))["Properties"]["icon"],
        "1f34e"
    );
    assert_eq!(
        read(&root.join(format!("{id}.sy")))["Properties"]["icon"],
        "1f4d4"
    );
    assert_eq!(read(&root.join(".siyuan/conf.json"))["icon"], "1f4d4");
    let source = t.path().join("source");
    fixture(&source);
    db.import_workspace(&source).unwrap();
    assert_eq!(books(&db).len(), 2);
}

#[test]
fn placeholder_filtered_only_by_prepared_connections_and_only_while_an_import_is_open() {
    let t = tempfile::tempdir().unwrap();
    let profile = t.path().join("profile");
    let mut db = Store::open(&profile).unwrap();
    let default = books(&db)[0]["id"].clone();
    let source = t.path().join("source");
    fixture(&source);
    db.import_workspace(&source).unwrap();
    assert_eq!(books(&db).len(), 2);
    db.renderer_prepare().unwrap();
    assert_eq!(books(&db).len(), 1);
    assert_eq!(books(&db)[0]["id"], BOOK);
    assert_eq!(
        db.api("/api/notebook/lsNotebooks", &json!({}))["data"]["notebooks"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let other = Store::open(&profile).unwrap();
    assert_eq!(books(&other).len(), 2);
    other.renderer_prepare().unwrap();
    ok(&other, "notebook/closeNotebook", json!({"notebook":BOOK}));
    assert_eq!(
        books(&db).iter().find(|b| b["closed"] == false).unwrap()["id"],
        default
    );
    ok(&other, "notebook/openNotebook", json!({"notebook":BOOK}));
    assert_eq!(books(&db).len(), 1);
    db.add_book("另一个空本").unwrap();
    assert_eq!(books(&db).len(), 2);
    drop(db);
    drop(other);
    let legacy = rusqlite::Connection::open(&profile).unwrap();
    legacy
        .execute(
            "DELETE FROM migrations WHERE name LIKE 'bootstrap-book-v1:%'",
            [],
        )
        .unwrap();
    drop(legacy);
    let db = Store::open(&profile).unwrap();
    db.renderer_prepare().unwrap();
    assert_eq!(books(&db).len(), 3);
}

#[test]
fn workspace_order_icon_recycle_restore_and_snapshot() {
    let t = tempfile::tempdir().unwrap();
    let source = t.path().join("source");
    fixture(&source);
    let mut db = Store::open(":memory:").unwrap();
    db.renderer_prepare().unwrap();
    let row = db.import_workspace(&source).unwrap().books[0];
    let new = ok(&db, "notebook/createNotebook", json!({"name":"工作"}))["notebook"]["id"].clone();
    ok(
        &db,
        "notebook/renameNotebook",
        json!({"notebook":new,"name":"新工作"}),
    );
    ok(
        &db,
        "notebook/reorder",
        json!({"sourceIDs":[new],"targetID":BOOK,"position":"before"}),
    );
    assert_eq!(books(&db)[0]["id"], new);
    db.ensure_notebook_document(row).unwrap();
    ok(
        &db,
        "notebook/setNotebookIcon",
        json!({"notebook":BOOK,"icon":"1f34e"}),
    );
    for icon in [
        "3c",
        "1f34e-",
        "https://external/image.png",
        "../bad",
        "d800",
    ] {
        reject(
            &db,
            "notebook/setNotebookIcon",
            json!({"notebook":BOOK,"icon":icon}),
        );
    }
    assert_eq!(
        ok(&db, "notebook/getNotebookConf", json!({"notebook":BOOK}))["conf"]["icon"],
        "1f34e"
    );
    let current = t.path().join("current");
    db.export_current(row, &current).unwrap();
    let conf = read(&current.join(BOOK).join(".siyuan/conf.json"));
    assert_eq!(conf["other"], 1234567890123456789_i64);
    assert_eq!(conf["icon"], "1f34e");
    assert_eq!(
        read(&current.join(BOOK).join(format!("{BOOK}.sy")))["Properties"]["icon"],
        "1f34e"
    );
    assert!(
        current
            .join(new.as_str().unwrap())
            .join(".siyuan/conf.json")
            .is_file()
    );
    let snapshot = t.path().join("snapshot");
    db.export_snapshot(row, &snapshot).unwrap();
    let raw = format!("{BOOK}/.siyuan/conf.json");
    assert_eq!(
        fs::read(snapshot.join(&raw)).unwrap(),
        fs::read(source.join(&raw)).unwrap()
    );
    let trash = || ok(&db, "notebook/removeNotebook", json!({"notebook":new}));
    trash();
    let token = ok(&db, HISTORY, json!({}))["histories"][0]["items"][0]["path"].clone();
    reject(&db, ROLLBACK, json!({"historyPath":"../../unsafe"}));
    ok(&db, ROLLBACK, json!({"historyPath":token}));
    assert_eq!(books(&db)[0]["closed"], true);
    assert_eq!(books(&db)[0]["name"], "新工作");
    assert_eq!(ok(&db, HISTORY, json!({}))["histories"], json!([]));
    trash();
    reject(&db, ROLLBACK, json!({"historyPath":token}));
    assert_eq!(books(&db).len(), 1);
}
