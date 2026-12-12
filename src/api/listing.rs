//! Read the current SQLite hierarchy only. Never open a caller-supplied path.
//! Locating a document and paging a directory share the same visible order.
use super::{
    bad_type, docs,
    notebook::{human_size, human_time},
    optional_bool,
    paths::{self, Book, Cache, Chain},
    refs, required, required_string, tags, valid,
};
use crate::{Error, Result, attributes::decode};
use chrono::{Local, NaiveDateTime, TimeZone};
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fmt::Write};

mod pins;
pub(super) use pins::pinned;

const UNAVAILABLE: Error = Error::Invalid("document tree item is unavailable");
const TOO_LARGE: Error = Error::Invalid("文档树过大");
const PAGE: usize = 512;
const MAX: usize = 32 * 1024 * 1024;

struct Entry {
    row: i64,
    id: String,
    key: Vec<u8>,
    position: i64,
    size: u64,
    created: i64,
    modified: i64,
    refs: Option<usize>,
    children: Option<usize>,
}

impl Entry {
    fn summary(&self, db: &Connection, book: &Book, now: i64) -> Result<Value> {
        let raw: String = db
            .prepare_cached(
                "SELECT json_extract(ltrim(structure,char(65279)),
            '$.Properties.name','$.Properties.alias','$.Properties.memo','$.Properties.bookmark',
            '$.Properties.custom-sy-subdoc-sort-mode') FROM notes WHERE id=?",
            )?
            .query_row([self.row], |r| r.get(0))?;
        let attrs: Value = serde_json::from_str(&raw).map_err(|_| paths::unavailable())?;
        let [name, alias, memo, bookmark] =
            [0, 1, 2, 3].map(|i| decode(attrs[i].as_str().unwrap_or_default()));
        let children = match self.children {
            Some(n) => n,
            None => child_count(db, book.row, self.row)?,
        };
        Ok(
            json!({"id":self.id,"name1":name,"alias":alias,"memo":memo,"bookmark":bookmark,
            "hSize":human_size(self.size),"hMtime":human(self.modified,now)?,"hCtime":human(self.created,now)?,
            "subFileCount":children,"childrenSortMode":mode(attrs[4].as_str())}),
        )
    }
}

pub(super) fn stamp(text: &str) -> Option<i64> {
    if text.len() != 14 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let date = NaiveDateTime::parse_from_str(text, "%Y%m%d%H%M%S").ok()?;
    Local
        .from_local_datetime(&date)
        .earliest()
        .map(|t| t.timestamp())
}

fn human(time: i64, now: i64) -> Result<String> {
    let date = Local.timestamp_opt(time, 0).single().ok_or(UNAVAILABLE)?;
    Ok(human_time(
        date.format("%Y-%m-%d %H:%M:%S").to_string(),
        time,
        now,
    ))
}

fn mode(text: Option<&str>) -> Option<i64> {
    text?.parse().ok().filter(|v| (0..=14).contains(v))
}

fn child_count(db: &Connection, book: i64, parent: i64) -> Result<usize> {
    Ok(db
        .prepare_cached(
            "SELECT count(*) FROM notes WHERE book=? AND parent=? AND trash=0 AND
        json_extract(ltrim(structure,char(65279)),'$.Properties.custom-hidden') IS NOT 'true'",
        )?
        .query_row((book, parent), |r| r.get(0))?)
}

fn ref_count(db: &Connection, row: i64) -> Result<usize> {
    // source_refs records only the target set per note. Re-read matching
    // sources to count distinct *blocks*, including two in the same note.
    if !db.prepare_cached("SELECT EXISTS(SELECT 1 FROM source_blocks b JOIN source_refs r ON r.target=b.block WHERE b.note=?)")?.query_row([row],|r|r.get(0))? {return Ok(0);}
    refs::tree_count(db, row)
}

struct Directory {
    row: Option<i64>,
    parent: String,
    path: String,
    sort: i64,
}

impl Directory {
    fn root(db: &Connection, book: &Book) -> Result<Self> {
        let sort: i64 = db.query_row(
            "SELECT coalesce(json_extract(CAST(coalesce(r.edited,r.data) AS TEXT),'$.sortMode'),15)
            FROM books b LEFT JOIN resources r ON r.workspace=b.workspace
            AND r.path=b.source_path||'/.siyuan/conf.json' WHERE b.id=?",
            [book.row],
            |r| r.get(0),
        )?;
        Ok(Self {
            row: None,
            parent: String::new(),
            path: "/".into(),
            sort: if sort == 15 { 6 } else { sort },
        })
    }
    fn descend(
        &mut self,
        db: &Connection,
        book: &Book,
        id: &str,
        allow_hidden: bool,
    ) -> Result<()> {
        if id == book.id || !valid(id) {
            return Err(UNAVAILABLE);
        }
        let (row, _) = paths::find(db, id, Some(book.row))?.ok_or(UNAVAILABLE)?;
        let (hidden, declared): (bool, Option<String>) = db
            .prepare_cached(
                "SELECT
            json_extract(ltrim(structure,char(65279)),'$.Properties.custom-hidden') IS 'true',
            json_extract(ltrim(structure,char(65279)),'$.Properties.custom-sy-subdoc-sort-mode')
            FROM notes WHERE id=?",
            )?
            .query_row([row], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if hidden && !allow_hidden {
            return Err(UNAVAILABLE);
        }
        self.sort = mode(declared.as_deref()).unwrap_or(self.sort);
        self.row = Some(row);
        self.parent = id.to_owned();
        self.path = self.child_path(id);
        Ok(())
    }
    fn child_path(&self, id: &str) -> String {
        let prefix = self.path.strip_suffix(".sy").unwrap_or("");
        format!("{prefix}/{id}.sy")
    }
    fn entries(&self, db: &Connection, book: &Book, show_hidden: bool) -> Result<Vec<Entry>> {
        let mut stmt=db.prepare_cached("SELECT id,title,position,octet_length(structure),
            json_extract(ltrim(structure,char(65279)),'$.ID','$.Properties.updated','$.Properties.custom-hidden',
            '$.Properties.custom-sy-title-empty')
            FROM notes WHERE book=? AND parent IS ? AND trash=0")?;
        let mut rows = stmt.query((book.row, self.row))?;
        let mut seen = HashSet::new();
        let mut bytes = 0;
        let mut entries = vec![];
        while let Some(row) = rows.next()? {
            let raw: String = row
                .get::<_, Option<String>>(4)?
                .ok_or(Error::Invalid("文档尚未生成原生 ID"))?;
            let attrs: Value = serde_json::from_str(&raw).map_err(|_| paths::unavailable())?;
            let id = attrs[0]
                .as_str()
                .filter(|id| valid(id))
                .ok_or(UNAVAILABLE)?;
            if id == book.id || (!show_hidden && attrs[2] == "true") {
                continue;
            }
            if !seen.insert(id.to_owned()) {
                return Err(paths::unavailable());
            }
            let name: String = row.get(1)?;
            bytes += name.len();
            if bytes > MAX || seen.len() > 100_000 {
                return Err(TOO_LARGE);
            }
            let title = if attrs[3] == "true" {
                "Untitled"
            } else {
                &name
            };
            let key = match self.sort {
                0 | 1 => tags::key(title.strip_suffix(".sy").unwrap_or(title), 0),
                4 | 5 => tags::key(title, 6),
                _ => vec![],
            };
            let position: i64 = row.get(2)?;
            let note = row.get(0)?;
            let created = stamp(&id[..14]).ok_or(UNAVAILABLE)?;
            entries.push(Entry {
                row: note,
                id: id.to_owned(),
                size: row.get(3)?,
                position: if position == i64::MAX { 0 } else { position },
                created,
                modified: attrs[1].as_str().and_then(stamp).unwrap_or(created),
                key,
                refs: matches!(self.sort, 7 | 8)
                    .then(|| ref_count(db, note))
                    .transpose()?,
                children: matches!(self.sort, 13 | 14)
                    .then(|| child_count(db, book.row, note))
                    .transpose()?,
            });
        }
        entries.sort_by(|a, b| {
            let order = match self.sort {
                0 | 1 => a.key.cmp(&b.key),
                2 | 3 => a.modified.cmp(&b.modified),
                4 | 5 => tags::natural(&a.key, &b.key),
                7 | 8 => a.refs.cmp(&b.refs),
                9 | 10 => a.created.cmp(&b.created),
                11 | 12 => a.size.cmp(&b.size),
                13 | 14 => a.children.cmp(&b.children),
                _ => std::cmp::Ordering::Equal,
            };
            let order = if matches!(self.sort, 1 | 3 | 5 | 8 | 10 | 12 | 14) {
                order.reverse()
            } else {
                order
            };
            order
                .then_with(|| a.position.cmp(&b.position))
                .then_with(|| b.id.cmp(&a.id))
        });
        Ok(entries)
    }
    // The Go reader uses a digest of public scope and visible ordered IDs.
    // Admin cache generations and absolute host paths never enter this token.
    fn revision(&self, book: &Book, entries: &[Entry]) -> Result<String> {
        let mut digest = Sha256::new();
        digest.update(b"publish:");
        digest.update(docs::go_json(&(
            &book.id,
            &self.parent,
            &self.path,
            self.sort,
        ))?);
        digest.update([0]);
        for e in entries {
            digest.update(e.id.as_bytes());
            digest.update([0]);
        }
        let mut out = String::with_capacity(64);
        for b in digest.finalize() {
            write!(out, "{b:02x}").unwrap();
        }
        Ok(out)
    }
    fn files(&self, db: &Connection, book: &Book, entries: &[Entry]) -> Result<Value> {
        let mut result = vec![];
        let mut bytes = 0;
        let now = Local::now().timestamp();
        let mut cache = Cache::default();
        for entry in entries {
            let chain = cache.chain(db, book, entry.row)?;
            let title = chain.last().ok_or(UNAVAILABLE)?.file_title()?;
            let mut file = entry.summary(db, book, now)?;
            bytes += file.to_string().len()
                + self.path.len()
                + title["name"].as_str().unwrap_or_default().len()
                + 256;
            if bytes > MAX {
                return Err(TOO_LARGE);
            }
            let count = match entry.refs {
                Some(n) => n,
                None => ref_count(db, entry.row)?,
            };
            if let Value::Object(fields) = &mut file {
                if let Value::Object(title) = title {
                    fields.extend(title);
                }
                fields.extend([
                    ("path".into(), json!(self.child_path(&entry.id))),
                    ("sort".into(), json!(entry.position)),
                    ("count".into(), json!(count)),
                    ("size".into(), json!(entry.size)),
                    ("mtime".into(), json!(entry.modified)),
                    ("ctime".into(), json!(entry.created)),
                    ("newFlashcardCount".into(), json!(0)),
                    ("dueFlashcardCount".into(), json!(0)),
                    ("flashcardCount".into(), json!(0)),
                ]);
            }
            result.push(file);
        }
        Ok(Value::Array(result))
    }
}

fn chain(db: &Connection, book: &Book, id: &str) -> Result<Chain> {
    if !valid(id) || id == book.id {
        return Err(UNAVAILABLE);
    }
    let (row, _) = paths::find(db, id, Some(book.row))?.ok_or(UNAVAILABLE)?;
    Cache::default().chain(db, book, row)
}

fn by_path(db: &Connection, body: &Value, id: &str) -> Result<Value> {
    let path = required_string(body, "path")?;
    if path.contains("..") {
        return Err(Error::Invalid(
            "path must not contain '..' and must be relative",
        ));
    }
    let number = |field: &str, default: i64| -> Result<i64> {
        let v = &body[field];
        if v.is_null() {
            return Ok(default);
        }
        Ok(v.as_f64().ok_or_else(|| bad_type(field, v, "float64"))? as i64)
    };
    let sort = number("sort", 256)?;
    if optional_bool(body, "flashcard")? {
        return Err(Error::Invalid("暂不支持闪卡计数"));
    }
    let limit = number("maxListCount", PAGE as i64)?;
    let hidden = optional_bool(body, "showHidden")?;
    let book = paths::notebook(db, id)?;
    let mut dir = Directory::root(db, &book)?;
    let parts = path
        .strip_suffix(".sy")
        .unwrap_or(path)
        .split('/')
        .filter(|s| !matches!(*s, "" | "."))
        .collect::<Vec<_>>();
    if let Some(leaf) = parts.last() {
        let ancestors = chain(db, &book, leaf)?;
        if !ancestors.iter().map(|m| m.id.as_str()).eq(parts) {
            return Err(UNAVAILABLE);
        }
        for m in ancestors {
            dir.descend(db, &book, &m.id, true)?;
        }
    }
    if sort != 256 {
        dir.sort = sort;
    }
    let mut entries = dir.entries(db, &book, hidden)?;
    if limit > 0 && entries.len() > limit as usize {
        if !optional_bool(body, "ignoreMaxListHint")? && !body["app"].is_null() {
            required_string(body, "app")?;
        }
        entries.truncate(limit as usize);
    }
    Ok(
        json!({"box":id,"path":path,"files":dir.files(db,&book,&entries)?,"effectiveSortMode":dir.sort}),
    )
}

pub(super) fn query(db: &Connection, path: &str, body: &Value) -> Result<Value> {
    let id = required_string(body, "notebook")?;
    if path.ends_with("/listDocsByPath") {
        return by_path(db, body, id);
    }
    let locate = path.ends_with("/locateDocTreeItem");
    let target = required_string(body, if locate { "id" } else { "parentID" })?;
    let (offset, limit, revision) = if locate {
        (0, 0, "")
    } else {
        let offset = required(body, "offset")?;
        let offset = offset
            .as_i64()
            .ok_or_else(|| bad_type("offset", offset, "int"))?;
        let limit = match &body["limit"] {
            Value::Null => PAGE as i64,
            v => v.as_i64().ok_or_else(|| bad_type("limit", v, "int"))?,
        };
        let revision = if body["revision"].is_null() {
            ""
        } else {
            required_string(body, "revision")?
        };
        if offset < 0 || !(1..=10240).contains(&limit) {
            return Err(Error::Invalid("invalid document tree range"));
        }
        (offset as usize, limit as usize, revision)
    };
    let book = paths::notebook(db, id).map_err(|e| match e {
        Error::Invalid("notebook not found" | "invalid ID argument") => UNAVAILABLE,
        _ => e,
    })?;
    let mut dir = Directory::root(db, &book)?;
    let mut steps = vec![];
    if locate || !target.is_empty() {
        for m in chain(db, &book, target)? {
            if locate {
                let entries = dir.entries(db, &book, false)?;
                let index = entries
                    .iter()
                    .position(|e| e.id == m.id)
                    .ok_or(UNAVAILABLE)?;
                steps.push(json!({"parentID":dir.parent,"path":dir.path,"id":m.id,"index":index,"total":entries.len(),
                    "effectiveSortMode":dir.sort,"revision":dir.revision(&book,&entries)?}));
            }
            dir.descend(db, &book, &m.id, false)?;
        }
    }
    if locate {
        return Ok(json!({"box":id,"id":target,"steps":steps}));
    }
    let entries = dir.entries(db, &book, false)?;
    let current = dir.revision(&book, &entries)?;
    let stale = !revision.is_empty() && revision != current;
    let offset = offset.min(entries.len());
    let files = if stale {
        json!([])
    } else {
        dir.files(
            db,
            &book,
            &entries[offset..(offset + limit).min(entries.len())],
        )?
    };
    Ok(
        json!({"box":id,"parentID":target,"path":dir.path,"files":files,"total":entries.len(),
        "offset":offset,"limit":limit,"effectiveSortMode":dir.sort,"revision":current,"stale":stale}),
    )
}

// Use the exact same visible and hidden ranks as the renderer. Refuse to
// remove or silently override a configured title/date/etc. sort.
pub(super) fn manual_siblings(
    db: &Connection,
    book: &Book,
    parent: Option<i64>,
) -> Result<(String, Vec<i64>)> {
    let mut dir = Directory::root(db, book)?;
    if let Some(row) = parent {
        for part in Cache::default().chain(db, book, row)? {
            dir.descend(db, book, &part.id, false)?;
        }
    }
    if dir.sort != 6 {
        return Err(Error::Invalid("请先将目标目录改为手动排序"));
    }
    let rows = dir
        .entries(db, book, true)?
        .into_iter()
        .map(|e| e.row)
        .collect();
    Ok((dir.path, rows))
}

pub(super) fn child_mode(db: &Connection, book: &Book, row: i64) -> Result<i64> {
    let mut dir = Directory::root(db, book)?;
    for part in Cache::default().chain(db, book, row)? {
        dir.descend(db, book, &part.id, false)?;
    }
    Ok(dir.sort)
}
