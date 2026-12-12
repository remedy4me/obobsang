//! Validate native filter snapshots and emit independent exports for SiYuan.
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
const STATUS: &str = "20261025000000-status1";
const GENRE: &str = "20240208160021-bpcl3hm";
const FIRST: &str = "20240208155931-cr0e00b";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Books {
    db: Store,
    book: i64,
    file: i64,
}

fn visible(table: &Table) -> Vec<&str> {
    table.rows.iter().map(|row| row.id.as_str()).collect()
}

impl Books {
    fn open(path: &Path) -> Result<Self> {
        let mut db = Store::open(":memory:")?;
        let book = db.import_workspace(path)?.books[0];
        let file = db
            .resources(book)?
            .into_iter()
            .find(|r| r.path.ends_with("storage/av/20240208155918-uylgwbj.json"))
            .ok_or("missing guide Books database")?
            .id;
        Ok(Self { db, book, file })
    }

    fn revision(&self) -> Result<i64> {
        Ok(self.db.table_view(self.file, TABLE)?.revision)
    }

    fn state(&self, name: &str) -> Result<Value> {
        let table = self.db.table_view(self.file, TABLE)?;
        let gallery = self.db.gallery_view(self.file, GALLERY)?;
        assert_eq!(table.revision, gallery.revision);
        for view in [&table, &gallery] {
            assert_eq!(view.total_rows, 3, "{name}");
            assert_eq!(view.filter_error, None, "{name}");
            assert_eq!(view.group_error, None, "{name}");
            assert_eq!(view.has_filters, name != "cleared", "{name}");
            if !view.has_filters {
                assert_eq!(view.filters, json!([]));
            }
        }
        Ok(json!({
            "rows": {"table":visible(&table), "gallery":visible(&gallery)},
            "table":table.grouping, "gallery":gallery.grouping,
        }))
    }

    fn write(&self, rules: &Value) -> Result<()> {
        let revision = self.revision()?;
        self.db
            .set_table_filters(self.file, revision, TABLE, rules["table"].clone())?;
        assert!(
            self.db
                .set_table_filters(self.file, revision, GALLERY, json!([]))
                .is_err()
        );
        self.db.set_table_filters(
            self.file,
            self.revision()?,
            GALLERY,
            rules["gallery"].clone(),
        )?;
        Ok(())
    }

    fn edit(&self) -> Result<()> {
        // The same row must stop matching both filters, while remaining
        // available in both layouts when the rules are cleared.
        let mut edits = vec![];
        for (column, label) in [(STATUS, "已完成"), (GENRE, "改编")] {
            edits.push(CellEdit {
                row: FIRST.to_owned(),
                column: column.to_owned(),
                text: json!([label]).to_string(),
            });
        }
        self.db.save_table(self.file, self.revision()?, edits)?;
        Ok(())
    }

    fn export(&self, root: &Path, name: &str) -> Result<Value> {
        self.db.export_current(self.book, &root.join(name))?;
        self.state(name)
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("missing native snapshots")?);
    let output = PathBuf::from(args.next().ok_or("missing export directory")?);
    let rules: Value = serde_json::from_slice(&fs::read(input.join("rules.json"))?)?;
    let mut report = json!({"samples": {}});
    for entry in fs::read_dir(input.join("samples"))? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "non-UTF8 sample")?;
        let books = Books::open(&entry.path())?;
        if name == "nested" {
            // An unsupported rewrite must not flatten an existing nested tree.
            let before = books.revision()?;
            assert!(
                books
                    .db
                    .set_table_filters(books.file,before,TABLE,json!([{"combination":"and","filters":[{"combination":"or","extension":true}]}]))
                    .is_err()
            );
            assert_eq!(books.revision()?, before);
        }
        report["samples"][&name] = books.state(&name)?["rows"].take();
    }
    let legacy = Books::open(&input.join("samples/legacy"))?;
    legacy.write(&rules)?;
    report["legacy"] = legacy.export(&output, "legacy")?;

    let grouped = Books::open(&input.join("manual"))?;
    grouped.write(&rules)?;
    report["grouped"] = grouped.export(&output, "grouped")?;
    grouped.edit()?;
    report["edited"] = grouped.export(&output, "edited")?;
    grouped.write(&json!({"table":[], "gallery":[]}))?;
    report["cleared"] = grouped.export(&output, "cleared")?;
    println!("{report}");
    Ok(())
}
