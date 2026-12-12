//! Run the same edits with and without SiYuan's generated reverse index.
use obobsang::{Store, av::OptionEdit};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

const BOOKS: &str = "storage/av/20240208155918-uylgwbj.json";
const AUTHORS: &str = "storage/av/20240208155809-en6nazm.json";
const ROLLUP: &str = "20240208161647-9kouyoq";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
struct Step {
    name: String,
    edits: Vec<(String, OptionEdit)>,
}

fn rollups(db: &Store, file: i64) -> Result<Value> {
    let authors = db.table(file)?;
    let index = authors
        .columns
        .iter()
        .position(|column| column.id == ROLLUP)
        .ok_or("missing Works count column")?;
    let mut counts = json!({});
    for row in authors.rows {
        assert!(counts.get(&row.id).is_none());
        counts[&row.id] = json!(row.cells[index].text);
    }
    Ok(counts)
}

fn verify(input: &Path, output: &Path, changes: &[u8]) -> Result<Value> {
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(input)?.books[0];
    let resources = db.resources(book)?;
    let find = |path: &str| {
        resources
            .iter()
            .find(|r| r.path.ends_with(path))
            .map(|r| r.id)
    };
    let books = find(BOOKS).ok_or("missing Books database")?;
    let authors = find(AUTHORS).ok_or("missing Authors database")?;
    let steps: Vec<Step> = serde_json::from_slice(changes)?;
    let mut result = json!({"initial":rollups(&db,authors)?});
    fs::create_dir(output)?;
    for step in steps {
        for (field, edit) in step.edits {
            let revision = db.table(books)?.revision;
            let related = db.table(authors)?.revision;
            db.edit_table_option(books, revision, &field, edit)?;
            assert_eq!(db.table(books)?.revision, revision + 1);
            assert_eq!(db.table(authors)?.revision, related + 1);
        }
        db.export_current(book, &output.join(&step.name))?;
        result[&step.name] = rollups(&db, authors)?;
    }
    Ok(result)
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("missing native databases")?);
    let output = PathBuf::from(args.next().ok_or("missing export directory")?);
    let changes = fs::read(input.join("changes.json"))?;
    let mut result = json!({});
    for mode in ["indexed", "no_index"] {
        result[mode] = verify(&input.join(mode), &output.join(mode), &changes)?;
    }
    println!("{result}");
    Ok(())
}
