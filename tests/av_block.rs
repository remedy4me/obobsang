use obobsang::{Error, Store};
use serde_json::{Value, json};
use std::fs;

fn database() -> Value {
    json!({"id":"books","spec":3,"viewID":"gallery","keyValues":[
        {"key":{"id":"pk","type":"block","name":"书名"},"values":[{"type":"block","blockID":"r","block":{"id":"r","content":"三体"}}]}
    ],"views":[
        {"id":"table","type":"table","name":"表格","table":{}},
        {"id":"gallery","type":"gallery","name":"封面","gallery":{}},
        {"id":"other","type":"kanban","name":"看板","kanban":{}}
    ]})
}
fn block(id: &str) -> Value {
    json!({"Type":"NodeAttributeView","ID":id,"AttributeViewID":"books","AttributeViewType":"gallery",
    "Properties":{"id":id,"custom-sy-av-view":"gallery","custom-sy-av-visible-views":"gallery, unknown,table, gallery","custom-extra":"keep"}})
}
fn fixture(data: Value, children: Value, scopes: &[&str]) -> (Store, i64) {
    let tmp = tempfile::tempdir().unwrap();
    for book in ["a", "b"] {
        let dir = tmp.path().join(book).join(".siyuan");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("conf.json"), json!({"name":book}).to_string()).unwrap();
    }
    for scope in scopes {
        let dir = tmp.path().join(scope).join("storage/av");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("books.json"), data.to_string()).unwrap();
    }
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(tmp.path()).unwrap().books[0];
    let doc = json!({"Type":"NodeDocument","Spec":"2","ID":"doc","Properties":{"title":"阅读"},"Children":children});
    let id = db.import(book, vec![doc.to_string()]).unwrap()[0];
    (db, id)
}
#[test]
fn preference_targets_one_nested_block_and_restores_independently() {
    let (db, id) = fixture(
        database(),
        json!([{"Type":"NodeBlockquote","ID":"quote","Children":[block("one")]},block("two")]),
        &["a"],
    );
    let before = db.original(id).unwrap();
    let view = db.database_view(id, 1, "one").unwrap();
    assert!(view.gallery && view.explicit);
    assert_eq!(view.visible.unwrap(), ["table", "gallery"]);
    let file = view.file;
    assert_eq!(
        db.set_database_view(id, 1, "one", file, 1, "gallery")
            .unwrap(),
        1
    );
    assert!(db.history(id).unwrap().is_empty());
    let rev = db
        .set_database_view(id, 1, "one", file, 1, "table")
        .unwrap();
    assert_eq!(rev, 2);
    let now = db.document(id, rev).unwrap();
    let node = &now["Children"][0]["Children"][0];
    assert_eq!(now["Spec"], "2");
    assert_eq!(node["AttributeViewType"], "table");
    assert_eq!(node["Properties"]["custom-sy-av-view"], "table");
    assert_eq!(
        node["Properties"]["custom-sy-av-visible-views"],
        "gallery, unknown,table, gallery"
    );
    assert_eq!(node["Properties"]["custom-extra"], "keep");
    assert!(db.database_view(id, rev, "two").unwrap().gallery);
    assert_eq!(db.table(file).unwrap().revision, 1);
    assert_eq!(db.original(id).unwrap(), before);
    db.restore(id, rev, 1).unwrap();
    assert!(db.database_view(id, 3, "one").unwrap().gallery);
}

#[test]
fn bad_addresses_and_stale_edits_leave_no_revisions() {
    let (db, id) = fixture(database(), json!([block("one")]), &[""]);
    let file = db.database_view(id, 1, "one").unwrap().file;
    for (rev, block, resource, version, view) in [
        (1, "one", file, 1, "other"),
        (1, "one", file, 1, "missing"),
        (1, "gone", file, 1, "table"),
        (1, "one", file + 1, 1, "table"),
        (2, "one", file, 1, "table"),
        (1, "one", file, 2, "table"),
    ] {
        assert!(
            db.set_database_view(id, rev, block, resource, version, view)
                .is_err()
        );
    }
    db.rename_table_view(file, 1, "table", "新视图").unwrap();
    assert!(matches!(
        db.set_database_view(id, 1, "one", file, 1, "table"),
        Err(Error::Conflict)
    ));
    assert!(db.history(id).unwrap().is_empty());
    assert!(db.database_view(id, 1, "one").unwrap().gallery);
}

#[test]
fn invalid_or_absent_preference_uses_first_view_even_for_legacy_data() {
    let mut node = block("one");
    node["Properties"]["custom-sy-av-view"] = json!("removed");
    node["Properties"]["custom-sy-av-visible-views"] = json!("removed, missing");
    let (db, id) = fixture(database(), json!([node]), &[""]);
    let view = db.database_view(id, 1, "one").unwrap();
    assert_eq!(view.view, "table");
    assert_eq!(view.visible.unwrap(), ["table"]);
    assert!(!view.gallery && !view.explicit);
    assert_eq!(
        db.set_database_view(id, 1, "one", view.file, 1, "table")
            .unwrap(),
        2
    );
    assert!(db.database_view(id, 2, "one").unwrap().explicit);
}

#[test]
fn reject_duplicate_blocks_views_and_ambiguous_resources() {
    let mut duplicate = database();
    duplicate["views"][1]["id"] = json!("table");
    let mut mismatch = database();
    mismatch["id"] = json!("wrong");
    for (av, children, dirs) in [
        (duplicate, json!([block("x")]), vec![""]),
        (mismatch, json!([block("x")]), vec!["a"]),
        (database(), json!([block("x"), block("x")]), vec![""]),
        (database(), json!([block("x")]), vec!["b"]),
        (database(), json!([block("x")]), vec!["", "a"]),
    ] {
        let (db, id) = fixture(av, children, &dirs);
        assert!(db.database_view(id, 1, "x").is_err());
        assert!(db.set_database_view(id, 1, "x", 1, 1, "table").is_err());
        assert!(db.history(id).unwrap().is_empty());
    }
}
