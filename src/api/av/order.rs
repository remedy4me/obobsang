//! SiYuan previews a drag against the full sorted collections. A conflicting
//! drop requires confirmation and removes sort rules in the same transaction.
use super::*;
use std::collections::{HashMap, HashSet};

fn ids(values: &Value) -> Result<Vec<&str>> {
    values
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .map(|v| v.as_str().ok_or(INVALID))
        .collect()
}

fn drag<'a>(order: &[&'a str], v: &Value) -> Result<Vec<&'a str>> {
    let selected = ids(&v["itemIDs"])?.into_iter().collect::<HashSet<_>>();
    if selected.is_empty() || selected.len() > 4096 {
        return Err(INVALID);
    }
    let (moved, mut rest): (Vec<_>, Vec<_>) =
        order.iter().copied().partition(|id| selected.contains(id));
    if moved.len() != selected.len() {
        return Err(Error::Conflict);
    }
    let next = field(v, "nextID")?;
    let previous = field(v, "previousID")?;
    let anchor = if next.is_empty() { previous } else { next };
    if selected.contains(anchor) {
        return Ok(order.to_vec());
    }
    let pos = if anchor.is_empty() {
        0
    } else {
        rest.iter()
            .position(|id| *id == anchor)
            .ok_or(Error::Conflict)?
            + usize::from(next.is_empty())
    };
    rest.splice(pos..pos, moved);
    Ok(rest)
}

pub(super) fn preview(av: &Database, v: &Value) -> Result<Value> {
    let block = required_string(v, "blockID")?;
    let view = av.current(block, required_string(v, "viewID")?)?;
    let group = field(v, "groupID")?;
    if group.is_empty() != view["group"].is_null() {
        return Err(INVALID);
    }
    let before = crate::av::api_order(&av.doc, view)?;
    let mut collections = HashMap::new();
    collections.insert("", ids(&before["itemIDs"])?);
    for (key, value) in before["groups"].as_object().ok_or(INVALID)? {
        collections.insert(key, ids(value)?);
    }
    render::sort_collections(av, view, collections.values_mut())?;
    let target = collections.get(group).ok_or(INVALID)?;
    let moved = drag(target, v)?;
    if &moved == target {
        return Ok(json!({"conflict":false,"doOperations":[],"undoOperations":[]}));
    }
    let mut sorted = moved.clone();
    render::sort_collections(av, view, std::iter::once(&mut sorted))?;
    let conflict = sorted != moved;
    let mut after = before.clone();
    if conflict {
        after["sorts"] = json!([]);
        for (key, items) in collections {
            if key.is_empty() {
                after["itemIDs"] = json!(items)
            } else {
                after["groups"][key] = json!(items)
            }
        }
    }
    if group.is_empty() {
        after["itemIDs"] = json!(moved)
    } else {
        after["groups"][group] = json!(moved)
    }
    let operation = |old: &Value, new: &Value| {
        edits::op_response(
            &json!({"action":"sortAttrViewRow",
        "avID":av.doc["id"],"viewID":view["id"],"blockID":block,
        "data":{"expected":old,"rowOrder":new}}),
            av,
        )
    };
    let mut apply = operation(&before, &after)?;
    if !conflict {
        apply["data"]["validateGroup"] = group.into()
    }
    Ok(
        json!({"conflict":conflict,"doOperations":[apply],"undoOperations":[operation(&after,&before)?]}),
    )
}

pub(super) fn verify(av: &Database, view: &Value, data: &Value) -> Result<()> {
    let Some(group) = data["validateGroup"].as_str() else {
        return Ok(());
    };
    if rows(&view["sorts"]).is_empty() {
        return Ok(());
    }
    let state = &data["rowOrder"];
    let current = ids(if group.is_empty() {
        &state["itemIDs"]
    } else {
        &state["groups"][group]
    })?;
    let mut sorted = current.clone();
    render::sort_collections(av, view, std::iter::once(&mut sorted))?;
    if sorted != current {
        return Err(Error::Conflict);
    }
    Ok(())
}
