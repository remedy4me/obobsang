//! Non-mutating navigation and reference checks against active documents.
use super::{
    INVALID_ID, NOT_FOUND, load,
    order::{children, id, is_block, locate},
    paths, refs, required_string, valid,
};
use crate::{Error, Result, attributes, block_dom, rich_title, siyuan};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
const LIMIT: Error = Error::Invalid("块查询超出本地限制");

fn dom(input: &str) -> Result<Value> {
    if input.len() > 1 << 20 {
        return Err(LIMIT);
    }
    let mut raw = String::new();
    if input.trim_start().starts_with('<') {
        let nodes = block_dom::parse(input)?;
        if let Some(first) = nodes.first() {
            match first["Type"].as_str() {
                Some("NodeHeading" | "NodeParagraph") => rich_title::summarize(first, &mut raw),
                Some("NodeMathBlock" | "NodeCodeBlock") => {
                    for part in children(first) {
                        if matches!(
                            part["Type"].as_str(),
                            Some("NodeMathBlockContent" | "NodeCodeBlockCode")
                        ) {
                            raw.push_str(part["Data"].as_str().unwrap_or_default())
                        }
                    }
                }
                _ => return Err(Error::Invalid("暂不支持此 BlockDOM 文本提取")),
            }
        }
    } else {
        if input.contains('<') {
            return Err(Error::Invalid("不支持混合 HTML 的文本"));
        }
        raw = attributes::decode(input);
    }
    Ok(siyuan::encode_mark(&raw.trim().replace('\n', "")).into())
}

fn notebook(v: &Value) -> Result<&str> {
    if v["notebook"].is_null() {
        return Ok("");
    }
    let book = required_string(v, "notebook")?;
    if !book.is_empty() && !valid(book) {
        return Err(INVALID_ID);
    }
    Ok(book)
}
fn ordered(db: &Connection, v: &Value) -> Result<Value> {
    let key = required_string(v, "id")?.trim();
    if key.is_empty() {
        return Err(Error::Invalid("Field [id] must not be empty"));
    }
    if !valid(key) {
        return Err(INVALID_ID);
    }
    let book = notebook(v)?;
    let doc = load(db, key)?
        .filter(|d| book.is_empty() || d.book == book)
        .ok_or(NOT_FOUND)?;
    let mut route = vec![];
    locate(children(&doc.root), key, &mut route);
    let list = |n: &Value| n["Type"] == "NodeList" && n["ListData"]["Typ"] == 1;
    let missing = json!({"start":0,"found":false});
    let Some(pos) = route.pop().filter(|p| list(p.node())) else {
        return Ok(missing);
    };
    let count = children(pos.node())
        .iter()
        .filter(|n| n["Type"] == "NodeListItem")
        .count() as i64;
    if count == 0 {
        return Ok(missing);
    }
    let Some(prev) = pos.siblings[..pos.at].iter().rev().find(|n| list(n)) else {
        return Ok(missing);
    };
    let Some(item) = children(prev)
        .iter()
        .rev()
        .find(|n| n["Type"] == "NodeListItem" && n["ListData"].is_object())
    else {
        return Ok(missing);
    };
    let num = item["ListData"]["Num"].as_i64().unwrap_or(0);
    if !(0..=999999999 - count).contains(&num) {
        return Ok(missing);
    }
    Ok(json!({"start":num+1,"found":true}))
}

fn annotations(db: &Connection, v: &Value) -> Result<Value> {
    let key = required_string(v, "id")?;
    let book = notebook(v)?;
    let mut defs = vec![];
    if valid(key) {
        let mut stmt=db.prepare_cached("SELECT n.structure FROM notes n JOIN books b ON n.book=b.id
        WHERE n.trash=0 AND (?1='' OR b.source_path=?1) AND instr(n.structure,'TextMarkFileAnnotationRefID') AND instr(n.structure,?2) ORDER BY n.id")?;
        let mut found = stmt.query((book, key))?;
        let mut budget = 64usize << 20;
        let mut seen = HashSet::new();
        while let Some(row) = found.next()? {
            let raw = row.get_ref(0)?.as_str().map_err(|_| LIMIT)?;
            budget = budget.checked_sub(raw.len()).ok_or(LIMIT)?;
            let root: Value =
                serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| LIMIT)?;
            let mut stack = vec![(&root, id(&root))];
            while let Some((n, parent)) = stack.pop() {
                let block = if is_block(n) && valid(id(n)) {
                    id(n)
                } else {
                    parent
                };
                if n["TextMarkType"]
                    .as_str()
                    .is_some_and(|t| t.split_whitespace().any(|m| m == "file-annotation-ref"))
                    && let Some(mark) = n["TextMarkFileAnnotationRefID"].as_str()
                    && let Some((_, tag)) = mark
                        .split(['?', '#'])
                        .next()
                        .and_then(|s| s.rsplit_once('/'))
                    && tag == key
                    && seen.insert(block.to_owned())
                {
                    if defs.len() >= 8192 {
                        return Err(LIMIT);
                    }
                    defs.push(json!({"refID":block,"defIDs":[]}));
                }
                stack.extend(children(n).iter().rev().map(|c| (c, block)));
            }
        }
    }
    Ok(json!({"refDefs":defs}))
}

fn bad(msg: impl Into<String>) -> Error {
    Error::Api {
        code: -1,
        msg: msg.into(),
        data: Value::Null,
    }
}
fn missing(msg: &str) -> Error {
    Error::Api {
        code: -1,
        msg: msg.into(),
        data: json!(false),
    }
}
fn array<'a>(v: &'a Value, name: &str, required: bool) -> Result<Vec<&'a str>> {
    if !required && v.get(name).is_none() {
        return Ok(vec![]);
    }
    if v[name].is_null() {
        return Err(bad(format!("Field [{name}] is required")));
    }
    let arr = v[name]
        .as_array()
        .ok_or_else(|| bad(format!("Field [{name}] should be of type [Array]")))?;
    if arr.len() > 500 {
        return Err(LIMIT);
    }
    if required && arr.is_empty() {
        return Err(bad(format!("Field [{name}] must not be empty")));
    }
    let mut seen = HashSet::new();
    let mut out = vec![];
    for item in arr {
        let key = item
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| bad(format!("Field [{name}] should contain non-empty strings")))?;
        if seen.insert(key) {
            out.push(key)
        }
    }
    Ok(out)
}

#[derive(Default)]
struct Selection {
    notes: HashSet<i64>,
    whole: HashSet<i64>,
    blocks: HashSet<String>,
    deleted: HashSet<String>,
    bindings: HashSet<(String, String)>,
}

impl Selection {
    fn add(&mut self, n: &Value, descend: bool, deleted: bool, book: &str) -> Result<()> {
        if is_block(n) && !id(n).is_empty() {
            if self.blocks.len() > 100000 {
                return Err(LIMIT);
            }
            self.blocks.insert(id(n).into());
            if deleted {
                self.deleted.insert(id(n).into());
                if let Some(keys) = n["Properties"]["custom-avs"].as_str() {
                    for av in keys.split(',').filter(|k| valid(k)) {
                        if self.bindings.len() > 500 {
                            return Err(LIMIT);
                        }
                        self.bindings.insert((av.into(), book.into()));
                    }
                }
            }
        }
        if descend {
            for c in children(n) {
                self.add(c, true, deleted, book)?
            }
        }
        Ok(())
    }
    fn check(&self, db: &Connection) -> Result<bool> {
        // For whole trees/notebooks a single set lookup suffices. Keep the
        // more precise per-edge inspection for mixed or partial selections.
        if !self.whole.is_empty() && self.blocks.is_empty() {
            let ids = json!(self.whole).to_string();
            if db
                .prepare_cached(
                    "WITH chosen(id) AS MATERIALIZED (SELECT value FROM json_each(?))
                SELECT 1 FROM chosen c JOIN source_blocks b ON b.note=c.id
                JOIN notes origin ON origin.id=c.id JOIN books target ON target.id=origin.book
                JOIN source_refs r ON r.target=b.block JOIN notes n ON n.id=r.note AND n.trash=0
                JOIN books source ON source.id=n.book AND source.workspace IS target.workspace
                WHERE r.note NOT IN (SELECT id FROM chosen)",
                )?
                .exists([ids])?
            {
                return Ok(true);
            }
            return super::av::surviving_carrier(db, &self.bindings, &self.deleted, &self.whole);
        }
        if self.notes.len() > 4096 {
            return Err(LIMIT);
        }
        for note in &self.notes {
            let edges = refs::references(db, *note, true, None)?;
            if edges.truncated {
                return Err(LIMIT);
            }
            if edges.items.into_iter().any(|r| {
                (self.whole.contains(note) || self.blocks.contains(&r.target_block))
                    && !self.whole.contains(&r.source)
                    && !self.blocks.contains(&r.source_block)
            }) {
                return Ok(true);
            }
        }
        super::av::surviving_carrier(db, &self.bindings, &self.deleted, &self.whole)
    }
}

fn check(db: &Connection, v: &Value) -> Result<Value> {
    let scope = match v.get("scope") {
        None => "blocks",
        Some(Value::String(s)) if s.trim().is_empty() => "blocks",
        Some(Value::String(s)) => s.as_str(),
        _ => return Err(bad("Field [scope] should be of type [String]")),
    };
    let mut set = Selection::default();
    let mut budget = 64usize << 20;
    let mut grouped: HashMap<i64, Vec<&str>> = HashMap::new();
    let mut exact = vec![];
    let mut deleted = vec![];
    let book;
    match scope {
        "blocks" => {
            let ids = array(v, "ids", true)?;
            exact = array(v, "exactIDs", false)?;
            deleted = array(v, "deletedIDs", false)?;
            if !ids.iter().all(|k| valid(k)) {
                return Err(INVALID_ID);
            }
            for (name, subset) in [("exactIDs", &exact), ("deletedIDs", &deleted)] {
                for k in subset {
                    if !valid(k) {
                        return Err(INVALID_ID);
                    }
                    if !ids.contains(k) {
                        return Err(bad(format!(
                            "Field [{name}] should be a subset of field [ids]"
                        )));
                    }
                }
            }
            book = notebook(v)?;
            for key in ids {
                let (row, b) = paths::find(db, key, None)?.ok_or(missing("block not found"))?;
                if !book.is_empty() && book != b {
                    return Err(missing("block not found"));
                }
                grouped.entry(row).or_default().push(key);
            }
        }
        "documents" => {
            for path in array(v, "paths", true)? {
                let key = path
                    .rsplit('/')
                    .next()
                    .and_then(|s| s.strip_suffix(".sy"))
                    .filter(|k| valid(k))
                    .ok_or(missing("block not found"))?;
                let doc = load(db, key)?.ok_or(missing("block not found"))?;
                if id(&doc.root) != key || doc.path(db, false)? != path {
                    return Err(missing("block not found"));
                }
                let (row, _) = paths::find(db, key, None)?.ok_or(missing("block not found"))?;
                let mut stmt = db.prepare_cached(
                    "WITH RECURSIVE branch(id) AS (SELECT ?1 UNION SELECT n.id
                     FROM notes n JOIN branch p ON n.parent=p.id WHERE n.trash=0 LIMIT 4097)
                     SELECT id FROM branch",
                )?;
                for r in stmt.query_map([row], |r| r.get(0))? {
                    set.whole.insert(r?);
                    if set.whole.len() > 4096 {
                        return Err(LIMIT);
                    }
                }
            }
        }
        "notebook" => {
            if v["notebook"].is_null() {
                return Err(bad("Field [notebook] is required"));
            }
            book = v["notebook"]
                .as_str()
                .ok_or_else(|| bad("Field [notebook] should be of type [String]"))?
                .trim();
            if book.is_empty() {
                return Err(bad("Field [notebook] must not be empty"));
            }
            if !valid(book) {
                return Err(INVALID_ID);
            }
            let row = paths::notebook(db, book)
                .map_err(|_| missing("notebook not found"))?
                .row;
            let mut stmt =
                db.prepare_cached("SELECT id FROM notes WHERE book=? AND trash=0 LIMIT 4097")?;
            for r in stmt.query_map([row], |r| r.get(0))? {
                set.whole.insert(r?);
            }
        }
        _ => return Err(bad("invalid block ref check scope")),
    }
    if set.whole.len() > 4096 {
        return Err(LIMIT);
    }
    let mut read=db.prepare_cached(
        "SELECT CASE WHEN ?2 OR instr(n.structure,'custom-avs') THEN n.structure ELSE '' END,b.source_path
         FROM notes n JOIN books b ON b.id=n.book WHERE n.id=?1 AND n.trash=0",
    )?;
    for (row, keys) in grouped {
        let (raw, b): (String, String) =
            read.query_row((row, scope == "blocks"), |r| Ok((r.get(0)?, r.get(1)?)))?;
        budget = budget.checked_sub(raw.len()).ok_or(LIMIT)?;
        let root: Value =
            serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| LIMIT)?;
        for key in keys {
            if id(&root) == key {
                set.whole.insert(row);
            }
            let mut path = vec![];
            let target = if id(&root) == key {
                &root
            } else {
                locate(children(&root), key, &mut path);
                path.last().ok_or(missing("block not found"))?.node()
            };
            set.add(
                target,
                id(&root) == key || !exact.contains(&key),
                deleted.contains(&key),
                &b,
            )?;
        }
        set.notes.insert(row);
    }
    if scope != "blocks" {
        for row in &set.whole {
            let (raw, b): (String, String) =
                read.query_row((row, scope == "blocks"), |r| Ok((r.get(0)?, r.get(1)?)))?;
            budget = budget.checked_sub(raw.len()).ok_or(LIMIT)?;
            if raw.contains("custom-avs") {
                let root: Value =
                    serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| LIMIT)?;
                let mut stack = vec![&root];
                while let Some(n) = stack.pop() {
                    if let Some(keys) = n["Properties"]["custom-avs"].as_str() {
                        for av in keys.split(',').filter(|k| valid(k)) {
                            if set.bindings.len() > 500 {
                                return Err(LIMIT);
                            }
                            set.bindings.insert((av.into(), b.clone()));
                        }
                    }
                    stack.extend(children(n));
                }
            }
        }
    }
    set.notes.extend(&set.whole);
    Ok(set.check(db)?.into())
}
pub(super) fn query(db: &Connection, path: &str, v: &Value) -> Result<Value> {
    match path {
        "/api/block/getDOMText" => dom(required_string(v, "dom")?),
        "/api/block/getOrderedListContinueStart" => ordered(db, v),
        "/api/block/getRefIDsByFileAnnotationID" => annotations(db, v),
        _ => check(db, v),
    }
}
