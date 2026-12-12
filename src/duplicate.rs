//! Same-notebook copies. A preview owns no document bodies or editor state.
mod assets;
mod rewrite;
use crate::{Draft, Error, Result, Store, blocks, check, siyuan};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Serialize;
use serde_json::Value;
use sha2_10::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Serialize)]
pub struct DuplicatePreview {
    pub token: String,
    pub count: usize,
    pub title: String,
    pub book: String,
    pub attachments: usize,
    pub bytes: i64,
}
struct Entry {
    id: i64,
    revision: i64,
    parent: Option<i64>,
    structured: bool,
    files: Vec<assets::File>,
}
struct Plan {
    preview: DuplicatePreview,
    entries: Vec<Entry>,
    siblings: Vec<i64>,
    book: i64,
    workspace: Option<i64>,
}

const INVALID: Error = Error::Invalid("文档层级异常、过深或含不可见的父文档");
const LARGE: Error = Error::Invalid("一次最多复制 2048 篇文档、64 MiB 内容和 10 万个块");
fn plan(store: &Store, id: i64, revision: i64, tree: bool) -> Result<Plan> {
    let db = &store.0;
    let (book, name, workspace, version, title, parent): (
        i64,
        String,
        Option<i64>,
        i64,
        String,
        Option<i64>,
    ) = db
        .query_row(
            "SELECT n.book,b.name,b.workspace,coalesce(f.version,0),n.title,n.parent FROM notes n
         JOIN books b ON b.id=n.book LEFT JOIN book_flags f ON f.book=b.id
         WHERE n.id=? AND n.revision=? AND n.trash=0",
            params![id, revision],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()?
        .ok_or(Error::Conflict)?;
    if tree && crate::notebook::document_book(db, id)?.is_some() {
        return Err(Error::Invalid("笔记本同 ID 文档仅支持单篇复制"));
    }
    let mut token = Sha256::new();
    token.update(format!(
        "copy-1/{id}/{revision}/{tree}/{book}/{workspace:?}/{version}/{name:?}"
    ));
    if workspace.is_some() {
        let path: String = db.query_row(
            "SELECT source_path||'/.siyuan/sort.json' FROM books WHERE id=?",
            [book],
            |r| r.get(0),
        )?;
        // Do not commit an ordering overlay that could not be exported.
        source_order(db, book, &path)?;
    }
    let mut ancestors = HashSet::new();
    let mut cursor = parent;
    while let Some(p) = cursor {
        if p == id || !ancestors.insert(p) || ancestors.len() > 128 {
            return Err(INVALID);
        }
        let (up, rev): (Option<i64>, i64) = db
            .query_row(
                "SELECT parent,revision FROM notes WHERE id=? AND book=? AND trash=0",
                params![p, book],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(INVALID)?;
        token.update(format!("a{p}/{rev}"));
        cursor = up;
    }
    let mut siblings = Vec::new();
    let mut q = db.prepare(
        "SELECT id,position,revision FROM notes WHERE book=? AND parent IS ? AND trash=0
         ORDER BY position,title,id LIMIT 100001",
    )?;
    let mut rows = q.query(params![book, parent])?;
    while let Some(row) = rows.next()? {
        let (key, rank, rev): (i64, i64, i64) = (row.get(0)?, row.get(1)?, row.get(2)?);
        token.update(format!("s{key}/{rank}/{rev}"));
        siblings.push(key);
    }
    if siblings.len() > 100000 {
        return Err(Error::Invalid("同级文档超过 10 万篇，无法调整排序"));
    }
    let mut entries = Vec::new();
    let mut size = 0;
    let mut bytes = 0;
    let mut attachments = 0;
    let mut ids = HashSet::new();
    let mut branch=db.prepare(
        "WITH RECURSIVE branch(id,depth) AS (
         SELECT ?1,0 UNION ALL SELECT n.id,t.depth+1 FROM main.notes n JOIN branch t ON t.id=n.parent
          WHERE ?2 AND n.trash=0 AND t.depth<=128 LIMIT 2049)
        SELECT n.id,n.book,n.revision,n.parent,n.position,n.structure IS NOT NULL,n.source_id IS NOT NULL,
        length(CAST(coalesce(n.structure,n.body) AS BLOB)),t.depth,n.source_path
        FROM branch t JOIN main.notes n ON n.id=t.id ORDER BY t.depth,n.parent,n.position,n.title,n.id",
    )?;
    let mut rows = branch.query(params![id, tree])?;
    while let Some(row) = rows.next()? {
        let (id, revision, parent, position, structured, imported, depth, path): (
            i64,
            i64,
            Option<i64>,
            i64,
            bool,
            bool,
            usize,
            Option<String>,
        ) = (
            row.get(0)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
            row.get(5)?,
            row.get(6)?,
            row.get(8)?,
            row.get(9)?,
        );
        if row.get::<_, i64>(1)? != book || !ids.insert(id) || depth + ancestors.len() > 128 {
            return Err(INVALID);
        }
        size += row.get::<_, i64>(7)?;
        if entries.len() >= 2048 || size > 64 * 1024 * 1024 {
            return Err(LARGE);
        }
        if !structured && imported {
            return Err(Error::Invalid("旧版文档尚未建立原始块结构，请先检查文档"));
        }
        token.update(format!(
            "d{id}/{revision}/{parent:?}/{position}/{structured}/{path:?}"
        ));
        let files = assets::files(db, id, workspace, path.as_deref(), &mut token)?;
        attachments += files.len();
        bytes += files.iter().map(|f| f.bytes).sum::<i64>();
        if bytes > 128 * 1024 * 1024 || attachments > 4096 {
            return Err(Error::Invalid("文档专属附件超过 4096 项或 128 MiB"));
        }
        entries.push(Entry {
            id,
            revision,
            parent,
            structured,
            files,
        });
    }
    let preview = DuplicatePreview {
        token: format!("{:x}", token.finalize()),
        count: entries.len(),
        title,
        book: name,
        attachments,
        bytes,
    };
    Ok(Plan {
        preview,
        entries,
        siblings,
        book,
        workspace,
    })
}
impl Store {
    pub fn preview_duplicate(
        &self,
        id: i64,
        revision: i64,
        tree: bool,
    ) -> Result<DuplicatePreview> {
        let _tx = self.0.unchecked_transaction()?;
        Ok(plan(self, id, revision, tree)?.preview)
    }
    pub fn duplicate(&self, id: i64, revision: i64, tree: bool, token: &str) -> Result<i64> {
        let db = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let plan = plan(self, id, revision, tree)?;
        if token != plan.preview.token {
            return Err(Error::Conflict);
        }
        let now = blocks::stamp(&db)?;
        let suffix: String = db.query_row(
            "SELECT strftime(' (Duplicated %Y-%m-%d %H:%M:%S)','now','localtime')",
            [],
            |r| r.get(0),
        )?;
        let mut ids = rewrite::Ids::new(&db, &now, &plan)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS copy_ranks(note INTEGER PRIMARY KEY REFERENCES notes(id) ON DELETE CASCADE)",
        )?;
        let mut root_rank = 0;
        {
            let mut update =
                db.prepare("UPDATE main.notes SET position=? WHERE id=? AND position<>?1")?;
            let mut record = db.prepare("INSERT OR IGNORE INTO copy_ranks(note) VALUES(?)")?;
            for (i, &sibling) in plan.siblings.iter().enumerate() {
                let rank = i as i64 + 1 + i64::from(root_rank != 0);
                update.execute(params![rank, sibling])?;
                record.execute([sibling])?;
                if sibling == id {
                    root_rank = rank + 1;
                }
            }
        }
        if root_rank == 0 {
            return Err(INVALID);
        }
        let mut parents = HashMap::new();
        let mut ranks = HashMap::<i64, i64>::new();
        for mut entry in plan.entries {
            let root_copy = entry.id == id;
            let (parent, rank) = if root_copy {
                (entry.parent, root_rank)
            } else {
                let key = entry.parent.ok_or(INVALID)?;
                let rank = ranks.entry(key).or_default();
                *rank += 1;
                (Some(*parents.get(&key).ok_or(INVALID)?), *rank)
            };
            let mut note = self.get(entry.id)?;
            let suffix = if root_copy && !note.title.is_empty() {
                suffix.as_str()
            } else {
                ""
            };
            let (draft, raw) = if entry.structured {
                let mut doc = self.read_document(entry.id, entry.revision, false)?;
                ids.rewrite(&mut doc, &note.title, suffix, tree)?;
                if note.notebook_document {
                    doc["Properties"]
                        .as_object_mut()
                        .ok_or(INVALID)?
                        .remove("custom-hidden");
                }
                assets::replace(&mut doc, &mut entry.files)?;
                let raw = doc.to_string();
                let (_, draft) = siyuan::parse(&raw)?;
                (draft, Some(raw))
            } else {
                note.title.push_str(suffix);
                (
                    Draft {
                        title: note.title,
                        body: note.body,
                    },
                    None,
                )
            };
            check(&draft)?;
            db.execute(
                "INSERT INTO main.notes(book,parent,position,title,body) VALUES(?,?,?,?,?)",
                params![plan.book, parent, rank, draft.title, draft.body],
            )?;
            let dest = db.last_insert_rowid();
            if let Some(raw) = raw {
                db.execute(
                    "UPDATE main.notes SET structure=? WHERE id=?",
                    params![raw, dest],
                )?;
                ids.verify(dest)?;
                assets::copy(&db, &entry.files, dest)?;
            }
            db.execute("INSERT INTO copy_ranks(note) VALUES(?)", [dest])?;
            parents.insert(entry.id, dest);
        }
        ids.finish()?;
        let new = parents[&id];
        db.commit()?;
        Ok(new)
    }
}

// Only overlay changed ranks on a current export. The original sort.json
// and the snapshot export remain byte-for-byte untouched.
pub(crate) fn order<'a>(
    db: &Connection,
    book: i64,
    path: &str,
    keys: impl Fn(i64) -> Option<&'a str>,
) -> Result<Option<Vec<u8>>> {
    if !db.table_exists(None, "copy_ranks")? {
        return Ok(None);
    }
    let mut ranks = db.prepare(
        "SELECT n.id,n.position FROM main.notes n JOIN copy_ranks r ON n.id=r.note
         WHERE n.book=? AND n.trash=0",
    )?;
    let mut rows = ranks.query([book])?;
    let mut order = None;
    while let Some(r) = rows.next()? {
        if order.is_none() {
            let obj = source_order(db, book, path)?;
            order = Some(obj);
        }
        let key = keys(r.get(0)?).ok_or(INVALID)?;
        if let Some(ref mut map) = order {
            map[key] = Value::from(r.get::<_, i64>(1)?)
        }
    }
    Ok(order.map(|obj| obj.to_string().into_bytes()))
}

pub(crate) fn source_order(db: &Connection, book: i64, path: &str) -> Result<Value> {
    let source: Option<Vec<u8>> = db
        .query_row(
            "SELECT coalesce(r.edited,r.data) FROM current_resources r JOIN main.books b
         ON b.workspace=r.workspace WHERE b.id=? AND r.path=?",
            params![book, path],
            |r| r.get(0),
        )
        .optional()?;
    let mut obj = serde_json::json!({});
    if let Some(data) = source {
        let err = || Error::Invalid("原始文档排序格式不受支持");
        let raw = std::str::from_utf8(&data)
            .map_err(|_| err())?
            .trim_start_matches('\u{feff}');
        crate::unique_json::check(raw)?;
        obj = serde_json::from_str(raw).map_err(|_| err())?;
        if obj
            .as_object()
            .is_none_or(|m| m.values().any(|v| !v.is_i64()))
        {
            return Err(err());
        }
    }
    Ok(obj)
}
