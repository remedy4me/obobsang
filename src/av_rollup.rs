//! Compute one level of native AV rollups from stored values. Neither a
//! rollup's persisted result nor a relation's display cache is authoritative.
#[path = "av_rollup/numbers.rs"]
mod numbers;

use super::{Store, array, date, invalid, relation_candidates, relations, text};
use crate::{Error, Result};
use rusqlite::{Transaction, TransactionBehavior};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const BAD: Error = Error::Invalid("汇总配置、目标字段或关联值无效");
const LARGE: Error = Error::Invalid("汇总计算量过大");
const GENERIC: &[&str] = &[
    "",
    "Unique values",
    "Count all",
    "Count values",
    "Count unique values",
    "Count empty",
    "Count not empty",
    "Percent empty",
    "Percent not empty",
    "Percent unique values",
];
const NUMERIC: &[&str] = &["Sum", "Average", "Median", "Min", "Max", "Range"];
const DATES: &[&str] = &["Earliest", "Latest", "Range"];
const CHECKS: &[&str] = &[
    "",
    "Count all",
    "Checked",
    "Unchecked",
    "Percent checked",
    "Percent unchecked",
];

pub(super) fn operators(kind: &str) -> Vec<&'static str> {
    match kind {
        "number" => [GENERIC, NUMERIC].concat(),
        "date" => [GENERIC, DATES].concat(),
        "checkbox" => CHECKS.to_vec(),
        "relation" => vec!["Count all", "Count values"],
        "block" | "text" | "url" | "phone" | "email" | "mAsset" | "select" | "mSelect" => {
            GENERIC.to_vec()
        }
        _ => vec![],
    }
}

#[derive(Debug, Serialize)]
pub struct RollupSettings {
    pub target_revision: i64,
    pub target_name: String,
    pub target_field: String,
    pub operator: String,
    pub operators: Vec<&'static str>,
    pub filtered: bool,
}

pub(super) struct Output {
    rows: HashMap<String, String>,
    empty: String,
    pub settings: Option<RollupSettings>,
}

impl Output {
    pub fn get(&self, row: &str) -> &str {
        self.rows.get(row).unwrap_or(&self.empty)
    }
}

// Bound aggregate work across the complete view, including many source rows
// referring to the same long target cell.
pub(super) struct Budget {
    remaining: usize,
    bytes: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            remaining: 2_000_000,
            bytes: 64 * 1024 * 1024,
        }
    }
}

impl Budget {
    fn charge(&mut self, items: usize, bytes: usize) -> Result<()> {
        self.remaining = self.remaining.checked_sub(items).ok_or(LARGE)?;
        self.bytes = self.bytes.checked_sub(bytes).ok_or(LARGE)?;
        Ok(())
    }
}

#[derive(Default)]
struct Cell {
    display: String,
    parts: Vec<(String, String)>,
    number: f64,
    stamp: Option<i64>,
    day_only: bool,
    links: usize,
}

fn flag(obj: &Value, key: &str) -> Result<bool> {
    obj.get(key).map_or(Ok(false), |v| v.as_bool().ok_or(BAD))
}

fn list(v: &Value) -> Result<&[Value]> {
    match v {
        Value::Array(items) => Ok(items),
        Value::Null => Ok(&[]),
        _ => Err(BAD),
    }
}

fn parse(key: &Value, cell: &Value, budget: &mut Budget) -> Result<Cell> {
    let kind = text(&key["type"]);
    let value = &cell[match kind {
        "select" => "mSelect",
        _ => kind,
    }];
    if cell["type"] != kind || (!value.is_object() && !value.is_array()) {
        return Err(BAD);
    }
    let mut item = Cell::default();
    match kind {
        "number" => {
            if !value.is_object() {
                return Err(BAD);
            }
            item.number = value
                .get("content")
                .map_or(Ok(0.), |v| v.as_f64().ok_or(BAD))?;
            if flag(value, "isNotEmpty")? {
                item.display = numbers::display(item.number, text(&key["numberFormat"]))?;
            } else if item.number != 0. {
                // The native empty-number fallback uses String(false) (%f).
                item.number = format!("{:.6}", item.number).parse().map_err(|_| BAD)?;
            }
        }
        "date" => {
            if !value.is_object() {
                return Err(BAD);
            }
            if flag(value, "isNotEmpty")? {
                let start = value["content"].as_i64().ok_or(BAD)?;
                let end = if flag(value, "hasEndDate")? && flag(value, "isNotEmpty2")? {
                    value["content2"].as_i64().filter(|x| *x != 0)
                } else {
                    None
                };
                item.stamp = (start != 0).then_some(start);
                item.day_only = flag(value, "isNotTime")?;
                item.display = date::formatted(
                    key,
                    date::DateCell {
                        start: item.stamp,
                        end,
                        date_only: item.day_only,
                    },
                )
                .ok_or(BAD)?;
            }
        }
        "checkbox" => {
            if !value.is_object() {
                return Err(BAD);
            }
            if flag(value, "checked")? {
                item.display = "√".into();
            }
        }
        "relation" => {
            if !value.is_object() {
                return Err(BAD);
            }
            item.links = list(&value["blockIDs"])?.len();
        }
        "select" | "mSelect" | "mAsset" => {
            let choices = list(value)?;
            budget.charge(choices.len(), 0)?;
            if kind == "select" && choices.len() > 1 {
                return Err(BAD);
            }
            for choice in choices {
                let content = choice["content"].as_str().ok_or(BAD)?;
                budget.charge(0, content.len())?;
                let label = if kind == "mAsset" {
                    let name = text(&choice["name"]);
                    budget.charge(0, name.len())?;
                    format!("{name} {content}")
                } else {
                    content.into()
                };
                item.parts.push((content.into(), label));
            }
            item.display = item
                .parts
                .iter()
                .map(|(_, v)| v.as_str())
                .collect::<Vec<_>>()
                .join(" ");
        }
        _ => {
            let value = value["content"].as_str().ok_or(BAD)?.trim();
            budget.charge(0, value.len())?;
            item.display = value.into();
        }
    }
    Ok(item)
}

// util.HumanizeRelTime uses elapsed time and 30-day months in the native
// Chinese locale. Date range measures the span of start times only.
fn duration(ms: i64) -> String {
    let seconds = ms / 1000;
    let (unit, size) = match seconds {
        0 => return "刚刚".into(),
        1..60 => ("秒", 1),
        60..3600 => ("分钟", 60),
        3600..86400 => ("小时", 3600),
        86400..604800 => ("天", 86400),
        604800..2592000 => ("个星期", 604800),
        2592000..31104000 => ("个月", 2592000),
        59616000..62208000 => return "2 年".into(),
        31104000..1150848000 => ("年", 31104000),
        _ => return "很久".into(),
    };
    format!("{} {unit}", seconds / size)
}

fn numeric(op: &str, cells: &[&Cell]) -> Result<f64> {
    let n = cells.len();
    let values = cells.iter().map(|c| c.number);
    let answer = match op {
        "Sum" => numbers::mean(values, 1)?,
        "Average" => numbers::mean(values, n)?,
        "Median" => {
            let mut sorted: Vec<_> = values.collect();
            sorted.sort_unstable_by(f64::total_cmp);
            if n.is_multiple_of(2) {
                numbers::mean([sorted[n / 2 - 1], sorted[n / 2]], 2)?
            } else {
                sorted[n / 2]
            }
        }
        "Min" => values.reduce(f64::min).ok_or(BAD)?,
        "Max" => values.reduce(f64::max).ok_or(BAD)?,
        "Range" => {
            let max = values.clone().reduce(f64::max).ok_or(BAD)?;
            let min = values.reduce(f64::min).ok_or(BAD)?;
            numbers::mean([max, -min], 1)?
        }
        _ => return Err(BAD),
    };
    Ok(answer)
}

fn aggregate(key: &Value, op: &str, cells: &[&Cell]) -> Result<String> {
    let kind = text(&key["type"]);
    let n = cells.len();
    let originals = || {
        cells
            .iter()
            .map(|c| c.display.as_str())
            .collect::<Vec<_>>()
            .join(", ")
            .trim()
            .to_owned()
    };
    let filled = || cells.iter().filter(|c| !c.display.is_empty()).count();
    let unique = || {
        cells
            .iter()
            .map(|c| c.display.as_str())
            .collect::<HashSet<_>>()
            .len()
    };
    let value = match op {
        "" => originals(),
        "Unique values" => {
            let mut seen = HashSet::new();
            let mut labels = Vec::new();
            for cell in cells {
                if matches!(kind, "mSelect" | "mAsset") {
                    let parts = cell
                        .parts
                        .iter()
                        .filter(|(id, _)| seen.insert(id.as_str()))
                        .map(|(_, label)| label.as_str())
                        .collect::<Vec<_>>();
                    if !parts.is_empty() {
                        labels.push(parts.join(" "));
                    }
                } else if seen.insert(cell.display.as_str()) {
                    labels.push(cell.display.clone());
                }
            }
            labels.join(", ").trim().to_owned()
        }
        "Count all" if kind == "relation" => {
            cells.iter().map(|c| c.links).sum::<usize>().to_string()
        }
        "Count all" | "Count values" => n.to_string(),
        "Count empty" | "Unchecked" => (n - filled()).to_string(),
        "Count not empty" | "Checked" => filled().to_string(),
        "Count unique values" => unique().to_string(),
        "Percent unique values" => numbers::percent(unique(), n),
        "Percent empty" | "Percent unchecked" => numbers::percent(n - filled(), n),
        "Percent not empty" | "Percent checked" => numbers::percent(filled(), n),
        "Range" if n < 2 => originals(),
        _ if n == 0 && op != "Sum" => String::new(),
        "Earliest" | "Latest" | "Range" if kind == "date" => {
            let mut times = cells
                .iter()
                .filter_map(|c| c.stamp.map(|stamp| (stamp, c.day_only)));
            let Some(first) = times.next() else {
                return Ok(originals());
            };
            let (mut min, mut max) = (first, first);
            for time in times {
                if time.0 < min.0 {
                    min = time;
                }
                if time.0 > max.0 {
                    max = time;
                }
            }
            if op == "Range" {
                duration(max.0 - min.0)
            } else {
                let (stamp, day_only) = if op == "Earliest" { min } else { max };
                date::formatted(
                    key,
                    date::DateCell {
                        start: Some(stamp),
                        end: None,
                        date_only: day_only,
                    },
                )
                .ok_or(BAD)?
            }
        }
        _ if kind == "number" => {
            let answer = numeric(op, cells)?;
            numbers::display(answer, text(&key["numberFormat"]))?
        }
        _ => return Err(BAD),
    };
    Ok(value)
}

fn column<'a>(doc: &'a Value, id: &str) -> Result<&'a Value> {
    array(&doc["keyValues"])
        .iter()
        .find(|f| f["key"]["id"] == id)
        .ok_or(BAD)
}

fn operator(calc: &Value) -> Result<&str> {
    if calc.is_null() {
        return Ok("");
    }
    if !calc.is_object() {
        return Err(BAD);
    }
    calc.get("operator")
        .map_or(Ok(""), |v| v.as_str().ok_or(BAD))
}

// Go also accepts case-insensitive JSON field aliases. Do not write a second
// spelling of an existing field, which would make the outcome order-dependent.
fn canonical(node: &Value, fields: &[&str]) -> bool {
    node.as_object().is_some_and(|m| {
        m.keys()
            .all(|k| !fields.iter().any(|f| k != f && k.eq_ignore_ascii_case(f)))
    })
}

fn uses_column(filters: &Value, field: &str) -> bool {
    array(filters)
        .iter()
        .any(|f| f["column"] == field || uses_column(&f["filters"], field))
}

fn writable(doc: &Value, target: &Value, key: &Value, relation: &Value) -> bool {
    let rule = &key["rollup"];
    let calc = &rule["calc"];
    canonical(key, &["id", "type", "rollup"])
        && canonical(rule, &["keyID", "relationKeyID", "filters", "calc"])
        && (calc.is_null() || canonical(calc, &["operator", "result"]))
        && super::can_add_view(doc)
        && super::can_add_view(target)
        && relations::check_pair(doc, &relation["key"], target).is_ok()
        && text(&key["renderTemplate"]).is_empty()
        && doc["automations"]["rules"]
            .as_array()
            .is_none_or(|rules| rules.iter().all(|r| r["enabled"] != true))
        && array(&doc["views"]).iter().all(|v| {
            v["group"]["field"] != key["id"]
                && !uses_column(&v["filters"], text(&key["id"]))
                && !uses_column(&v[text(&v["type"])]["filters"], text(&key["id"]))
        })
}

pub(super) fn compute(
    doc: &Value,
    target: &Value,
    target_revision: i64,
    key: &Value,
    defaults: bool,
    budget: &mut Budget,
) -> Result<Output> {
    project(doc, target, target_revision, key, defaults, budget, None)
}

pub(super) struct Batch<'a> {
    pub linked: usize,
    pub original: Vec<&'a Value>,
    pub number: Option<f64>,
}

pub(super) fn for_filter<'a>(
    doc: &Value,
    target: &'a Value,
    key: &Value,
    defaults: bool,
    budget: &mut Budget,
) -> Result<HashMap<String, Batch<'a>>> {
    let mut rows = HashMap::new();
    project(doc, target, 0, key, defaults, budget, Some(&mut rows))?;
    Ok(rows)
}

fn project<'a>(
    doc: &Value,
    target: &'a Value,
    target_revision: i64,
    key: &Value,
    defaults: bool,
    budget: &mut Budget,
    mut batches: Option<&mut HashMap<String, Batch<'a>>>,
) -> Result<Output> {
    let filtering = batches.is_some();
    let rule = &key["rollup"];
    let rel = column(doc, text(&rule["relationKeyID"]))?;
    let target_field = column(target, text(&rule["keyID"]))?;
    let dest = &target_field["key"];
    let kind = text(&dest["type"]);
    let op = operator(&rule["calc"])?;
    let choices = operators(kind);
    if !choices.contains(&op) || rel["key"]["type"] != "relation" {
        return Err(BAD);
    }
    if kind == "number" {
        numbers::display(
            0.,
            dest.get("numberFormat")
                .map_or(Ok(""), |f| f.as_str().ok_or(BAD))?,
        )?;
    }
    if kind == "date" && !date::supported_format(dest) {
        return Err(BAD);
    }
    let mut blocks = array(&target["keyValues"])
        .iter()
        .filter(|f| f["key"]["type"] == "block");
    let primary = blocks.next().ok_or(BAD)?;
    if blocks.next().is_some() {
        return Err(BAD);
    }
    let rows = list(&primary["values"])?;
    let values = list(&target_field["values"])?;
    let links = list(&rel["values"])?;
    budget.charge(rows.len().max(1) + values.len() + links.len(), 0)?;
    let eligible = relation_candidates::eligible_filters(target, &rule["filters"])?;
    let mut ids = HashSet::with_capacity(rows.len());
    for cell in rows {
        if cell["type"] != "block" || !cell["block"].is_object() {
            return Err(BAD);
        }
        let row = text(&cell["blockID"]);
        if eligible.as_ref().is_none_or(|set| set.contains(row)) {
            ids.insert(row);
        }
    }
    let mut parsed = HashMap::new();
    for v in values {
        let row = text(&v["blockID"]);
        if !ids.contains(row) {
            continue;
        }
        let payload = if kind == "select" { "mSelect" } else { kind };
        if v["type"] == kind && !v[payload].is_null() {
            parsed.insert(row, (parse(dest, v, budget)?, v));
        } else if v["type"] != kind {
            return Err(BAD);
        }
    }
    let default = Cell::default();
    let mut output = Output {
        rows: HashMap::new(),
        empty: aggregate(dest, op, &[])?,
        settings: writable(doc, target, key, rel).then(|| RollupSettings {
            target_revision,
            target_name: text(&target["name"]).into(),
            target_field: text(&dest["name"]).into(),
            operator: op.into(),
            operators: choices,
            filtered: eligible.is_some(),
        }),
    };
    for link in links {
        let relation = &link["relation"];
        if link["type"] != "relation" || !(relation.is_null() || relation.is_object()) {
            return Err(BAD);
        }
        let related = list(&relation["blockIDs"])?;
        budget.charge(related.len(), 0)?;
        let mut seen = HashSet::new();
        let mut count = 0;
        let mut cells = vec![];
        let mut original = vec![];
        for row in related {
            let id = row.as_str().filter(|id| !id.is_empty()).ok_or(BAD)?;
            if !seen.insert(id) {
                return Err(BAD);
            }
            if !ids.contains(id) {
                continue;
            }
            count += 1;
            let (item, raw) = if let Some((v, raw)) = parsed.get(id) {
                (v, *raw)
            } else if defaults || kind == "checkbox" {
                (&default, &Value::Null)
            } else {
                continue;
            };
            budget.charge(item.parts.len(), item.display.len() + 2)?;
            if filtering && op.is_empty() {
                original.push(raw);
            }
            cells.push(item);
        }
        let id = text(&link["blockID"]);
        if let Some(ref mut rows) = batches {
            if relation.is_null() {
                continue;
            }
            let number = match op {
                "" => None,
                "Average" | "Median" | "Min" | "Max" if cells.is_empty() => None,
                "Sum" | "Average" | "Median" | "Min" | "Max" => Some(numeric(op, &cells)?),
                // Count operators return an unformatted integer, independent
                // of any currency or precision on the destination field.
                "Count all"
                | "Count values"
                | "Count empty"
                | "Count not empty"
                | "Count unique values"
                | "Checked"
                | "Unchecked" => Some(
                    aggregate(dest, op, &cells)?
                        .parse::<u64>()
                        .map_err(|_| BAD)? as f64,
                ),
                _ => return Err(BAD),
            };
            budget.charge(1, id.len() + 96)?;
            rows.insert(
                id.into(),
                Batch {
                    linked: count,
                    original,
                    number,
                },
            );
            continue;
        }
        let result = aggregate(dest, op, &cells)?;
        if result != output.empty {
            budget.charge(0, result.len() + id.len())?;
            output.rows.insert(id.into(), result);
        }
    }
    Ok(output)
}

impl Store {
    /// Change only an existing operator. A stale target can mean that the
    /// destination column changed type without changing the source revision.
    pub fn set_table_rollup(
        &self,
        id: i64,
        revision: i64,
        field: &str,
        target_revision: i64,
        operator: &str,
    ) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let (workspace, current, mut doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        if self.linked_file(workspace, text(&doc["id"]))? != Some(id) {
            return Err(BAD);
        }
        let inspect = |doc: &Value| -> Result<RollupSettings> {
            let column = column(doc, field)?;
            if column["key"]["type"] != "rollup" {
                return Err(BAD);
            }
            let mut links = self.view_links(workspace, id, doc, &[column])?;
            let info = links.settings(field).ok_or(BAD)?;
            if info.target_revision != target_revision {
                return Err(Error::Conflict);
            }
            Ok(info)
        };
        let info = inspect(&doc)?;
        if !info.operators.contains(&operator) {
            return Err(Error::Invalid("不支持此汇总运算"));
        }
        if info.operator == operator {
            return Ok(());
        }
        let col = doc["keyValues"]
            .as_array_mut()
            .ok_or_else(invalid)?
            .iter_mut()
            .find(|f| f["key"]["id"] == field)
            .ok_or(BAD)?;
        let calc = &mut col["key"]["rollup"]["calc"];
        if calc.is_null() {
            *calc = json!({})
        }
        calc["operator"] = json!(operator);
        calc["result"] = Value::Null;
        // Do not commit a setting that cannot be evaluated on this snapshot.
        inspect(&doc)?;
        self.write_table(id, revision, &doc)?;
        tx.commit()?;
        Ok(())
    }
}
