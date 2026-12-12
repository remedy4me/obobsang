//! Resolve paths against the current hierarchy. Imported source_path is
//! immutable and becomes stale after a local move.
use super::{INVALID_ID, NOT_FOUND, valid};
use crate::{Error, Result};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

const LIMIT: usize = 32 * 1024 * 1024;
const LARGE: Error = Error::Invalid("返回路径过多或过长");
pub(super) fn unavailable() -> Error {
    Error::Api {
        code: -1,
        msg: "document metadata is not ready".into(),
        data: json!({"reason":"indexUnavailable"}),
    }
}

pub(super) struct Book {
    pub(super) row: i64,
    pub(super) id: String,
    pub(super) name: String,
}

pub(super) fn notebook(db: &Connection, id: &str) -> Result<Book> {
    if !valid(id) {
        return Err(INVALID_ID);
    }
    let mut stmt = db.prepare_cached(
        "SELECT b.id,b.name,coalesce(json_extract(CAST(coalesce(r.edited,r.data) AS TEXT),'$.closed'),0)
         FROM books b LEFT JOIN resources r ON r.workspace=b.workspace
         AND r.path=b.source_path||'/.siyuan/conf.json'
         WHERE b.source_path=? LIMIT 2",
    )?;
    let mut rows = stmt.query([id])?;
    let row = rows.next()?.ok_or(Error::Invalid("notebook not found"))?;
    let book = Book {
        row: row.get(0)?,
        id: id.into(),
        name: row.get(1)?,
    };
    let closed: bool = row.get(2)?;
    if rows.next()?.is_some() {
        return Err(Error::Invalid("存在重复笔记本 ID"));
    }
    if closed {
        return Err(Error::Invalid("notebook closed"));
    }
    Ok(book)
}

// Struct order is part of Go's JSON digest, unlike the field order of Value.
#[derive(Serialize)]
struct Title {
    format: &'static str,
    text: String,
    empty: bool,
}
pub(super) struct Meta {
    pub(super) id: String,
    parent: Option<i64>,
    title: Title,
    spec: String,
    icon: String,
    rich: Value,
}
impl Meta {
    pub(super) fn file_title(&self) -> Result<Value> {
        let revision = if self.rich.is_null() {
            super::docs::revision(&self.title)?
        } else {
            super::docs::rich_revision(&self.rich)?
        };
        let mut file = json!({"name":self.title.text,"titleFormat":self.title.format,"titleRevision":revision,
            "icon":super::docs::icon(&self.icon)});
        if self.title.empty {
            file["titleEmpty"] = json!(true);
        }
        Ok(file)
    }
}
pub(super) type Chain = Vec<Rc<Meta>>;
#[derive(Default)]
pub(super) struct Cache {
    items: HashMap<(i64, i64), Rc<Meta>>,
    size: usize,
}

impl Cache {
    pub(super) fn chain(&mut self, db: &Connection, book: &Book, leaf: i64) -> Result<Chain> {
        let mut chain = Vec::new();
        let mut cursor = Some(leaf);
        let mut stmt = db.prepare_cached(
            "SELECT n.title,p.id,n.book,
             json_extract(ltrim(n.structure,char(65279)),'$.ID','$.Spec',
                '$.Properties.custom-sy-title-empty','$.Properties.icon','$.DocumentTitle')
             FROM notes n LEFT JOIN notes p ON p.id=n.parent AND p.trash=0
             WHERE n.id=? AND n.trash=0",
        )?;
        while let Some(row) = cursor {
            if chain.len() > 128 {
                return Err(unavailable());
            }
            if let Some(meta) = self.items.get(&(book.row, row)) {
                cursor = meta.parent;
                chain.push(meta.clone());
                continue;
            }
            let (title, parent, owner, raw): (String, Option<i64>, i64, Option<String>) = stmt
                .query_row([row], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .optional()?
                .ok_or_else(unavailable)?;
            if owner != book.row {
                return Err(unavailable());
            }
            let raw = raw.ok_or(Error::Invalid("文档尚未生成原生 ID"))?;
            self.size += title.len() + raw.len();
            if self.size > LIMIT {
                return Err(LARGE);
            }
            let mut fields: Value = serde_json::from_str(&raw).map_err(|_| unavailable())?;
            let id = fields[0]
                .as_str()
                .filter(|s| valid(s))
                .ok_or_else(unavailable)?
                .to_owned();
            let spec =
                crate::siyuan::title_spec(fields[1].as_str().ok_or_else(unavailable)?, &title)
                    .to_owned();
            let rich = fields[4].take();
            let (format, empty) = if rich.is_null() {
                ("plain", fields[2] == "true")
            } else {
                let nodes: Vec<serde::de::IgnoredAny> =
                    serde_json::from_str(rich["content"].as_str().ok_or_else(unavailable)?)
                        .map_err(|_| unavailable())?;
                ("inline-ast", nodes.is_empty())
            };
            let meta = Rc::new(Meta {
                id,
                parent,
                title: Title {
                    format,
                    text: title,
                    empty,
                },
                spec,
                icon: fields[3]
                    .as_str()
                    .map(crate::attributes::decode)
                    .unwrap_or_default(),
                rich,
            });
            self.items.insert((book.row, row), meta.clone());
            chain.push(meta);
            cursor = parent;
        }
        chain.reverse();
        Ok(chain)
    }
}

// Restrict by notebook before deciding that an ID is ambiguous. A block
// lookup (batch HPaths) may match a descendant, a document lookup may not.
pub(super) fn find(db: &Connection, id: &str, book: Option<i64>) -> Result<Option<(i64, String)>> {
    let mut stmt = db.prepare_cached(
        "SELECT n.id,b.source_path FROM source_blocks s
         CROSS JOIN notes n ON n.id=s.note
         CROSS JOIN books b ON b.id=n.book
         WHERE s.block=?1 AND n.trash=0 AND (?2 IS NULL OR
           (n.book=?2 AND coalesce(n.source_id,json_extract(ltrim(n.structure,char(65279)),'$.ID'))=?1))
         LIMIT 2",
    )?;
    let mut rows = stmt.query((id, book))?;
    let Some(r) = rows.next()? else {
        return Ok(None);
    };
    let found = (r.get(0)?, r.get(1)?);
    if rows.next()?.is_some() {
        return Err(Error::Invalid("存在重复块 ID"));
    }
    Ok(Some(found))
}

pub(super) fn human(chain: &Chain) -> String {
    let mut path = String::new();
    for meta in chain {
        path.push('/');
        path.push_str(&meta.title.text);
    }
    path
}

pub(super) fn physical(chain: &Chain) -> String {
    let mut path = String::new();
    for meta in chain {
        path.push('/');
        path.push_str(&meta.id);
    }
    path.push_str(".sy");
    path
}

fn batch(db: &Connection, body: &Value) -> Result<Value> {
    let paths = body["paths"]
        .as_array()
        .ok_or(Error::Invalid("Field [paths] should be of type [Array]"))?;
    if paths.len() > 500 {
        return Err(LARGE);
    }
    let mut seen = HashSet::new();
    let mut books = HashMap::new();
    let mut cache = Cache::default();
    let mut total = 0;
    let mut result = vec![];
    for p in paths {
        let p = p.as_str().ok_or(Error::Invalid("invalid path"))?;
        let base = p
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("");
        let id = base.strip_suffix(".sy").unwrap_or(base);
        if !valid(id) {
            continue;
        }
        let Some((row, key)) = find(db, id, None)? else {
            continue;
        };
        if !seen.insert(row) {
            continue;
        }
        let book = match books.entry(key) {
            std::collections::hash_map::Entry::Vacant(e) => {
                let b = notebook(db, e.key())?;
                e.insert(b)
            }
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
        };
        let chain = cache.chain(db, book, row)?;
        let full = format!("{}{}", book.name, human(&chain));
        total += full.len();
        if total > LIMIT {
            return Err(LARGE);
        }
        result.push(full);
    }
    Ok(if result.is_empty() {
        Value::Null
    } else {
        json!(result)
    })
}

fn legacy(db: &Connection, book: &Book, path: &str) -> Result<Value> {
    // Match whole display prefixes, not split('/') components: the title
    // "A/B" competes with a child B under A and must be reported separately.
    let mut stmt = db.prepare_cached(
        "WITH RECURSIVE walk(id,hpath,depth) AS (
          SELECT n.id,'/'||n.title,0 FROM notes n
          LEFT JOIN notes p ON p.id=n.parent AND p.trash=0
          WHERE n.book=?1 AND n.trash=0 AND p.id IS NULL
            AND substr(?2||'/',1,length(n.title)+2)='/'||n.title||'/'
          UNION ALL
          SELECT n.id,w.hpath||'/'||n.title,w.depth+1 FROM walk w
          CROSS JOIN notes n INDEXED BY tree_order ON n.book=?1 AND n.parent=w.id AND n.trash=0
          WHERE w.depth<128 AND substr(?2||'/',length(w.hpath)+1,length(n.title)+2)='/'||n.title||'/'
        ) SELECT id FROM walk WHERE hpath=?2 LIMIT 501",
    )?;
    let path = path
        .replace('\u{a0}', " ")
        .replace(['\u{200b}', '\u{200c}', '\u{200d}', '\u{feff}'], "");
    let mut rows = stmt.query((book.row, path))?;
    let mut clean = Vec::new();
    let mut unsupported = Vec::new();
    let mut cache = Cache::default();
    while let Some(row) = rows.next()? {
        if clean.len() + unsupported.len() >= 500 {
            return Err(LARGE);
        }
        let chain = cache.chain(db, book, row.get(0)?)?;
        let id = chain.last().ok_or_else(unavailable)?.id.clone();
        if chain
            .iter()
            .any(|m| m.title.empty || m.title.text.is_empty() || m.title.text.contains('/'))
        {
            unsupported.push(id);
        } else {
            clean.push(id)
        }
    }
    clean.sort();
    if unsupported.is_empty() {
        return Ok(json!(clean));
    }
    unsupported.sort();
    let mut data = json!({"reason":"legacyPathUnsupported","unsupportedIDs":unsupported});
    let msg = if clean.is_empty() {
        "legacy document paths are unsupported; use structured document addressing"
    } else {
        data["reason"] = json!("pathAmbiguous");
        data["cleanIDs"] = json!(clean);
        "document path is ambiguous; use a document ID or resolveDocPath"
    };
    Err(Error::Api {
        code: -1,
        msg: msg.into(),
        data,
    })
}

pub(super) fn document(book: &Book, chain: &Chain) -> Result<Value> {
    let leaf = chain.last().ok_or_else(unavailable)?;
    let mut path = String::new();
    let mut hashes = Vec::new();
    let mut segments = vec![];
    for m in chain {
        path.push('/');
        path.push_str(&m.id);
        let file = format!("{path}.sy");
        let digest = if m.rich.is_null() {
            super::docs::revision(&(1, &book.id, &m.id, file, &m.title, &m.spec))?
        } else {
            let rich = super::docs::rich_revision(&m.rich)?;
            super::docs::revision(&(2, &book.id, &m.id, file, &m.title, &m.spec, rich))?
        };
        hashes.push(digest);
        segments.push(json!({"id":m.id,"text":m.title.text,"empty":m.title.empty}));
    }
    path.push_str(".sy");
    let revision = super::docs::revision(&(1, &book.id, &leaf.id, &path, 2, hashes))?;
    let parent = chain.iter().rev().nth(1).map(|m| &m.id);
    Ok(
        json!({"notebook":book.id,"id":leaf.id,"parentID":parent,"path":path,"title":leaf.title,
      "segments":segments,"depth":chain.len(),"displayPath":human(chain),"revision":revision}),
    )
}

fn documents(db: &Connection, book: &Book, body: &Value) -> Result<Value> {
    let ids = body["ids"]
        .as_array()
        .filter(|a| (1..=128).contains(&a.len()))
        .ok_or(Error::Invalid("ids must contain 1 to 128 document IDs"))?;
    let include = match body.get("includeIcons") {
        None => false,
        Some(Value::Bool(b)) => *b,
        _ => {
            return Err(Error::Invalid(
                "Field [includeIcons] should be of type [Boolean]",
            ));
        }
    };
    let mut seen = HashSet::new();
    let mut docs = vec![];
    let mut missing = vec![];
    let mut cache = Cache::default();
    let mut icons = serde_json::Map::new();
    let mut total = 0;
    for id in ids {
        let id = id
            .as_str()
            .filter(|s| valid(s))
            .ok_or(Error::Invalid("invalid document ID"))?;
        if !seen.insert(id) {
            continue;
        }
        let Some((row, _)) = find(db, id, Some(book.row))? else {
            missing.push(id);
            continue;
        };
        let chain = cache.chain(db, book, row)?;
        if chain.last().is_none_or(|m| m.id != id) {
            return Err(unavailable());
        }
        for m in &chain {
            if m.id == book.id {
                return Err(Error::Invalid("暂不支持笔记本自身作为文档"));
            }
            total += m.title.text.len() * 3 + 256;
            if total > LIMIT {
                return Err(LARGE);
            }
            if include && !icons.contains_key(&m.id) {
                icons.insert(m.id.clone(), json!(m.icon));
            }
        }
        docs.push(document(book, &chain)?);
    }
    let mut result = json!({"documents":docs,"missingIDs":missing});
    if !icons.is_empty() {
        result["icons"] = Value::Object(icons);
    }
    Ok(result)
}

pub(super) fn query(db: &Connection, path: &str, body: &Value) -> Result<Value> {
    if path == "/api/filetree/getHPathsByPaths" {
        return batch(db, body);
    }
    if path == "/api/filetree/getIDsByHPath"
        && (body["path"].is_null() || body["notebook"].is_null())
    {
        return Ok(Value::Null);
    }
    let key = body["notebook"]
        .as_str()
        .ok_or(Error::Invalid("invalid notebook ID"))?;
    let book = notebook(db, key)?;
    if path == "/api/filetree/getDocPaths" {
        return documents(db, &book, body);
    }
    let p = body["path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Error::Invalid("invalid path"))?;
    if p.len() > 1024 * 1024 {
        return Err(LARGE);
    }
    if path == "/api/filetree/getIDsByHPath" {
        return legacy(db, &book, p);
    }
    if p == "/" {
        return Ok(json!("/"));
    }
    let id = p
        .rsplit('/')
        .next()
        .and_then(|s| s.strip_suffix(".sy"))
        .filter(|s| valid(s))
        .ok_or(NOT_FOUND)?;
    let (row, _) = find(db, id, Some(book.row))?.ok_or(NOT_FOUND)?;
    let chain = Cache::default().chain(db, &book, row)?;
    if physical(&chain) != p {
        return Err(NOT_FOUND);
    }
    Ok(json!(human(&chain)))
}
