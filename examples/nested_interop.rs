//! Called by tests/nested_compat.py on a disposable two-document workspace.
use obobsang::{Error, Store, blocks::Edit};
use serde_json::Value;
use std::{env, error, fs, path::Path};

type Result<T> = std::result::Result<T, Box<dyn error::Error>>;

fn load(data: &Path) -> Result<(Store, i64, i64)> {
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(data)?.books[0];
    let note = db
        .tree(book)?
        .into_iter()
        .find(|n| n.parent.is_some())
        .ok_or("missing child")?
        .id;
    Ok((db, book, note))
}

fn edit(data: &Path, output: &Path) -> Result<()> {
    let (db, book, note) = load(data)?;
    let original = db.original(note)?;
    let initial = db.get(note)?.revision;
    let before = db.document(note, initial)?;
    let join = |path| Edit::JoinNested { path };
    let split = |path, offset| Edit::SplitNested { path, offset };
    let invalid = db.edit(
        note,
        initial,
        vec![split(vec![0, 0, 1, 0], 3), join(vec![1, 2])],
    );
    assert!(matches!(invalid,Err(Error::Invalid(s)) if s.contains("引用")));
    assert_eq!(db.document(note, initial)?, before);
    let divided = db.edit(
        note,
        initial,
        vec![
            split(vec![0, 0, 1, 0], 3),
            split(vec![1, 1, 0], 1),
            split(vec![2, 2, 0], 2),
            Edit::FormatBlocks {
                first: vec![0, 0, 1, 0],
                start: 1,
                last: vec![0, 0, 3, 0],
                end: 1,
                style: "strong".into(),
            },
        ],
    )?;
    fs::create_dir(output)?;
    db.export_current(book, &output.join("split"))?;
    let merged = db.edit(
        note,
        divided,
        vec![join(vec![0, 0, 2]), join(vec![1, 2]), join(vec![2, 3])],
    )?;
    db.export_current(book, &output.join("joined"))?;
    let restored = db.restore(note, merged, initial)?;
    assert_eq!(db.document(note, restored)?, before);
    assert_eq!(db.original(note)?, original);
    db.export_current(book, &output.join("restored"))?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [flag, inputs @ ..] if flag == "--readback" && !inputs.is_empty() => {
            let mut results = Vec::<Value>::new();
            for path in inputs {
                let (db, _, note) = load(Path::new(path))?;
                results.push(db.document(note, db.get(note)?.revision)?);
            }
            println!("{}", serde_json::to_string(&results)?);
            Ok(())
        }
        [source, out] => edit(Path::new(source), Path::new(out)),
        _ => Err("invoke with python3 tests/nested_compat.py".into()),
    }
}
