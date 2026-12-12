//! Explicit write capability, separate from Store::api and all MCP routes.
//! The immediate transaction covers address resolution, comparison and mutation.
//! See docs/write-api.md for the intentionally smaller supported request shapes.
use super::{INVALID_ID, NOT_FOUND, required_string, valid};
use crate::{Error, Result, Store, book_state::Change};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{Value, json};

mod attrs;
mod blocks;
mod docs;
pub(crate) mod markdown;
mod renderer_books;
pub(crate) mod renderer_nav;
mod replace;
mod tags;
mod transactions;

pub const ROUTES: &[&str] = &[
    "/api/block/updateBlock",
    "/api/block/insertBlock",
    "/api/block/appendBlock",
    "/api/block/prependBlock",
    "/api/notebook/createNotebook",
    "/api/notebook/renameNotebook",
    "/api/notebook/openNotebook",
    "/api/notebook/closeNotebook",
    "/api/notebook/reorder",
    "/api/notebook/changeSortNotebook",
    "/api/filetree/createDocWithMd",
    "/api/filetree/renameDocByID",
    "/api/filetree/renameDoc",
    "/api/filetree/moveDocsByID",
    "/api/filetree/moveDocs",
    "/api/filetree/removeDocByID",
    "/api/filetree/removeDoc",
    "/api/attr/setBlockAttrs",
    "/api/attr/batchSetBlockAttrs",
    "/api/bookmark/renameBookmark",
    "/api/bookmark/removeBookmark",
    "/api/tag/renameTag",
    "/api/tag/removeTag",
    "/api/tag/reorderTag",
    "/api/tag/batchRemoveTag",
    "/api/tag/previewTagRemoval",
    "/api/tag/removeTagWithCollections",
    "/api/search/findReplace",
];

const MAX_BODY: usize = 65536;
const BAD: Error = Error::Invalid("写入请求格式无效或包含不支持的参数");
const INACTIVE: Error = Error::Invalid("笔记本不存在、已关闭或已移入回收站");
const DUPLICATE: Error = Error::Invalid("存在重复 ID，无法唯一定位写入目标");
const SCOPE: Error = Error::Invalid("不能跨工作空间写入");

pub fn parse_body(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > MAX_BODY {
        return Err(BAD);
    }
    let raw = std::str::from_utf8(bytes).map_err(|_| BAD)?;
    crate::unique_json::check(raw).map_err(|_| BAD)?;
    let body: Value = serde_json::from_str(raw).map_err(|_| BAD)?;
    if !body.is_object() {
        return Err(BAD);
    }
    Ok(body)
}

fn keys(body: &Value, allowed: &[&str]) -> Result<()> {
    if !body
        .as_object()
        .is_some_and(|m| m.keys().all(|k| allowed.contains(&k.as_str())))
    {
        return Err(BAD);
    }
    Ok(())
}

fn native(id: &str) -> Result<&str> {
    valid(id).then_some(id).ok_or(INVALID_ID)
}

fn expect_revision(body: &Value, revision: i64) -> Result<()> {
    if let Some(v) = body.get("ifRevision")
        && v.as_i64() != Some(revision)
    {
        return Err(Error::Conflict);
    }
    Ok(())
}

#[derive(Debug)]
struct Book {
    id: i64,
    name: String,
    workspace: Option<i64>,
    closed: bool,
}

fn book(db: &Connection, folder: &str) -> Result<Book> {
    let mut query = db.prepare_cached(
        "SELECT b.id,b.name,b.workspace,f.closed,f.trashed
        FROM main.books b JOIN book_flags f ON f.book=b.id WHERE b.source_path=? LIMIT 2",
    )?;
    let mut rows = query.query([native(folder)?])?;
    let row = rows.next()?.ok_or(INACTIVE)?;
    let found = Book {
        id: row.get(0)?,
        name: row.get(1)?,
        workspace: row.get(2)?,
        closed: row.get(3)?,
    };
    let trashed: bool = row.get(4)?;
    if rows.next()?.is_some() {
        return Err(DUPLICATE);
    }
    if trashed {
        return Err(INACTIVE);
    }
    Ok(found)
}
fn active(db: &Connection, folder: &str) -> Result<Book> {
    let entry = book(db, folder)?;
    if entry.closed {
        return Err(INACTIVE);
    }
    Ok(entry)
}

struct Target {
    row: i64,
    book: Book,
    parent: Option<i64>,
    revision: i64,
    root: String,
    title: String,
}

// Look for ambiguity before hiding trashed/closed owners. A stale identifier
// must never silently retarget another workspace when a book is closed.
fn owner(db: &Connection, id: &str) -> Result<i64> {
    let mut q = db.prepare_cached("SELECT note FROM source_blocks WHERE block=? LIMIT 2")?;
    let mut rows = q.query([native(id)?])?;
    let row: i64 = rows.next()?.ok_or(NOT_FOUND)?.get(0)?;
    if rows.next()?.is_some() {
        return Err(DUPLICATE);
    }
    Ok(row)
}

fn target(db: &Connection, id: &str) -> Result<Target> {
    load_target(db, owner(db, id)?)
}

fn load_target(db: &Connection, row: i64) -> Result<Target> {
    let (folder,parent,revision,root,title):(String,Option<i64>,i64,String,String)=db.query_row(
        "SELECT b.source_path,n.parent,n.revision,json_extract(ltrim(n.structure,char(65279)),'$.ID'),n.title
         FROM notes n JOIN books b ON n.book=b.id WHERE n.id=? AND n.trash=0",
         [row],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))
    ).optional()?.ok_or(NOT_FOUND)?;
    native(&root)?;
    let book = active(db, &folder)?;
    Ok(Target {
        row,
        book,
        parent,
        revision,
        root,
        title,
    })
}

fn raw_document(db: &Connection, row: i64) -> Result<Value> {
    let raw: String = db.query_row(
        "SELECT structure FROM notes WHERE id=? AND trash=0",
        [row],
        |r| r.get(0),
    )?;
    crate::unique_json::check(&raw)?;
    let root: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| BAD)?;
    if root["Type"] != "NodeDocument" {
        return Err(BAD);
    }
    Ok(root)
}

impl Store {
    /// An explicit write-only dispatcher. Read routes never fall through here.
    pub fn write_api(&self, path: &str, body: &Value) -> Value {
        let result = (|| -> Result<Value> {
            if !ROUTES.contains(&path) {
                return Err(Error::Invalid("不支持此写入接口"));
            }
            if self.0.is_readonly("main")? {
                return Err(Error::Invalid("数据库为只读"));
            }
            if !body.is_object() || serde_json::to_vec(body).map_err(|_| BAD)?.len() > MAX_BODY {
                return Err(BAD);
            }
            let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
            let data = if path.starts_with("/api/block/") {
                blocks::write(self, &tx, path, body)?
            } else if path.starts_with("/api/notebook/") {
                self.write_notebook(&tx, path, body)?
            } else if path.starts_with("/api/filetree/") {
                docs::write(self, &tx, path, body)?
            } else if path == "/api/search/findReplace" {
                replace::write(self, &tx, body)?
            } else if path.starts_with("/api/tag/") {
                tags::write(self, &tx, path, body)?
            } else {
                attrs::write(self, &tx, path, body)?
            };
            tx.commit()?;
            Ok(data)
        })();
        match result {
            Ok(data) => json!({"code":0,"msg":"","data":data}),
            Err(Error::Api { code, msg, data }) => json!({"code":code,"msg":msg,"data":data}),
            Err(e) => {
                let msg = match e {
                    Error::Conflict => "内容已变化，请刷新后重试",
                    Error::Invalid(message) => message,
                    _ => "数据库写入失败",
                };
                json!({"code":-1,"msg":msg,"data":null})
            }
        }
    }

    fn write_order(&self, tx: &Transaction<'_>, body: &Value, relative: bool) -> Result<Value> {
        let (requested, anchor) = if relative {
            keys(body, &["sourceIDs", "targetID", "position"])?;
            let after = match required_string(body, "position")? {
                "before" => false,
                "after" => true,
                _ => return Err(BAD),
            };
            (
                super::string_array(body, "sourceIDs", true)?,
                Some((active(tx, required_string(body, "targetID")?)?, after)),
            )
        } else {
            keys(body, &["notebooks"])?;
            (super::string_array(body, "notebooks", true)?, None)
        };
        let mut selected = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for id in requested {
            let b = active(tx, id)?;
            if !seen.insert(b.id) {
                return Err(DUPLICATE);
            }
            selected.push(b);
        }
        let scope = selected.first().ok_or(BAD)?.workspace;
        if selected.iter().any(|b| b.workspace != scope) {
            return Err(SCOPE);
        }
        let catalog = self.book_catalog()?;
        let mut items = crate::book_state::ordered(&catalog.books, scope);
        let before: Vec<_> = items.iter().map(|e| e.id).collect();
        let ordered = selected
            .iter()
            .map(|book| {
                items
                    .iter()
                    .copied()
                    .find(|e| e.id == book.id)
                    .ok_or(INACTIVE)
            })
            .collect::<Result<Vec<_>>>()?;
        if let Some((anchor, after)) = anchor {
            if anchor.workspace != scope {
                return Err(SCOPE);
            }
            if seen.contains(&anchor.id) {
                return Err(BAD);
            }
            items.retain(|e| !seen.contains(&e.id));
            let pos = items
                .iter()
                .position(|e| e.id == anchor.id)
                .ok_or(INACTIVE)?
                + usize::from(after);
            items.splice(pos..pos, ordered);
        } else {
            // changeSortNotebook replaces only the requested slots. Preserve
            // both the order and positions of all other notebooks.
            for (slot, entry) in items
                .iter_mut()
                .filter(|e| seen.contains(&e.id))
                .zip(ordered)
            {
                *slot = entry;
            }
        }
        let changed = items.iter().map(|e| e.id).ne(before);
        if changed {
            crate::book_state::save_order(tx, items)?;
        }
        Ok(if relative {
            json!({"changed":changed})
        } else {
            Value::Null
        })
    }

    fn write_notebook(&self, tx: &Transaction<'_>, path: &str, body: &Value) -> Result<Value> {
        if matches!(
            path,
            "/api/notebook/reorder" | "/api/notebook/changeSortNotebook"
        ) {
            return self.write_order(tx, body, path.ends_with("/reorder"));
        }
        if path == "/api/notebook/createNotebook" {
            keys(body, &["name", "workspaceNotebook"])?;
            let workspace = if body.get("workspaceNotebook").is_some() {
                Some(
                    active(tx, required_string(body, "workspaceNotebook")?)?
                        .workspace
                        .ok_or(SCOPE)?,
                )
            } else {
                None
            };
            let id = Self::insert_book_in(tx, workspace, required_string(body, "name")?)?;
            let folder: String =
                tx.query_row("SELECT source_path FROM books WHERE id=?", [id], |r| {
                    r.get(0)
                })?;
            let mut result = super::notebooks(tx, &json!({}))?;
            let created = result["notebooks"]
                .as_array_mut()
                .and_then(|a| a.iter_mut().find(|row| row["id"] == folder))
                .ok_or(BAD)?
                .take();
            return Ok(json!({"notebook":created}));
        }
        let b = book(tx, required_string(body, "notebook")?)?;
        if body.get("ifName").is_some() && required_string(body, "ifName")? != b.name {
            return Err(Error::Conflict);
        }
        if path == "/api/notebook/renameNotebook" {
            keys(body, &["notebook", "name", "ifName"])?;
            if b.closed {
                return Err(INACTIVE);
            }
            self.rename_book_in(tx, b.id, &b.name, required_string(body, "name")?)?;
        } else {
            keys(body, &["notebook", "ifName"])?;
            let close = path == "/api/notebook/closeNotebook";
            if b.closed != close {
                self.change_book_in(
                    tx,
                    b.id,
                    &self.book_catalog()?.stamp,
                    if close { Change::Close } else { Change::Open },
                )?;
            }
        }
        Ok(Value::Null)
    }
}
