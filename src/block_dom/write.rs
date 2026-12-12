//! Apply parsed DOM as a revisioned edit, never as a document import.
//! Compare canonical projections but overlay only the edited payload on the
//! stored tree. IDs, hidden metadata and block-level properties stay native.
use super::{BAD_ID, INVALID, children, dates, field, kind, parse, render, task};
use crate::{Error, Result, Store, blocks, rich_table, siyuan};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::HashSet;

pub(crate) fn fresh(db: &Connection, nodes: &mut [Value], now: &str) -> Result<()> {
    let mut stmt = db.prepare_cached(
        "SELECT 1 FROM main.source_blocks WHERE block=?1
        UNION ALL SELECT 1 FROM main.notes WHERE source_id=?1
        UNION ALL SELECT 1 FROM main.books WHERE source_path=?1 LIMIT 1",
    )?;
    let mut stack = nodes.iter_mut().collect::<Vec<_>>();
    while let Some(n) = stack.pop() {
        if let Some(id) = n["ID"].as_str() {
            if stmt.exists([id])? {
                return Err(BAD_ID);
            }
            if n["Properties"].get(dates::KEY).is_some() {
                return Err(INVALID);
            }
            if matches!(n["Type"].as_str(), Some("NodeHeading" | "NodeParagraph")) {
                dates::refresh(n, Default::default())?;
            }
            blocks::touch(n, now)?;
        }
        if let Some(list) = n.get_mut("Children").and_then(Value::as_array_mut) {
            stack.extend(list)
        }
    }
    Ok(())
}

// The index intentionally deduplicates repeated IDs within a note.
// Reject such ambiguity on writes, even if one duplicate is nested.
pub(crate) fn check_ids(db: &Connection, note: i64, root: &Value, incoming: &Value) -> Result<()> {
    let mut targets = HashSet::new();
    let mut stack = vec![incoming];
    while let Some(n) = stack.pop() {
        if let Some(id) = n["ID"].as_str() {
            targets.insert(id);
        }
        stack.extend(children(n)?);
    }
    let mut seen = HashSet::new();
    let mut stack = vec![root];
    let mut stmt =
        db.prepare_cached("SELECT 1 FROM main.source_blocks WHERE block=?1 AND note<>?2 LIMIT 1")?;
    while let Some(n) = stack.pop() {
        if let Some(id) = n["ID"].as_str()
            && targets.contains(id)
            && (!seen.insert(id) || stmt.exists((id, note))?)
        {
            return Err(BAD_ID);
        }
        stack.extend(children(n)?);
    }
    if seen.len() != targets.len() {
        return Err(BAD_ID);
    }
    Ok(())
}

pub(crate) fn overlay(old: &mut Value, projection: &Value, new: &Value, now: &str) -> Result<()> {
    if projection == new {
        return Ok(());
    }
    for key in ["Type", "ID", "Properties", "ListData"] {
        if projection[key] != new[key] {
            return Err(INVALID);
        }
    }
    match kind(old)? {
        "NodeHeading" | "NodeParagraph" => {
            if projection["HeadingLevel"] != new["HeadingLevel"] {
                old["HeadingLevel"] = new["HeadingLevel"].clone();
            }
            if projection["Children"] != new["Children"] {
                let before = dates::labels(old)?;
                let mut parts = children(new)?.to_owned();
                if let Some(marker) = children(old)?
                    .first()
                    .filter(|n| n["Type"] == "NodeHeadingC8hMarker")
                {
                    parts.insert(0, marker.clone())
                }
                old["Children"] = Value::Array(parts);
                dates::refresh(old, before)?;
            }
        }
        "NodeCodeBlock" => {
            // Keep the ID of a content node if the original file had one.
            let parts = old["Children"].as_array_mut().ok_or(INVALID)?;
            let data = children(new)?;
            parts[1]["CodeBlockInfo"] = data[1]["CodeBlockInfo"].clone();
            parts[2]["Data"] = data[2]["Data"].clone();
            for i in [0, 3] {
                let fence = field(&data[i], "Data")?;
                if !field(&parts[i], "Data")?.starts_with('~')
                    && fence.len() > field(&parts[i], "Data")?.len()
                {
                    parts[i]["Data"] = json!(fence);
                    parts[i]["CodeBlockFenceLen"] = json!(fence.len());
                }
            }
            blocks::touch(&mut parts[2], now)?;
        }
        "NodeMathBlock" => {
            let body = &mut old["Children"][1];
            body["Data"] = new["Children"][1]["Data"].clone();
            blocks::touch(body, now)?;
        }
        "NodeBlockquote" | "NodeList" | "NodeListItem" => {
            let projected = children(projection)?;
            let incoming = children(new)?;
            if projected.len() != incoming.len() {
                return Err(INVALID);
            }
            let task_item = projected[0]["Type"] == "NodeTaskListItemMarker";
            if task_item && projected[0] != incoming[0] {
                let checked = task(incoming)?;
                let marker = &mut old["Children"][0];
                marker["TaskListItemChecked"] = json!(checked);
                marker["TaskListItemMarker"] = json!(if checked { 88 } else { 32 });
                if marker.get("Data").is_some() {
                    marker["Data"] = json!(if checked { "[X]" } else { "[ ]" })
                }
                old["ListData"]["Checked"] = json!(checked);
            }
            let skip = usize::from(task_item || projected[0]["Type"] == "NodeBlockquoteMarker");
            let parts = old["Children"].as_array_mut().ok_or(INVALID)?;
            let first = usize::from(parts[0]["Type"] == "NodeBlockquoteMarker" || task_item);
            if parts.len() - first != incoming.len() - skip {
                return Err(INVALID);
            }
            for (i, part) in parts[first..].iter_mut().enumerate() {
                overlay(part, &projected[i + skip], &incoming[i + skip], now)?;
            }
        }
        _ => return Err(INVALID),
    }
    blocks::touch(old, now)
}

enum Position<'a> {
    Insert(usize),
    Replace(&'a str),
}
impl Store {
    /// Insert complete top-level blocks at a zero-based position. Supply new
    /// IDs for every block, including nested list items and paragraphs.
    pub fn insert_block_dom(
        &self,
        note: i64,
        revision: i64,
        index: usize,
        dom: &str,
    ) -> Result<i64> {
        self.edit_dom(note, revision, Position::Insert(index), dom)
    }
    /// Replace a single top-level block's contents. The incoming block tree
    /// must have the same block IDs, order, types and block properties.
    pub fn replace_block_dom(
        &self,
        note: i64,
        revision: i64,
        target: &str,
        dom: &str,
    ) -> Result<i64> {
        self.edit_dom(note, revision, Position::Replace(target), dom)
    }
    fn edit_dom(&self, note: i64, revision: i64, position: Position<'_>, dom: &str) -> Result<i64> {
        let mut incoming = parse(dom)?;
        if incoming.is_empty() || incoming.iter().any(|n| n["Type"] == "NodeListItem") {
            return Err(INVALID);
        }
        let tx = self.0.unchecked_transaction()?;
        let info = self.get(note)?;
        if info.trash || info.revision != revision {
            return Err(Error::Conflict);
        }
        if !info.structured {
            return Err(INVALID);
        }
        let mut root = self.read_document(note, revision, false)?;
        let before = siyuan::has_rich_table(&root).then(|| root.clone());
        let now = blocks::stamp(&tx)?;
        match position {
            Position::Insert(index) => {
                let parts = root["Children"].as_array_mut().ok_or(INVALID)?;
                if index > parts.len()
                    || parts
                        .get(index)
                        .is_some_and(|n| n["Type"] == "NodeKramdownBlockIAL")
                {
                    return Err(INVALID);
                }
                fresh(&tx, &mut incoming, &now)?;
                parts.splice(index..index, incoming);
            }
            Position::Replace(id) => {
                let [new] = incoming.as_slice() else {
                    return Err(INVALID);
                };
                check_ids(&tx, note, &root, new)?;
                let parts = root["Children"].as_array_mut().ok_or(INVALID)?;
                let i = parts.iter().position(|p| p["ID"] == id).ok_or(BAD_ID)?;
                if parts
                    .get(i + 1)
                    .is_some_and(|n| n["Type"] == "NodeKramdownBlockIAL")
                {
                    return Err(INVALID);
                }
                let old = &mut parts[i];
                let current = parse(&render(old)?)?;
                let [projection] = current.as_slice() else {
                    return Err(INVALID);
                };
                if projection == new {
                    return Ok(revision);
                }
                overlay(old, projection, new, &now)?;
            }
        }
        blocks::touch(&mut root, &now)?;
        if let Some(before) = before {
            rich_table::check_edit(&before, &root)?
        }
        let raw = serde_json::to_string(&root).map_err(|_| INVALID)?;
        if !blocks::removed_ids(&tx, note, &raw)?.is_empty() {
            return Err(BAD_ID);
        }
        let (_, draft) = siyuan::parse(&raw)?;
        let next = self.write_revision(note, revision, draft, Some(raw))?;
        tx.commit()?;
        Ok(next)
    }
}
