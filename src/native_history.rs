//! Import a notebook's own native .sy snapshots on explicit request. This is
//! separate from SQLite's rolling local revision history and the .sy originals.
use crate::{Error, Result, Store, api::valid, blocks, check, siyuan};
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::Path};

#[cfg(target_os = "linux")]
mod scan;
const SCOPE: Error = Error::Invalid("请选择已打开、从原工作空间导入且未加密的思源笔记本");
const STALE: Error = Error::Invalid("笔记本或当前文档已变化，请重新核对历史版本");
const INVALID: Error = Error::Invalid("历史文档格式、文件名或块 ID 无效");
const CONFLICT: Error = Error::Invalid("文档或块 ID 冲突，无法安全恢复");
#[cfg(target_os = "linux")]
const TOO_MUCH: Error = Error::Invalid("历史记录过多，请缩小日期范围（单次最多 5000 份、96 MiB）");
const OPS: [&str; 7] = [
    "clean", "update", "delete", "format", "sync", "replace", "outline",
];

pub(crate) fn init(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS native_history(
        id INTEGER PRIMARY KEY, book INTEGER NOT NULL REFERENCES books(id), path TEXT NOT NULL,
        created TEXT NOT NULL, op TEXT NOT NULL, doc TEXT NOT NULL, digest BLOB NOT NULL,
        title TEXT NOT NULL, body TEXT NOT NULL, raw TEXT NOT NULL, UNIQUE(book,path,digest));
        CREATE INDEX IF NOT EXISTS native_history_when ON native_history(book,created DESC,id DESC);
        CREATE INDEX IF NOT EXISTS native_history_doc ON native_history(book,doc,created DESC,id DESC);")?;
    Ok(())
}

#[derive(PartialEq)]
pub struct Source {
    book: i64,
    workspace: i64,
    version: i64,
    folder: String,
    full: bool,
    fingerprint: Vec<u8>,
}

#[derive(Default, Serialize, Debug)]
pub struct Report {
    pub added: usize,
    pub existing: usize,
    pub unsupported: usize,
    pub encrypted: usize,
    pub excluded: usize,
}
pub struct Batch {
    source: Source,
    files: Vec<Snapshot>,
    report: Report,
}
struct Snapshot {
    draft: crate::Draft,
    path: String,
    created: String,
    op: String,
    doc: String,
    raw: String,
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Query {
    pub note: Option<i64>,
    pub keyword: String,
    pub from: String,
    pub to: String,
    pub op: String,
    pub offset: usize,
}
#[derive(Serialize, Debug)]
pub struct Item {
    pub entry: i64,
    pub doc: String,
    pub title: String,
    pub created: String,
    pub path: String,
    pub op: String,
}
#[derive(Serialize, Debug)]
pub struct Page {
    pub items: Vec<Item>,
    pub more: bool,
}
#[derive(Serialize, Debug)]
pub struct Text {
    pub title: String,
    pub body: String,
}
#[derive(Serialize, Debug)]
pub struct Comparison {
    pub historical: Text,
    pub current: Option<Text>,
    pub note: Option<i64>,
    pub token: String,
}
fn dates(from: &str, to: &str) -> Result<()> {
    let bad = Error::Invalid("历史日期范围无效");
    for day in [from, to] {
        if !day.is_empty()
            && (day.len() != 10 || NaiveDate::parse_from_str(day, "%Y-%m-%d").is_err())
        {
            return Err(bad);
        }
    }
    if !to.is_empty() && from > to {
        return Err(bad);
    }
    Ok(())
}

fn encrypted(raw: &[u8]) -> Result<bool> {
    let text = std::str::from_utf8(raw)
        .map_err(|_| SCOPE)?
        .trim_start_matches('\u{feff}');
    crate::unique_json::check(text)?;
    let value: Value = serde_json::from_str(text).map_err(|_| SCOPE)?;
    let fields = value.as_object().ok_or(SCOPE)?;
    Ok(fields.iter().any(|(k, v)| {
        (k.eq_ignore_ascii_case("encrypted") && v != false)
            || (k.eq_ignore_ascii_case("boxCrypt") && !v.is_null())
    }))
}

fn scope(db: &Connection, book: i64) -> Result<Source> {
    let (source,config):(Source,Vec<u8>)=db.query_row(
        "SELECT b.workspace,b.source_path,f.version,o.full_import,s.root_hash,r.data
         FROM books b JOIN book_flags f ON f.book=b.id
         JOIN workspace_origins o ON o.workspace=b.workspace JOIN sync_roots s ON s.workspace=b.workspace
         JOIN resources r ON r.workspace=b.workspace AND r.path=b.source_path||'/.siyuan/conf.json'
         WHERE b.id=? AND length(r.data)<=1048576 AND length(r.data)>0",
        [book],|r|Ok((Source{book,workspace:r.get(0)?,folder:r.get(1)?,version:r.get(2)?,full:r.get(3)?,fingerprint:r.get(4)?},r.get(5)?))
    ).optional()?.ok_or(SCOPE)?;
    if !valid(&source.folder) || encrypted(&config)? {
        return Err(SCOPE);
    }
    Ok(source)
}

fn parse(raw: &str, expected: &str) -> Result<crate::Draft> {
    fn has_id(value: &Value) -> bool {
        match value {
            Value::Object(map) => map.contains_key("ID") || map.values().any(has_id),
            Value::Array(items) => items.iter().any(has_id),
            _ => false,
        }
    }
    fn walk(node: &Value, ids: &mut HashSet<String>) -> Result<()> {
        if let Some(id) = node.get("ID") {
            let id = id.as_str().filter(|id| valid(id)).ok_or(INVALID)?;
            if !ids.insert(id.into()) || node["Properties"].get("id").is_some_and(|v| v != id) {
                return Err(INVALID);
            }
        }
        // source_blocks indexes ID keys throughout the JSON tree. A key in
        // extra metadata must never create another owner or alias a real ID.
        if let Some(fields) = node.as_object() {
            if fields
                .get("Children")
                .is_some_and(|v| !v.is_array() && !v.is_null())
            {
                return Err(INVALID);
            }
            for (key, value) in fields {
                if key == "Children" {
                    if let Some(children) = value.as_array() {
                        for child in children {
                            walk(child, ids)?;
                        }
                    }
                } else if has_id(value) {
                    return Err(INVALID);
                }
            }
        }
        Ok(())
    }
    let (doc, draft) = siyuan::parse(raw)?;
    check(&draft)?;
    if doc != expected || !valid(&doc) {
        return Err(INVALID);
    }
    let root: Value =
        serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| INVALID)?;
    walk(&root, &mut HashSet::new())?;
    Ok(draft)
}

impl Source {
    pub fn read(self, path: &Path, from: &str, to: &str) -> Result<Batch> {
        dates(from, to)?;
        #[cfg(target_os = "linux")]
        return scan::read(self, path, from, to);
        #[cfg(not(target_os = "linux"))]
        {
            let _ = path;
            Err(Error::Invalid("原版历史目录读取仅支持 Linux"))
        }
    }
}

// Only use physical rows to detect hidden or ambiguous identity. Never use
// the text of a closed book, a moved document or another matching block.
fn owner(db: &Connection, scope: &Source, doc: &str) -> Result<Option<(i64, i64)>> {
    let mut stmt=db.prepare_cached(
        "SELECT id,revision,book,trash,source_id,
                json_extract(ltrim(structure,char(65279)),'$.ID'),
                NOT EXISTS(SELECT 1 FROM json_tree(ltrim(structure,char(65279)))
                           WHERE key='ID' AND type='text' GROUP BY value HAVING count(*)>1)
         FROM main.notes WHERE id IN (
          SELECT note FROM source_blocks WHERE block=?1 UNION SELECT id FROM main.notes WHERE source_id=?1)
         LIMIT 2")?;
    let mut rows = stmt.query([doc])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    if row.get::<_, i64>(2)? != scope.book
        || row.get::<_, bool>(3)?
        || row.get::<_, Option<String>>(4)?.is_some_and(|s| s != doc)
        || row.get::<_, Option<String>>(5)?.as_deref() != Some(doc)
        || !row.get::<_, bool>(6)?
    {
        return Err(CONFLICT);
    }
    let found = (row.get(0)?, row.get(1)?);
    if rows.next()?.is_some() {
        return Err(CONFLICT);
    }
    Ok(Some(found))
}

struct Plan {
    comparison: Comparison,
    revision: Option<i64>,
    raw: String,
    doc: String,
}
fn plan(db: &Connection, book: i64, entry: i64) -> Result<Plan> {
    let source = scope(db, book)?;
    let (doc, raw, digest): (String, String, Vec<u8>) = db
        .query_row(
            "SELECT doc,raw,digest FROM native_history WHERE id=? AND book=?",
            params![entry, book],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or(STALE)?;
    if doc == source.folder || Sha256::digest(raw.as_bytes())[..] != digest {
        return Err(INVALID);
    }
    let draft = parse(&raw, &doc)?;
    let current = owner(db, &source, &doc)?;
    let (note, revision) = current.unzip();
    if db.prepare_cached("SELECT 1 FROM json_tree(ltrim(?1,char(65279))) j WHERE j.key='ID' AND j.type='text' AND (
         EXISTS(SELECT 1 FROM source_blocks s WHERE s.block=j.value AND s.note IS NOT ?2)
         OR EXISTS(SELECT 1 FROM main.notes n WHERE n.source_id=j.value AND n.id IS NOT ?2)
         OR EXISTS(SELECT 1 FROM main.books b WHERE b.source_path=j.value)) LIMIT 1")?
        .exists(params![raw,note])?{return Err(CONFLICT)}
    let current = if let Some(id) = note {
        Some(db.query_row(
            "SELECT title,body FROM notes WHERE id=? AND book=? AND trash=0",
            params![id, book],
            |r| {
                Ok(Text {
                    title: r.get(0)?,
                    body: r.get(1)?,
                })
            },
        )?)
    } else {
        None
    };
    let mut hash = Sha256::new();
    hash.update(digest);
    hash.update(source.fingerprint);
    for part in [
        book,
        source.version,
        entry,
        note.unwrap_or(-1),
        revision.unwrap_or(-1),
    ] {
        hash.update(part.to_le_bytes())
    }
    let token = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, hash.finalize());
    Ok(Plan {
        revision,
        doc,
        raw,
        comparison: Comparison {
            token,
            note,
            current,
            historical: Text {
                title: draft.title,
                body: draft.body,
            },
        },
    })
}

impl Store {
    pub fn history_source(&self, book: i64) -> Result<Source> {
        scope(&self.0, book)
    }
    pub fn import_native_history(&self, mut batch: Batch) -> Result<Report> {
        let tx = rusqlite::Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let book = batch.source.book;
        if scope(&tx, book)? != batch.source {
            return Err(STALE);
        }
        for file in batch.files {
            let draft = file.draft;
            if db_foreign(&tx, book, &file.doc)? {
                batch.report.excluded += 1;
                continue;
            }
            let digest = Sha256::digest(file.raw.as_bytes());
            let changed = tx.execute(
                "INSERT INTO native_history(book,path,created,op,doc,digest,title,body,raw)
                 VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(book,path,digest) DO NOTHING",
                params![
                    book,
                    file.path,
                    file.created,
                    file.op,
                    file.doc,
                    &digest[..],
                    draft.title,
                    draft.body,
                    file.raw
                ],
            )?;
            batch.report.added += changed;
            batch.report.existing += 1 - changed;
        }
        tx.commit()?;
        Ok(batch.report)
    }

    pub fn native_history(&self, book: i64, query: Query) -> Result<Page> {
        let tx = self.0.unchecked_transaction()?;
        scope(&tx, book)?;
        dates(&query.from, &query.to)?;
        if query.offset > 1000000
            || query.keyword.len() > 1024
            || query.keyword.contains('\0')
            || (!query.op.is_empty() && !OPS.contains(&query.op.as_str()))
        {
            return Err(Error::Invalid("无效的历史筛选条件"));
        }
        let doc = if let Some(note) = query.note {
            Some(tx.query_row("SELECT json_extract(ltrim(structure,char(65279)),'$.ID') FROM notes WHERE id=? AND book=? AND trash=0",
                params![note,book],|r|r.get::<_,Option<String>>(0)).optional()?.flatten().ok_or(STALE)?)
        } else {
            None
        };
        let mut q=tx.prepare(
            "SELECT h.id,h.doc,h.title,h.created,h.path,h.op FROM native_history h
             WHERE h.book=?1 AND (?2 IS NULL OR h.doc=?2)
             AND (?3='' OR h.created>=?3) AND (?4='' OR h.created<=?4||' 23:59:59')
             AND (?5='' OR h.op=?5)
             AND (?6='' OR instr(h.doc,lower(?6)) OR instr(lower(h.title),lower(?6)) OR instr(lower(h.body),lower(?6)))
             AND NOT EXISTS(SELECT 1 FROM source_blocks s JOIN main.notes n ON n.id=s.note WHERE s.block=h.doc AND n.book<>h.book)
             AND NOT EXISTS(SELECT 1 FROM main.notes n WHERE n.source_id=h.doc AND n.book<>h.book)
             ORDER BY h.created DESC,h.id DESC LIMIT 51 OFFSET ?7")?;
        let mut items = q
            .query_map(
                params![
                    book,
                    doc,
                    query.from,
                    query.to,
                    query.op,
                    query.keyword.trim(),
                    query.offset
                ],
                |r| {
                    Ok(Item {
                        entry: r.get(0)?,
                        doc: r.get(1)?,
                        title: r.get(2)?,
                        created: r.get(3)?,
                        path: r.get(4)?,
                        op: r.get(5)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let more = items.len() > 50;
        items.truncate(50);
        Ok(Page { items, more })
    }

    pub fn compare_native_history(&self, book: i64, entry: i64) -> Result<Comparison> {
        let tx = self.0.unchecked_transaction()?;
        Ok(plan(&tx, book, entry)?.comparison)
    }

    pub fn restore_native_history(&self, book: i64, entry: i64, token: &str) -> Result<i64> {
        let tx = rusqlite::Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let Plan {
            revision,
            doc,
            raw,
            comparison,
        } = plan(&tx, book, entry)?;
        if comparison.token != token {
            return Err(STALE);
        }
        let Text { title, body } = comparison.historical;
        let id = if let Some((id, revision)) = comparison.note.zip(revision) {
            let removed = blocks::removed_ids(&tx, id, &raw)?;
            self.write_revision(id, revision, crate::Draft { title, body }, Some(raw))?;
            blocks::check_unlinked(&tx, id, &removed)?;
            id
        } else {
            // New local document. No source_path: never include it in the
            // immutable import snapshot or pretend it came from data/.
            tx.execute(
                "INSERT INTO main.notes(book,title,body,source_id,source,position)
                VALUES(?,?,?,?,?,9223372036854775807)",
                params![book, title, body, doc, raw],
            )?;
            tx.last_insert_rowid()
        };
        tx.commit()?;
        Ok(id)
    }
}

fn db_foreign(db: &Connection, book: i64, doc: &str) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM main.notes n WHERE n.book<>?1 AND n.id IN (
           SELECT note FROM source_blocks WHERE block=?2 UNION SELECT id FROM main.notes WHERE source_id=?2)")?
       .exists(params![book,doc])?)
}
