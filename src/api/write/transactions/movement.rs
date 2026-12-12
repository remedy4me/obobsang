//! Same-document tree operations. Work against the current batch tree, not
//! the index's pre-batch positions. Resolve destinations *after* detaching
//! the source, so a move into a descendant cannot form a cycle.
use super::*;
use crate::api::{
    order::{Position, heading_range},
    page,
};

fn path(root: &Value, key: &str) -> Result<Vec<usize>> {
    native(key)?;
    if id(root) == key {
        return Ok(vec![]);
    }
    let mut chain = vec![];
    if !locate(children(root), key, &mut chain) {
        return Err(NOT_FOUND);
    }
    for (i, p) in chain.iter().enumerate() {
        let n = p.node();
        if protected(n)
            || n["Properties"]["heading-fold"] == "1"
            || (i + 1 < chain.len() && !tree::container(n))
            || p.siblings
                .get(p.at + 1)
                .is_some_and(|v| v["Type"] == "NodeKramdownBlockIAL")
        {
            return Err(UNSUPPORTED);
        }
    }
    Ok(chain.into_iter().map(|p| p.at).collect())
}

fn descend<'a>(mut root: &'a mut Value, indices: &[usize]) -> Result<&'a mut Value> {
    for &i in indices {
        root = root["Children"].get_mut(i).ok_or(BAD)?;
    }
    Ok(root)
}

fn folded(n: &Value) -> bool {
    n["Type"] == "NodeHeading"
        && n["Properties"]["fold"] == "1"
        && n["Properties"]["heading-fold"] != "1"
}

pub(super) fn fold_value(value: &Value) -> Result<bool> {
    let raw = value.as_str().ok_or(BAD)?;
    crate::unique_json::check(raw)?;
    let data: Value = serde_json::from_str(raw).map_err(|_| BAD)?;
    keys(&data, &["fold"])?;
    match data["fold"].as_str() {
        Some("1") => Ok(true),
        Some("") => Ok(false),
        _ => Err(UNSUPPORTED),
    }
}

pub(super) fn fold(
    db: &Connection,
    root: &mut Value,
    mut op: Operation<'_>,
) -> Result<(Value, bool)> {
    if !op.parent.is_empty() || !op.prev.is_empty() || !op.next.is_empty() {
        return Err(BAD);
    }
    let key = id(root).to_owned();
    let indices = path(root, op.key)?;
    let (&at, parents) = indices.split_last().ok_or(BAD)?;
    let list = descend(root, parents)?["Children"]
        .as_array_mut()
        .ok_or(BAD)?;
    let node = &list[at];
    let requested = if op.action == "setAttrs" {
        if !matches!(
            node["Type"].as_str(),
            Some("NodeListItem" | "NodeList" | "NodeBlockquote" | "NodeParagraph")
        ) {
            return Err(UNSUPPORTED);
        }
        let fold = fold_value(&op.response["data"])?;
        if fold
            && node["Type"] == "NodeListItem"
            && children(node).iter().filter(|c| !id(c).is_empty()).count() < 2
        {
            return Err(UNSUPPORTED);
        }
        fold
    } else {
        if node["Type"] != "NodeHeading" {
            return Err(UNSUPPORTED);
        }
        let section = heading_range(Position { siblings: list, at });
        if section
            .iter()
            .any(|c| id(c).is_empty() || protected(c) || c["Properties"]["heading-fold"] == "1")
        {
            return Err(UNSUPPORTED);
        }
        let fold = op.action == "foldHeading";
        op.response["retData"] = if fold {
            json!(section.iter().map(id).collect::<Vec<_>>())
        } else {
            let mut folds = block_dom::Folds::default();
            let visible: Vec<_> = section
                .iter()
                .filter(|n| folds.advance(n).is_none())
                .collect();
            let counts = page::ref_counts(db, &key)?;
            json!(block_dom::render_page(&visible, 1, &counts, None, None)?)
        };
        fold
    };
    let attrs = &mut list[at]["Properties"];
    if attrs.get("fold").is_some_and(|v| v != "1" && v != "0") {
        return Err(UNSUPPORTED);
    }
    let changed = if requested {
        if attrs["fold"] == "1" {
            false
        } else {
            if !attrs.is_null() && !attrs.is_object() {
                return Err(UNSUPPORTED);
            }
            attrs["fold"] = json!("1");
            true
        }
    } else {
        attrs
            .as_object_mut()
            .and_then(|p| p.remove("fold"))
            .is_some()
    };
    Ok((op.response, changed))
}

fn range_end(siblings: &[Value], at: usize) -> usize {
    at + 1
        + if folded(&siblings[at]) {
            heading_range(Position { siblings, at }).len()
        } else {
            0
        }
}

pub(super) fn compatible(parent: &Value, child: &Value) -> bool {
    match parent["Type"].as_str() {
        Some("NodeDocument" | "NodeBlockquote" | "NodeListItem") => child["Type"] != "NodeListItem",
        Some("NodeList") => {
            child["Type"] == "NodeListItem"
                && parent["ListData"]["Typ"].as_i64().unwrap_or(0)
                    == child["ListData"]["Typ"].as_i64().unwrap_or(0)
        }
        _ => false,
    }
}

fn movable(n: &Value) -> Result<()> {
    let mut stack = vec![n];
    while let Some(node) = stack.pop() {
        if protected(node)
            || node["Type"] == "NodeKramdownBlockIAL"
            || node["Properties"]["heading-fold"] == "1"
        {
            return Err(UNSUPPORTED);
        }
        if !id(node).is_empty()
            && !tree::container(node)
            && !matches!(
                node["Type"].as_str(),
                Some(
                    "NodeHeading"
                        | "NodeParagraph"
                        | "NodeCodeBlock"
                        | "NodeMathBlock"
                        | "NodeThematicBreak"
                )
            )
        {
            return Err(UNSUPPORTED);
        }
        stack.extend(children(node));
    }
    Ok(())
}

pub(super) fn relocate(
    db: &Connection,
    root: &mut Value,
    mut op: Operation<'_>,
) -> Result<(Value, bool)> {
    let src = path(root, op.key)?;
    let (&at, parents) = src.split_last().ok_or(BAD)?;
    let source = descend(root, parents)?;
    let siblings = source["Children"].as_array_mut().ok_or(BAD)?;
    let end = if let Some(group) = op.response["blockIDs"].as_array() {
        // Only a trusted replay may supply a cached folded-heading boundary.
        let end = at + 1 + group.len();
        if siblings[at]["Type"] != "NodeHeading"
            || end > siblings.len()
            || siblings[at + 1..end]
                .iter()
                .zip(group)
                .any(|(n, k)| k != id(n))
        {
            return Err(BAD);
        }
        end
    } else {
        let end = range_end(siblings, at);
        if folded(&siblings[at]) {
            op.response["blockIDs"] =
                json!(siblings[at + 1..end].iter().map(id).collect::<Vec<_>>());
        }
        end
    };
    let mut group: Vec<_> = siblings.drain(at..end).collect();
    for member in &group {
        native(id(member))?;
        movable(member)?;
    }
    let now = stamp(db)?;
    let origin = id(source).to_owned();
    if !parents.is_empty() {
        touch(source, &now)?
    }
    let sibling = if !op.next.is_empty() {
        op.next
    } else {
        op.prev
    };
    let mut target = path(
        root,
        if sibling.is_empty() {
            op.parent
        } else {
            sibling
        },
    )?;
    let adjacent = if sibling.is_empty() {
        None
    } else {
        Some(target.pop().ok_or(BAD)?)
    };
    let dest = descend(root, &target)?;
    if !op.parent.is_empty() && op.parent != id(dest) || group.iter().any(|n| !compatible(dest, n))
    {
        return Err(UNSUPPORTED);
    }
    let same = origin == id(dest);
    if !target.is_empty() {
        touch(dest, &now)?
    }
    let list = dest["Children"].as_array_mut().ok_or(BAD)?;
    let pos = match adjacent {
        Some(index) if !op.next.is_empty() => index,
        Some(index) => range_end(list, index),
        None => usize::from(list.first().is_some_and(|n| {
            matches!(
                n["Type"].as_str(),
                Some("NodeTaskListItemMarker" | "NodeBlockquoteMarker")
            )
        })),
    };
    if list
        .get(pos)
        .is_some_and(|c| c["Type"] == "NodeKramdownBlockIAL")
    {
        return Err(UNSUPPORTED);
    }
    let changed = !same || at != pos;
    if changed {
        touch(&mut group[0], &now)?
    }
    list.splice(pos..pos, group);
    // Bound depth before another action can use recursive path lookup.
    let mut stack = vec![(&*root, 0)];
    while let Some((n, d)) = stack.pop() {
        if d > 64 {
            return Err(UNSUPPORTED);
        }
        stack.extend(children(n).iter().map(|c| (c, d + 1)));
    }
    Ok((op.response, changed))
}

/// Match each drag gesture to its original undo partner. On undo the newly
/// adjacent heading may cover more children than it did during the move.
pub(super) fn group_ids(done: &[Value], undo: &mut [Value]) {
    for action in done
        .iter()
        .filter(|v| v["action"] == "move" && v["blockIDs"].is_array())
    {
        let group = &action["context"]["moveGroupID"];
        let mut matches = undo.iter_mut().filter(|v| {
            v["action"] == "move"
                && v["id"] == action["id"]
                && (group.is_null() || v["context"]["moveGroupID"] == *group)
        });
        if let Some(op) = matches.next()
            && matches.next().is_none()
        {
            op["blockIDs"] = action["blockIDs"].clone()
        }
    }
}
