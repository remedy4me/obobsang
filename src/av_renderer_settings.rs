//! Native AV settings use three independent scopes: field definitions,
//! view headers and layout-local settings. Never replace a whole layout.
use super::*;

fn string(data: &Value, icon: bool) -> Result<&str> {
    let value = data
        .as_str()
        .filter(|s| s.len() <= 16 * 1024 && !s.contains('\0'))
        .ok_or(BAD)?;
    if icon && !value.is_empty() {
        // Only locally resolvable Unicode emoji sequences, no HTML or URLs.
        if value.len() > 128
            || !value.split('-').all(|part| {
                (2..=6).contains(&part.len())
                    && part.bytes().all(|b| b.is_ascii_hexdigit())
                    && u32::from_str_radix(part, 16)
                        .ok()
                        .and_then(char::from_u32)
                        .is_some_and(|ch| {
                            !ch.is_control() && !matches!(ch, '<' | '>' | '&' | '\'' | '"')
                        })
            })
        {
            return Err(BAD);
        }
    }
    Ok(value)
}

fn assign(node: &mut Value, key: &str, value: Value) -> Result<()> {
    if !fields::canonical(node, &[key])
        || !node[key].is_null()
            && (node[key].is_boolean() != value.is_boolean()
                || node[key].is_string() != value.is_string()
                || node[key].is_number() != value.is_number())
    {
        return Err(BAD);
    }
    node[key] = value;
    Ok(())
}

pub(super) fn apply(doc: &mut Value, index: usize, op: &Value) -> Result<()> {
    let a = text(&op["action"]);
    let data = &op["data"];
    match a {
        "setAttrViewColIcon" | "setAttrViewColDesc" => {
            let id = native(&op["id"])?;
            let icon = a.ends_with("Icon");
            let val = string(data, icon)?;
            let kv = doc["keyValues"]
                .as_array_mut()
                .ok_or(BAD)?
                .iter_mut()
                .find(|kv| kv["key"]["id"] == id)
                .ok_or(BAD)?;
            assign(
                &mut kv["key"],
                if icon { "icon" } else { "desc" },
                val.into(),
            )?;
            // Stored group keys are snapshots. Keep their presentation in sync
            // without modifying the membership or automatically un-hiding rows.
            for view in doc["views"].as_array_mut().ok_or(BAD)? {
                if view["group"]["field"] != id {
                    continue;
                }
                if let Some(groups) = view["groups"].as_array_mut() {
                    for g in groups {
                        if !g["groupKey"].is_null() {
                            if g["groupKey"]["id"] != id {
                                return Err(BAD);
                            }
                            assign(
                                &mut g["groupKey"],
                                if icon { "icon" } else { "desc" },
                                val.into(),
                            )?;
                        }
                    }
                }
            }
            return Ok(());
        }
        "sortAttrViewView" => {
            let id = native(&op["id"])?;
            let previous = text(&op["previousID"]);
            let from = writable_view_index(doc, id)?;
            if !previous.is_empty() {
                writable_view_index(doc, previous)?;
            }
            if id != previous {
                let views = doc["views"].as_array_mut().ok_or(BAD)?;
                let moved = views.remove(from);
                let to = position(views, previous, |v| text(&v["id"]))?;
                views.insert(to, moved);
            }
            return Ok(());
        }
        "setAttrViewViewName" | "setAttrViewViewIcon" | "setAttrViewViewDesc" => {
            let i = writable_view_index(doc, native(&op["id"])?)?;
            let prop = match a {
                "setAttrViewViewName" => "name",
                "setAttrViewViewDesc" => "desc",
                _ => "icon",
            };
            let val = string(data, prop == "icon")?.trim();
            if prop == "name"
                && (val.is_empty() || val.len() > 4096 || val.chars().any(char::is_control))
            {
                return Err(BAD);
            }
            return assign(&mut doc["views"][i], prop, val.into());
        }
        "setAttrViewCoverFromAssetKeyID" => {
            let id = text(&op["keyID"]);
            if !id.is_empty() && field(doc, id)?["key"]["type"] != "mAsset" {
                return Err(BAD);
            }
        }
        _ => {}
    }
    let view = &mut doc["views"][index];
    let kind = text(&view["type"]).to_owned();
    let card = matches!(kind.as_str(), "gallery" | "kanban");
    let flag = || data.as_bool().ok_or(BAD);
    let integer = |min, max| data.as_u64().filter(|x| (min..=max).contains(x)).ok_or(BAD);
    if !view[&kind].is_object() {
        return Err(BAD);
    }
    let layout = &mut view[&kind];
    match a {
        "hideAttrViewName" => assign(view, "hideAttrViewName", flag()?.into()),
        "setAttrViewPageSize" => assign(view, "pageSize", integer(1, 10000)?.into()),
        "setAttrViewShowIcon" => {
            if layout["showRelationIcon"].is_null() {
                let previous = layout["showIcon"] == true;
                assign(layout, "showRelationIcon", previous.into())?;
            }
            assign(layout, "showIcon", flag()?.into())
        }
        "setAttrViewShowRelationIcon" => assign(layout, "showRelationIcon", flag()?.into()),
        "setAttrViewWrapField" => {
            let wrap = flag()?;
            for f in layout[if card { "fields" } else { "columns" }]
                .as_array_mut()
                .ok_or(BAD)?
            {
                assign(f, "wrap", wrap.into())?;
            }
            assign(layout, "wrapField", wrap.into())
        }
        "setAttrViewColFullRow" if card => {
            let col = native(&op["id"])?;
            let mut columns = layout["fields"]
                .as_array_mut()
                .ok_or(BAD)?
                .iter_mut()
                .filter(|v| v["id"] == col);
            let f = columns.next().ok_or(BAD)?;
            if columns.next().is_some() {
                return Err(BAD);
            }
            assign(f, "fullRow", flag()?.into())
        }
        "setAttrViewCardWidth" if card => assign(layout, "cardWidth", integer(140, 600)?.into()),
        "setAttrViewCardAspectRatioValue" if card => assign(
            layout,
            "cardAspectRatioValue",
            data.as_f64()
                .filter(|v| (0.25..=2.5).contains(v))
                .ok_or(BAD)?
                .into(),
        ),
        "setAttrViewCardLayout" if card => assign(layout, "cardLayout", integer(0, 1)?.into()),
        "setAttrViewFitImage" if card => assign(layout, "fitImage", flag()?.into()),
        "setAttrViewDisplayFieldName" if card => assign(layout, "displayFieldName", flag()?.into()),
        "setAttrViewDisplayEmptyFields" if card => {
            assign(layout, "displayEmptyFields", flag()?.into())
        }
        "setAttrViewFillColBackgroundColor" if kind == "kanban" => {
            assign(layout, "fillColBackgroundColor", flag()?.into())
        }
        "setAttrViewCoverFrom" if card => assign(layout, "coverFrom", integer(0, 2)?.into()),
        "setAttrViewCoverFromAssetKeyID" if card => {
            assign(layout, "coverFromAssetKeyID", text(&op["keyID"]).into())
        }
        _ => Err(BAD),
    }
}
