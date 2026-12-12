//! Read and edit the temporary native snapshots created by av_option_compat.py.
use obobsang::{Store, av::OptionEdit};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

const TABLE: &str = "20240208155918-7wjzu7p";
const GALLERY: &str = "20250615173530-5yn6s87";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
struct Step {
    name: String,
    edits: Vec<(String, OptionEdit)>,
}

struct Books {
    db: Store,
    book: i64,
    file: i64,
}

impl Books {
    fn open(path: &Path) -> Result<Self> {
        let mut db = Store::open(":memory:")?;
        let book = db.import_workspace(path)?.books[0];
        let file = db
            .resources(book)?
            .into_iter()
            .find(|r| r.path.ends_with("storage/av/20240208155918-uylgwbj.json"))
            .ok_or("missing Books database")?
            .id;
        Ok(Self { db, book, file })
    }

    fn state(&self) -> Result<Value> {
        let table = self.db.table_view(self.file, TABLE)?;
        let gallery = self.db.gallery_view(self.file, GALLERY)?;
        assert_eq!(table.revision, gallery.revision);
        for view in [&table, &gallery] {
            assert_eq!(view.group_error, None);
            assert_eq!(view.filter_error, None);
            assert_eq!(view.total_rows, 3);
        }
        let options = serde_json::to_value(&table.option_fields)?;
        assert_eq!(options, serde_json::to_value(&gallery.option_fields)?);
        Ok(json!({"options": options, "table":table.grouping, "gallery":gallery.grouping}))
    }

    fn apply(&self, step: Step, output: &Path) -> Result<Value> {
        for (field, edit) in step.edits {
            let revision = self.db.table(self.file)?.revision;
            self.db
                .edit_table_option(self.file, revision, &field, edit)
                .map_err(|e| format!("{} {field}: {e}", step.name))?;
            assert_eq!(self.db.table(self.file)?.revision, revision + 1);
        }
        self.db.export_current(self.book, &output.join(step.name))?;
        self.state()
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("missing native snapshots")?);
    let output = PathBuf::from(args.next().ok_or("missing export directory")?);
    let steps: Vec<Step> = serde_json::from_slice(&fs::read(input.join("changes.json"))?)?;
    let books = Books::open(&input.join("initial"))?;
    let mut report = json!({"native":{"initial":books.state()?}, "rust":{}});
    for step in steps {
        let name = step.name.clone();
        report["native"][&name] = Books::open(&input.join(&name))?.state()?;
        report["rust"][&name] = books.apply(step, &output)?;
    }
    println!("{report}");
    Ok(())
}
