//! Lute derives inline tag association dates server-side. Older tags with
//! no date stay undated. Incoming HTML must not set or change these dates.
use super::{INVALID, children};
use crate::{Result, attributes, siyuan, unique_json};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) const KEY: &str = "custom-sy-tag-created";

pub(super) fn read(raw: &str) -> Result<BTreeMap<String, i64>> {
    let decoded = attributes::decode(raw);
    unique_json::check(&decoded)?;
    serde_json::from_str(&decoded).map_err(|_| INVALID)
}

pub(crate) fn labels(n: &Value) -> Result<BTreeSet<String>> {
    let mut labels = BTreeSet::new();
    for part in children(n)? {
        if part["Type"] == "NodeTextMark"
            && part["TextMarkType"]
                .as_str()
                .is_some_and(|s| s.split_whitespace().any(|t| t == "tag"))
        {
            let label =
                siyuan::decode_entities(part["TextMarkTextContent"].as_str().ok_or(INVALID)?);
            let label = label.trim_end_matches('\u{200d}');
            if label.is_empty() || label.contains(char::is_control) {
                return Err(INVALID);
            }
            labels.insert(label.to_string());
        }
    }
    Ok(labels)
}

pub(crate) fn refresh(node: &mut Value, before: BTreeSet<String>) -> Result<()> {
    let after = labels(node)?;
    if before == after {
        return Ok(());
    }
    let mut dates = match node["Properties"].get(KEY) {
        Some(raw) => read(raw.as_str().ok_or(INVALID)?)?,
        None => BTreeMap::new(),
    };
    dates.retain(|k, v| *v > 0 && before.contains(k) && after.contains(k));
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| INVALID)?
        .as_millis() as i64;
    for label in after.difference(&before) {
        dates.insert(label.clone(), now);
    }
    if dates.is_empty() {
        if let Some(p) = node["Properties"].as_object_mut() {
            p.remove(KEY);
        }
    } else {
        let raw = serde_json::to_string(&dates).map_err(|_| INVALID)?;
        let encoded = attributes::encode(KEY, &raw)?;
        if encoded.len() > 65536 {
            return Err(INVALID);
        }
        node["Properties"][KEY] = json!(encoded);
    }
    Ok(())
}

// A paragraph split can move a tag or leave a copy on either side.
// Transfer only active dates. Legacy undated tags remain undated.
pub(crate) fn split(left: &mut Value, right: &mut Value, before: BTreeSet<String>) -> Result<()> {
    let wanted = labels(right)?;
    if wanted.is_empty() {
        return Ok(());
    }
    let mut dates = read(left["Properties"][KEY].as_str().ok_or(INVALID)?)?;
    dates.retain(|k, v| *v > 0 && before.contains(k) && wanted.contains(k));
    if !dates.is_empty() {
        let raw = serde_json::to_string(&dates).map_err(|_| INVALID)?;
        right["Properties"][KEY] = json!(attributes::encode(KEY, &raw)?);
    }
    refresh(left, before)
}
