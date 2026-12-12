//! The Protyle ghost row and the inserted row must use the same visible neighbour.
//! Only the preview allocates temporary IDs. It never saves a resource.
use super::*;

fn group_value(
    doc: &Value,
    view: &Value,
    group_id: &str,
    previous: &str,
    values: &mut HashMap<String, Value>,
) -> Result<Option<Group>> {
    if group_id.is_empty() {
        return Ok(None);
    }
    group_write::check_rule(doc, view)?;
    let item_ids = group_write::rows(doc, view)?;
    let grouping = groups::build(doc, view, &item_ids)?.ok_or(BAD)?;
    let target = grouping
        .groups
        .into_iter()
        .find(|g| g.id == group_id)
        .ok_or(BAD)?;
    if !previous.is_empty() && !target.rows.iter().any(|id| id == previous) {
        return Err(BAD);
    }
    let key = &field(doc, &grouping.field)?["key"];
    let choice = if target.empty {
        json!([])
    } else {
        let catalog = choices::catalog(key).ok_or(BAD)?;
        let color = catalog.get(target.label.as_str()).ok_or(BAD)?;
        json!([{"content":target.label,"color":color}])
    };
    values.insert(grouping.field, json!({"mSelect":choice}));
    Ok(Some(target))
}

fn neighbour<'a>(
    doc: &'a Value,
    view: &'a Value,
    group: Option<&'a Group>,
    previous: &'a str,
    mut matched: HashSet<String>,
) -> Result<Option<&'a str>> {
    if group.is_some_and(|g| g.hidden) {
        return Ok(None);
    }
    if !previous.is_empty() {
        // The explicit anchor belongs to this group (checked above), but it
        // may no longer pass the filter. Never substitute an unrelated row.
        return Ok(matched.contains(previous).then_some(previous));
    }
    // Inserting at the start uses the first visible item, before pagination.
    // An incomplete manual order is followed by the remaining primary rows.
    let mut ids: Vec<_> = if let Some(group) = group {
        group
            .rows
            .iter()
            .map(String::as_str)
            .filter(|id| matched.contains(*id))
            .collect()
    } else {
        row_order(view)
            .iter()
            .map(text)
            .chain(
                array(&primary(doc)?["values"])
                    .iter()
                    .map(|v| text(&v["blockID"])),
            )
            .filter(|id| matched.remove(*id))
            .collect()
    };
    crate::api::sort_av_rows(doc, view, &mut ids)?;
    Ok(ids.first().copied())
}

pub(super) fn row_values(
    doc: &Value,
    view: &Value,
    group_id: &str,
    previous: &str,
    matched: HashSet<String>,
    now: i64,
) -> Result<HashMap<String, Value>> {
    let mut explicit = HashMap::new();
    let group = group_value(doc, view, group_id, previous, &mut explicit)?;
    if !has_filters(view) {
        return Ok(explicit);
    }
    let mut values = filter::initial_values(doc, view, now, || {
        neighbour(doc, view, group.as_ref(), previous, matched)
    })?;
    values.extend(explicit);
    Ok(values)
}

pub(crate) fn api_defaults(
    db: &rusqlite::Connection,
    doc: &Value,
    view: &Value,
    group: &str,
    previous: &str,
    adding: &str,
) -> Result<Value> {
    for id in [group, previous, adding] {
        if !id.is_empty() && !valid(id) {
            return Err(BAD);
        }
    }
    if !has_filters(view) && group.is_empty() {
        return Ok(json!({"values":null}));
    }
    let now: i64 = db.query_row(
        "SELECT CAST(unixepoch('subsec')*1000 AS INTEGER)",
        [],
        |row| row.get(0),
    )?;
    let matched = if has_filters(view) {
        filter::evaluate(doc, view)?
    } else {
        HashSet::new()
    };
    let mut values = row_values(doc, view, group, previous, matched, now)?;
    if values.is_empty() {
        return Ok(json!({"values":null}));
    }
    let stamp = blocks::stamp(db)?;
    for (column, cell) in &mut values {
        let kind = text(&field(doc, column)?["key"]["type"]);
        cell["id"] = blocks::new_id(db, &stamp)?.into();
        cell["keyID"] = json!(column);
        cell["type"] = kind.into();
        if !adding.is_empty() {
            cell["blockID"] = adding.into()
        }
        if kind == "block" {
            cell["block"] = json!({"content":""})
        }
        if matches!(kind, "select" | "mSelect") && array(&cell["mSelect"]).is_empty() {
            cell.as_object_mut().ok_or(BAD)?.remove("mSelect");
        }
        cell["createdAt"] = now.into();
        cell["updatedAt"] = (now + 1000).into();
    }
    Ok(json!({"values":values}))
}
