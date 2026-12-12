//! The Protyle ghost row and the inserted row must agree on group defaults.
//! Only the preview allocates temporary IDs. It never saves a resource.
use super::*;

pub(super) fn group_value(
    doc: &Value,
    view: &Value,
    group_id: &str,
    previous: &str,
    values: &mut HashMap<String, Value>,
) -> Result<()> {
    if group_id.is_empty() {
        return Ok(());
    }
    group_write::check_rule(doc, view)?;
    let item_ids = group_write::rows(doc, view)?;
    let grouping = groups::build(doc, view, &item_ids)?.ok_or(BAD)?;
    let target = grouping
        .groups
        .iter()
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
    Ok(())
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
    let mut values = if has_filters(view) {
        let matched = filter::evaluate(doc, view)?;
        filter::initial_values(doc, view, &matched, now)?
    } else {
        HashMap::new()
    };
    group_value(doc, view, group, previous, &mut values)?;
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
