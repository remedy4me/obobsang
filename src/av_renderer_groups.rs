//! Group state is stored per view, not copied to unrelated views or columns.
//! Delegate membership and color calculation to the shared group builder.
use super::*;

fn rule(db: &rusqlite::Connection, doc: &mut Value, i: usize, data: &Value) -> Result<()> {
    let view = &doc["views"][i];
    if !data.is_null()
        && (!data.is_object()
            || data.as_object().is_some_and(|map| {
                map.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "field" | "order" | "method" | "hideEmpty" | "range" | "valueSource"
                    )
                })
            }))
    {
        return Err(BAD);
    }
    if data.is_null()
        || (data.get("field").is_some() && (data["field"].is_null() || data["field"] == ""))
    {
        if !data.is_null()
            && data
                .as_object()
                .ok_or(BAD)?
                .values()
                .any(|v| !v.is_null() && v != "" && v != 0 && v != false)
        {
            return Err(BAD);
        }
        return group_write::assign(db, doc, i, None, false);
    }
    let field = native(&data["field"])?;
    if !data["method"].is_null() && data["method"] != 0
        || !data["range"].is_null()
        || !data["valueSource"].is_null()
            && data["valueSource"] != "stored"
            && data["valueSource"] != ""
    {
        return Err(BAD);
    }
    let order = if data["order"].is_null() {
        0
    } else {
        data["order"].as_u64().filter(|n| *n <= 3).ok_or(BAD)?
    };
    let hide = if data["hideEmpty"].is_null() {
        false
    } else {
        data["hideEmpty"].as_bool().ok_or(BAD)?
    };
    let same = view["group"]["field"] == field;
    // SiYuan initializes a new select group in option order even when the
    // frontend sends order=0. Subsequent edits can choose 0/1/2/3.
    if same {
        doc["views"][i]["group"]["order"] = order.into()
    }
    group_write::assign(db, doc, i, Some(field), hide)?;
    if data["valueSource"] == "stored" {
        doc["views"][i]["group"]["valueSource"] = json!("stored")
    }
    Ok(())
}

pub(super) fn apply(
    db: &rusqlite::Connection,
    doc: &mut Value,
    i: usize,
    op: &Value,
) -> Result<()> {
    let action = text(&op["action"]);
    let data = &op["data"];
    match action {
        "setAttrViewGroup" => return rule(db, doc, i, op.get("data").ok_or(BAD)?),
        "removeAttrViewGroup" => return group_write::assign(db, doc, i, None, false),
        _ => {}
    }
    group_write::check_rule(doc, &doc["views"][i])?;
    let view = &mut doc["views"][i];
    if view["group"].is_null() {
        return Err(BAD);
    }
    let groups = view["groups"].as_array_mut().ok_or(BAD)?;
    if groups.is_empty()
        || groups
            .iter()
            .any(|g| !fields::canonical(g, &["id", "groupHidden", "groupFolded", "groupSort"]))
    {
        return Err(BAD);
    }
    let flag = || data.as_bool().ok_or(BAD);
    match action {
        "foldAttrViewGroups" => {
            let changes = data.as_object().ok_or(BAD)?;
            if changes.is_empty() || changes.len() > groups.len() {
                return Err(BAD);
            }
            let mut n = 0;
            for g in groups {
                if let Some(fold) = changes.get(text(&g["id"])) {
                    g["groupFolded"] = fold.as_bool().ok_or(BAD)?.into();
                    n += 1;
                }
            }
            if n != changes.len() {
                return Err(BAD);
            }
        }
        "hideAttrViewAllGroups" => {
            let hidden = if flag()? { 2 } else { 0 };
            for g in groups {
                g["groupHidden"] = hidden.into()
            }
        }
        "hideAttrViewGroup" | "foldAttrViewGroup" | "sortAttrViewGroup" => {
            let id = native(&op["id"])?;
            let target = groups.iter().position(|g| g["id"] == id).ok_or(BAD)?;
            match action {
                "hideAttrViewGroup" => {
                    groups[target]["groupHidden"] =
                        data.as_u64().filter(|n| *n <= 2).ok_or(BAD)?.into()
                }
                "foldAttrViewGroup" => groups[target]["groupFolded"] = flag()?.into(),
                _ => {
                    let moved = groups.remove(target);
                    let at = position(groups, text(&op["previousID"]), |g| text(&g["id"]))?;
                    groups.insert(at, moved);
                    for (i, g) in groups.iter_mut().enumerate() {
                        g["groupSort"] = i.into()
                    }
                    view["group"]["order"] = json!(2);
                }
            }
        }
        _ => return Err(BAD),
    }
    Ok(())
}
