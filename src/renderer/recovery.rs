//! A bounded, private journal for unconfirmed Protyle writes. Normal saves
//! leave no entry. A crash between the document commit and journal cleanup
//! can leave an already-saved edit here, so nothing is ever replayed.
use obobsang::{Error, Result, Store, api::renderer::Editors, block_dom};
use rusqlite::{Connection, OpenFlags, params};
use serde_json::{Value, json};
use std::path::Path;

const BAD: Error = Error::Invalid("找不到此恢复记录或文档当前不可见");
const FULL: Error = Error::Invalid("恢复记录已满，请先在工作空间列表中整理未确认的编辑");
const MAX: usize = 4 << 20;

pub struct Journal(Connection);

impl Journal {
    pub fn new(dir: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(
            dir.join("renderer-recovery.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.execute_batch(
            "PRAGMA trusted_schema=OFF;
             PRAGMA secure_delete=ON;
             PRAGMA synchronous=FULL;
             CREATE TABLE IF NOT EXISTS pending(
                 id INTEGER PRIMARY KEY AUTOINCREMENT, note INTEGER NOT NULL,
                 root TEXT NOT NULL, created INTEGER NOT NULL, body BLOB NOT NULL
             ) STRICT;",
        )?;
        Ok(Self(db))
    }

    fn begin(&self, store: &Store, editors: &Editors, body: &Value) -> Result<i64> {
        let (note, root) = editors.recovery_owner(store, body)?;
        let txs = body["transactions"]
            .as_array()
            .filter(|txs| !txs.is_empty() && txs.len() <= 64)
            .ok_or(BAD)?;
        // Keep just the intended changes. Never copy previous content, app
        // or session identifiers, transport headers, or credentials.
        let mut ops: Vec<&Value> = Vec::new();
        for tx in txs {
            let batch = tx["doOperations"].as_array().ok_or(BAD)?;
            if batch.is_empty() || batch.len() > 256 - ops.len() {
                return Err(BAD);
            }
            ops.extend(batch);
        }
        let bytes = serde_json::to_vec(&ops).map_err(|_| BAD)?;
        if bytes.len() > MAX {
            return Err(Error::Invalid("单次恢复记录超过 4 MiB，请拆分编辑"));
        }
        let count=self.0.execute(
            "INSERT INTO pending(note,root,created,body)
             SELECT ?1,?2,unixepoch(),?3 FROM (SELECT COUNT(*) total,coalesce(sum(length(body)),0) used FROM pending)
             WHERE total<256 AND used+length(?3)<=33554432",
            params![note,root,bytes])?;
        if count != 1 {
            return Err(FULL);
        }
        Ok(self.0.last_insert_rowid())
    }

    pub fn submit(&self, store: &Store, editors: &mut Editors, body: &Value) -> Value {
        let id = match self.begin(store, editors, body) {
            Ok(id) => id,
            Err(e) => return super::failure(e),
        };
        let mut response = editors.apply(store, body).unwrap_or_else(super::failure);
        if response["code"] != 0 {
            response["obobsangRecovery"] = json!(id);
        } else {
            // The note has already committed. A cleanup failure must not
            // turn that success into a second, duplicate transaction.
            let _ = self.delete(id);
        }
        response
    }

    fn delete(&self, id: i64) -> Result<()> {
        if self.0.execute("DELETE FROM pending WHERE id=?", [id])? != 1 {
            return Err(BAD);
        }
        Ok(())
    }

    pub fn list(&self, store: &Store) -> Result<Value> {
        let mut q = self
            .0
            .prepare("SELECT id,note,root,created FROM pending ORDER BY id DESC LIMIT 256")?;
        let mut rows = q.query([])?;
        let mut found = vec![];
        while let Some(row) = rows.next()? {
            let root: String = row.get(2)?;
            if let Ok(title) = store.renderer_recovery_title(row.get(1)?, &root) {
                found.push(json!({"id":row.get::<_,i64>(0)?,"title":title.chars().take(160).collect::<String>(),
                    "root":root,"created":row.get::<_,i64>(3)?}));
            }
        }
        Ok(json!(found))
    }

    pub fn read(&self, store: &Store, body: &Value, remove: bool) -> Result<Value> {
        let id = body["id"].as_i64().filter(|v| *v > 0).ok_or(BAD)?;
        let (note, root, bytes): (i64, String, Vec<u8>) = self
            .0
            .query_row(
                "SELECT note,root,body FROM pending WHERE id=? AND length(body)<=4194304",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .map_err(|_| BAD)?;
        store.renderer_recovery_title(note, &root)?;
        if remove {
            self.delete(id)?;
            return Ok(Value::Null);
        }
        let payload: String = String::from_utf8(bytes).map_err(|_| BAD)?;
        let operations: Vec<Value> = serde_json::from_str(&payload).map_err(|_| BAD)?;
        let mut text = vec![];
        for op in operations {
            let data = &op["data"];
            if let Some(plain) = data["text"]["content"]
                .as_str()
                .or_else(|| data["block"]["content"].as_str())
            {
                text.push(plain.to_owned());
            } else if let Some(dom) = data["blockDOM"].as_str().or_else(|| data.as_str())
                && op["action"] != "doUpdateUpdated"
            {
                text.push(block_dom::recovery_text(dom));
            }
        }
        Ok(json!({"text":text.join("\n"),"source":payload}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use obobsang::book_state::Change;

    const DOC: &str = "20261020123000-d005000";
    const ID: &str = "20261020123000-a005000";
    fn paragraph(text: &str) -> Value {
        json!({"ID":ID,"Type":"NodeParagraph","Properties":{"id":ID,"updated":"20261020123000"},
            "Children":[{"Type":"NodeText","Data":text}]})
    }
    fn fixture() -> (Store, Editors, i64) {
        let mut db = Store::open(":memory:").unwrap();
        let mut editors = Editors::default();
        let root = json!({"ID":DOC,"Type":"NodeDocument","Spec":"2","Properties":{"id":DOC,"title":"工作记录"},
            "Children":[paragraph("第一段")]});
        let note = db.import(1, vec![root.to_string()]).unwrap()[0];
        for id in ["A", "B"] {
            editors
                .open(&db, &json!({"id":DOC,"obobsangSession":id}))
                .unwrap();
        }
        (db, editors, note)
    }
    fn edit(id: &str, text: &str) -> Value {
        let dom = |s: &str| block_dom::render(&paragraph(s)).unwrap();
        json!({"app":"desktop","session":id,"reqId":1744201752314_i64,"transactions":[{
            "doOperations":[{"action":"update","id":ID,"data":dom(text)}],
            "undoOperations":[{"action":"update","id":ID,"data":dom("第一段")}]
        }]})
    }
    #[test]
    fn successful_saves_clear_the_record_and_a_conflict_survives_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let (db, mut editors, note) = fixture();
        let journal = Journal::new(dir.path()).unwrap();
        let first = journal.submit(&db, &mut editors, &edit("A", "保存成功"));
        assert_eq!(first["code"], 0, "{first}");
        assert_eq!(journal.list(&db).unwrap(), json!([]));
        let stale = journal.submit(&db, &mut editors, &edit("B", "过时的 <b>文稿</b>"));
        assert_ne!(stale["code"], 0);
        let id = stale["obobsangRecovery"].as_i64().unwrap();
        drop(journal);
        let journal = Journal::new(dir.path()).unwrap();
        let request = json!({"id":id});
        assert_eq!(journal.list(&db).unwrap()[0]["root"], DOC);
        let item = journal.read(&db, &request, false).unwrap();
        assert_eq!(item["text"], "过时的 <b>文稿</b>");
        assert!(!item["source"].as_str().unwrap().contains("第一段"));
        assert!(db.get(note).unwrap().body.contains("保存成功"));
        assert_eq!(journal.read(&db, &request, true).unwrap(), Value::Null);
        assert!(journal.read(&db, &request, false).is_err());
        assert_eq!(journal.list(&db).unwrap(), json!([]));
    }
    #[test]
    fn interrupted_write_is_unconfirmed_and_never_applied_automatically() {
        let dir = tempfile::tempdir().unwrap();
        let (db, mut editors, note) = fixture();
        let journal = Journal::new(dir.path()).unwrap();
        assert!(
            journal
                .begin(&db, &editors, &edit("closed", "拒绝"))
                .is_err()
        );
        let id = journal.begin(&db, &editors, &edit("A", "中断")).unwrap();
        drop(journal);
        editors.close("A");
        let journal = Journal::new(dir.path()).unwrap();
        let request = json!({"id":id});
        assert_eq!(journal.read(&db, &request, false).unwrap()["text"], "中断");
        assert!(db.get(note).unwrap().body.contains("第一段"));
        db.change_book(1, &db.book_catalog().unwrap().stamp, Change::Close)
            .unwrap();
        assert_eq!(journal.list(&db).unwrap(), json!([]));
        assert!(journal.read(&db, &request, false).is_err());
        assert!(journal.read(&db, &request, true).is_err());
    }
    #[test]
    fn protyle_caret_and_footer_do_not_leak_into_recovery_text() {
        let dom = r#"<div data-node-id="20261020123000-a005000" data-type="NodeParagraph" class="p"><div contenteditable="true" spellcheck="false">未保存的修改 &amp; hello<wbr></div><div class="protyle-attr" contenteditable="false">隐藏的标记</div></div>"#;
        assert_eq!(block_dom::recovery_text(dom), "未保存的修改 & hello");
    }

    #[test]
    fn a_full_journal_does_not_evict_edits_or_modify_the_note() {
        let dir = tempfile::tempdir().unwrap();
        let (db, mut editors, note) = fixture();
        let journal = Journal::new(dir.path()).unwrap();
        journal
            .0
            .execute(
                "WITH RECURSIVE n(v) AS(VALUES(1) UNION ALL SELECT v+1 FROM n WHERE v<256)
            INSERT INTO pending(note,root,created,body) SELECT ?,?,unixepoch(),x'5b5d' FROM n",
                params![note, DOC],
            )
            .unwrap();
        let result = journal.submit(&db, &mut editors, &edit("A", "满"));
        assert_ne!(result["code"], 0);
        assert!(result["obobsangRecovery"].is_null());
        assert_eq!(journal.list(&db).unwrap().as_array().unwrap().len(), 256);
        assert!(db.get(note).unwrap().body.contains("第一段"));
    }
}
