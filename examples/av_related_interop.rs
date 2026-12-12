//! Driver for tests/av_related_compat.py. Uses disposable workspaces only.
use obobsang::Store;
use serde_json::{Value, json};
use std::{env, fs, path::PathBuf};

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(env::args_os().nth(1).unwrap());
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(&root.join("source"))?.books[0];
    let file = db
        .resources(book)?
        .into_iter()
        .find(|f| f.path.ends_with("20240208155809-en6nazm.json"))
        .unwrap()
        .id;
    let mut cases: Vec<Value> = serde_json::from_slice(&fs::read(root.join("cases.json"))?)?;
    let mut output = vec![];
    let mut table = db.table(file)?;
    let versions = table
        .filter_fields
        .iter()
        .filter_map(|c| Some((c.id.clone(), c.linked.as_ref()?.version.clone())))
        .collect();
    cases.insert(0, table.filters.clone());
    for filters in cases {
        let revision = table.revision;
        let check = |save| {
            db.check_filters(
                file,
                revision,
                &table.view,
                filters.clone(),
                &versions,
                save,
            )
            .unwrap_or_else(|e| panic!("{filters}: {e}"))
        };
        let matched = check(false);
        assert_eq!(db.table(file)?.revision, revision);
        assert_eq!(check(true), matched);
        table = db.table(file)?;
        assert!(
            table.filter_error.is_none() && table.can_edit_filters,
            "{:?} {}",
            table.filter_error,
            filters
        );
        assert_eq!(table.rows.len(), matched);
        output.push(json!({"rows":table.rows.iter().map(|r|&r.id).collect::<Vec<_>>(),"rules":table.filters}));
    }
    db.export_snapshot(book, &root.join("snapshot"))?;
    db.export_current(book, &root.join("export"))?;
    println!("{}", json!(output));
    Ok(())
}
