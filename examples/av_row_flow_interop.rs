//! Temporary driver for tests/av_row_flow_compat.py.
use obobsang::{
    Store,
    av::{RowChange, RowOperation},
};
use serde_json::{Value, json};
use std::{env, fs, path::PathBuf};
const TABLE: &str = "20240208155918-7wjzu7p";
const GALLERY: &str = "20250615173530-5yn6s87";

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let root = PathBuf::from(args.next().unwrap());
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(&root.join("source"))?.books[0];
    let file = db
        .resources(book)?
        .into_iter()
        .find(|v| v.path.ends_with("20240208155918-uylgwbj.json"))
        .unwrap()
        .id;
    if args.next().is_some() {
        println!(
            "{}",
            json!(
                db.table(file)?
                    .rows
                    .iter()
                    .map(|r| &r.id)
                    .collect::<Vec<_>>()
            )
        );
        return Ok(());
    }
    let cases: Vec<Value> = serde_json::from_slice(&fs::read(root.join("cases.json"))?)?;
    let mut states = vec![];
    let mut ids = vec![];
    for case in cases {
        let view = case["view"].as_str().unwrap();
        let title = case["title"].as_str().unwrap();
        let table = || {
            if view == TABLE {
                db.table(file)
            } else {
                db.gallery_view(file, GALLERY)
            }
        };
        db.set_table_filters(file, table()?.revision, view, case["filters"].clone())?;
        let t = table()?;
        assert!(t.row_actions.add, "{case} {:?}", t.filter_error);
        let row = db.append_view_row(file, t.revision, view, title, None, &Default::default())?;
        let after = table()?;
        states.push(json!({"id":row,"visible":after.rows.iter().any(|r|r.id==row)}));
        ids.push(row);
    }
    for view in [TABLE, GALLERY] {
        db.set_table_filters(file, db.table(file)?.revision, view, json!([]))?;
    }
    db.export_current(book, &root.join("added"))?;
    let change = |row: &str, operation: RowOperation| -> obobsang::Result<String> {
        let req = RowChange {
            view: TABLE.into(),
            row: row.into(),
            operation,
            versions: Default::default(),
        };
        let rev = db.table(file)?.revision;
        let plan = db.preview_row_change(file, rev, req.clone())?;
        assert_eq!(db.table(file)?.revision, rev);
        Ok(db.apply_row_change(file, rev, req, plan.token)?.row)
    };
    let copy = change(&ids[0], RowOperation::Copy)?;
    change(&copy, RowOperation::Move { after: "".into() })?;
    change(&ids[1], RowOperation::Remove)?;
    db.export_current(book, &root.join("export"))?;
    db.export_snapshot(book, &root.join("snapshot"))?;
    println!("{}", json!({"states":states,"copy":copy}));
    Ok(())
}
