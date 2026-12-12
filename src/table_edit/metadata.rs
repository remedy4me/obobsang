//! A native BlockDOM save duplicates cell properties in a leading span IAL,
//! and TableCellAlign in the style. Accept only exact redundant copies.
//! Drop those copies when changing the corresponding source attributes.
use super::{INVALID, children};
use crate::Result;
use serde_json::{Value, json};

pub(super) fn marker(cell: &Value) -> Result<usize> {
    let Some(first) = children(cell)?.first() else {
        return Ok(0);
    };
    if first["Type"] != "NodeKramdownSpanIAL" {
        return Ok(0);
    }
    if first.as_object().is_none_or(|m| m.len() != 2) {
        return Err(INVALID);
    }
    let props = cell["Properties"].as_object().ok_or(INVALID)?;
    let mut rest = first["Data"]
        .as_str()
        .and_then(|s| s.strip_prefix("{:"))
        .and_then(|s| s.strip_suffix('}'))
        .ok_or(INVALID)?;
    let mut seen = vec![];
    while !rest.is_empty() {
        let (key, value) = rest
            .strip_prefix(' ')
            .and_then(|s| s.split_once("=\""))
            .ok_or(INVALID)?;
        let (value, end) = value.split_once('"').ok_or(INVALID)?;
        if !matches!(key, "class" | "style" | "colspan" | "rowspan")
            || seen.contains(&key)
            || props.get(key).and_then(Value::as_str) != Some(value)
        {
            return Err(INVALID);
        }
        seen.push(key);
        rest = end;
    }
    if seen.is_empty() || seen.len() != props.len() {
        return Err(INVALID);
    }
    Ok(1)
}

pub(super) fn style(cell: &Value) -> Result<Option<&str>> {
    let Some(style) = cell["Properties"].get("style") else {
        return Ok(None);
    };
    let s = style.as_str().ok_or(INVALID)?;
    if !s.to_ascii_lowercase().contains("text-align") {
        return Ok(None);
    }
    let suffix = match cell["TableCellAlign"].as_u64() {
        Some(1) => "text-align: left;",
        Some(2) => "text-align: center;",
        Some(3) => "text-align: right;",
        _ => return Err(INVALID),
    };
    let prefix = s.strip_suffix(suffix).ok_or(INVALID)?.trim_end();
    if !prefix.is_empty()
        && (!prefix.ends_with(';') || prefix.to_ascii_lowercase().contains("text-align"))
    {
        return Err(INVALID);
    }
    Ok(Some(prefix))
}

pub(super) fn detach(cell: &mut Value) -> Result<()> {
    if marker(cell)? != 0 {
        let parts = cell["Children"].as_array_mut().ok_or(INVALID)?;
        parts.remove(0);
        if parts.is_empty() {
            cell.as_object_mut().unwrap().remove("Children");
        }
    }
    Ok(())
}

pub(super) fn detach_alignment(cell: &mut Value) -> Result<()> {
    if let Some(prefix) = style(cell)? {
        let prefix = prefix.to_string();
        detach(cell)?;
        if prefix.is_empty() {
            cell["Properties"].as_object_mut().unwrap().remove("style");
        } else {
            cell["Properties"]["style"] = json!(prefix);
        }
    }
    Ok(())
}
