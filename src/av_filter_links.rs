//! Typed, one-hop filter inputs. Never use persisted relation labels or
//! cached rollup values, and never accept a target path from the client.
use super::*;
use crate::av::{Column, RelationItem, Store, array, filter_write, relations, rollup, text};
use rusqlite::OptionalExtension;
use serde::Serialize;
use serde_json::json;

const EXACT: &str = "Contains any item";
const EXCLUDE: &str = "Does not contain any item";
const BROKEN: Error = Error::Invalid("无法筛选此关联或汇总，请检查目标数据库、字段和关联记录");

#[derive(Serialize, Debug)]
pub struct LinkedField {
    pub version: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<RelationItem>,
}

struct Target {
    file: i64,
    revision: i64,
    version: String,
    doc: Value,
    labels: HashMap<String, String>,
    defaults: bool,
}

#[derive(Default)]
pub(in crate::av) struct Catalog {
    targets: HashMap<String, Target>,
    // Map only columns whose actual relation graph has been validated.
    fields: HashMap<String, (String, Value)>,
}

fn descriptor(key: &Value, target: &Value) -> Option<Value> {
    let config = &key["rollup"];
    let dest = &array(&target["keyValues"])
        .iter()
        .find(|v| v["key"]["id"] == config["keyID"])?["key"];
    let kind = text(&dest["type"]);
    let calc = &config["calc"];
    let op = text(&calc["operator"]);
    if !(calc.is_null() || calc.is_object())
        || !calc.is_null() && !crate::av::fields::canonical(calc, &["operator"])
        || calc.get("operator").is_some_and(|v| !v.is_string())
        || !rollup::operators(kind).contains(&op)
        || !crate::av::fields::canonical(config, &["keyID", "relationKeyID", "filters", "calc"])
    {
        return None;
    }
    match op {
        "" if matches!(
            kind,
            "number" | "date" | "block" | "text" | "url" | "email" | "phone" | "checkbox"
        ) =>
        {
            Some(json!({"type":kind}))
        }
        "Sum"
        | "Average"
        | "Median"
        | "Min"
        | "Max"
        | "Count all"
        | "Count values"
        | "Count empty"
        | "Count not empty"
        | "Count unique values"
        | "Checked"
        | "Unchecked" => Some(json!({"type":"number"})),
        _ => None,
    }
}

impl Store {
    pub(in crate::av) fn filter_catalog(
        &self,
        workspace: i64,
        source: i64,
        doc: &Value,
    ) -> Result<Catalog> {
        let mut result = Catalog::default();
        let mut remaining = 24 * 1024 * 1024;
        let mut work = 2_000_000;
        let mut seen = HashSet::new();
        let fields = array(&doc["keyValues"]);

        if !fields.iter().any(|f| f["key"]["type"] == "relation")
            || self.linked_file(workspace, text(&doc["id"]))? != Some(source)
        {
            return Ok(result);
        }
        let primary = fields.iter().find(|v| v["key"]["type"] == "block");
        let primary_count = primary.map_or(0, |p| array(&p["values"]).len());
        for field in fields
            .iter()
            .filter(|v| v["key"]["type"] == "relation")
            .take(128)
        {
            let key = &field["key"];
            let target = text(&key["relation"]["avID"]);

            if seen.insert(target) && seen.len() <= 32 {
                let Some(file) = self.linked_file(workspace, target)? else {
                    continue;
                };
                let bytes: Option<usize> = self
                    .0
                    .query_row(
                        "SELECT length(coalesce(edited,data)) FROM accessible_resources WHERE id=?",
                        [file],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(n) = bytes.filter(|&n| n <= remaining) else {
                    continue;
                };
                remaining -= n;
                let linked = match self.av(file) {
                    Ok((_, revision, value))
                        if value["id"] == target && value["subItems"]["enabled"] != true =>
                    {
                        (revision, value)
                    }
                    Ok(_) | Err(Error::Invalid(_)) => continue,
                    Err(e) => return Err(e),
                };
                let Some(primary) = array(&linked.1["keyValues"])
                    .iter()
                    .find(|v| v["key"]["type"] == "block")
                else {
                    continue;
                };
                if array(&primary["values"])
                    .iter()
                    .any(|v| v["block"].get("content").is_some_and(|c| !c.is_string()))
                {
                    continue;
                }
                let labels = array(&primary["values"])
                    .iter()
                    .map(|v| {
                        (
                            text(&v["blockID"]).into(),
                            text(&v["block"]["content"]).into(),
                        )
                    })
                    .collect();
                result.targets.insert(
                    target.into(),
                    Target {
                        file,
                        revision: linked.0,
                        version: format!("{file}:{}", linked.0),
                        doc: linked.1,
                        labels,
                        defaults: doc["id"] == target,
                    },
                );
            }
            let Some(dest) = result.targets.get(target) else {
                continue;
            };
            if charge(
                &mut work,
                primary_count
                    + dest.labels.len()
                    + fields.len()
                    + array(&dest.doc["keyValues"]).len()
                    + array(&field["values"]).len(),
            )
            .is_err()
            {
                break;
            }
            if relations::check_filter_pair(doc, key, &dest.doc).is_err() {
                continue;
            }
            result.fields.insert(
                text(&key["id"]).into(),
                (target.into(), json!({"type":"relation"})),
            );
        }
        for field in fields.iter().filter(|v| v["key"]["type"] == "rollup") {
            let key = &field["key"];
            let cfg = &key["rollup"];
            let Some((target, kind)) = result.fields.get(text(&cfg["relationKeyID"])) else {
                continue;
            };
            if kind["type"] != "relation" {
                continue;
            }
            let dest = result.targets.get_mut(target).ok_or(BROKEN)?;
            dest.defaults |= has_filters(cfg);
            if charge(&mut work, array(&dest.doc["keyValues"]).len()).is_err() {
                break;
            }
            if let Some(inner) = descriptor(key, &dest.doc) {
                result
                    .fields
                    .insert(text(&key["id"]).into(), (target.clone(), inner));
            }
        }
        Ok(result)
    }
}

impl Catalog {
    pub(in crate::av) fn cached(&self, target: &str, file: i64) -> Option<(i64, &Value)> {
        let item = self.targets.get(target)?;
        (item.file == file).then_some((item.revision, &item.doc))
    }

    fn lookup(&self, column: &str) -> Result<(&Target, &Value)> {
        let (target, inner) = self.fields.get(column).ok_or(BROKEN)?;
        Ok((self.targets.get(target).ok_or(BROKEN)?, inner))
    }

    pub(in crate::av) fn column(&self, key: &Value, bytes: &mut usize) -> Option<Column> {
        let (target, inner) = self.lookup(text(&key["id"])).ok()?;
        let mut items = vec![];
        if key["type"] == "relation" && target.labels.len() <= 10_000 {
            let size = target
                .labels
                .iter()
                .map(|(id, label)| id.len() + label.len() + 64)
                .sum::<usize>();
            if size <= *bytes {
                *bytes -= size;
                items = target
                    .labels
                    .iter()
                    .map(|(id, label)| RelationItem {
                        id: id.clone(),
                        label: label.clone(),
                    })
                    .collect();
                items.sort_unstable_by(|a, b| a.label.cmp(&b.label).then_with(|| a.id.cmp(&b.id)));
            }
        }
        let mut col = Column::from_key(key);
        col.linked = Some(LinkedField {
            version: target.version.clone(),
            kind: text(&inner["type"]).into(),
            items,
        });
        Some(col)
    }

    pub(in crate::av) fn validate(
        &self,
        leaf: &Value,
        versions: Option<&HashMap<String, String>>,
    ) -> Result<()> {
        let column = text(&leaf["column"]);
        let (target, inner) = self.lookup(column)?;
        if versions.is_some_and(|m| m.get(column) != Some(&target.version)) {
            return Err(Error::Conflict);
        }
        let op = text(&leaf["operator"]);
        let value = &leaf["value"];
        if inner["type"] == "relation" {
            filter_write::known(leaf, &["column", "operator", "value", "valueSource"])?;
            filter_write::known(value, &["type", "relation"])?;
            if value["type"] != "relation" {
                return Err(INVALID);
            }
            let rel = &value["relation"];
            if let Some(v) = value.get("relation") {
                filter_write::known(v, &["blockIDs", "contents"])?;
                if !v["contents"].is_null() && !v["contents"].as_array().is_some_and(Vec::is_empty)
                {
                    return Err(INVALID);
                }
            }
            let ids = list(&rel["blockIDs"])?;
            match op {
                EMPTY | FILLED if ids.is_empty() => Ok(()),
                "Contains" | NOT_CONTAINS
                    if ids.len() == 1
                        && ids[0].as_str().is_some_and(|v| {
                            !v.trim().is_empty()
                                && v.len() <= 4096
                                && !v.contains(['\0', '\r', '\n'])
                        }) =>
                {
                    Ok(())
                }
                EXACT | EXCLUDE if !ids.is_empty() && ids.len() <= 10_000 => {
                    let mut distinct = HashSet::new();
                    for v in ids {
                        let row = id(v)?;
                        if !target.labels.contains_key(row) || !distinct.insert(row) {
                            return Err(INVALID);
                        }
                    }
                    Ok(())
                }
                _ => Err(INVALID),
            }
        } else {
            filter_write::known(value, &["type", "rollup"])?;
            filter_write::known(&value["rollup"], &["contents"])?;
            let items = list(&value["rollup"]["contents"])?;
            if value["type"] != "rollup"
                || items.len() != 1
                || !matches!(string(leaf, "quantifier")?, "" | "Any" | "All" | "None")
            {
                return Err(INVALID);
            }
            if inner["type"] == "checkbox" && !items[0]["checkbox"].is_object() {
                return Err(INVALID);
            }
            if inner["type"] == "date" {
                let mut date = leaf.clone();
                date.as_object_mut().ok_or(INVALID)?.remove("quantifier");
                date["value"] = items[0].clone();
                filter_write::validate_date(&date)
            } else {
                filter_write::known(
                    leaf,
                    &["column", "operator", "value", "valueSource", "quantifier"],
                )?;
                filter_write::validate_value(inner, op, &mut items[0].clone())
            }
        }
    }
}

impl Filter<'_> {
    pub(super) fn linked(&mut self, field: &Value, node: &Value, op: &str) -> Result<Vec<bool>> {
        let catalog = self.catalog.ok_or(UNSUPPORTED)?;
        catalog.validate(node, None)?;
        let (target, inner) = catalog.lookup(text(&node["column"]))?;
        let kind = text(&inner["type"]);
        if kind == "relation" {
            let ids = list(&node["value"]["relation"]["blockIDs"])?;
            let wanted: HashSet<&str> = ids.iter().map(text).collect();
            let needle = if matches!(op, "Contains" | NOT_CONTAINS) {
                lower(text(&ids[0]))
            } else {
                String::new()
            };
            let mut mask = vec![matches!(op, EMPTY | EXCLUDE | NOT_CONTAINS); self.rows.len()];
            for cell in list(&field["values"])? {
                let i = *self.rows.get(id(&cell["blockID"])?).ok_or(BROKEN)?;
                let keys = list(&cell["relation"]["blockIDs"])?;
                charge(&mut self.work, keys.len())?;
                let mut hit = false;
                for key in keys {
                    let row = id(key)?;
                    if !needle.is_empty() {
                        let label = target.labels.get(row).ok_or(BROKEN)?;
                        charge(&mut self.bytes, label.len())?;
                        hit |= lower(label).contains(&needle);
                    } else {
                        hit |= wanted.contains(row);
                    }
                }
                mask[i] = match op {
                    EMPTY => keys.is_empty(),
                    FILLED => !keys.is_empty(),
                    NOT_CONTAINS | EXCLUDE => !hit,
                    _ => hit,
                };
            }
            return Ok(mask);
        }
        let comparison = &node["value"]["rollup"]["contents"][0];
        let test = if kind == "date" {
            let mut rule = node.clone();
            rule["value"] = comparison.clone();
            Test::Date(dates::Predicate::compile(&rule, op, self.today)?)
        } else {
            predicate(kind, op, comparison)?
        };
        let batches = rollup::for_filter(
            self.doc,
            &target.doc,
            &field["key"],
            target.defaults,
            &mut self.rollup_budget,
        )?;
        let q = string(node, "quantifier")?;
        let mut mask = vec![false; self.rows.len()];
        // The table renderer fills missing relation cells before filtering.
        let op_name = text(&field["key"]["rollup"]["calc"]["operator"]);
        let empty = rollup::Batch {
            linked: 0,
            original: vec![],
            number: matches!(
                op_name,
                "Sum"
                    | "Count all"
                    | "Count values"
                    | "Count empty"
                    | "Count not empty"
                    | "Count unique values"
                    | "Checked"
                    | "Unchecked"
            )
            .then_some(0.),
        };
        for (row, &i) in &self.rows {
            let batch = batches.get(*row).unwrap_or(&empty);
            let len = batch.original.len() + usize::from(batch.number.is_some());
            charge(&mut self.work, len)?;
            if matches!(op, EMPTY | FILLED) {
                // Go compares typed payload presence, not displayed text. A
                // reduction may produce fewer values than eligible links.
                let gap = len < batch.linked;
                mask[i] = match (q, op) {
                    ("", EMPTY) | ("All", EMPTY) | ("None", FILLED) => len == 0,
                    ("Any", EMPTY) => len == 0 || gap,
                    ("All", FILLED) => len > 0 && !gap,
                    _ => len > 0,
                };
                continue;
            }
            let mut matches = 0;
            for cell in &batch.original {
                if matches_cell(&test, kind, op, cell, &mut self.bytes)? {
                    matches += 1;
                }
            }
            if let Some(n) = batch.number {
                let value = json!({"number":{"isNotEmpty":true,"content":n}});
                if matches_cell(&test, kind, op, &value, &mut self.bytes)? {
                    matches += 1;
                }
            }
            mask[i] = match q {
                "All" => matches == len,
                "None" => matches == 0,
                _ => matches > 0,
            };
        }
        Ok(mask)
    }
}
