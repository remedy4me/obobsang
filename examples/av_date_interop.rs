//! Read SiYuan's generated dates and write independent exports for av_date_compat.py.
use obobsang::{
    Store,
    av::{CellEdit, Table},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

const TABLE: &str = "20240208155918-7wjzu7p";
const GALLERY: &str = "20250615173530-5yn6s87";
const DATE: &str = "20261028000000-date001";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Books {
    db: Store,
    book: i64,
    file: i64,
}

fn project(view: &Table, sample: &str) -> Result<Vec<Value>> {
    assert_eq!(view.filter_error, None, "{sample}");
    assert_eq!(view.total_rows, 4, "{sample}");
    assert_eq!(
        view.has_filters,
        !matches!(sample, "initial" | "edited" | "dynamic"),
        "{sample}"
    );
    let column = view
        .columns
        .iter()
        .position(|c| c.id == DATE)
        .ok_or("missing date column")?;
    let mut items = Vec::new();
    for row in &view.rows {
        let cell = &row.cells[column];
        assert_eq!(cell.editable, view.gallery.is_none(), "{sample} {}", row.id);
        items.push(json!({"id":row.id, "date":cell.date, "text":cell.text}));
    }
    Ok(items)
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

    fn state(&self, name: &str) -> Result<Value> {
        let table = self.db.table_view(self.file, TABLE)?;
        let gallery = self.db.gallery_view(self.file, GALLERY)?;
        assert_eq!(table.revision, gallery.revision);
        Ok(json!({"table":project(&table,name)?, "gallery":project(&gallery,name)?}))
    }

    fn update(&self, dates: &Value) -> Result<()> {
        let edits = dates
            .as_object()
            .ok_or("missing date edits")?
            .iter()
            .map(|(row, value)| CellEdit {
                row: row.clone(),
                column: DATE.to_owned(),
                text: value.to_string(),
            })
            .collect();
        let rev = self.db.table_view(self.file, TABLE)?.revision;
        self.db.save_table(self.file, rev, edits)?;
        assert_eq!(self.db.table_view(self.file, TABLE)?.revision, rev + 1);
        Ok(())
    }

    fn filter(&self, rules: &Value) -> Result<()> {
        for (view, layout) in [(TABLE, "table"), (GALLERY, "gallery")] {
            let rev = self.db.table_view(self.file, TABLE)?.revision;
            self.db
                .set_table_filters(self.file, rev, view, rules[layout].clone())?;
        }
        Ok(())
    }

    fn export(&self, output: &Path, name: &str) -> Result<Value> {
        self.db.export_current(self.book, &output.join(name))?;
        self.state(name)
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("missing snapshots")?);
    let output = PathBuf::from(args.next().ok_or("missing output directory")?);
    let config: Value = serde_json::from_slice(&fs::read(input.join("config.json"))?)?;
    let samples = input.join("samples");
    let mut report = json!({"samples": {}});
    for entry in fs::read_dir(&samples)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "non-UTF8 sample")?;
        report["samples"][&name] = Books::open(&entry.path())?.state(&name)?;
    }
    // The native update API accepts != even though its current date menu
    // omits this operator. A round trip must retain that historical rule.
    let existing = Books::open(&samples.join("same_day"))?;
    report["same_day"] = existing.export(&output, "same_day")?;
    let empty = Books::open(&samples.join("initial"))?;
    empty.filter(&config["empty"])?;
    report["empty"] = empty.export(&output, "empty")?;
    let books = Books::open(&samples.join("initial"))?;
    books.update(&config["edits"])?;
    report["edited"] = books.export(&output, "edited")?;
    books.filter(&config["fixed"])?;
    report["filtered"] = books.export(&output, "filtered")?;
    let dynamic = Books::open(&samples.join("dynamic"))?;
    dynamic.filter(&config["relative"])?;
    report["day_future"] = dynamic.export(&output, "day_future")?;
    println!("{report}");
    Ok(())
}
