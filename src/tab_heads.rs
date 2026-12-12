//! Bounded background-tab metadata. One statement, one snapshot, no note
//! bodies or source JSON. The notes view excludes closed and recycled books.
use crate::{Error, Result, Store};
use serde::Serialize;

#[derive(Serialize, Debug)]
pub struct TabHead {
    pub id: i64,
    pub book: i64,
    pub revision: i64,
    pub title: String,
}

impl Store {
    pub fn tab_heads(&self, ids: &[i64]) -> Result<Vec<TabHead>> {
        if ids.len() > 32 || ids.iter().any(|&id| id <= 0) {
            return Err(Error::Invalid("文档标签请求无效"));
        }
        let mut stmt = self.0.prepare_cached(
            "SELECT id,book,revision,substr(title,1,120)
            FROM notes WHERE id IN (SELECT value FROM json_each(?)) AND trash=0",
        )?;
        let rows = stmt.query_map([serde_json::json!(ids).to_string()], |row| {
            Ok(TabHead {
                id: row.get(0)?,
                book: row.get(1)?,
                revision: row.get(2)?,
                title: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Draft, Store, book_state::Change};
    #[test]
    fn tab_headers_recheck_visibility_and_omit_contents() {
        let mut db = Store::open(":memory:").unwrap();
        let id = db
            .create(
                1,
                Draft {
                    title: "🚀".repeat(160),
                    body: "never include".into(),
                },
            )
            .unwrap();
        let book = db.add_book("second").unwrap();
        let other = db
            .create(
                book,
                Draft {
                    title: "other".into(),
                    body: "".into(),
                },
            )
            .unwrap();
        assert!(db.tab_heads(&[id; 33]).is_err());
        assert!(db.tab_heads(&[0]).is_err());
        let list = db.tab_heads(&[id, id, 9999]).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "🚀".repeat(120));
        assert!(
            !serde_json::json!(list)
                .to_string()
                .contains("never include")
        );
        db.trash(other, 1, true).unwrap();
        db.move_note(id, 1, None, book).unwrap();
        let list = db.tab_heads(&[id, other]).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].revision, list[0].book), (2, book));
        db.change_book(book, &db.book_catalog().unwrap().stamp, Change::Close)
            .unwrap();
        assert!(db.tab_heads(&[id, other]).unwrap().is_empty());
    }
}
