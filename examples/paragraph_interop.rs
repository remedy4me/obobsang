//! Exercise the paragraph editor on the two-document workspace in tests/paragraph_compat.py.
//! The second pass imports the copies saved by the native SiYuan kernel.
use obobsang::{Error, Store, blocks::Edit};
use serde_json::Value;
use std::{env, error, fs, path::Path};

type Result<T> = std::result::Result<T, Box<dyn error::Error>>;

fn load(path: &Path) -> Result<(Store, i64, i64)> {
    let mut store = Store::open(":memory:")?;
    let report = store.import_workspace(path)?;
    assert_eq!(report.books.len(), 1);
    let book = report.books[0];
    let tree = store.tree(book)?;
    assert_eq!(tree.len(), 2);
    let child = tree
        .into_iter()
        .find(|entry| entry.parent.is_some())
        .ok_or("missing nested document")?;
    Ok((store, book, child.id))
}

fn edit(data: &Path, output: &Path) -> Result<()> {
    fs::create_dir(output)?;
    let (db, book, id) = load(data)?;
    let original = db.original(id)?;
    let initial = db.get(id)?.revision;
    let before = db.document(id, initial)?;
    let format = |first, start| Edit::FormatBlocks {
        first: vec![0, first],
        start,
        last: vec![2, 0],
        end: 3,
        style: "strong".into(),
    };
    // A wider selection would cover a reference. Rejection must be atomic.
    assert!(db.edit(id, initial, vec![format(0, 0)]).is_err());
    assert!(db.history(id)?.is_empty());
    assert_eq!(db.document(id, initial)?, before);

    // Both boundaries follow one BMP character and a supplementary code point.
    let formatted = db.edit(id, initial, vec![format(2, 3)])?;
    let styled = db.document(id, formatted)?;
    db.export_current(book, &output.join("formatted"))?;

    // Do not drop the middle block while the parent document refers to it.
    let failure = db
        .edit(id, formatted, vec![Edit::JoinPrevious { index: 1 }])
        .unwrap_err();
    assert!(
        matches!(failure, Error::Invalid(reason) if reason.contains("引用")),
        "{failure}"
    );
    let split_at = |offset| Edit::SplitBlock {
        path: vec![1, 0],
        offset,
    };
    assert!(db.edit(id, formatted, vec![split_at(2)]).is_err());
    assert_eq!(db.history(id)?.len(), 1);
    assert_eq!(db.document(id, formatted)?, styled);

    let split = db.edit(id, formatted, vec![split_at(3)])?;
    let divided = db.document(id, split)?;
    assert_eq!(divided["Children"][1]["ID"], styled["Children"][1]["ID"]);
    db.export_current(book, &output.join("split"))?;

    let joined = db.edit(id, split, vec![Edit::JoinPrevious { index: 2 }])?;
    db.export_current(book, &output.join("joined"))?;

    // Restore the actual snapshots, including the newly allocated right-hand ID.
    let mut current = joined;
    for (name, version, expected) in [
        ("undo-join", split, divided),
        ("undo-split", formatted, styled),
        ("restored", initial, before),
    ] {
        current = db.restore(id, current, version)?;
        assert_eq!(db.document(id, current)?, expected);
        db.export_current(book, &output.join(name))?;
    }
    assert_eq!(db.original(id)?, original);
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [flag, inputs @ ..] if flag == "--readback" && !inputs.is_empty() => {
            let mut children: Vec<Value> = Vec::new();
            for path in inputs {
                let (db, _, id) = load(Path::new(path))?;
                children.push(db.document(id, db.get(id)?.revision)?);
            }
            println!("{}", serde_json::to_string(&children)?);
            Ok(())
        }
        [data, output] => edit(Path::new(data), Path::new(output)),
        _ => Err("expected DATA NEW_DIRECTORY or --readback DATA...".into()),
    }
}
