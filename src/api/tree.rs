//! SiYuan's listDocTree enumerates a directory below a document in byte
//! order. Recreate that view from the live hierarchy, never the original
//! workspace or the user-supplied filesystem path.
use super::{paths, required_string, valid};
use crate::{Error, Result};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const NO_DIRECTORY: Error = Error::Invalid("document directory not found");
const MAX_NODES: usize = 100_000;

pub(super) fn list(db: &Connection, body: &Value) -> Result<Value> {
    let book = paths::notebook(db, required_string(body, "notebook")?)?;
    let raw = required_string(body, "path")?;
    if raw.contains("..") {
        return Err(Error::Invalid("path must not contain '..'"));
    }
    let path = raw.strip_suffix(".sy").unwrap_or(raw);
    let mut ids = Vec::new();
    for id in path.split('/').filter(|s| !matches!(*s, "" | ".")) {
        if ids.len() >= 129 || !valid(id) {
            return Err(NO_DIRECTORY);
        }
        ids.push(id);
    }
    // The native route requires a strict subdirectory, even for "/".
    let last = ids
        .last()
        .ok_or(Error::Invalid("path escapes notebook directory"))?;
    let (root, _) = paths::find(db, last, Some(book.row))?.ok_or(NO_DIRECTORY)?;
    let chain = paths::Cache::default().chain(db, &book, root)?;
    if !chain.iter().map(|item| item.id.as_str()).eq(ids) {
        return Err(NO_DIRECTORY);
    }
    descendants(db, book.row, root)
}

fn descendants(db: &Connection, book: i64, root: i64) -> Result<Value> {
    // Limit inside the CTE so sorting does not first collect an unbounded
    // result. Only visit live children in the same book via tree_order.
    let mut stmt = db.prepare_cached(
        "WITH RECURSIVE branch(id,depth) AS (
             SELECT id,1 FROM notes WHERE book=?1 AND parent=?2 AND trash=0
             UNION ALL
             SELECT n.id,b.depth+1 FROM branch b JOIN notes n ON n.parent=b.id
             WHERE n.book=?1 AND n.trash=0 AND b.depth<=128
             LIMIT ?3
         )
         SELECT b.depth,n.id,n.parent,
                coalesce(n.source_id,json_extract(ltrim(n.structure,char(65279)),'$.ID')) AS native
         FROM branch b JOIN notes n ON n.id=b.id
         ORDER BY b.depth DESC,native",
    )?;
    let mut rows = stmt.query((book, root, MAX_NODES + 1))?;
    let mut seen = HashSet::new();
    let mut levels: HashMap<i64, Vec<Value>> = HashMap::new();
    while let Some(row) = rows.next()? {
        let depth: i64 = row.get(0)?;
        if depth > 128 || seen.len() >= MAX_NODES {
            return Err(Error::Invalid("文档树过深或过大"));
        }
        let key: i64 = row.get(1)?;
        let parent = row.get(2)?;
        let id: String = row
            .get::<_, Option<_>>(3)?
            .ok_or(Error::Invalid("文档尚未生成原生 ID"))?;
        if !valid(&id) || !seen.insert(id.clone()) {
            return Err(paths::unavailable());
        }
        // Children have already been assembled. Move them straight into
        // the parent so a deep subtree is never cloned once per ancestor.
        let mut node = json!({"id":id});
        if let Some(children) = levels.remove(&key) {
            node["children"] = Value::Array(children);
        }
        levels.entry(parent).or_default().push(node);
    }
    let tree = levels.remove(&root).ok_or(NO_DIRECTORY)?;
    let mut data = json!({});
    data["tree"] = Value::Array(tree);
    Ok(data)
}
