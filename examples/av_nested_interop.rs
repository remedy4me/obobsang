//! Disposable nested filter round-trip driver. See tests/av_nested_compat.py.
use obobsang::{Result, Store, av::Table};
use serde_json::{Value, json};
use std::{env, fs, path::PathBuf};

const VIEWS: [(&str, &str); 4] = [
    ("table", "20240208155918-7wjzu7p"),
    ("gallery", "20250615173530-5yn6s87"),
    ("kanban", "20261205000000-board01"),
    ("calendar", "20261205000000-dates01"),
];
fn read(db: &Store, id: i64, kind: &str, view: &str) -> Result<Table> {
    match kind {
        "table" => db.table_view(id, view),
        "gallery" => db.gallery_view(id, view),
        _ => db.visual_view(id, view),
    }
}
fn state(db: &Store, id: i64) -> Result<Value> {
    let mut all = json!({});
    for (kind, view) in VIEWS {
        let t = read(db, id, kind, view)?;
        assert!(
            t.can_edit_filters && t.filter_error.is_none(),
            "{kind} {:?} {}",
            t.filter_error,
            t.filters
        );
        let count = db.preview_table_filters(id, t.revision, view, t.filters.clone())?;
        assert_eq!(count, t.rows.len());
        all[kind] =
            json!({"rules":t.filters,"rows":t.rows.iter().map(|r|&r.id).collect::<Vec<_>>()});
    }
    Ok(all)
}
fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let root = PathBuf::from(args.next().unwrap());
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(&root.join("source"))?.books[0];
    let id = db
        .resources(book)?
        .into_iter()
        .find(|v| v.path.ends_with("20240208155918-uylgwbj.json"))
        .unwrap()
        .id;
    let before = state(&db, id)?;
    if args.next().is_some() {
        println!("{before}");
        return Ok(());
    }
    let input: Value = serde_json::from_slice(&fs::read(root.join("input.json"))?)?;
    for (kind, view) in VIEWS {
        let revision = db.table(id)?.revision;
        let filters = &input[kind];
        let count = db.preview_table_filters(id, revision, view, filters.clone())?;
        assert_eq!(db.table(id)?.revision, revision);
        db.set_table_filters(id, revision, view, filters.clone())?;
        assert!(
            db.preview_table_filters(id, revision, view, filters.clone())
                .is_err()
        );
        assert_eq!(read(&db, id, kind, view)?.rows.len(), count);
    }
    let after = state(&db, id)?;
    db.export_snapshot(book, &root.join("snapshot"))?;
    db.export_current(book, &root.join("export"))?;
    println!("{}", json!({"before":before,"after":after}));
    Ok(())
}
