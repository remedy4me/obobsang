//! Single and batch attribute reads use the same local visibility and
//! decoding rules. No fallback to the imported snapshot for hidden notes.
use super::{load, properties, string_array, valid};
use crate::{Error, Result, attributes};
use rusqlite::Connection;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn decoded(node: &Value) -> Value {
    let mut attrs = properties(node);
    if let Some(fields) = attrs.as_object_mut() {
        for value in fields.values_mut() {
            if let Some(text) = value.as_str() {
                *value = Value::String(attributes::decode(text))
            }
        }
    }
    attrs
}

pub(super) fn batch(db: &Connection, body: &Value) -> Result<Value> {
    let mut owners = db.prepare_cached(
        "SELECT n.id FROM source_blocks s JOIN notes n ON n.id=s.note
        WHERE s.block=? AND n.trash=0 LIMIT 2",
    )?;
    let mut grouped: BTreeMap<i64, BTreeSet<&str>> = BTreeMap::new();
    for id in string_array(body, "ids", true)?
        .into_iter()
        .filter(|id| valid(id))
    {
        let mut rows = owners.query([id])?;
        if let Some(row) = rows.next()? {
            let note = row.get(0)?;
            if rows.next()?.is_some() {
                return Err(Error::Invalid("存在重复块 ID"));
            }
            grouped.entry(note).or_default().insert(id);
        }
    }
    let mut response = Map::new();
    let mut budget = 16usize * 1024 * 1024;
    // Decode one tree at a time even for many blocks in a large document.
    for ids in grouped.into_values() {
        let Some(doc) = load(db, ids.first().unwrap())? else {
            continue;
        };
        let mut stack = vec![&doc.root];
        while let Some(node) = stack.pop() {
            if let Some(key) = node["ID"].as_str().filter(|id| ids.contains(*id)) {
                let attrs = decoded(node);
                budget = budget
                    .checked_sub(key.len() + attrs.to_string().len() + 8)
                    .ok_or(Error::Invalid("返回内容过大"))?;
                if response.insert(key.into(), attrs).is_some() {
                    return Err(Error::Invalid("存在重复块 ID"));
                }
            }
            if let Some(children) = node["Children"].as_array() {
                stack.extend(children);
            }
        }
    }
    Ok(Value::Object(response))
}
