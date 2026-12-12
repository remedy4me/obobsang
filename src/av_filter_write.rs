//! Write the subset of native view filters representable by the editor.
//! Reading supports nested rules. Never flatten an existing tree on save.
use super::{
    Column, Error, Result, Store, array, choices, filter, has_filters, text, writable_view_index,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const INVALID: Error = Error::Invalid("筛选条件或字段值无效");
const READ_ONLY: Error = Error::Invalid("此视图的筛选配置无法安全替换");
const LIMIT: usize = 64;

fn supported(key: &Value) -> bool {
    let id = text(&key["id"]);
    if id.trim().is_empty() || id.contains('\0') || id.len() > 1024 {
        return false;
    }
    match text(&key["type"]) {
        "select" | "mSelect" => choices::catalog(key).is_some(),
        "block" | "text" | "number" | "url" | "email" | "phone" | "checkbox" | "date" => true,
        _ => false,
    }
}

pub(super) fn fields(doc: &Value) -> Vec<Column> {
    array(&doc["keyValues"])
        .iter()
        .map(|field| &field["key"])
        .filter(|key| supported(key))
        .map(Column::from_key)
        .collect()
}

fn known(value: &Value, keys: &[&str]) -> Result<()> {
    if value
        .as_object()
        .is_some_and(|obj| obj.keys().all(|k| keys.contains(&k.as_str())))
    {
        Ok(())
    } else {
        Err(INVALID)
    }
}

fn validate_value(key: &Value, op: &str, value: &mut Value) -> Result<()> {
    let kind = text(&key["type"]);
    let name = if matches!(kind, "select" | "mSelect") {
        "mSelect"
    } else {
        kind
    };
    known(value, &["type", name])?;
    if value["type"] != kind || !filter::valid_operator(kind, op) {
        return Err(INVALID);
    }
    let unary = matches!(op, "Is empty" | "Is not empty");
    if value.get(name).is_none() && (unary || matches!(op, "Is true" | "Is false")) {
        return Ok(());
    }
    let payload = &mut value[name];
    match kind {
        "mSelect" | "select" => {
            let colors = choices::catalog(key).ok_or(INVALID)?;
            let selected = payload.as_array_mut().ok_or(INVALID)?;
            if selected.len() > colors.len() || (!unary && selected.is_empty()) {
                return Err(INVALID);
            }
            let mut seen = HashSet::new();
            for item in selected {
                known(item, &["content", "color"])?;
                let name = text(&item["content"]);
                let color = colors.get(name).ok_or(INVALID)?;
                if !seen.insert(name.to_owned())
                    || item.get("color").is_some_and(|v| !v.is_string())
                {
                    return Err(INVALID);
                }
                // Selection is by exact name. Never trust a client-supplied palette.
                item["color"] = json!(color);
            }
        }
        "number" => {
            known(
                payload,
                &["content", "isNotEmpty", "format", "formattedContent"],
            )?;
            if payload
                .get("content")
                .is_some_and(|v| !v.as_f64().is_some_and(f64::is_finite))
                || payload.get("isNotEmpty").is_some_and(|v| !v.is_boolean())
                || ["format", "formattedContent"]
                    .iter()
                    .any(|&k| payload.get(k).is_some_and(|v| v != ""))
                || !unary && (payload["isNotEmpty"] != true || !payload["content"].is_number())
            {
                return Err(INVALID);
            }
        }
        "checkbox" => {
            known(payload, &["checked"])?;
            let checked = payload["checked"].as_bool().ok_or(INVALID)?;
            if op == "Is true" && !checked || op == "Is false" && checked {
                return Err(INVALID);
            }
        }
        _ => {
            known(payload, &["content"])?;
            if unary && payload.get("content").is_none() {
                return Ok(());
            }
            let content = payload["content"].as_str().ok_or(INVALID)?;
            if content.len() > 4096 || content.contains('\0') || !unary && content.trim().is_empty()
            {
                return Err(INVALID);
            }
        }
    }
    Ok(())
}

fn relative_period(period: &Value) -> Result<()> {
    known(period, &["count", "unit", "direction"])?;
    let direction = period["direction"].as_i64().ok_or(INVALID)?;
    let count = period["count"].as_u64().ok_or(INVALID)?;
    if !matches!(period["unit"].as_u64(), Some(0..=3))
        || !(-1..=1).contains(&direction)
        || count > 999
        || (count == 0 && direction != 0)
    {
        return Err(INVALID);
    }
    Ok(())
}

// Editing is intentionally stricter than rendering. For example a date
// operand with isNotEmpty=false would silently disable a saved comparison.
fn validate_date(leaf: &Value) -> Result<()> {
    known(
        leaf,
        &[
            "column",
            "operator",
            "value",
            "valueSource",
            "dateEndpoint",
            "relativeDate",
            "relativeDate2",
        ],
    )?;
    let op = text(&leaf["operator"]);
    let value = &leaf["value"];
    known(value, &["type", "date"])?;
    if value["type"] != "date"
        || !filter::valid_operator("date", op)
        || leaf
            .get("dateEndpoint")
            .is_some_and(|v| !matches!(v.as_str(), Some("" | "start" | "end")))
    {
        return Err(INVALID);
    }
    let between = op == "Is between";
    let empty_test = matches!(op, "Is empty" | "Is not empty");
    let relative = leaf.get("relativeDate");
    if let Some(period) = relative {
        if empty_test {
            return Err(INVALID);
        }
        relative_period(period)?;
    }
    match (relative.is_some() && between, leaf.get("relativeDate2")) {
        (true, Some(period)) => relative_period(period)?,
        (false, None) => {}
        _ => return Err(INVALID),
    }
    let fixed = relative.is_none() && !empty_test;
    let Some(date) = value.get("date") else {
        return if fixed { Err(INVALID) } else { Ok(()) };
    };
    known(
        date,
        &[
            "content",
            "content2",
            "hasEndDate",
            "isNotTime",
            "isNotEmpty",
            "isNotEmpty2",
            "formattedContent",
        ],
    )?;
    if date.get("isNotTime").is_some_and(|v| !v.is_boolean())
        || date.get("formattedContent").is_some_and(|v| v != "")
        || date.get("hasEndDate").is_some_and(|v| !v.is_boolean())
        || (date["hasEndDate"] == true) != (fixed && between)
    {
        return Err(INVALID);
    }
    for (stamp, present, required) in [
        ("content", "isNotEmpty", fixed),
        ("content2", "isNotEmpty2", fixed && between),
    ] {
        let ms = date
            .get(stamp)
            .map_or(Ok(0), |v| v.as_i64().ok_or(INVALID))?;
        if date.get(present).is_some_and(|v| !v.is_boolean())
            || (date[present] == true) != required
            || (ms != 0) != required
            || !crate::av::date::TIMESTAMP_RANGE.contains(&ms)
        {
            return Err(INVALID);
        }
    }
    Ok(())
}

// Native setters wrap flat legacy conditions in an implicit AND root, even
// when clearing. Empty OR is a genuine reject-all filter and is read only.
fn normalize(doc: &Value, input: Value) -> Result<Value> {
    let Value::Array(mut conditions) = input else {
        return Err(INVALID);
    };
    let mut combination = "and";
    if conditions.len() == 1
        && (conditions[0].get("combination").is_some() || conditions[0].get("filters").is_some())
    {
        let mut root = conditions.pop().ok_or(INVALID)?;
        known(
            &root,
            &["column", "operator", "value", "combination", "filters"],
        )?;
        if root.get("column").is_some_and(|v| v != "")
            || root.get("operator").is_some_and(|v| v != "")
            || !root["value"].is_null()
        {
            return Err(INVALID);
        }
        combination = match root["combination"].as_str() {
            Some("and") => "and",
            Some("or") => "or",
            _ => return Err(INVALID),
        };
        conditions = match root["filters"].take() {
            Value::Null => vec![],
            Value::Array(children) => children,
            _ => return Err(INVALID),
        };
    }
    let mut root = json!({"column":"","operator":"","value":null,"combination":combination});
    if conditions.is_empty() {
        return if combination == "and" {
            Ok(json!([root]))
        } else {
            Err(INVALID)
        };
    }
    if conditions.len() > LIMIT {
        return Err(Error::Invalid("最多可编辑 64 条筛选条件"));
    }
    let keys: HashMap<_, _> = array(&doc["keyValues"])
        .iter()
        .map(|entry| &entry["key"])
        .map(|key| (text(&key["id"]), key))
        .collect();
    for leaf in &mut conditions {
        if leaf
            .get("valueSource")
            .is_some_and(|s| s != "" && s != "stored")
        {
            return Err(INVALID);
        }
        let key = keys
            .get(text(&leaf["column"]))
            .filter(|key| supported(key))
            .ok_or(INVALID)?;
        if key["type"] == "date" {
            validate_date(leaf)?;
            continue;
        }
        known(leaf, &["column", "operator", "value", "valueSource"])?;
        let op = leaf["operator"].as_str().ok_or(INVALID)?.to_owned();
        validate_value(key, &op, &mut leaf["value"])?;
    }
    root["filters"] = Value::Array(conditions);
    Ok(Value::Array(vec![root]))
}

pub(super) fn editable(doc: &Value, view: &Value) -> bool {
    let layout_rules = &view[text(&view["type"])]["filters"];
    if writable_view_index(doc, text(&view["id"])).is_err()
        || doc["subItems"]["enabled"] == true
        || view["subItemsDisplay"] == "nested"
        || !layout_rules.is_null() && !layout_rules.as_array().is_some_and(Vec::is_empty)
        || array(&doc["keyValues"])
            .iter()
            .filter(|entry| entry["key"]["type"] == "block")
            .count()
            != 1
    {
        return false;
    }
    !has_filters(view) || normalize(doc, view["filters"].clone()).is_ok()
}

impl Store {
    pub fn set_table_filters(
        &self,
        id: i64,
        revision: i64,
        view: &str,
        filters: Value,
    ) -> Result<()> {
        let (_, current, mut doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        let i = writable_view_index(&doc, view)?;
        let selected = &doc["views"][i];
        if !editable(&doc, selected) {
            return Err(READ_ONLY);
        }
        if has_filters(selected) {
            filter::evaluate(&doc, selected)?;
        }
        let replacement = normalize(&doc, filters)?;
        if selected["filters"] == replacement
            || !has_filters(selected) && replacement[0]["filters"].is_null()
        {
            return Ok(());
        }
        // The source kernel keeps groupItemIds, groupHidden, and groupCreated
        // unchanged on a filter-only update. Visibility is a render-time result.
        doc["views"][i]["filters"] = replacement;
        let updated = &doc["views"][i];
        if has_filters(updated) {
            filter::evaluate(&doc, updated)?;
        }
        self.write_table(id, revision, &doc)
    }
}
