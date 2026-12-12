//! Resolve exact child titles against the current (not imported) hierarchy.
//! Each segment is a complete title: slashes and backslashes are literal.
use super::{
    bad_type,
    docs::revision,
    paths::{self, Book, Cache, unavailable},
    required, required_string, valid,
};
use crate::{Error, Result};
use regex::Regex;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::sync::LazyLock;

fn failure(msg: impl Into<String>, reason: Option<&str>) -> Error {
    Error::Api {
        code: -1,
        msg: msg.into(),
        data: reason.map_or(Value::Null, |r| json!({"reason":r})),
    }
}

fn start(value: &Value) -> Result<(&str, Option<&str>)> {
    let kind = required_string(value, "kind")?;
    if !matches!(kind, "root" | "document") {
        return Err(Error::Invalid("Field [kind] has an invalid value"));
    }
    let id = match &value["id"] {
        Value::Null => None,
        Value::String(id) => Some(id.as_str()),
        other => return Err(bad_type("id", other, "string")),
    };
    Ok((kind, id))
}

fn segments(value: &Value) -> Result<Vec<&str>> {
    let array = value
        .as_array()
        .ok_or_else(|| bad_type("segments", value, "[]json.RawMessage"))?;
    if array.len() > 128 {
        return Err(Error::Invalid("segments must contain at most 128 titles"));
    }
    let mut titles = Vec::with_capacity(array.len());
    for (i, v) in array.iter().enumerate() {
        let kind = match v {
            Value::String(title) => {
                titles.push(title.as_str());
                continue;
            }
            Value::Null => "null",
            Value::Bool(_) => "bool",
            Value::Object(_) => "object",
            Value::Array(_) => "array",
            Value::Number(_) => "number",
        };
        let message = if v.is_null() {
            "value must not be null".to_owned()
        } else {
            format!("json: cannot unmarshal {kind} into Go value of type string")
        };
        return Err(failure(
            format!("Field [segments] has an invalid type: element [{i}]: {message}"),
            None,
        ));
    }

    // Go's normalizeTitleText preserves ZWJ in emoji, and permits ideographic
    // spaces in the middle. Refuse input it would trim or otherwise rewrite.
    static INVALID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[^\pL\pM\pN\pP\pS \x{3000}\x{200D}]").unwrap());
    for &title in &titles {
        if title.is_empty() {
            return Err(failure(
                "empty ancestor title requires a document ID",
                Some("invalidTitle"),
            ));
        }
        if title.chars().take(513).count() > 512
            || title.trim() != title
            || matches!(title, "." | "..")
            || title.contains("__@ZWJ@__")
            || INVALID.is_match(title)
        {
            return Err(failure("invalid document title", Some("invalidTitle")));
        }
    }
    Ok(titles)
}

struct Doc {
    row: i64,
    id: String,
}

fn child_matches(
    db: &Connection,
    book: &Book,
    parent: Option<&Doc>,
    title: &str,
) -> Result<Vec<Doc>> {
    // A child whose parent went into the trash is now a root, just as in
    // getDocPaths. Use the indexed parent equality on every deeper level.
    let parent_check = if parent.is_some() {
        "n.parent=?2"
    } else {
        "(n.parent IS ?2 OR NOT EXISTS(SELECT 1 FROM notes p WHERE p.id=n.parent AND p.trash=0))"
    };
    let sql = format!("SELECT n.id,coalesce(n.source_id,json_extract(ltrim(n.structure,char(65279)),'$.ID')) AS native_id
        FROM notes n WHERE n.book=?1 AND n.trash=0 AND {parent_check}
        AND n.title=?3 COLLATE BINARY AND native_id IS NOT ?4
        AND CASE WHEN json_extract(ltrim(n.structure,char(65279)),'$.DocumentTitle') IS NULL
            THEN json_extract(ltrim(n.structure,char(65279)),'$.Properties.custom-sy-title-empty') IS NOT 'true'
            ELSE json_array_length(json_extract(ltrim(n.structure,char(65279)),'$.DocumentTitle.content'))>0
            END
        ORDER BY native_id LIMIT 129");
    let mut stmt = db.prepare_cached(&sql)?;
    let mut rows = stmt.query((book.row, parent.map(|p| p.row), title, &book.id))?;
    let mut result = Vec::new();
    while let Some(r) = rows.next()? {
        let row = r.get(0)?;
        let id = r
            .get::<_, Option<String>>(1)?
            .filter(|s| valid(s))
            .ok_or_else(unavailable)?;
        if paths::find(db, &id, Some(book.row))?.is_none_or(|v| v.0 != row) {
            return Err(unavailable());
        }
        result.push(Doc { row, id });
    }
    Ok(result)
}

fn describe(db: &Connection, book: &Book, cache: &mut Cache, doc: &Doc) -> Result<Value> {
    let chain = cache.chain(db, book, doc.row)?;
    if chain.last().is_none_or(|m| m.id != doc.id) || chain.iter().any(|m| m.id == book.id) {
        return Err(unavailable());
    }
    paths::document(book, &chain)
}

pub(super) fn resolve(db: &Connection, body: &Value) -> Result<Value> {
    let key = required_string(body, "notebook")?;
    let origin = required(body, "start")?;
    if !origin.is_object() {
        return Err(bad_type("start", origin, "map[string]json.RawMessage"));
    }
    let (kind, id) = start(origin)
        .map_err(|e| failure(format!("Field [start] has an invalid type: {e}"), None))?;
    let titles = segments(required(body, "segments")?)?;
    match kind {
        "root" if id.is_some() => {
            return Err(Error::Invalid("root start must not contain a document ID"));
        }
        "document" if !id.is_some_and(valid) => {
            return Err(Error::Invalid("invalid document path start"));
        }
        _ => (),
    }
    if !valid(key) {
        return Err(Error::Invalid("invalid notebook ID"));
    }
    let book = paths::notebook(db, key)?;
    let mut cache = Cache::default();
    let mut current = None;
    let mut resolved = Value::Null;
    let start_revision = if let Some(id) = id {
        let Some((row, _)) = paths::find(db, id, Some(book.row))? else {
            let msg = if id == key {
                "notebook document is unavailable".into()
            } else {
                format!("parent document is unavailable in notebook [{key}]")
            };
            return Err(failure(msg, Some("parentUnavailable")));
        };
        let doc = Doc { row, id: id.into() };
        resolved = describe(db, &book, &mut cache, &doc)?;
        current = Some(doc);
        resolved["revision"].clone()
    } else {
        json!(revision(&(1, key, 2, false))?)
    };
    let mut conditions = Vec::new();
    let mut candidates = Vec::new();
    let mut truncated = false;
    let mut status = "resolved";
    let mut next = titles.len();
    for (i, title) in titles.into_iter().enumerate() {
        let mut matches = child_matches(db, &book, current.as_ref(), title)?;
        if matches.len() > 1 {
            status = "ambiguous";
            next = i;
            truncated = matches.len() > 128;
            let mut bytes = 0;
            for candidate in matches.iter().take(128) {
                let data = describe(db, &book, &mut cache, candidate)?;
                bytes += data.to_string().len();
                if bytes > 32 * 1024 * 1024 {
                    return Err(Error::Invalid("返回路径过多或过长"));
                }
                candidates.push(data);
            }
            break;
        }
        let child = matches.pop();
        conditions.push(
            json!({"parentID":current.as_ref().map(|d|&d.id),"title":title,
            "expectedID":child.as_ref().map(|d|&d.id)}),
        );
        let Some(child) = child else {
            status = "missing";
            next = i;
            break;
        };
        current = Some(child);
    }
    if let Some(doc) = current
        && Some(doc.id.as_str()) != id
    {
        resolved = describe(db, &book, &mut cache, &doc)?;
    }
    Ok(
        json!({"status":status,"start":{"notebook":key,"id":id,"revision":start_revision},
        "resolved":resolved,"nextIndex":next,"candidates":candidates,
        "candidatesTruncated":truncated,"nameConditions":conditions}),
    )
}
