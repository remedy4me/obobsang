//! A plain table is edited by overlaying cell contents on the stored rows.
//! Cell IALs, alignment metadata and unknown fields are never regenerated.
use super::*;

fn cells(stored: &mut Value, before: &Value, after: &Value) -> Result<()> {
    if before["Type"] != after["Type"]
        || stored["Type"] != before["Type"]
        || protected(stored)
        || before["Properties"] != after["Properties"]
        || stored.get("ID").is_some()
    {
        return Err(UNSUPPORTED);
    }
    if before["Type"] == "NodeTableCell" {
        if before["Children"] != after["Children"] {
            let mut nodes = children(after).to_owned();
            if let Some(first) = children(stored)
                .first()
                .filter(|v| v["Type"] == "NodeKramdownSpanIAL")
            {
                nodes.insert(0, first.clone());
            }
            let prefix = usize::from(nodes.len() > children(after).len());
            if children(stored).get(prefix..) != Some(children(before)) {
                return Err(UNSUPPORTED);
            }
            if nodes.is_empty() {
                stored.as_object_mut().ok_or(BAD)?.remove("Children");
            } else {
                stored["Children"] = Value::Array(nodes)
            }
        }
        Ok(())
    } else {
        rows(stored, before, after)
    }
}

fn rows(stored: &mut Value, before: &Value, after: &Value) -> Result<()> {
    let old = children(before);
    let new = children(after);
    let raw = stored["Children"].as_array_mut().ok_or(BAD)?;
    if old.len() != new.len() || old.len() != raw.len() {
        return Err(UNSUPPORTED);
    }
    for ((dest, left), right) in raw.iter_mut().zip(old).zip(new) {
        cells(dest, left, right)?
    }
    Ok(())
}

// Rows and cells lack stable IDs. A shape change is safe only if every
// child can be regenerated, without dropping any hidden cell attributes.
fn plain(stored: &Value, before: &Value) -> Result<()> {
    keys(stored, &["Type", "Data", "Children", "TableCellAlign"])?;
    if stored["Type"] != before["Type"]
        || stored.get("Data").is_some_and(|v| v != &before["Data"])
        || stored.get("TableCellAlign").is_some_and(|v| v != 0)
        || children(stored).len() != children(before).len()
    {
        return Err(UNSUPPORTED);
    }
    if stored["Type"] == "NodeTableCell" {
        if children(stored) != children(before) {
            return Err(UNSUPPORTED);
        }
    } else {
        for (raw, visible) in children(stored).iter().zip(children(before)) {
            plain(raw, visible)?
        }
    }
    Ok(())
}

pub(super) fn update(stored: &mut Value, before: &Value, after: &Value, now: &str) -> Result<()> {
    if before["TableAligns"] != after["TableAligns"]
        || children(before).len() != children(after).len()
    {
        if stored
            .get("TableAligns")
            .is_some_and(|v| v != &before["TableAligns"])
            || children(stored).len() != children(before).len()
        {
            return Err(UNSUPPORTED);
        }
        for (raw, visible) in children(stored).iter().zip(children(before)) {
            plain(raw, visible)?
        }
        stored["Children"] = after["Children"].clone();
        stored["TableAligns"] = after["TableAligns"].clone();
    } else {
        rows(stored, before, after)?;
    }
    if let Some(widths) = after["Properties"].get("colgroup") {
        stored["Properties"]["colgroup"] = widths.clone()
    } else {
        stored["Properties"]
            .as_object_mut()
            .ok_or(BAD)?
            .remove("colgroup");
    }
    touch(stored, now)?;
    // Fail the whole batch if any display-only value would be lost.
    let mut check = block_dom::read::renderer_block(&renderer_image::render(stored)?)?;
    check["Properties"]
        .as_object_mut()
        .ok_or(BAD)?
        .remove("updated");
    if let Some(v) = before["Properties"].get("updated") {
        check["Properties"]["updated"] = v.clone()
    }
    if check != *after {
        return Err(UNSUPPORTED);
    }
    Ok(())
}
