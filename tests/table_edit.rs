use obobsang::{
    Error, Store,
    blocks::Edit,
    md_import::TextFile,
    table_edit::{TableEdit, apply},
};
use serde_json::{Value, json};

fn edit(payload: Value) -> Edit {
    serde_json::from_value(json!({"kind":"table","edit":payload})).unwrap()
}

fn markdown() -> (Store, i64, i64) {
    let store = Store::open(":memory:").unwrap();
    let id = store
        .import_text(
            1,
            vec![TextFile {
                name: "sample.md".into(),
                content: "| Name | Price |\n| --- | ---: |\n| old | 23 |".into(),
            }],
        )
        .unwrap()[0];
    let revision = store.get(id).unwrap().revision;
    (store, id, revision)
}

#[test]
fn edits_and_native_roundtrip_keep_the_table_identity_and_alignment() {
    let (store, id, revision) = markdown();
    let before = store.document(id, revision).unwrap();
    let next = store
        .edit(
            id,
            revision,
            vec![
                edit(json!({"kind":"cell","index":0,"row":0,"column":0,"text":"书名"})),
                edit(json!({"kind":"align","index":0,"column":0,"align":2})),
                edit(json!({"kind":"insert_row","index":0,"row":1})),
                edit(json!({"kind":"cell","index":0,"row":1,"column":0,"text":"新书 📖"})),
                edit(json!({"kind":"cell","index":0,"row":1,"column":1,"text":"45"})),
                edit(json!({"kind":"delete_row","index":0,"row":2})),
                edit(json!({"kind":"insert_row","index":0,"row":2})),
            ],
        )
        .unwrap();
    let root = store.document(id, next).unwrap();
    let table = &root["Children"][0];
    let rows = &table["Children"];
    assert_eq!(table["ID"], before["Children"][0]["ID"]);
    assert_eq!(table["TableAligns"], json!([2, 3]));
    assert_eq!(rows[0]["Children"][0]["Children"][0]["TableCellAlign"], 2);
    assert_eq!(rows[1]["Children"][0]["TableCellAlign"], 2);
    assert_eq!(rows[2]["Children"][1]["TableCellAlign"], 3);
    assert_eq!(rows[2]["Children"][0]["Data"], "td");
    assert!(store.get(id).unwrap().body.contains("新书 📖"));
    let md = store.markdown(id).unwrap();
    assert!(
        md.contains("| 书名 | Price |\n| :---: | ---: |\n| 新书 📖 | 45 |"),
        "{md}"
    );
    assert!(matches!(
        store.edit(
            id,
            revision,
            vec![edit(json!({"kind":"delete_row","index":0,"row":1}))]
        ),
        Err(Error::Conflict)
    ));
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    store.export_current(1, &out).unwrap();
    let mut other = Store::open(":memory:").unwrap();
    let report = other.import_workspace(&out).unwrap();
    let imported = other.tree(report.books[0]).unwrap()[0].id;
    assert_eq!(other.document(imported, 1).unwrap(), root);
    let restored = store.restore(id, next, revision).unwrap();
    assert_eq!(store.document(id, restored).unwrap(), before);
}

fn sample() -> Value {
    json!({"Type":"NodeDocument","Children":[{
        "Type":"NodeTable","ID":"table","Properties":{"id":"table","colgroup":"120px|","custom-test":"keep"},
        "Children":[{"Type":"NodeTableHead","Children":[{"Type":"NodeTableRow","Children":[
            {"Type":"NodeTableCell","TableCellAlign":1},{"Type":"NodeTableCell"}]}]},
            {"Type":"NodeTableRow","TableAligns":[1,0],"Children":[
                {"Type":"NodeTableCell","Properties":{"style":"color:red"},"Children":[{"Type":"NodeText","Data":"old","future":true}]},
                {"Type":"NodeTableCell"}]}]}]})
}
#[test]
fn native_empty_cells_and_legacy_metadata() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    let mut doc = sample();
    for op in [
        TableEdit::Cell {
            index: 0,
            row: 1,
            column: 0,
            text: "changed".into(),
        },
        TableEdit::Cell {
            index: 0,
            row: 1,
            column: 1,
            text: "新增".into(),
        },
        TableEdit::Align {
            index: 0,
            column: 1,
            align: 3,
        },
    ] {
        apply(&db, &mut doc, op, "20250620013405").unwrap();
    }
    let table = &doc["Children"][0];
    assert_eq!(table["Properties"]["updated"], "20250620013405");
    assert_eq!(table["Properties"]["colgroup"], "120px|");
    assert_eq!(table["Properties"]["custom-test"], "keep");
    assert_eq!(table["TableAligns"], json!([1, 3]));
    let row = &table["Children"][1];
    assert_eq!(row["TableAligns"], json!([1, 3]));
    assert_eq!(row["Children"][0]["Children"][0]["future"], true);
    assert_eq!(row["Children"][0]["Properties"]["style"], "color:red");
    assert_eq!(row["Children"][1]["Children"][0]["Data"], "新增");
}

#[test]
fn unsupported_or_ambiguous_tables_are_never_flattened() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    for bad in [
        json!({"TableCellRich":{"format":"kramdown"}}),
        json!({"tablecellrich":null}),
        json!({"Properties":{"colspan":"2"}}),
        json!({"Properties":{"rowspan":"2"}}),
        json!({"Properties":{"style":"text-align:center"}}),
        json!({"Children":[{"Type":"NodeTextMark","TextMarkTextContent":"bold"}]}),
        json!({"Children":[{"Type":"NodeText"},{"Type":"NodeText"}]}),
        json!({"Children":[{"Type":"NodeText","Data":"multi\nline"}]}),
        json!({"Children":"malformed"}),
    ] {
        let mut doc = sample();
        let cell = &mut doc["Children"][0]["Children"][1]["Children"][1];
        cell.as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        let before = doc.clone();
        assert!(
            apply(
                &db,
                &mut doc,
                TableEdit::DeleteRow { index: 0, row: 1 },
                "now"
            )
            .is_err()
        );
        assert_eq!(before, doc);
    }
    let mut doc = sample();
    doc["Children"][0]["Properties"]["custom-sy-table-rich"] = json!("1");
    assert!(
        apply(
            &db,
            &mut doc,
            TableEdit::InsertRow { index: 0, row: 1 },
            "now"
        )
        .is_err()
    );
    let mut doc = sample();
    doc["Children"][0]["Children"][1]["Children"]
        .as_array_mut()
        .unwrap()
        .pop();
    assert!(
        apply(
            &db,
            &mut doc,
            TableEdit::Align {
                index: 0,
                column: 0,
                align: 1
            },
            "now"
        )
        .is_err()
    );
}

#[test]
fn invalid_index_or_value_rolls_back_the_entire_batch() {
    let (db, id, rev) = markdown();
    let before = db.document(id, rev).unwrap();
    for bad in [
        json!({"kind":"insert_row","index":0,"row":0}),
        json!({"kind":"delete_row","index":0,"row":0}),
        json!({"kind":"delete_row","index":0,"row":2}),
        json!({"kind":"align","index":0,"column":2,"align":0}),
        json!({"kind":"align","index":0,"column":1,"align":4}),
        json!({"kind":"cell","index":0,"row":0,"column":1,"text":"a\nb"}),
        json!({"kind":"cell","index":0,"row":0,"column":1,"text":"\0"}),
    ] {
        assert!(
            db.edit(
                id,
                rev,
                vec![
                    edit(json!({"kind":"cell","index":0,"row":0,"column":0,"text":"no"})),
                    edit(bad)
                ]
            )
            .is_err()
        );
        assert_eq!(db.document(id, rev).unwrap(), before);
    }
}

#[test]
fn create_and_resize_table_at_top_level() {
    let (db, id, rev) = markdown();
    let original = db.document(id, rev).unwrap();
    let next = db
        .edit(
            id,
            rev,
            vec![
                edit(json!({"kind":"create","index":0,"rows":2,"columns":2})),
                edit(json!({"kind":"insert_column","index":0,"column":2})),
                edit(json!({"kind":"cell","index":0,"row":1,"column":2,"text":"末列"})),
                edit(json!({"kind":"delete_column","index":0,"column":1})),
            ],
        )
        .unwrap();
    let doc = db.document(id, next).unwrap();
    assert_eq!(doc["Children"][1], original["Children"][0]);
    let table = &doc["Children"][0];
    assert_eq!(table["ID"].as_str().unwrap().len(), 22);
    assert_eq!(table["ID"], table["Properties"]["id"]);
    assert_ne!(table["ID"], doc["Children"][1]["ID"]);
    assert_eq!(table["TableAligns"], json!([0, 0]));
    assert_eq!(table["Children"].as_array().unwrap().len(), 3);
    let header = &table["Children"][0]["Children"][0]["Children"];
    assert_eq!(header[0]["Children"][0]["Data"], "列 1");
    assert_eq!(header[1]["Children"][0]["Data"], "列 3");
    assert_eq!(
        table["Children"][1]["Children"][1]["Children"][0]["Data"],
        "末列"
    );
    assert_eq!(
        table["Children"][2]["Children"].as_array().unwrap().len(),
        2
    );
    assert_eq!(table["Children"][2]["Children"][1]["Data"], "td");
    assert!(matches!(
        db.edit(
            id,
            rev,
            vec![edit(
                json!({"kind":"create","index":0,"rows":1,"columns":1})
            )]
        ),
        Err(Error::Conflict)
    ));
    let restored = db.restore(id, next, rev).unwrap();
    assert_eq!(db.document(id, restored).unwrap(), original);
}

#[test]
fn column_edits_move_widths_alignments_and_custom_metadata() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    let mut doc = sample();
    doc["Children"][0]["TableAligns"] = json!([1, 0]);
    let before = doc["Children"][0].clone();
    apply(
        &db,
        &mut doc,
        TableEdit::InsertColumn {
            index: 0,
            column: 0,
        },
        "now",
    )
    .unwrap();
    let table = &doc["Children"][0];
    assert_eq!(table["Properties"]["colgroup"], "|120px|");
    assert_eq!(table["TableAligns"], json!([0, 1, 0]));
    assert_eq!(table["Children"][1]["TableAligns"], json!([0, 1, 0]));
    assert_eq!(
        table["Children"][1]["Children"][1],
        before["Children"][1]["Children"][0]
    );
    apply(
        &db,
        &mut doc,
        TableEdit::DeleteColumn {
            index: 0,
            column: 0,
        },
        "now",
    )
    .unwrap();
    let mut expected = before;
    expected["Properties"]["updated"] = json!("now");
    assert_eq!(doc["Children"][0], expected);
    doc["Children"][0]["Properties"]["colgroup"] = json!("unknown");
    let original = doc.clone();
    assert!(
        apply(
            &db,
            &mut doc,
            TableEdit::DeleteColumn {
                index: 0,
                column: 1
            },
            "now"
        )
        .is_err()
    );
    assert_eq!(doc, original);
}

#[test]
fn table_sizes_and_final_row_and_column_are_guarded() {
    let (db, id, rev) = markdown();
    let original = db.document(id, rev).unwrap();
    for bad in [
        json!({"kind":"create","index":3,"rows":1,"columns":1}),
        json!({"kind":"create","index":0,"rows":0,"columns":1}),
        json!({"kind":"create","index":0,"rows":1,"columns":0}),
        json!({"kind":"create","index":0,"rows":1,"columns":257}),
        json!({"kind":"create","index":0,"rows":50000,"columns":1}),
        json!({"kind":"create","index":0,"rows":usize::MAX,"columns":256}),
        json!({"kind":"delete_row","index":1,"row":1}),
        json!({"kind":"delete_column","index":1,"column":0}),
        json!({"kind":"insert_column","index":1,"column":2}),
        json!({"kind":"delete_column","index":1,"column":1}),
    ] {
        assert!(
            db.edit(
                id,
                rev,
                vec![
                    edit(json!({"kind":"create","index":1,"rows":1,"columns":1})),
                    edit(bad),
                ]
            )
            .is_err()
        );
        assert_eq!(db.document(id, rev).unwrap(), original);
    }
}

#[test]
fn reject_large_combined_creations_and_invalidate_cache_on_shift() {
    let (db, id, revision) = markdown();
    let prior = db.document(id, revision).unwrap();
    let many = || edit(json!({"kind":"create","index":0,"rows":150,"columns":200}));
    assert!(db.edit(id, revision, vec![many(), many()]).is_err());
    let cell = || edit(json!({"kind":"cell","index":0,"row":1,"column":1,"text":"first"}));
    let insert = edit(json!({"kind":"create","index":0,"rows":1,"columns":1}));
    assert!(db.edit(id, revision, vec![cell(), insert, cell()]).is_err());
    assert_eq!(prior, db.document(id, revision).unwrap());
}

#[test]
fn individual_and_workspace_export_use_reimportable_compact_tables() {
    let (db, id, revision) = markdown();
    let current = db
        .edit(
            id,
            revision,
            vec![edit(
                json!({"kind":"create","index":1,"rows":64,"columns":10}),
            )],
        )
        .unwrap();
    let (key, bytes) = db.sy_bytes(id, current).unwrap();
    let doc = db.document(id, current).unwrap();
    assert_eq!(bytes, serde_json::to_vec(&doc).unwrap());
    assert!(serde_json::to_vec_pretty(&doc).unwrap().len() > bytes.len() * 2);
    let temp = tempfile::tempdir().unwrap();
    let out = temp.path().join("workspace");
    db.export_current(1, &out).unwrap();
    let book_dir = std::fs::read_dir(&out)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(
        std::fs::read(book_dir.join(format!("{key}.sy"))).unwrap(),
        bytes
    );
    let mut target = Store::open(":memory:").unwrap();
    let copy = target
        .import(1, vec![String::from_utf8(bytes).unwrap()])
        .unwrap()[0];
    assert_eq!(target.document(copy, 1).unwrap(), doc);
}
