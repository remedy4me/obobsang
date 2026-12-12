//! Manual order snapshots are scoped to one complete view, including hidden
//! and off-page items. A renderer cannot add rows or change group membership
//! by forging a drag receipt.
use super::*;

fn permutation<const N: usize>(a: &Value, b: &Value) -> Result<()> {
    let a = a.as_array().ok_or(BAD)?;
    let b = b.as_array().ok_or(BAD)?;
    if a.len() != b.len() || a.len() > N {
        return Err(BAD);
    }
    let mut members = a.iter().map(native).collect::<Result<HashSet<_>>>()?;
    if members.len() != a.len() || b.iter().any(|id| !members.remove(text(id))) {
        return Err(BAD);
    }
    Ok(())
}

pub(crate) fn api_order(doc: &Value, view: &Value) -> Result<Value> {
    rows::orders_ok(doc)?;
    if doc["subItems"]["enabled"] == true
        || view["subItemsDisplay"] == "nested"
        || !matches!(text(&view["type"]), "table" | "gallery" | "kanban")
    {
        return Err(BAD);
    }
    let state = json!({"itemIDs":row_order(view),"groups":{},"sorts":array(&view["sorts"])});
    check_sorts(doc, &state["sorts"])?;
    if !array(&view[text(&view["type"])]["sorts"]).is_empty() {
        return Err(BAD);
    }
    let mut state = state;
    let complete = array(&primary(doc)?["values"])
        .iter()
        .map(|v| &v["blockID"])
        .collect::<Vec<_>>();
    permutation::<100000>(&state["itemIDs"], &json!(complete))?;
    if !view["group"].is_null() {
        group_write::check_rule(doc, view)?;
        let all = group_write::rows(doc, view)?;
        let grouping = groups::build(doc, view, &all)?.ok_or(BAD)?;
        let cache = array(&view["groups"])
            .iter()
            .map(|g| (text(&g["id"]), g))
            .collect::<HashMap<_, _>>();
        if cache.len() != grouping.groups.len() {
            return Err(BAD);
        }
        for g in grouping.groups {
            let stored = cache.get(g.id.as_str()).ok_or(BAD)?;
            let members = json!(array(&stored["groupItemIds"]));
            if !valid(&g.id) || !fields::canonical(stored, &["groupItemIds"]) {
                return Err(BAD);
            }
            permutation::<100000>(&members, &json!(g.rows))?;
            state["groups"][g.id] = members;
        }
    } else if !array(&view["groups"]).is_empty() {
        return Err(BAD);
    }
    if state.to_string().len() > 512 * 1024 {
        return Err(BAD);
    }
    Ok(state)
}

pub(super) fn apply(doc: &mut Value, index: usize, op: &Value) -> Result<()> {
    let state = api_order(doc, &doc["views"][index])?;
    let data = &op["data"];
    let next = &data["rowOrder"];
    if data["expected"] != state {
        return Err(Error::Conflict);
    }
    if data
        .as_object()
        .ok_or(BAD)?
        .keys()
        .any(|k| !matches!(k.as_str(), "rowOrder" | "expected" | "validateGroup"))
        || next.as_object().is_none_or(|m| m.len() != 3)
        || next["groups"].as_object().ok_or(BAD)?.len()
            != state["groups"].as_object().ok_or(BAD)?.len()
        || !op["id"].as_str().is_some_and(str::is_empty)
        || !text(&op["groupID"]).is_empty()
        || !text(&op["targetGroupID"]).is_empty()
    {
        return Err(BAD);
    }
    permutation::<100000>(&state["itemIDs"], &next["itemIDs"])?;
    if let Some(group) = data.get("validateGroup") {
        let id = group.as_str().ok_or(BAD)?;
        if id.is_empty() != doc["views"][index]["group"].is_null()
            || !id.is_empty() && state["groups"].get(id).is_none()
            || !id.is_empty() && next["itemIDs"] != state["itemIDs"]
            || next["sorts"] != state["sorts"]
        {
            return Err(BAD);
        }
    }
    for (id, old) in state["groups"].as_object().ok_or(BAD)? {
        let new = &next["groups"][id];
        if data.get("validateGroup").is_some() && data["validateGroup"] != *id && old != new {
            return Err(BAD);
        }
        permutation::<100000>(old, new)?;
    }
    let spec = doc["spec"].as_u64().ok_or(BAD)?;
    sorts(doc, index, &next["sorts"])?;
    let view = &mut doc["views"][index];
    rows::replace_order(view, next["itemIDs"].as_array().ok_or(BAD)?.clone(), spec)?;
    if let Some(groups) = view["groups"].as_array_mut() {
        for g in groups {
            let entries = &next["groups"][text(&g["id"])];
            g["groupItemIds"] = entries.clone();
        }
    }
    Ok(())
}
