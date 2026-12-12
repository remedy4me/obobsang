//! Driver for tests/av_rollup_compat.py. Read snapshots via the same API as
//! the desktop, change one operator, and export the complete current workspace.
use obobsang::{Result, Store, av::Table};
use serde_json::{Value, json};
use std::{env, path::PathBuf};

fn projection(table: &Table) -> Value {
    let mut result = json!({});
    for row in &table.rows {
        result[&row.id] = json!({});
        for (index, key) in table.columns.iter().enumerate() {
            if key.kind == "rollup" && key.name.contains('/') {
                result[&row.id][&key.name] = json!(row.cells[index].text);
            }
        }
    }
    result
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1).map(PathBuf::from);
    let source = args.next().expect("snapshot");
    let export = args.next().expect("output");
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(&source)?.books[0];
    let file = db
        .resources(book)?
        .into_iter()
        .find(|r| r.path.ends_with("20240208155809-en6nazm.json"))
        .expect("Authors");
    let initial = db.table(file.id)?;
    let key = initial
        .columns
        .iter()
        .find(|c| c.name == "number/Sum")
        .expect("Sum");
    let info = key.rollup.as_ref().expect("settings");
    assert_eq!(info.operator, "Sum");
    db.set_table_rollup(
        file.id,
        initial.revision,
        &key.id,
        info.target_revision,
        "Average",
    )?;
    let updated = db.table(file.id)?;
    assert_eq!(updated.revision, initial.revision + 1);
    db.export_current(book, &export)?;
    println!(
        "{}",
        json!({"initial":projection(&initial),"updated":projection(&updated)})
    );
    Ok(())
}
