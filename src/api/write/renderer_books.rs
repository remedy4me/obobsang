//! Notebook projection for an explicitly prepared native renderer connection.
use super::{BAD, DUPLICATE, active, book, keys, raw_document, required_string};
use crate::{
    Draft, Error, Result, Store, api, blocks,
    book_state::{self, Change},
    notebook, notebook_document,
};
use rusqlite::Transaction;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

impl Store {
    /// Call once on each connection dedicated to the original renderer.
    /// No dummy documents, no legacy book renaming or profile conversions.
    pub fn renderer_prepare(&self) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        let bootstrap: Option<String> = tx
            .query_row(
                "SELECT b.source_path FROM main.books b JOIN migrations m
             ON m.name='bootstrap-book-v1:'||b.source_path
             WHERE b.id=1 AND b.workspace IS NULL",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = bootstrap {
            if !api::valid(&id) {
                return Err(Error::Invalid("默认笔记本 ID 无效"));
            }
            if !tx.is_readonly("main")? {
                tx.execute_batch(
                    "CREATE TEMP VIEW IF NOT EXISTS renderer_placeholder AS
                 SELECT b.source_path FROM main.books b JOIN book_flags f ON f.book=b.id
                 JOIN migrations m ON m.name='bootstrap-book-v1:'||b.source_path
                 WHERE b.id=1 AND b.name='我的笔记' AND b.workspace IS NULL AND f.version=1
                 AND NOT f.trashed AND NOT f.closed AND NOT f.pinned
                 AND NOT EXISTS(SELECT 1 FROM main.notes WHERE book=b.id)
                 AND NOT EXISTS(SELECT 1 FROM main.books other WHERE other.id<>b.id AND other.source_path=b.source_path)
                 AND EXISTS(SELECT 1 FROM books WHERE workspace IS NOT NULL)",
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub(super) fn renderer_books_read(&self, path: &str, body: &Value) -> Value {
        let result = (|| -> Result<Value> {
            let db = self.0.unchecked_transaction()?;
            if path == "/api/history/getNotebookHistory" {
                keys(body, &[])?;
                return history(&db);
            }
            if path == "/api/notebook/getNotebookConf" {
                let mut data = api::notebook::query(&db, path, body)?;
                let item = book(&db, required_string(body, "notebook")?)?;
                if item.workspace.is_none() {
                    data["conf"]["icon"] = json!(notebook::local_icon(&db, item.id)?);
                }
                sanitize_icon(&mut data["conf"]);
                return Ok(data);
            }
            let mut data = api::notebooks(&db, body)?;
            let entries = data["notebooks"].as_array_mut().ok_or(BAD)?;
            if db.table_exists(None, "renderer_book_icons")? {
                let mut q=db.prepare("SELECT b.source_path,i.icon FROM available_books b JOIN renderer_book_icons i ON i.book=b.id WHERE b.workspace IS NULL")?;
                let icons = q
                    .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                    .collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()?;
                for entry in &mut *entries {
                    if let Some(value) = entry["id"].as_str().and_then(|id| icons.get(id)) {
                        entry["icon"] = json!(value);
                    }
                }
            }
            for entry in entries {
                sanitize_icon(entry);
            }
            if let Some(id) = hidden(&db)? {
                data["notebooks"]
                    .as_array_mut()
                    .ok_or(super::BAD)?
                    .retain(|entry| entry["id"] != id);
            }
            Ok(data)
        })();
        match result {
            Ok(data) => json!({"code":0,"msg":"","data":data}),
            Err(Error::Invalid(msg)) => json!({"code":-1,"msg":msg,"data":null}),
            Err(_) => json!({"code":-1,"msg":"读取笔记本列表失败","data":null}),
        }
    }
}
fn hidden(db: &Connection) -> Result<Option<String>> {
    if !db
        .prepare_cached(
            "SELECT 1 FROM sqlite_temp_schema WHERE type='view' AND name='renderer_placeholder'",
        )?
        .exists([])?
    {
        return Ok(None);
    }
    Ok(db
        .query_row(
            "SELECT source_path FROM temp.renderer_placeholder",
            [],
            |r| r.get(0),
        )
        .optional()?)
}

fn unicode_icon(icon: &str) -> bool {
    icon.is_empty()
        || (icon.len() <= 224
            && api::docs::icon(icon) == icon
            && icon.split('-').all(|part| {
                !part.is_empty()
                    && part.len() <= 6
                    && part.bytes().all(|b| b.is_ascii_hexdigit())
                    && u32::from_str_radix(part, 16)
                        .ok()
                        .and_then(char::from_u32)
                        .is_some_and(|c| !c.is_control() && !c.is_whitespace())
            }))
}
fn sanitize_icon(item: &mut Value) {
    if !item["icon"].as_str().is_some_and(unicode_icon) {
        item["icon"] = json!("");
    }
}

fn history(db: &Connection) -> Result<Value> {
    let mut groups = Vec::new();
    if db.table_exists(None, "renderer_book_bin")? {
        let mut stmt=db.prepare("SELECT b.name,h.created,h.path FROM renderer_book_bin h
            JOIN main.books b ON b.id=h.book JOIN book_flags f ON f.book=b.id
            WHERE f.trashed=1 AND f.version=h.version ORDER BY h.created DESC,h.book DESC LIMIT 10001")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            if groups.len() == 10000 {
                return Err(Error::Invalid("笔记本回收记录过多"));
            }
            let title: String = row.get(0)?;
            let date: String = row.get(1)?;
            let path: String = row.get(2)?;
            // The original renderer interpolates both fields into HTML.
            if !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'/'))
                || !date
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b' ' | b':'))
            {
                return Err(BAD);
            }
            groups.push(json!({"hCreated":date,"items":[{"id":"","title":title,"path":path,"op":"delete","notebook":""}]}));
        }
    }
    Ok(json!({"histories":groups}))
}

impl Store {
    pub(super) fn renderer_books_write(
        &self,
        tx: &Transaction<'_>,
        path: &str,
        body: &Value,
    ) -> Result<Value> {
        match path {
            "/api/notebook/closeNotebook" => {
                let item = book(tx, required_string(body, "notebook")?)?;
                if !item.closed
                    && !tx
                        .prepare_cached("SELECT 1 FROM books WHERE id<>?")?
                        .exists([item.id])?
                {
                    return Err(Error::Invalid("请保留至少一个打开的笔记本"));
                }
                return self.write_notebook(tx, path, body);
            }
            "/api/notebook/createNotebook" => {
                // Only infer the destination when all visible open books
                // belong to a single imported workspace.
                let mut request = body.clone();
                if body.get("workspaceNotebook").is_none() {
                    let skip = hidden(tx)?;
                    let anchor:Option<String>=tx.query_row("SELECT CASE WHEN count(*)=count(workspace) AND count(DISTINCT workspace)=1 THEN min(source_path) END FROM books WHERE source_path IS NOT ?",[skip],|r|r.get(0))?;
                    if let Some(id) = anchor {
                        request["workspaceNotebook"] = json!(id);
                    }
                }
                return self.write_notebook(tx, path, &request);
            }
            "/api/notebook/removeNotebook" => {
                keys(body, &["notebook"])?;
                let id = required_string(body, "notebook")?;
                let b = book(tx, id)?;
                if !b.closed
                    && !tx
                        .prepare_cached("SELECT 1 FROM books WHERE id<>?")?
                        .exists([b.id])?
                {
                    return Err(Error::Invalid("请保留至少一个打开的笔记本"));
                }
                super::renderer_nav::remove_book(tx, b.workspace.unwrap_or(0), id)?;
                self.change_book_in(tx, b.id, &self.book_catalog()?.stamp, Change::Trash)?;
                // A path is an opaque, version-bound token. It is never
                // interpreted as an OS path, including during rollback.
                tx.execute_batch(
                    "CREATE TABLE IF NOT EXISTS renderer_book_bin(
                    book INTEGER PRIMARY KEY REFERENCES books(id),version INTEGER NOT NULL,
                    created TEXT NOT NULL,path TEXT UNIQUE NOT NULL)",
                )?;
                tx.execute("INSERT INTO renderer_book_bin(book,version,created,path)
                    SELECT book,version,datetime('now','localtime'),'/history/'||strftime('%Y-%m-%d-%H%M%S','now','localtime')||'-delete/'||?1||'-'||version
                    FROM book_flags WHERE book=?2
                    ON CONFLICT(book) DO UPDATE SET version=excluded.version,created=excluded.created,path=excluded.path",(id,b.id))?;
            }
            "/api/history/rollbackNotebookHistory" => {
                keys(body, &["historyPath"])?;
                let token = required_string(body, "historyPath")?;
                if !tx.table_exists(None, "renderer_book_bin")? {
                    return Err(Error::Conflict);
                }
                let (row, id): (i64, String) = tx
                    .query_row(
                        "SELECT h.book,b.source_path FROM renderer_book_bin h
                    JOIN main.books b ON b.id=h.book JOIN book_flags f ON f.book=b.id
                    WHERE h.path=? AND f.trashed=1 AND h.version=f.version",
                        [token],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .ok_or(Error::Conflict)?;
                if tx
                    .prepare_cached("SELECT 1 FROM main.books WHERE source_path=? AND id<>?")?
                    .exists((&id, row))?
                {
                    return Err(DUPLICATE);
                }
                self.change_book_in(tx, row, &self.book_catalog()?.stamp, Change::Restore)?;
                let catalog = self.book_catalog()?;
                if catalog.books.iter().any(|b| b.id == row && !b.closed) {
                    self.change_book_in(tx, row, &catalog.stamp, Change::Close)?;
                }
                tx.execute("DELETE FROM renderer_book_bin WHERE book=?", [row])?;
            }
            "/api/notebook/setNotebookIcon" => {
                keys(body, &["notebook", "icon"])?;
                let id = required_string(body, "notebook")?;
                let icon = required_string(body, "icon")?;
                if !unicode_icon(icon) {
                    return Err(Error::Invalid("仅支持 Unicode 图标"));
                }
                let b = active(tx, id)?;
                let catalog = self.book_catalog()?;
                let entry = catalog.books.iter().find(|e| e.id == b.id).ok_or(BAD)?;
                if b.workspace.is_some() {
                    book_state::config(tx, entry, "icon", &json!(icon).to_string())?;
                } else {
                    tx.execute_batch(
                        "CREATE TABLE IF NOT EXISTS renderer_book_icons(
                        book INTEGER PRIMARY KEY REFERENCES books(id),icon TEXT NOT NULL)",
                    )?;
                    tx.execute(
                        "INSERT INTO renderer_book_icons(book,icon) VALUES(?,?)
                        ON CONFLICT(book) DO UPDATE SET icon=excluded.icon",
                        (b.id, icon),
                    )?;
                }
                tx.execute(
                    "UPDATE book_flags SET version=version+1 WHERE book=?",
                    [b.id],
                )?;
                if let Some(row) = notebook_document::existing(tx, b.id, id)? {
                    self.renderer_set_icon(tx, row, icon)?;
                }
            }
            "/api/attr/setBlockAttrs" => {
                keys(body, &["id", "attrs", "ifRevision"])?;
                keys(&body["attrs"], &["icon"])?;
                let icon = required_string(&body["attrs"], "icon")?;
                let item = super::docs::doc(tx, required_string(body, "id")?)?;
                super::expect_revision(body, item.revision)?;
                self.renderer_set_icon(tx, item.row, icon)?;
            }
            _ => return Err(BAD),
        }
        Ok(Value::Null)
    }

    fn renderer_set_icon(&self, db: &Connection, row: i64, icon: &str) -> Result<()> {
        if !unicode_icon(icon) {
            return Err(Error::Invalid("仅支持 Unicode 图标"));
        }
        let mut root = raw_document(db, row)?;
        let properties = root["Properties"].as_object_mut().ok_or(BAD)?;
        if properties.get("icon").is_some_and(|v| !v.is_string()) {
            return Err(BAD);
        }
        if properties
            .get("icon")
            .and_then(Value::as_str)
            .unwrap_or_default()
            == icon
        {
            return Ok(());
        }
        if icon.is_empty() {
            properties.remove("icon");
        } else {
            properties.insert("icon".to_string(), json!(icon));
        }
        blocks::touch(&mut root, &blocks::stamp(db)?)?;
        let note = self.get(row)?;
        self.write_revision(
            row,
            note.revision,
            Draft {
                title: note.title,
                body: note.body,
            },
            Some(root.to_string()),
        )?;
        Ok(())
    }
}
