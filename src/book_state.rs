//! Notebook visibility is separate from per-note deletion. Keep physical tables,
//! FTS indexes and history intact. Connection-local read views make visibility
//! consistent across the editor, search, APIs, references and read-only CLI.
//! Only identity checks, index maintenance, snapshots and explicit export
//! should read main.notes/main.books directly. Writes qualify main and have
//! final guards against a stale window (including moves between books).
use crate::{Error, Result, Store, notebook};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write;

#[derive(Debug, Serialize)]
pub struct Catalog {
    pub stamp: String,
    pub books: Vec<Entry>,
}

#[derive(Debug, Serialize)]
pub struct Entry {
    pub id: i64,
    pub workspace: Option<i64>,
    pub name: String,
    pub folder: Option<String>,
    pub closed: bool,
    pub pinned: bool,
    pub trashed: bool,
    pub sort: i64,
    pub version: i64,
    pub documents: i64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Close,
    Open,
    Pin,
    Unpin,
    Up,
    Down,
    Trash,
    Restore,
}

const FIELDS: &str = "(book INTEGER PRIMARY KEY,closed INTEGER NOT NULL CHECK(closed IN (0,1)),sort INTEGER NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0 CHECK(pinned IN (0,1)),trashed INTEGER NOT NULL DEFAULT 0 CHECK(trashed IN (0,1)),version INTEGER NOT NULL DEFAULT 1)";

pub(crate) fn init(db: &Connection, reader: bool) -> Result<()> {
    crate::assets::init(db, reader)?;
    crate::api::write::renderer_nav::init(db, reader)?;
    // A read-only connection to an older v6 database can still honour native
    // closed flags without migrating or touching any persistent files.
    if !db
        .prepare("SELECT 1 FROM main.sqlite_schema WHERE type='table' AND name='book_flags'")?
        .exists([])?
    {
        let schema = if reader { "temp" } else { "main" };
        db.execute_batch(&format!("CREATE TABLE {schema}.book_flags{FIELDS};"))?;
        register(db)?;
    } else if !reader {
        register(db)?;
    }
    db.execute_batch("
        CREATE TEMP VIEW available_books AS
          SELECT b.*,coalesce(f.closed,0) closed,coalesce(f.sort,0) sort,coalesce(f.pinned,0) pinned
          FROM main.books b LEFT JOIN book_flags f ON b.id=f.book WHERE coalesce(f.trashed,0)=0;
        CREATE TEMP VIEW books AS SELECT * FROM available_books WHERE closed=0;
        CREATE TEMP VIEW notes AS SELECT n.* FROM main.notes n
          WHERE NOT EXISTS(SELECT 1 FROM book_flags f WHERE f.book=n.book AND (f.trashed OR f.closed));
        -- A document may have moved away from the original source folder.
        -- Its scoped resources follow its current book, not its old one.
        CREATE TEMP VIEW accessible_resources AS
          SELECT r.* FROM current_resources r
          WHERE CASE
            WHEN r.path LIKE 'assets/%' OR r.path LIKE 'storage/av/%'
            THEN EXISTS(SELECT 1 FROM books WHERE workspace=r.workspace)
            ELSE coalesce(
              (SELECT n.book IN (SELECT id FROM books WHERE workspace=r.workspace)
               FROM main.notes n JOIN main.books b ON b.id=n.book
               WHERE b.workspace=r.workspace AND n.source_path=substr(r.path,1,
                 CASE WHEN instr(r.path,'/assets/')>0 THEN instr(r.path,'/assets/')
                      ELSE instr(r.path,'/storage/av/') END - 1)||'.sy' LIMIT 1),
              EXISTS(SELECT 1 FROM books WHERE workspace=r.workspace
                  AND source_path=substr(r.path,1,instr(r.path,'/')-1)))
          END;")?;
    if !reader {
        db.execute_batch("
           CREATE TEMP TRIGGER book_insert_guard BEFORE INSERT ON main.notes
           WHEN EXISTS(SELECT 1 FROM book_flags WHERE book=NEW.book AND (closed OR trashed))
           BEGIN SELECT RAISE(ABORT,'笔记本已关闭或移入回收站，请先重新打开'); END;
           CREATE TEMP TRIGGER book_update_guard BEFORE UPDATE ON main.notes
           WHEN EXISTS(SELECT 1 FROM book_flags WHERE book IN (OLD.book,NEW.book) AND (closed OR trashed))
           BEGIN SELECT RAISE(ABORT,'笔记本已关闭或移入回收站，请先重新打开'); END;")?;
    }
    Ok(())
}

pub(crate) fn register(db: &Connection) -> Result<()> {
    let mut query = db.prepare(
        "SELECT b.id,coalesce(r.edited,r.data) FROM main.books b
        LEFT JOIN resources r ON r.workspace=b.workspace AND r.path=b.source_path||'/.siyuan/conf.json'
        WHERE NOT EXISTS(SELECT 1 FROM book_flags f WHERE f.book=b.id)")?;
    let mut rows = query.query([])?;
    let mut add = db.prepare("INSERT INTO book_flags(book,closed,sort) VALUES(?,?,?)")?;
    while let Some(r) = rows.next()? {
        let raw: Option<Vec<u8>> = r.get(1)?;
        let config: serde_json::Value = raw
            .as_deref()
            .and_then(|v| serde_json::from_slice(v).ok())
            .unwrap_or_default();
        add.execute(params![
            r.get::<_, i64>(0)?,
            config["closed"].as_bool().unwrap_or(false),
            config["sort"].as_i64().unwrap_or_default()
        ])?;
    }
    Ok(())
}

pub(crate) fn config(db: &Connection, entry: &Entry, field: &str, value: &str) -> Result<()> {
    let Some(workspace) = entry.workspace else {
        return Ok(());
    };
    let path = format!(
        "{}/.siyuan/conf.json",
        entry
            .folder
            .as_ref()
            .ok_or(Error::Invalid("笔记本目录缺失"))?
    );
    let (id, bytes): (i64, Vec<u8>) = db.query_row(
        "SELECT id,coalesce(edited,data) FROM resources WHERE workspace=? AND path=?",
        params![workspace, path],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let raw = std::str::from_utf8(&bytes).map_err(|_| Error::Invalid("笔记本配置无效"))?;
    let (_, new) = notebook::replace_field(raw, field, value)?;
    if db.execute(
        "UPDATE resources SET edited=nullif(?1,data),revision=revision+1 WHERE id=?2",
        params![new, id],
    )? != 1
    {
        return Err(Error::Conflict);
    }
    Ok(())
}

pub(crate) fn ordered(entries: &[Entry], workspace: Option<i64>) -> Vec<&Entry> {
    let mut items: Vec<_> = entries
        .iter()
        .filter(|e| !e.trashed && e.workspace == workspace)
        .collect();
    items.sort_by_key(|e| {
        (
            e.sort,
            std::cmp::Reverse(workspace.and(e.folder.as_ref())),
            e.id,
        )
    });
    items
}

fn reorder(db: &Connection, entries: &[Entry], current: &Entry, up: bool) -> Result<()> {
    // Pinned books are a local display preference. Swap only amongst visible
    // peers with the same preference, preserving slots occupied by other books.
    let mut items = ordered(entries, current.workspace);
    let i = items
        .iter()
        .position(|e| e.id == current.id)
        .ok_or(Error::Conflict)?;
    let peer = |j: &usize| items[*j].pinned == current.pinned;
    let j = if up {
        (0..i).rev().find(peer)
    } else {
        (i + 1..items.len()).find(peer)
    }
    .ok_or(Error::Invalid("同一工作空间和置顶分区内没有相邻笔记本"))?;
    items.swap(i, j);
    save_order(db, items)
}

pub(crate) fn save_order(db: &Connection, items: Vec<&Entry>) -> Result<()> {
    for (pos, entry) in items.into_iter().enumerate() {
        let order = pos as i64 + 1;
        if entry.sort != order {
            config(db, entry, "sort", &order.to_string())?;
            db.execute(
                "UPDATE book_flags SET sort=?,version=version+1 WHERE book=?",
                (order, entry.id),
            )?;
        }
    }
    Ok(())
}

impl Store {
    pub fn book_catalog(&self) -> Result<Catalog> {
        let mut q = self.0.prepare(
            "SELECT b.id,b.workspace,b.name,b.source_path,f.closed,f.pinned,f.trashed,f.sort,f.version,
            (SELECT count(*) FROM main.notes n WHERE n.book=b.id AND n.trash=0)
            FROM main.books b JOIN book_flags f ON b.id=f.book
            ORDER BY f.trashed,f.pinned DESC,b.workspace,f.sort,CASE WHEN b.workspace IS NOT NULL THEN b.source_path END DESC,b.id")?;
        let books = q
            .query_map([], |r| {
                Ok(Entry {
                    id: r.get(0)?,
                    workspace: r.get(1)?,
                    name: r.get(2)?,
                    folder: r.get(3)?,
                    closed: r.get(4)?,
                    pinned: r.get(5)?,
                    trashed: r.get(6)?,
                    sort: r.get(7)?,
                    version: r.get(8)?,
                    documents: r.get(9)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let data =
            serde_json::to_vec(&books).map_err(|_| Error::Invalid("笔记本列表无法序列化"))?;
        let mut stamp = String::with_capacity(64);
        for byte in Sha256::digest(data) {
            write!(stamp, "{byte:02x}").expect("formatting a byte into a string");
        }
        Ok(Catalog { stamp, books })
    }

    pub fn change_book(&self, book: i64, stamp: &str, change: Change) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        self.change_book_in(&tx, book, stamp, change)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn change_book_in(
        &self,
        tx: &Transaction<'_>,
        book: i64,
        stamp: &str,
        change: Change,
    ) -> Result<()> {
        use Change::*;
        let catalog = self.book_catalog()?;
        if catalog.stamp != stamp {
            return Err(Error::Invalid("笔记本列表已变化，请刷新后重试"));
        }
        let e = catalog
            .books
            .iter()
            .find(|e| e.id == book)
            .ok_or(Error::Conflict)?;
        if e.trashed != matches!(change, Restore) {
            return Err(Error::Conflict);
        }
        let mut closed = e.closed;
        let mut pinned = e.pinned;
        let mut trashed = e.trashed;
        match change {
            Up | Down => {
                return reorder(tx, &catalog.books, e, matches!(change, Up));
            }
            Close | Open => {
                closed = matches!(change, Close);
                if e.closed == closed {
                    return Err(Error::Conflict);
                }
                config(tx, e, "closed", if closed { "true" } else { "false" })?;
            }
            Pin | Unpin => {
                pinned = matches!(change, Pin);
                if e.pinned == pinned {
                    return Err(Error::Conflict);
                }
            }
            Trash | Restore => trashed = matches!(change, Trash),
        }
        if tx.execute(
            "UPDATE book_flags SET closed=?,pinned=?,trashed=?,version=version+1 WHERE book=?",
            params![closed, pinned, trashed, book],
        )? != 1
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}
