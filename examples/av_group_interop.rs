//! Run on the synthetic workspace snapshots from tests/av_group_compat.py.
use obobsang::{Store, av::CellEdit};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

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

    fn group(&self, view: &str, field: Option<&str>, hide: bool) -> Result<()> {
        self.db
            .set_table_group(self.file, self.revision()?, view, field, hide)?;
        Ok(())
    }

    fn fold(&self, view: &str, label: &str, folded: bool) -> Result<()> {
        let table = match view {
            TABLE => self.db.table_view(self.file, view)?,
            _ => self.db.gallery_view(self.file, view)?,
        };
        let group = table
            .grouping
            .ok_or("missing grouping")?
            .groups
            .into_iter()
            .find(|g| g.label == label)
            .ok_or("missing group")?;
        self.db
            .fold_table_group(self.file, table.revision, view, &group.id, folded)?;
        Ok(())
    }

    fn state(&self) -> Result<Value> {
        let table = self.db.table_view(self.file, TABLE)?;
        let gallery = self.db.gallery_view(self.file, GALLERY)?;
        assert_eq!(table.revision, gallery.revision);
        assert_eq!(table.group_error, None);
        assert_eq!(gallery.group_error, None);
        assert_eq!(table.filter_error, None);
        assert_eq!(gallery.filter_error, None);
        if gallery.has_filters {
            assert_eq!(gallery.total_rows, 3);
            assert_eq!(gallery.rows.len(), 2);
        }
        Ok(json!({"table":table.grouping, "gallery":gallery.grouping,
                  "filtered":gallery.has_filters}))
    }

    fn export(&self, path: &Path) -> Result<Value> {
        self.db.export_current(self.book, path)?;
        self.state()
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("missing native snapshots")?);
    let out = PathBuf::from(args.next().ok_or("missing output directory")?);
    let mut report = json!({});

    let books = Books::open(&input.join("plain"))?;
    let original = books.revision()?;
    books.group(TABLE, Some(STATUS), false)?;
    assert!(
        books
            .db
            .set_table_group(books.file, original, GALLERY, Some(GENRE), true)
            .is_err()
    );
    books.group(GALLERY, Some(GENRE), true)?;
    books.fold(TABLE, "待审核", true)?;
    books.fold(GALLERY, "获奖", true)?;
    report["created"] = books.export(&out.join("created"))?;

    // Native data includes a manual row move inside one of the groups.
    let books = Books::open(&input.join("folded"))?;
    report["folded"] = books.state()?;
    let mut edits = vec![];
    for (column, labels) in [(STATUS, vec!["已完成"]), (GENRE, vec!["改编", "获奖"])] {
        edits.push(CellEdit {
            row: FIRST.to_owned(),
            column: column.to_owned(),
            text: serde_json::to_string(&labels)?,
        });
    }
    books.db.save_table(books.file, books.revision()?, edits)?;
    report["edited"] = books.export(&out.join("edited"))?;
    books.group(TABLE, None, false)?;
    books.group(GALLERY, None, false)?;
    report["disabled"] = books.export(&out.join("disabled"))?;

    let books = Books::open(&input.join("folded"))?;
    assert!(books.db.table_view(books.file, TABLE)?.can_add_row);
    let row = books
        .db
        .add_table_row(books.file, books.revision()?, "新书待分类")?;
    report["added"] = books.export(&out.join("added"))?;
    report["added"]["row"] = json!(row);

    // Folding must preserve applied filters and complete group membership.
    let books = Books::open(&input.join("filtered"))?;
    assert!(!books.db.table_view(books.file, TABLE)?.can_add_row);
    assert!(
        books
            .db
            .add_table_row(books.file, books.revision()?, "不应新增")
            .is_err()
    );
    books.fold(GALLERY, "获奖", false)?;
    report["filtered"] = books.export(&out.join("filtered"))?;
    println!("{report}");
    Ok(())
}
