//! Run JS-generated inline batches against the actual store, export, then
//! read the original kernel's editor save back in tests/live_compat.py.
use obobsang::{Store, blocks::Edit, live::Line};
use serde::Deserialize;
use std::{env, error::Error, io, path::Path};

#[derive(Deserialize)]
struct Batch {
    edits: Vec<Edit>,
    lines: Vec<Line>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let mut db = Store::open(":memory:")?;
    let book = db
        .import_workspace(Path::new(&args.next().ok_or("missing workspace")?))?
        .books[0];
    let id = db.tree(book)?[0].id;
    let initial = db.get(id)?.revision;
    let Some(out) = args.next() else {
        println!("{}", db.document(id, initial)?);
        return Ok(());
    };
    let batches: Vec<Batch> = serde_json::from_reader(io::stdin().lock())?;
    let before = db.original(id)?;
    let mut version = initial;
    for batch in batches {
        let saved = db.edit_live(id, version, batch.edits, batch.lines)?;
        version = saved.revision;
        assert_eq!(db.get(id)?.body, saved.body);
    }
    let edited = db.document(id, version)?;
    db.export_current(book, Path::new(&out))?;
    let undo = db.restore(id, version, initial)?;
    assert_eq!(db.original(id)?, before);
    let redo = db.restore(id, undo, version)?;
    assert_eq!(db.document(id, redo)?, edited);
    Ok(())
}
