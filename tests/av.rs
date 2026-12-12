use obobsang::{Error, Store, av::CellEdit};
use serde_json::json;
use std::fs;

fn change(column: &str, text: &str) -> CellEdit {
    CellEdit {
        row: "row1".into(),
        column: column.into(),
        text: text.into(),
    }
}
#[test]
fn edits_are_atomic_versioned_and_separate_from_original() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    fs::create_dir_all(data.join("book/.siyuan")).unwrap();
    fs::write(data.join("book/.siyuan/conf.json"), r#"{"name":"db"}"#).unwrap();
    fs::create_dir_all(data.join("storage/av")).unwrap();
    let doc = json!({"id":"a","name":"test","keyValues":[
 {"key":{"type":"block","name":"item","id":"a"},"values":[{"type":"block","blockID":"row1","isDetached":true,"block":{"id":"row1","content":"old"}}]},
 {"key":{"type":"number","name":"amount","id":"b"},"values":[{"type":"number","blockID":"row1","number":{"content":2,"isNotEmpty":true}}]}
 ],"custom":{"keep":true}});
    fs::write(data.join("storage/av/a.json"), doc.to_string()).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&data).unwrap().books[0];
    let id = db
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path.ends_with("a.json"))
        .unwrap()
        .id;
    assert!(
        db.save_table(id, 1, vec![change("a", "new"), change("b", "not a number")])
            .is_err()
    );
    assert_eq!(db.table(id).unwrap().rows[0].cells[0].text, "old");
    db.save_table(id, 1, vec![change("a", "new"), change("b", "12.5")])
        .unwrap();
    assert!(matches!(
        db.save_table(id, 1, vec![change("a", "stale")]),
        Err(Error::Conflict)
    ));
    let t = db.table(id).unwrap();
    assert_eq!(t.rows[0].cells[1].text, "12.5");
    assert_eq!(t.rows[0].cells[0].text, "new");
    db.export_snapshot(book, &tmp.path().join("before"))
        .unwrap();
    db.export_current(book, &tmp.path().join("after")).unwrap();
    assert_eq!(
        fs::read_to_string(tmp.path().join("before/storage/av/a.json")).unwrap(),
        doc.to_string()
    );
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(tmp.path().join("after/storage/av/a.json")).unwrap())
            .unwrap();
    assert_eq!(saved["custom"], doc["custom"]);
    assert_eq!(
        saved["keyValues"][1]["values"][0]["number"]["content"],
        12.5
    );
}
