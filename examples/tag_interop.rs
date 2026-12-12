//! Exercise the tag batch API on the workspace prepared by tests/tag_compat.py.
//! Read getTag bodies on stdin and print responses for each exported revision.
use obobsang::{Store, tags::TagChange};
use serde_json::{Value, json};
use std::{env, error::Error, fs, io, path::Path};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn load(data: &Path) -> Result<(Store, i64)> {
    let mut db = Store::open(":memory:")?;
    let import = db.import_workspace(data)?;
    assert_eq!(import.books.len(), 1);
    assert_eq!(import.notes, 2);
    let book = import.books[0];
    assert_eq!(
        db.tree(book)?.iter().filter(|n| n.parent.is_some()).count(),
        1
    );
    Ok((db, book))
}

fn tags(db: &Store, cases: &[Value]) -> Vec<Value> {
    cases
        .iter()
        .map(|body| db.api("/api/tag/getTag", body))
        .collect()
}

fn apply(db: &Store, book: i64, change: &TagChange, count: usize) -> Result<String> {
    let preview = db.preview_tags(Some(book), change)?;
    assert_eq!((preview.notes.len(), preview.total), (2, count));
    let batch = db.apply_tags(Some(book), change, &preview.token)?;
    assert_eq!((batch.documents, batch.total), (2, count));
    Ok(batch.undo)
}

fn edit(data: &Path, output: &Path, cases: &[Value]) -> Result<Value> {
    fs::create_dir(output)?;
    let (db, book) = load(data)?;
    let save = |name: &str| -> Result<Vec<Value>> {
        db.export_current(book, &output.join(name))?;
        Ok(tags(&db, cases))
    };
    let rename = TagChange::Rename {
        old: "Plan".into(),
        new: "Active/Plan".into(),
    };
    let remove = TagChange::Remove {
        labels: vec!["Active/Plan".into()],
    };
    let created = tags(&db, cases);
    let undo = apply(&db, book, &rename, 10)?;
    let renamed = save("renamed")?;
    assert_eq!(db.undo_tags(&undo)?, 2);
    let restored = save("undo-rename")?;

    // Start a second branch from the restored source. An earlier undo token
    // must never be needed to reproduce the exact-delete scenario.
    apply(&db, book, &rename, 10)?;
    let undo = apply(&db, book, &remove, 4)?;
    let removed = save("removed")?;
    assert_eq!(db.undo_tags(&undo)?, 2);
    let restored_tags = save("undo-remove")?;
    Ok(
        json!({"created":created, "renamed":renamed, "removed":removed,
              "undo-rename":restored, "undo-remove":restored_tags}),
    )
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let cases: Vec<Value> = serde_json::from_reader(io::stdin().lock())?;
    let result = match args.as_slice() {
        [flag, inputs @ ..] if flag == "--readback" && !inputs.is_empty() => {
            let mut answers = Vec::new();
            for input in inputs {
                let (db, _) = load(Path::new(input))?;
                answers.push(tags(&db, &cases));
            }
            json!(answers)
        }
        [data, output] => edit(Path::new(data), Path::new(output), &cases)?,
        _ => return Err("expected DATA NEW_DIRECTORY or --readback DATA...".into()),
    };
    println!("{result}");
    Ok(())
}
