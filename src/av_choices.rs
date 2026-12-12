//! SiYuan stores both select and mSelect in Value.MSelect. The IPC payload
//! is a JSON string array, never the joined display label or client colors.
use super::{CellEdit, array, invalid, text};
use crate::{Error, Result, blocks};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

fn is_choice(key: &Value) -> bool {
    matches!(text(&key["type"]), "select" | "mSelect")
}

pub(super) fn catalog(key: &Value) -> Option<HashMap<&str, &str>> {
    if !is_choice(key) {
        return None;
    }
    let mut colors = HashMap::new();
    for entry in key["options"].as_array()? {
        let name = entry["name"].as_str()?;
        let color = match entry.get("color") {
            None => "",
            Some(value) => value.as_str()?,
        };
        // Built-in indices 1..14, custom palette indices 15..78. Preserve
        // original spellings and let the kernel resolve custom colors.
        if name.trim().is_empty()
            || name.contains('\0')
            || !color.trim().is_empty() && !matches!(color.trim().parse::<u8>(), Ok(1..=78))
            || colors.insert(name, color).is_some()
        {
            return None;
        }
    }
    (!colors.is_empty()).then_some(colors)
}

pub(super) fn options(key: &Value) -> Vec<String> {
    if catalog(key).is_none() {
        return Vec::new();
    }
    array(&key["options"])
        .iter()
        .map(|v| text(&v["name"]).to_owned())
        .collect()
}

pub(super) fn selected(cell: &Value) -> Vec<String> {
    array(&cell["mSelect"])
        .iter()
        .map(|v| text(&v["content"]).to_owned())
        .collect()
}

fn valid_cell(key: &Value, cell: &Value, colors: &HashMap<&str, &str>) -> bool {
    if cell.is_null() {
        return true;
    }
    if cell["type"] != key["type"]
        || cell["keyID"] != key["id"]
        || text(&cell["id"]).is_empty()
        || !cell["mSelect"].is_null() && !cell["mSelect"].is_array()
        || cell["isDetached"] == true
    {
        return false;
    }
    let values = array(&cell["mSelect"]);
    let mut seen = HashSet::new();
    (key["type"] != "select" || values.len() <= 1)
        && values.iter().all(|v| {
            let name = text(&v["content"]);
            colors.contains_key(name) && seen.insert(name)
        })
}

pub(super) fn editable(key: &Value, cell: &Value, catalog: Option<&HashMap<&str, &str>>) -> bool {
    catalog.is_some_and(|colors| valid_cell(key, cell, colors))
}

// Store::av has already checked column and row addresses for duplicates.
// Stage changes in the caller's document so the entire batch, including
// regular text/number edits, shares a single revision compare-and-swap.
pub(super) fn apply(db: &Connection, doc: &mut Value, edit: &CellEdit, now: i64) -> Result<bool> {
    let fields = doc["keyValues"].as_array_mut().ok_or_else(invalid)?;
    let column = fields
        .iter()
        .position(|f| f["key"]["id"] == edit.column)
        .ok_or_else(invalid)?;
    let field = &fields[column];
    let key = &field["key"];
    if !is_choice(key) {
        return Ok(false);
    }

    let mut primary = fields.iter().filter(|f| f["key"]["type"] == "block");
    let rows = primary.next().ok_or_else(invalid)?;
    if primary.next().is_some()
        || !array(&rows["values"])
            .iter()
            .any(|v| v["blockID"] == edit.row && v["type"] == "block" && v["block"].is_object())
    {
        return Err(Error::Invalid("数据库主键行缺失或不明确"));
    }
    let colors = catalog(key).ok_or(Error::Invalid("列选项缺失、重复或无效"))?;
    let names: Vec<String> = serde_json::from_str(&edit.text).map_err(|_| invalid())?;
    if names.len() > colors.len() || key["type"] == "select" && names.len() > 1 {
        return Err(invalid());
    }
    let values = array(&field["values"]);
    let position = values.iter().position(|v| v["blockID"] == edit.row);
    let old = position.map(|i| &values[i]).unwrap_or(&Value::Null);
    if !valid_cell(key, old, &colors) {
        return Err(invalid());
    }
    let previous: HashMap<_, _> = array(&old["mSelect"])
        .iter()
        .map(|v| (text(&v["content"]), v))
        .collect();
    let mut seen = HashSet::new();
    let mut choices = Vec::with_capacity(names.len());
    for name in &names {
        let color = colors
            .get(name.as_str())
            .ok_or(Error::Invalid("请选择已有选项"))?;
        if !seen.insert(name) {
            return Err(Error::Invalid("请勿重复选择同一选项"));
        }
        // Preserve extensions on retained selections. Newly selected values
        // receive only the native content/color pair, not option metadata.
        let mut value = previous
            .get(name.as_str())
            .copied()
            .cloned()
            .unwrap_or_else(|| json!({"content":name}));
        value["color"] = json!(color);
        choices.push(value);
    }
    let mut cell = if position.is_some() {
        old.clone()
    } else {
        if choices.is_empty() {
            return Ok(true);
        }
        let id = blocks::new_id(db, &blocks::stamp(db)?)?;
        json!({"id":id,"keyID":edit.column,"blockID":edit.row,"type":key["type"],"createdAt":now})
    };
    if fields
        .iter()
        .flat_map(|f| array(&f["values"]))
        .filter(|v| v["id"] == cell["id"])
        .count()
        != usize::from(position.is_some())
    {
        return Err(Error::Invalid("数据库单元格 ID 重复"));
    }
    // Value.SetUpdatedAt distinguishes a newly filled value from a default.
    cell["updatedAt"] = json!(if cell["createdAt"] == now {
        now + 1000
    } else {
        now
    });
    if choices.is_empty() {
        // Go's json:"mSelect,omitempty" keeps the value identity when cleared.
        cell.as_object_mut().ok_or_else(invalid)?.remove("mSelect");
    } else {
        cell["mSelect"] = Value::Array(choices);
    }
    let values = &mut fields[column]["values"];
    if values.is_null() {
        *values = json!([]);
    }
    let values = values.as_array_mut().ok_or_else(invalid)?;
    if let Some(index) = position {
        values[index] = cell;
    } else {
        values.push(cell);
    }
    Ok(true)
}
