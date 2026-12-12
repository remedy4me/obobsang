//! Evaluate stored SiYuan filters against the primary key rows. Compile
//! each operand once, then visit its sparse column, including hidden fields.
//! Every branch is validated even when its parent already has a result.
#[path = "av_filter_date.rs"]
mod dates;
#[path = "av_row_defaults.rs"]
mod defaults;
pub(super) use defaults::{initial_values, safe_defaults};
#[path = "av_filter_links.rs"]
mod links;
pub(super) use links::Catalog;
pub use links::LinkedField;

use crate::{Error, Result};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

const INVALID: Error = Error::Invalid("数据库筛选条件或单元格格式无效");
const UNSUPPORTED: Error = Error::Invalid("暂不支持此筛选字段、运算符或值来源");
const COMPLEX: Error = Error::Invalid("数据库筛选条件过多或计算量过大");
const EMPTY: &str = "Is empty";
const FILLED: &str = "Is not empty";
const NOT_CONTAINS: &str = "Does not contains";

pub(super) fn valid_operator(kind: &str, op: &str) -> bool {
    match kind {
        "block" | "text" | "url" | "email" | "phone" => matches!(
            op,
            "=" | "!=" | "Contains" | NOT_CONTAINS | "Starts with" | "Ends with" | EMPTY | FILLED
        ),
        "date" => matches!(
            op,
            "=" | "!=" | ">" | ">=" | "<" | "<=" | "Is between" | EMPTY | FILLED
        ),
        "number" => matches!(op, "=" | "!=" | ">" | ">=" | "<" | "<=" | EMPTY | FILLED),
        "select" | "mSelect" => {
            matches!(op, "=" | "!=" | "Contains" | NOT_CONTAINS | EMPTY | FILLED)
        }
        "checkbox" => matches!(op, "=" | "!=" | "Is true" | "Is false"),
        _ => false,
    }
}

fn blank(node: &Value) -> bool {
    node.as_object().is_some_and(|fields| {
        fields.iter().all(|(k, v)| match k.as_str() {
            "column" | "operator" => v == "",
            "value" => v.is_null(),
            "combination" => v == "" || v == "and",
            "filters" => v.is_null() || v.as_array().is_some_and(Vec::is_empty),
            _ => false,
        })
    })
}

pub(super) fn rules(view: &Value) -> &Value {
    let top = &view["filters"];
    if top.is_null() || top.as_array().is_some_and(Vec::is_empty) {
        &view[super::text(&view["type"])]["filters"]
    } else {
        top
    }
}

pub(super) fn has_filters(view: &Value) -> bool {
    let filters = rules(view);
    !filters.is_null()
        && filters
            .as_array()
            .is_none_or(|list| list.iter().any(|node| !blank(node)))
}

fn list(value: &Value) -> Result<&[Value]> {
    match value {
        Value::Null => Ok(&[]),
        Value::Array(items) => Ok(items),
        _ => Err(INVALID),
    }
}

fn id(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 1024)
        .ok_or(INVALID)
}

fn string<'a>(node: &'a Value, key: &str) -> Result<&'a str> {
    node.get(key).map_or(Ok(""), |v| v.as_str().ok_or(INVALID))
}

fn boolean(node: &Value, key: &str) -> Result<bool> {
    node.get(key)
        .map_or(Ok(false), |v| v.as_bool().ok_or(INVALID))
}

fn number(node: &Value) -> Result<(f64, bool)> {
    let n = node.get("content").map_or(Ok(0.0), |v| {
        v.as_f64().filter(|f| f.is_finite()).ok_or(INVALID)
    })?;
    Ok((n, boolean(node, "isNotEmpty")?))
}

fn lower(s: &str) -> String {
    // Go strings.ToLower maps one scalar at a time, without final-sigma
    // context or multi-character expansions.
    s.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

enum Test<'a> {
    Pass,
    Empty(bool),
    Equal(regex::Regex),
    Text(String),
    Number(f64),
    Date(dates::Predicate),
    Choices(HashSet<&'a str>),
    Checked(bool),
}

fn payload<'a>(cell: &'a Value, kind: &str) -> Result<&'a Value> {
    let choices = matches!(kind, "select" | "mSelect");
    let value = &cell[if choices { "mSelect" } else { kind }];
    let correct_shape = if choices {
        value.is_array()
    } else {
        value.is_object()
    };
    if !value.is_null() && !correct_shape {
        return Err(INVALID);
    }
    Ok(value)
}

fn predicate<'a>(kind: &str, op: &str, value: &'a Value) -> Result<Test<'a>> {
    if !valid_operator(kind, op) {
        return Err(UNSUPPORTED);
    }
    // Value.Filter treats an unconfigured leaf as a no-op, even for
    // "Is empty". A configured empty check still carries {type: ...}.
    if value.is_null() {
        return Ok(Test::Pass);
    }
    if value["type"] != kind {
        return Err(INVALID);
    }
    let other = payload(value, kind)?;
    if matches!(op, EMPTY | FILLED) {
        return Ok(Test::Empty(op == EMPTY));
    }
    match kind {
        "checkbox" => {
            let wanted = other.is_null() || boolean(other, "checked")?;
            Ok(Test::Checked(op != "Is false" && wanted))
        }
        "select" | "mSelect" => {
            let mut choices = HashSet::new();
            for item in list(other)? {
                choices.insert(item["content"].as_str().ok_or(INVALID)?);
            }
            if choices.is_empty() {
                return Ok(Test::Pass);
            }
            Ok(Test::Choices(choices))
        }
        _ if other.is_null() => Err(INVALID),
        "number" => {
            let (n, present) = number(other)?;
            Ok(if present { Test::Number(n) } else { Test::Pass })
        }
        _ => {
            let s = string(other, "content")?;
            if s.trim().is_empty() {
                return Ok(Test::Pass);
            }
            if s.len() > 65536 {
                return Err(COMPLEX);
            }
            if matches!(op, "=" | "!=") {
                // Rust regex case-insensitivity uses Unicode simple folding,
                // like strings.EqualFold. No user regex syntax is evaluated.
                let pattern = format!(r"(?i)\A{}\z", regex::escape(s));
                Ok(Test::Equal(
                    regex::Regex::new(&pattern).map_err(|_| COMPLEX)?,
                ))
            } else {
                Ok(Test::Text(lower(s)))
            }
        }
    }
}

fn charge(budget: &mut usize, bytes: usize) -> Result<()> {
    *budget = budget.checked_sub(bytes).ok_or(COMPLEX)?;
    Ok(())
}

// Rendered rows get a typed default for a missing stored cell before the
// kernel runs Value.Filter. Missing checkbox = unchecked; empty number =
// content zero, but equality also checks the isNotEmpty flag.
fn matches_cell(
    test: &Test<'_>,
    kind: &str,
    op: &str,
    cell: &Value,
    budget: &mut usize,
) -> Result<bool> {
    let value = payload(cell, kind)?;
    if let Test::Date(rule) = test {
        return rule.matches(op, value);
    }
    let mut hit = false;
    let empty = match kind {
        "number" => {
            let (n, present) = number(value)?;
            if let Test::Number(other) = test {
                hit = match op {
                    "=" | "!=" => present && n == *other,
                    ">" => n > *other,
                    ">=" => n >= *other,
                    "<" => n < *other,
                    "<=" => n <= *other,
                    _ => return Err(INVALID),
                };
            }
            !present
        }
        "checkbox" => {
            let checked = boolean(value, "checked")?;
            if let Test::Checked(expected) = test {
                hit = checked == *expected;
            }
            false
        }
        "select" | "mSelect" => {
            let options = list(value)?;
            if kind == "select" && options.len() > 1 {
                return Err(INVALID);
            }
            for item in options {
                let name = item["content"].as_str().ok_or(INVALID)?;
                charge(budget, name.len() + 16)?;
                if let Test::Choices(targets) = test {
                    hit |= targets.contains(name);
                }
            }
            options.is_empty() || kind == "select" && options[0]["content"] == ""
        }
        _ => {
            let s = string(value, "content")?;
            charge(budget, s.len())?;
            hit = match test {
                Test::Equal(re) => re.is_match(s),
                Test::Text(needle) => match op {
                    "Contains" | NOT_CONTAINS => lower(s).contains(needle),
                    "Starts with" => lower(s).starts_with(needle),
                    "Ends with" => lower(s).ends_with(needle),
                    _ => return Err(INVALID),
                },
                _ => false,
            };
            s.is_empty()
        }
    };
    Ok(match test {
        Test::Pass => true,
        Test::Empty(wanted) => empty == *wanted,
        _ if matches!(op, "!=" | NOT_CONTAINS) => !hit,
        _ => hit,
    })
}

struct Filter<'a> {
    doc: &'a Value,
    catalog: Option<&'a Catalog>,
    rollup_budget: super::rollup::Budget,
    today: chrono::NaiveDate,
    fields: HashMap<&'a str, &'a Value>,
    rows: HashMap<&'a str, usize>,
    nodes: usize,
    work: usize,
    bytes: usize,
}

impl Filter<'_> {
    fn group(&mut self, children: &[Value], any: bool, depth: usize) -> Result<Vec<bool>> {
        if children.len() > self.nodes {
            return Err(COMPLEX);
        }
        let mut mask = vec![!any; self.rows.len()];
        for child in children {
            let flags = self.node(child, depth)?;
            for (a, b) in mask.iter_mut().zip(flags) {
                if any {
                    *a |= b;
                } else {
                    *a &= b;
                }
            }
        }
        Ok(mask)
    }

    fn node(&mut self, node: &Value, depth: usize) -> Result<Vec<bool>> {
        charge(&mut self.nodes, 1)?;
        charge(&mut self.work, self.rows.len())?;
        if !node.is_object() {
            return Err(INVALID);
        }
        let children = list(&node["filters"])?;
        let logic = string(node, "combination")?;
        let column = string(node, "column")?;
        let op = string(node, "operator")?;
        if !matches!(string(node, "valueSource")?, "" | "stored")
            || !string(node, "quantifier")?.is_empty()
                && (!logic.is_empty()
                    || !children.is_empty()
                    || self
                        .fields
                        .get(column)
                        .is_none_or(|f| f["key"]["type"] != "rollup"))
        {
            return Err(UNSUPPORTED);
        }
        let date_options = !node["relativeDate"].is_null()
            || !node["relativeDate2"].is_null()
            || !string(node, "dateEndpoint")?.is_empty();
        if !logic.is_empty() || !children.is_empty() {
            if depth > 3 {
                return Err(COMPLEX);
            }
            if !matches!(logic, "" | "and" | "or")
                || date_options
                || !column.is_empty()
                || !op.is_empty()
                || !node["value"].is_null()
            {
                return Err(INVALID);
            }
            return self.group(children, logic == "or", depth + 1);
        }
        if blank(node) {
            return Ok(vec![true; self.rows.len()]);
        }
        let field = self
            .fields
            .get(column)
            .ok_or(Error::Invalid("筛选字段不存在"))?;
        let kind = id(&field["key"]["type"])?;
        if matches!(kind, "relation" | "rollup") {
            return self.linked(field, node, op);
        }
        let test = if kind == "date" {
            if !valid_operator(kind, op) {
                return Err(UNSUPPORTED);
            }
            Test::Date(dates::Predicate::compile(node, op, self.today)?)
        } else {
            if date_options {
                return Err(UNSUPPORTED);
            }
            predicate(kind, op, &node["value"])?
        };
        let default = matches_cell(&test, kind, op, &Value::Null, &mut self.bytes)?;
        let mut mask = vec![default; self.rows.len()];
        let cells = list(&field["values"])?;
        charge(&mut self.work, cells.len())?;
        for cell in cells {
            let row = id(&cell["blockID"])?;
            if cell["type"] != kind || cell.get("keyID").is_some_and(|k| k != column) {
                return Err(INVALID);
            }
            if let Some(&index) = self.rows.get(row) {
                mask[index] = matches_cell(&test, kind, op, cell, &mut self.bytes)?;
            }
        }
        Ok(mask)
    }
}

pub(super) fn evaluate(doc: &Value, view: &Value) -> Result<HashSet<String>> {
    with_links(doc, view, None)
}

pub(super) fn with_links(
    doc: &Value,
    view: &Value,
    catalog: Option<&Catalog>,
) -> Result<HashSet<String>> {
    // Native sub-items have visibility rules depending on the parent chain.
    // Until that traversal is implemented, don't hide parents or descendants.
    if doc["subItems"]["enabled"] == true || view["subItemsDisplay"] == "nested" {
        return Err(Error::Invalid("暂不支持树形子项筛选"));
    }
    // Store::av has already checked duplicate cell addresses. The primary
    // column alone defines membership, never cached item or group lists.
    let mut fields = HashMap::new();
    let mut primary = None;
    for field in list(&doc["keyValues"])? {
        let key = &field["key"];
        if fields.insert(id(&key["id"])?, field).is_some() {
            return Err(INVALID);
        }
        if key["type"] == "block" && primary.replace(field).is_some() {
            return Err(INVALID);
        }
    }
    let cells = list(&primary.ok_or(INVALID)?["values"])?;
    if cells.len() > 500_000 {
        return Err(COMPLEX);
    }
    let mut rows = HashMap::with_capacity(cells.len());
    for (i, cell) in cells.iter().enumerate() {
        if cell["type"] != "block"
            || !cell["block"].is_object()
            || rows.insert(id(&cell["blockID"])?, i).is_some()
        {
            return Err(INVALID);
        }
    }
    let mut filter = Filter {
        doc,
        catalog,
        rollup_budget: super::rollup::Budget::default(),
        today: chrono::Local::now().date_naive(),
        fields,
        rows,
        nodes: 256,
        work: 10_000_000,
        bytes: 128 * 1024 * 1024,
    };
    let mask = filter.group(list(rules(view))?, false, 0)?;
    Ok(filter
        .rows
        .into_iter()
        .filter(|&(_, i)| mask[i])
        .map(|(id, _)| id.to_owned())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc() -> Value {
        json!({"keyValues":[
            {"key":{"type":"block","id":"title"},"values":[
                {"blockID":"a","type":"block","block":{"content":"(A).*"}},
                {"blockID":"b","type":"block","block":{"content":"B"}},
                {"blockID":"c","type":"block","block":{"content":"C"}}]},
            {"key":{"type":"number","id":"n"},"values":[
                {"blockID":"a","type":"number","number":{"content":0,"isNotEmpty":true}},
                {"blockID":"b","type":"number","number":{"content":-1,"isNotEmpty":true}}]},
            {"key":{"type":"text","id":"t"},"values":[
                {"blockID":"a","type":"text","text":{"content":"Σigma"}},
                {"blockID":"b","type":"text","text":{"content":"  "}}]},
            {"key":{"type":"checkbox","id":"ok"},"values":[
                {"blockID":"a","type":"checkbox","checkbox":{"checked":true}}]},
            {"key":{"type":"mSelect","id":"tags"},"values":[
                {"blockID":"a","type":"mSelect","mSelect":[{"content":"A,B"},{"content":"C"}]},
                {"blockID":"b","type":"mSelect","mSelect":[{"content":"B"}]}]}
        ]})
    }

    fn ids(filters: Value) -> Vec<String> {
        let view = json!({"type":"table","filters":filters,"table":{"columns":[{"id":"title"}]}});
        let mut ids: Vec<_> = evaluate(&doc(), &view).unwrap().into_iter().collect();
        ids.sort();
        ids
    }

    #[test]
    fn missing_cells_receive_typed_render_defaults() {
        for (operator, expected) in [
            ("=", vec!["a"]),
            ("!=", vec!["b", "c"]),
            (">", vec![]),
            (">=", vec!["a", "c"]),
            ("<", vec!["b"]),
            ("<=", vec!["a", "b", "c"]),
            (EMPTY, vec!["c"]),
            (FILLED, vec!["a", "b"]),
        ] {
            let rule = json!({"column":"n","operator":operator,"value":{"type":"number","number":{"content":0,"isNotEmpty":true}}});
            assert_eq!(ids(json!([rule])), expected, "{operator}");
        }
        for op in ["=", "!=", "Is false", "Is true"] {
            let rule = json!({"column":"ok","operator":op,"value":{"type":"checkbox","checkbox":{"checked":op=="!="}}});
            assert_eq!(ids(json!([rule])), ["b", "c"], "{op}");
        }
        assert_eq!(
            ids(json!([{"column":"ok","operator":"Is true","value":{"type":"checkbox"}}])),
            ["a"]
        );
    }

    #[test]
    fn exact_choice_names_literal_text_and_case_folding() {
        let other = json!({"type":"mSelect","mSelect":[{"content":"A,B"},{"content":"D"}]});
        for op in ["Contains", "="] {
            assert_eq!(
                ids(json!([{"column":"tags","operator":op,"value":other}])),
                ["a"]
            );
        }
        for op in [NOT_CONTAINS, "!="] {
            assert_eq!(
                ids(json!([{"column":"tags","operator":op,"value":other}])),
                ["b", "c"]
            );
        }
        assert_eq!(
            ids(
                json!([{"column":"title","operator":"=","value":{"type":"block","block":{"content":"(a).*"}}}])
            ),
            ["a"]
        );
        assert_eq!(
            ids(
                json!([{"column":"t","operator":"=","value":{"type":"text","text":{"content":"ςIGMA"}}}])
            ),
            ["a"]
        );
        assert_eq!(
            ids(
                json!([{"column":"t","operator":"Does not contains","value":{"type":"text","text":{"content":"σI"}}}])
            ),
            ["b", "c"]
        );
        assert_eq!(
            ids(json!([{"column":"t","operator":"Is empty","value":{"type":"text"}}])),
            ["c"]
        );
    }

    #[test]
    fn null_operands_empty_groups_and_legacy_flat_implicit_and() {
        let blank = json!({"column":"","operator":"","value":null,"combination":"and"});
        assert!(!has_filters(&json!({"filters":[blank]})));
        assert!(has_filters(&json!({"filters":[{"combination":"or"}]})));
        assert!(ids(json!([{"combination":"or"}])).is_empty());
        assert_eq!(
            ids(
                json!([blank,{"column":"ok","operator":"Is true","value":null},{"column":"t","operator":"Is not empty","value":null}])
            ),
            ["a", "b", "c"]
        );
        let old = json!({"type":"gallery","gallery":{"filters":[
            {"column":"t","operator":"Is not empty","value":{"type":"text"}},
            {"combination":"or","filters":[{"column":"ok","operator":"Is false","value":{"type":"checkbox"}}]}
        ]}});
        assert!(has_filters(&old));
        assert_eq!(
            evaluate(&doc(), &old).unwrap(),
            HashSet::from(["b".to_string()])
        );
        let mut modern = old;
        modern["filters"] = json!([{"column":"n","operator":"Is empty","value":{"type":"number"}}]);
        assert_eq!(
            evaluate(&doc(), &modern).unwrap(),
            HashSet::from(["c".to_string()])
        );
    }

    #[test]
    fn malformed_unreachable_branches_and_excessive_nesting_reject_entire_query() {
        let leaf = json!({"column":"t","operator":"Contains","value":{"type":"text","text":{"content":"i"}}});
        let mut deep = leaf.clone();
        for _ in 0..5 {
            deep = json!({"combination":"and","filters":[deep]});
        }
        for bad in [
            deep,
            json!(null),
            json!({"combination":"xor"}),
            json!({"filters":"invalid"}),
            json!({"column":"missing","operator":"="}),
            json!({"column":"t","operator":"=","valueSource":"rendered"}),
            json!({"column":"n","operator":"<","value":{"type":"number","number":{"content":"NaN"}}}),
            json!({"column":"tags","operator":"Contains","value":{"type":"mSelect","mSelect":[{}]}}),
            json!({"column":"t","operator":"=","value":{"type":"number"}}),
            json!({"column":"t","operator":"unknown"}),
        ] {
            let view =
                json!({"filters":[{"combination":"or","filters":[{"combination":"and"},bad]}]});
            assert!(evaluate(&doc(), &view).is_err(), "{bad}");
        }
        assert!(evaluate(&doc(), &json!({"filters":vec![leaf;257]})).is_err());
    }
}
