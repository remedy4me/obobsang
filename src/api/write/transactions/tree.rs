//! Protyle sends whole-list updates for ordinary Tab/Shift+Tab. Match
//! existing nodes by immutable ID, not by position or rendered text.
use super::*;
use std::collections::HashMap;

pub(super) fn container(n: &Value) -> bool {
    matches!(
        n["Type"].as_str(),
        Some("NodeList" | "NodeListItem" | "NodeBlockquote")
    )
}

pub(super) fn removable(n: &Value) -> Result<()> {
    if !container(n) {
        return deletable(n);
    }
    keys(n, &["Type", "ID", "Properties", "Children", "ListData"])?;
    keys(&n["Properties"], &["id", "updated"])?;
    if let Some(data) = n.get("ListData") {
        keys(
            data,
            &[
                "Typ",
                "Marker",
                "Num",
                "Start",
                "Delimiter",
                "BulletChar",
                "Checked",
                "Tight",
                "Padding",
                "MarkerOffset",
            ],
        )?;
    }
    for c in children(n) {
        if c["Type"] == "NodeBlockquoteMarker" || c["Type"] == "NodeTaskListItemMarker" {
            keys(
                c,
                &["Type", "Data", "TaskListItemChecked", "TaskListItemMarker"],
            )?;
        } else {
            return Err(UNSUPPORTED);
        }
    }
    Ok(())
}

fn peel(n: &mut Value) -> Result<Vec<Value>> {
    if !container(n) {
        return Ok(vec![]);
    }
    let all = n["Children"].as_array_mut().ok_or(BAD)?;
    let start = usize::from(all.first().is_some_and(|c| {
        matches!(
            c["Type"].as_str(),
            Some("NodeBlockquoteMarker" | "NodeTaskListItemMarker")
        )
    }));
    Ok(all.split_off(start))
}

// New children can be addressed by later operations in the same SQLite
// transaction, before the source_blocks index has been rebuilt. The in-memory
// tree proves membership. Only collisions in *other* notes are ambiguous.
pub(super) fn unique(db: &Connection, row: i64, key: &str) -> Result<bool> {
    let mut q =
        db.prepare_cached("SELECT 1 FROM main.source_blocks WHERE block=? AND note<>? LIMIT 1")?;
    Ok(!q.exists((native(key)?, row))?)
}

fn collect(
    db: &Connection,
    row: i64,
    mut n: Value,
    old: &mut HashMap<String, Value>,
) -> Result<()> {
    let key = native(id(&n))?.to_owned();
    if protected(&n)
        || n["Properties"]["heading-fold"] == "1"
        || n["Properties"]["fold"] == "1"
        || !(container(&n)
            || matches!(
                n["Type"].as_str(),
                Some(
                    "NodeParagraph"
                        | "NodeHeading"
                        | "NodeCodeBlock"
                        | "NodeMathBlock"
                        | "NodeTable"
                        | "NodeThematicBreak"
                )
            ))
    {
        return Err(UNSUPPORTED);
    }
    if !unique(db, row, &key)? {
        return Err(DUPLICATE);
    }
    for child in peel(&mut n)? {
        collect(db, row, child, old)?
    }
    if old.insert(key, n).is_some() {
        return Err(DUPLICATE);
    }
    Ok(())
}

pub(super) fn timestamp(node: &Value) -> Result<String> {
    let key = native(id(node))?;
    Ok(node["Properties"]["updated"]
        .as_str()
        .unwrap_or(&key[..14])
        .to_owned())
}

fn reconcile(
    db: &Connection,
    mut incoming: Value,
    old: &mut HashMap<String, Value>,
    known: &mut HashSet<String>,
) -> Result<Value> {
    let key = native(id(&incoming))?.to_owned();
    let date = timestamp(&incoming)?;
    if protected(&incoming) {
        return Err(UNSUPPORTED);
    }
    let nested = peel(&mut incoming)?;
    let mut restored = if let Some(mut prev) = old.remove(&key) {
        if prev["Type"] != incoming["Type"] {
            // "- " or "> " turns the existing paragraph into a wrapper.
            // Undo can turn it back only when no hidden metadata is lost.
            if !matches!(
                (prev["Type"].as_str(), incoming["Type"].as_str()),
                (
                    Some("NodeParagraph"),
                    Some(
                        "NodeList"
                            | "NodeBlockquote"
                            | "NodeHeading"
                            | "NodeCodeBlock"
                            | "NodeMathBlock"
                            | "NodeTable"
                            | "NodeThematicBreak"
                    )
                ) | (
                    Some(
                        "NodeList"
                            | "NodeBlockquote"
                            | "NodeHeading"
                            | "NodeCodeBlock"
                            | "NodeMathBlock"
                            | "NodeTable"
                            | "NodeThematicBreak"
                    ),
                    Some("NodeParagraph")
                )
            ) {
                return Err(UNSUPPORTED);
            }
            removable(&prev)?;
            if incoming["Type"] == "NodeTable" {
                keys(&incoming["Properties"], &["id", "updated", "colgroup"])?;
            } else {
                keys(&incoming["Properties"], &["id", "updated"])?;
            }
            touch(&mut incoming, &date)?;
            incoming
        } else if container(&prev) {
            let props = incoming["Properties"].as_object_mut().ok_or(BAD)?;
            props.remove("updated");
            let old_props = prev["Properties"].as_object().ok_or(BAD)?;
            if props
                .iter()
                .any(|(k, v)| k != "id" && old_props.get(k) != Some(v))
                || old_props.iter().any(|(k, v)| {
                    !matches!(k.as_str(), "id" | "updated") && props.get(k) != Some(v)
                })
            {
                return Err(UNSUPPORTED);
            }
            if prev["Type"] != "NodeBlockquote" {
                let typ = |n: &Value| n["ListData"]["Typ"].as_i64().unwrap_or(0);
                if typ(&prev) != typ(&incoming) {
                    return Err(UNSUPPORTED);
                }
                if prev["Type"] == "NodeListItem" {
                    if typ(&prev) == 1 && prev["ListData"]["Num"] != incoming["ListData"]["Num"] {
                        for k in ["Num", "Marker"] {
                            prev["ListData"][k] = incoming["ListData"][k].take()
                        }
                    } else if typ(&prev) == 3 {
                        let marker = &incoming["Children"][0];
                        let done = marker["TaskListItemChecked"].as_bool().ok_or(BAD)?;
                        let target = &mut prev["Children"][0];
                        if target["Type"] != "NodeTaskListItemMarker" {
                            return Err(UNSUPPORTED);
                        }
                        let symbol = block_dom::task_marker(std::slice::from_ref(marker))?;
                        if block_dom::task_marker(std::slice::from_ref(target))? != symbol {
                            target["TaskListItemChecked"] = json!(done);
                            target["TaskListItemMarker"] = marker["TaskListItemMarker"].clone();
                            if target.get("Data").is_some() {
                                target["Data"] = json!(format!("[{symbol}]"))
                            }
                            if prev["ListData"].get("Checked").is_some() {
                                prev["ListData"]["Checked"] = json!(done)
                            }
                        }
                    }
                }
            }
            touch(&mut prev, &date)?;
            prev
        } else {
            update(&mut prev, incoming, &date)?;
            prev
        }
    } else {
        if !known.insert(key) {
            return Err(DUPLICATE);
        }
        block_dom::write::fresh(db, std::slice::from_mut(&mut incoming), &date)?;
        incoming
    };
    if container(&restored) {
        if nested.is_empty() {
            return Err(UNSUPPORTED);
        }
        let parts = restored["Children"].as_array_mut().ok_or(BAD)?;
        for child in nested {
            parts.push(reconcile(db, child, old, known)?)
        }
    }
    Ok(restored)
}

pub(super) fn delete(db: &Connection, row: i64, node: &mut Value) -> Result<()> {
    let mut old = HashMap::new();
    collect(db, row, node.take(), &mut old)?;
    for removed in old.values() {
        removable(removed)?;
    }
    Ok(())
}

pub(super) fn replace(
    db: &Connection,
    row: i64,
    current: &mut Value,
    incoming: Value,
    known: &mut HashSet<String>,
) -> Result<bool> {
    if id(current) != id(&incoming) {
        return Err(BAD);
    }
    let before = renderer_image::render(current)?;
    if before == renderer_image::render(&incoming)? {
        return Ok(false);
    }
    let mut old = HashMap::new();
    collect(db, row, current.take(), &mut old)?;
    *current = reconcile(db, incoming, &mut old, known)?;
    for vanished in old.values() {
        removable(vanished)?
    }
    renderer_image::render(current)?;
    Ok(true)
}

pub(super) fn validate(root: &Value) -> Result<()> {
    let mut stack = vec![(root, 0)];
    let mut seen = HashSet::new();
    while let Some((n, d)) = stack.pop() {
        if d > 64 || !id(n).is_empty() && !seen.insert(id(n)) {
            return Err(UNSUPPORTED);
        }
        if container(n) && children(n).iter().all(|c| id(c).is_empty()) {
            return Err(UNSUPPORTED);
        }
        stack.extend(children(n).iter().map(|c| (c, d + 1)))
    }
    Ok(())
}
