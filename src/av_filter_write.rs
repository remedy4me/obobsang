//! Write the subset of native view filters representable by the editor.
//! Normalize every supported group without flattening or sorting its children.
use super::{
    Column, Error, Result, Store, array, choices, filter, has_filters, text, writable_view_index,
};
use rusqlite::{Transaction, TransactionBehavior};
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

pub(super) fn fields(doc: &Value, catalog: &filter::Catalog) -> Vec<Column> {
    let mut bytes = 4 * 1024 * 1024;
    array(&doc["keyValues"])
        .iter()
        .map(|field| &field["key"])
        .filter_map(|key| {
            if supported(key) {
                Some(Column::from_key(key))
            } else {
                catalog.column(key, &mut bytes)
            }
        })
        .collect()
}

pub(super) fn known(value: &Value, keys: &[&str]) -> Result<()> {
    if value
        .as_object()
        .is_some_and(|obj| obj.keys().all(|k| keys.contains(&k.as_str())))
    {
        Ok(())
    } else {
        Err(INVALID)
    }
}

pub(super) fn validate_value(key: &Value, op: &str, value: &mut Value) -> Result<()> {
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
pub(super) fn validate_date(leaf: &Value) -> Result<()> {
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

// kernel/av.MaxFilterNestingDepth counts group levels from zero at the
// canonical root. The implicit root around a legacy list counts too.
const LAST_GROUP: usize = 3;
struct Schema<'a> {
    catalog: &'a filter::Catalog,
    versions: Option<&'a HashMap<String, String>>,
    keys: HashMap<&'a str, &'a Value>,
    groups: usize,
    leaves: usize,
}

fn grouped(node: &Value) -> bool {
    node.get("combination").is_some() || node.get("filters").is_some()
}

impl Schema<'_> {
    fn leaf(&mut self, leaf: &mut Value) -> Result<()> {
        self.leaves += 1;
        if self.leaves > LIMIT {
            return Err(Error::Invalid("最多可编辑 64 条筛选条件"));
        }
        if leaf
            .get("valueSource")
            .is_some_and(|s| s != "" && s != "stored")
        {
            return Err(INVALID);
        }
        let key = self.keys.get(text(&leaf["column"])).ok_or(INVALID)?;
        if matches!(text(&key["type"]), "relation" | "rollup") {
            return self.catalog.validate(leaf, self.versions);
        }
        if !supported(key) {
            return Err(INVALID);
        }
        if key["type"] == "date" {
            return validate_date(leaf);
        }
        known(leaf, &["column", "operator", "value", "valueSource"])?;
        let op = leaf["operator"].as_str().ok_or(INVALID)?.to_owned();
        validate_value(key, &op, &mut leaf["value"])
    }

    fn group(&mut self, node: &mut Value, depth: usize) -> Result<()> {
        self.groups += 1;
        if depth > LAST_GROUP {
            return Err(Error::Invalid("筛选条件最多支持四级分组"));
        }
        if self.groups > LIMIT {
            return Err(Error::Invalid("筛选条件组总数不能超过 64"));
        }
        known(
            node,
            &["column", "operator", "value", "combination", "filters"],
        )?;
        if node.get("column").is_some_and(|v| v != "")
            || node.get("operator").is_some_and(|v| v != "")
            || !node["value"].is_null()
            || !matches!(text(&node["combination"]), "and" | "or")
        {
            return Err(INVALID);
        }
        node["column"] = json!("");
        node["operator"] = json!("");
        node["value"] = Value::Null;
        if node["filters"].is_null() || node["filters"].as_array().is_some_and(Vec::is_empty) {
            // Empty AND clears the root. An empty OR hides every row and an
            // empty nested AND can silently override a sibling under OR.
            if depth > 0 || node["combination"] != "and" {
                return Err(Error::Invalid("请补全或移除空的条件组"));
            }
            node.as_object_mut().ok_or(INVALID)?.remove("filters");
            return Ok(());
        }
        let children = node["filters"].as_array_mut().ok_or(INVALID)?;
        if children.len() > LIMIT * 2 {
            return Err(INVALID);
        }
        for child in children {
            if grouped(child) {
                self.group(child, depth + 1)?;
            } else {
                self.leaf(child)?;
            }
        }
        Ok(())
    }
}

pub(super) fn normalize(
    doc: &Value,
    input: Value,
    catalog: &filter::Catalog,
    versions: Option<&HashMap<String, String>>,
) -> Result<Value> {
    let Value::Array(mut conditions) = input else {
        return Err(INVALID);
    };
    let mut root = if conditions.len() == 1 && grouped(&conditions[0]) {
        conditions.pop().ok_or(INVALID)?
    } else {
        let mut root = json!({"combination":"and"});
        root["filters"] = Value::Array(conditions);
        root
    };
    let keys = array(&doc["keyValues"])
        .iter()
        .map(|entry| &entry["key"])
        .map(|key| (text(&key["id"]), key))
        .collect();
    Schema {
        catalog,
        versions,
        keys,
        groups: 0,
        leaves: 0,
    }
    .group(&mut root, 0)?;
    Ok(Value::Array(vec![root]))
}

pub(super) fn editable(doc: &Value, view: &Value, catalog: &filter::Catalog) -> bool {
    let layout_rules = &view[text(&view["type"])]["filters"];
    if writable_view_index(doc, text(&view["id"])).is_err()
        || !super::fields::canonical(view, &["filters", "type", "id", "subItemsDisplay"])
        || !super::fields::canonical(&view[text(&view["type"])], &["filters"])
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
    !has_filters(view) || normalize(doc, view["filters"].clone(), catalog, None).is_ok()
}

impl Store {
    /// Counts unique primary rows, independent of multi-select group membership
    /// and the window's temporary keyword. Does not persist any changes.
    pub fn preview_table_filters(
        &self,
        id: i64,
        revision: i64,
        view: &str,
        filters: Value,
    ) -> Result<usize> {
        self.check_filters(id, revision, view, filters, &HashMap::new(), false)
    }

    pub fn set_table_filters(
        &self,
        id: i64,
        revision: i64,
        view: &str,
        filters: Value,
    ) -> Result<()> {
        self.check_filters(id, revision, view, filters, &HashMap::new(), true)
            .map(|_| ())
    }

    pub fn check_filters(
        &self,
        id: i64,
        revision: i64,
        view: &str,
        filters: Value,
        versions: &HashMap<String, String>,
        save: bool,
    ) -> Result<usize> {
        let tx = Transaction::new_unchecked(
            &self.0,
            if save {
                TransactionBehavior::Immediate
            } else {
                TransactionBehavior::Deferred
            },
        )?;
        let (workspace, current, mut doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        let i = writable_view_index(&doc, view)?;
        let selected = &doc["views"][i];
        let catalog = self.filter_catalog(workspace, id, &doc)?;
        if !editable(&doc, selected, &catalog) {
            return Err(READ_ONLY);
        }
        if has_filters(selected) {
            normalize(&doc, selected["filters"].clone(), &catalog, Some(versions))?;
            filter::with_links(&doc, selected, Some(&catalog))?;
        }
        let replacement = normalize(&doc, filters, &catalog, Some(versions))?;
        let changed = selected["filters"] != replacement
            && (has_filters(selected) || !replacement[0]["filters"].is_null());
        // The source kernel keeps groupItemIds, groupHidden, and groupCreated
        // unchanged on a filter-only update. Visibility is a render-time result.
        doc["views"][i]["filters"] = replacement;
        let updated = &doc["views"][i];
        let matched = if has_filters(updated) {
            filter::with_links(&doc, updated, Some(&catalog))?.len()
        } else {
            let primary = array(&doc["keyValues"])
                .iter()
                .find(|kv| kv["key"]["type"] == "block")
                .ok_or(INVALID)?;
            array(&primary["values"]).len()
        };
        if save && changed {
            self.write_table(id, revision, &doc)?;
            tx.commit()?;
        }
        Ok(matched)
    }
}
