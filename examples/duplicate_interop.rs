//! Test harness for tests/duplicate_compat.py. Copies only the synthetic
//! workspace provided by that script and never edits the input files.
use obobsang::Store;
use serde_json::{Value, json};
use std::path::PathBuf;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = PathBuf::from(std::env::args_os().nth(1).expect("fixture folder"));
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(&path.join("source"))?.books[0];
    let id = db.tree(book)?[0].id;
    let copy = |tree| {
        let preview = db.preview_duplicate(id, 1, tree)?;
        db.duplicate(id, 1, tree, &preview.token)
    };
    let single = copy(false)?;
    let tree = copy(true)?;
    db.export_snapshot(book, &path.join("snapshot"))?;
    db.export_current(book, &path.join("workspace/data"))?;
    let describe = |key| -> obobsang::Result<Value> {
        let doc = db.document(key, 1)?;
        Ok(json!({"doc":doc["ID"],"block":doc["Children"][0]["ID"],"title":db.get(key)?.title}))
    };
    let sub = |parent| -> obobsang::Result<i64> {
        Ok(db
            .tree(book)?
            .into_iter()
            .find(|n| n.parent == Some(parent))
            .unwrap()
            .id)
    };
    println!(
        "{}",
        json!({"parent":describe(id)?,"child":describe(sub(id)?)?,"single":describe(single)?,"tree":describe(tree)?,"sub":describe(sub(tree)?)?})
    );
    Ok(())
}
