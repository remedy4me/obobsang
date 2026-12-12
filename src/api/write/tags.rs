//! Global native tag operations. The outer immediate transaction includes
//! checking collection dependencies and the final order/history writes.
use super::{BAD, DUPLICATE, SCOPE, expect_revision, keys, load_target, owner, required_string};
use crate::{
    Error, Result, Store,
    tags::{self, TagChange},
};
use rusqlite::{Connection, Transaction};
use serde_json::{Value, json};
use std::collections::HashSet;

const COLLECTION: Error = Error::Invalid("无法排除数据库自动收集依赖，已取消标签操作");
const LIMIT: Error = Error::Invalid("标签操作超出本地接口限制");

// SiYuan's Go decoder also recognises noncanonical casing, so rejecting
// shadowed fields matters even after the duplicate-key JSON check.
fn canonical(node: &Value, fields: &[&str]) -> Result<()> {
    if node.as_object().is_some_and(|m| {
        m.keys()
            .all(|k| !fields.iter().any(|f| k != f && k.eq_ignore_ascii_case(f)))
    }) {
        Ok(())
    } else {
        Err(COLLECTION)
    }
}

fn no_collections(db: &Connection, workspace: i64) -> Result<()> {
    // Check all local AV resources, including ones not directly displayed in
    // any open document. Never rely on an empty list provided by the client.
    let mut stmt = db.prepare_cached(
        "SELECT path,CAST(coalesce(edited,data) AS TEXT) FROM main.resources
         WHERE workspace=? AND path GLOB 'storage/av/*.json'",
    )?;
    let mut rows = stmt.query([workspace])?;
    let mut budget = 64usize << 20;
    while let Some(row) = rows.next()? {
        let path = row.get_ref(0)?.as_str().map_err(|_| COLLECTION)?;
        let raw = row.get_ref(1)?.as_str().map_err(|_| COLLECTION)?;
        budget = budget.checked_sub(raw.len()).ok_or(LIMIT)?;
        if raw.len() > 16 << 20 {
            return Err(LIMIT);
        }
        crate::unique_json::check(raw).map_err(|_| COLLECTION)?;
        let av: Value = serde_json::from_str(raw).map_err(|_| COLLECTION)?;
        canonical(&av, &["id", "automations", "keyValues"])?;
        let id = av["id"]
            .as_str()
            .filter(|id| !id.is_empty() && !id.contains('/'))
            .ok_or(COLLECTION)?;
        if path != format!("storage/av/{id}.json") {
            return Err(COLLECTION);
        }
        let automation = &av["automations"];
        if !automation.is_null() {
            canonical(automation, &["rules"])?;
            if !automation["rules"].as_array().is_some_and(Vec::is_empty) {
                return Err(COLLECTION);
            }
        }
        for field in av["keyValues"].as_array().ok_or(COLLECTION)? {
            canonical(field, &["values"])?;
            if field["values"].is_null() {
                continue;
            }
            for value in field["values"].as_array().ok_or(COLLECTION)? {
                canonical(value, &["block"])?;
                if value["block"].is_null() {
                    continue;
                }
                canonical(&value["block"], &["collectionRuleID"])?;
                let rule = &value["block"]["collectionRuleID"];
                if !rule.is_null() && rule != "" {
                    return Err(COLLECTION);
                }
            }
        }
    }
    Ok(())
}

fn change(path: &str, body: &Value) -> Result<TagChange> {
    match path {
        "/api/tag/renameTag" => {
            keys(body, &["oldLabel", "newLabel", "ifRevision"])?;
            return Ok(TagChange::Rename {
                old: required_string(body, "oldLabel")?.into(),
                new: required_string(body, "newLabel")?.into(),
            });
        }
        "/api/tag/removeTag" => keys(body, &["label", "ifRevision"])?,
        "/api/tag/previewTagRemoval" => keys(body, &["label", "labels"])?,
        "/api/tag/removeTagWithCollections" | "/api/tag/batchRemoveTag" => {
            keys(body, &["label", "labels", "collections", "ifRevision"])?;
            if !body["collections"].as_array().is_some_and(Vec::is_empty) {
                return Err(COLLECTION);
            }
            if path.ends_with("batchRemoveTag") && body.get("label").is_some() {
                return Err(BAD);
            }
        }
        _ => return Err(BAD),
    }
    let labels = if let Some(items) = body.get("labels") {
        let items = items
            .as_array()
            .filter(|a| (1..=100).contains(&a.len()))
            .ok_or(BAD)?;
        if body.get("label").is_some() {
            return Err(BAD);
        }
        let mut seen = HashSet::new();
        let mut labels = vec![];
        for item in items {
            let label = item.as_str().ok_or(BAD)?;
            if seen.insert(label) {
                labels.push(label.into())
            }
        }
        labels
    } else {
        vec![required_string(body, "label")?.into()]
    };
    Ok(TagChange::Remove { labels })
}

pub(super) fn write(
    store: &Store,
    tx: &Transaction<'_>,
    path: &str,
    body: &Value,
) -> Result<Value> {
    if path == "/api/tag/reorderTag" {
        keys(body, &["label", "target", "position"])?;
        tags::order::reorder_in(
            tx,
            None,
            required_string(body, "label")?,
            required_string(body, "target")?,
            required_string(body, "position")?,
            None,
        )?;
        return Ok(Value::Null);
    }
    let change = change(path, body)?;
    let preview = path == "/api/tag/previewTagRemoval";
    let (mut documents, mut count, mut bytes) = (0, 0, 0);
    let mut workspace = None;
    let plan = tags::plan_checked(tx, None, &change, |note, raw| {
        documents += 1;
        count += note.count;
        bytes += raw.len();
        if documents > 500 || count > 4096 || bytes > 64 << 20 {
            return Err(LIMIT);
        }
        if documents > 1 && body.get("ifRevision").is_some() {
            return Err(BAD);
        }
        expect_revision(body, note.revision)?;
        let target = load_target(tx, note.id)?;
        let key = target.book.workspace.ok_or(SCOPE)?;
        if workspace.replace(key).is_some_and(|old| old != key) {
            return Err(SCOPE);
        }
        if owner(tx, &target.root)? != note.id {
            return Err(DUPLICATE);
        }
        let root = serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| BAD)?;
        tags::collect(&root, "", &mut |id, label| {
            if change.replacement(&label).is_some() && owner(tx, id)? != note.id {
                return Err(DUPLICATE);
            }
            Ok(())
        })
    });
    let plan = match plan {
        Err(Error::Invalid(tags::NO_MATCH)) if preview => return Ok(json!([])),
        result => result?,
    };
    no_collections(tx, workspace.ok_or(SCOPE)?)?;
    if preview {
        return Ok(json!([]));
    }
    store.apply_tag_plan(tx, &change, plan)?;
    Ok(Value::Null)
}
