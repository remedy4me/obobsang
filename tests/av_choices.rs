use obobsang::{Error, Store, av::CellEdit};
use serde_json::{Value, json};
use std::fs;

fn sample() -> Value {
    json!({"spec":7,"id":"a","name":"book","extra":true,"keyValues":[
        {"key":{"id":"primary","type":"block"},"values":[
            {"id":"title-1","type":"block","blockID":"r1","isDetached":true,"block":{"content":"One"}},
            {"id":"title-2","type":"block","blockID":"r2","isDetached":true,"block":{"content":"Two"}}]},
        {"key":{"id":"one","type":"select","name":"状态","options":[
            {"name":"todo","color":"1","desc":"do not copy"},{"name":"done","color":"10"}]},
         "values":[{"id":"v1","keyID":"one","type":"select","blockID":"r1","createdAt":123,"updatedAt":456,
            "mSelect":[{"content":"todo","color":"1"}],"custom":"keep"}]},
        {"key":{"id":"many","type":"mSelect","options":[
            {"name":"红、绿","color":"15","desc":"same name includes separator"},
            {"name":"Blue","color":"2"},{"name":"A, B","color":"4"}]},
         "values":[{"id":"v2","keyID":"many","type":"mSelect","blockID":"r1",
            "mSelect":[{"content":"Blue","color":"2","extension":1}]}]},
        {"key":{"id":"empty","type":"select","options":[{"name":"yes","color":"14"}]},"values":null}
    ],"views":[{"id":"v","type":"table","table":{},"itemIds":["r2","r1"]}]})
}

fn fixture(doc: &Value) -> (Store, i64, i64) {
    let root = tempfile::tempdir().unwrap();
    let data = root.path();
    fs::create_dir_all(data.join("book/.siyuan")).unwrap();
    fs::write(data.join("book/.siyuan/conf.json"), r#"{"name":"book"}"#).unwrap();
    fs::create_dir_all(data.join("storage/av")).unwrap();
    fs::write(data.join("storage/av/a.json"), doc.to_string()).unwrap();
    let mut store = Store::open(":memory:").unwrap();
    let book = store.import_workspace(data).unwrap().books[0];
    let id = store
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path.ends_with("a.json"))
        .unwrap()
        .id;
    (store, book, id)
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

#[test]
fn edit_and_clear_keep_native_identity_colors_and_extensions() {
    let original = sample();
    let (db, book, id) = fixture(&original);
    let view = db.table(id).unwrap();
    assert_eq!(view.columns[2].options, ["红、绿", "Blue", "A, B"]);
    assert_eq!(view.rows[1].cells[1].selected, ["todo"]);
    assert!(view.rows[0].cells[2].editable && view.rows[1].cells[1].editable);
    db.save_table(
        id,
        1,
        vec![
            edit("one", "r1", &["done"]),
            edit("many", "r1", &["A, B", "Blue", "红、绿"]),
        ],
    )
    .unwrap();
    let saved = current(&db, book);
    let fields = &saved["keyValues"];
    assert_eq!(fields[0], original["keyValues"][0]);
    assert_eq!(fields[1]["key"], original["keyValues"][1]["key"]);
    assert_eq!(fields[2]["key"], original["keyValues"][2]["key"]);
    assert_eq!(fields[3], original["keyValues"][3]);
    assert_eq!(saved["views"], original["views"]);
    let one = &fields[1]["values"][0];
    assert_eq!(one["id"], "v1");
    assert_eq!(one["createdAt"], 123);
    assert!(one["updatedAt"].as_i64().unwrap() > 456);
    assert_eq!(one["custom"], "keep");
    assert_eq!(one["mSelect"], json!([{"content":"done","color":"10"}]));
    assert_eq!(
        fields[2]["values"][0]["mSelect"],
        json!([
        {"content":"A, B","color":"4"},{"content":"Blue","color":"2","extension":1},
        {"content":"红、绿","color":"15"}])
    );
    assert_eq!(
        db.table(id).unwrap().rows[1].cells[2].selected,
        ["A, B", "Blue", "红、绿"]
    );
    assert!(matches!(
        db.save_table(id, 1, vec![edit("one", "r1", &[])]),
        Err(Error::Conflict)
    ));
    db.save_table(id, 2, vec![edit("one", "r1", &[]), edit("many", "r1", &[])])
        .unwrap();
    let cleared = current(&db, book);
    for (index, uid) in [(1, "v1"), (2, "v2")] {
        let cell = &cleared["keyValues"][index]["values"][0];
        assert_eq!(cell["id"], uid);
        assert!(cell.get("mSelect").is_none());
    }
    db.save_table(id, 3, vec![edit("one", "r1", &["todo"])])
        .unwrap();
    assert_eq!(current(&db, book)["keyValues"][1]["values"][0]["id"], "v1");
}

#[test]
fn create_missing_cells_only_for_real_rows() {
    let original = sample();
    let (db, book, id) = fixture(&original);
    db.save_table(
        id,
        1,
        vec![edit("empty", "r2", &["yes"]), edit("many", "r2", &["Blue"])],
    )
    .unwrap();
    let doc = current(&db, book);
    let fields = &doc["keyValues"];
    assert_eq!(
        fields[2]["values"][0],
        original["keyValues"][2]["values"][0]
    );
    let added = &fields[2]["values"][1];
    let first = &fields[3]["values"][0];
    assert_ne!(added["id"], first["id"]);
    for (cell, kind, key) in [(first, "select", "empty"), (added, "mSelect", "many")] {
        assert_eq!(cell["type"], kind);
        assert_eq!(cell["keyID"], key);
        assert_eq!(cell["blockID"], "r2");
        assert!(cell.get("isDetached").is_none());
        assert_eq!(cell["id"].as_str().unwrap().len(), 22);
        assert!(cell["createdAt"].as_i64().unwrap() > 0);
        assert_eq!(
            cell["createdAt"].as_i64().unwrap() + 1000,
            cell["updatedAt"]
        );
    }
    assert_eq!(first["mSelect"], json!([{"content":"yes","color":"14"}]));
    assert!(
        db.save_table(id, 2, vec![edit("empty", "ghost", &["yes"])])
            .is_err()
    );
    assert_eq!(current(&db, book), doc);
}

#[test]
fn rejects_invalid_selection_and_rolls_back_the_entire_batch() {
    let original = sample();
    let (db, book, id) = fixture(&original);
    for bad in [
        edit("one", "r1", &["todo", "done"]),
        edit("one", "r1", &["TODO"]),
        edit("many", "r2", &[""]),
        edit("many", "r1", &["Blue", "Blue"]),
        edit("many", "r1", &["红", "绿"]),
        edit("many", "r1", &["nonexistent"]),
        CellEdit {
            column: "one".into(),
            row: "r1".into(),
            text: "done".into(),
        },
        CellEdit {
            column: "one".into(),
            row: "r1".into(),
            text: r#"[{"content":"done","color":"1"}]"#.into(),
        },
    ] {
        let primary = CellEdit {
            column: "primary".into(),
            row: "r2".into(),
            text: "rollback".into(),
        };
        assert!(
            db.save_table(id, 1, vec![primary, edit("empty", "r2", &["yes"]), bad])
                .is_err()
        );
    }
    assert_eq!(db.table(id).unwrap().revision, 1);
    assert_eq!(current(&db, book), original);
}

#[test]
fn refuses_ambiguous_options_values_and_primary_rows() {
    for n in 0..9 {
        let mut original = sample();
        let fields = &mut original["keyValues"];
        match n {
            0 => fields[1]["key"]["options"][0]["name"] = json!("done"),
            1 => fields[1]["key"]["options"][0]["color"] = json!("79"),
            2 => fields[1]["values"][0]["type"] = json!("mSelect"),
            3 => fields[1]["values"][0]["id"] = json!("v2"),
            4 => fields[1]["values"][0]["mSelect"] = json!([{"content":"todo"},{"content":"done"}]),
            5 => fields[1]["values"][0]["mSelect"] = json!("todo"),
            6 => fields[1]["values"][0]["mSelect"][0]["content"] = json!("old deleted option"),
            7 => fields[0]["values"][0]["blockID"] = json!("orphan"),
            _ => fields[3]["key"]["type"] = json!("block"),
        }
        let (db, book, id) = fixture(&original);
        assert!(
            db.save_table(id, 1, vec![edit("one", "r1", &["done"])])
                .is_err(),
            "{n}"
        );
        assert_eq!(current(&db, book), original);
    }
}

#[test]
fn unconfigured_and_ambiguous_fields_stay_read_only() {
    let mut original = sample();
    original["keyValues"][1]["key"]["options"][1]["name"] = json!("todo");
    original["keyValues"][2]["values"][0]["mSelect"] = json!([
        {"content":"Blue","color":"2"},{"content":"Blue","color":"2"}
    ]);
    original["keyValues"][3]["key"]
        .as_object_mut()
        .unwrap()
        .remove("options");
    let (db, book, id) = fixture(&original);
    let table = db.table(id).unwrap();
    assert!(table.columns[1].options.is_empty() && table.columns[3].options.is_empty());
    assert!(!table.rows[1].cells[1].editable);
    assert!(!table.rows[1].cells[2].editable);
    assert!(!table.rows[1].cells[3].editable);
    assert!(
        db.save_table(
            id,
            1,
            vec![edit("many", "r2", &["Blue"]), edit("many", "r2", &[])]
        )
        .is_err()
    );
    assert!(
        db.save_table(id, 1, vec![edit("empty", "r2", &[])])
            .is_err()
    );
    assert_eq!(current(&db, book), original);
}
