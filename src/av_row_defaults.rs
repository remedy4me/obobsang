//! Native add-row defaults. Resolve branches before touching any cells:
//! AND is sequential with whole-branch rollback, OR keeps the first match.
use super::*;
use crate::av::{array, choices, text};
use serde_json::json;

const BAD: Error = Error::Invalid("无法从当前筛选安全生成初值，请在未筛选的视图中添加");

type Defaults = HashMap<String, Value>;
struct Plan<'a> {
    fields: HashMap<&'a str, &'a Value>,
    previous: Option<&'a str>,
    now: i64,
    today: chrono::NaiveDate,
}

pub(in crate::av) fn safe_defaults(rules: &Value) -> bool {
    array(rules).iter().all(|v| {
        let kind = text(&v["value"]["type"]);
        (kind != "relation"
            || matches!(
                text(&v["operator"]),
                EMPTY | "Does not contain any item" | NOT_CONTAINS
            ))
            && safe_defaults(&v["filters"])
    })
}

impl Plan<'_> {
    fn apply(&self, nodes: &[Value], any: bool, values: &mut Defaults) -> Result<()> {
        let before = values.clone();
        for node in nodes {
            if let Some(children) = node["filters"].as_array() {
                self.apply(children, node["combination"] == "or", values)?;
            } else if let Some(value) = self.initial(node)? {
                values.insert(text(&node["column"]).into(), value);
            }
            if any {
                if self.matches(node, values)? {
                    return Ok(());
                }
                values.clone_from(&before);
            }
        }
        if !any {
            for node in nodes {
                if !self.matches(node, values)? {
                    *values = before;
                    break;
                }
            }
        }
        Ok(())
    }

    fn matches(&self, node: &Value, values: &Defaults) -> Result<bool> {
        if let Some(children) = node["filters"].as_array() {
            let any = node["combination"] == "or";
            for child in children {
                if self.matches(child, values)? == any {
                    return Ok(any);
                }
            }
            return Ok(!any);
        }
        let op = text(&node["operator"]);
        let kind = text(&node["value"]["type"]);
        let test = match kind {
            // Render-dependent columns aren't used to validate initial
            // values. No implicit cross-database links are written here.
            "rollup" | "relation" => return Ok(true),
            "date" => Test::Date(dates::Predicate::compile(node, op, self.today)?),
            _ => predicate(kind, op, &node["value"])?,
        };
        let cell = values.get(text(&node["column"])).unwrap_or(&Value::Null);
        matches_cell(&test, kind, op, cell, &mut 65536)
    }

    fn initial(&self, node: &Value) -> Result<Option<Value>> {
        let op = text(&node["operator"]);
        let value = &node["value"];
        let kind = text(&value["type"]);
        let field = self.fields.get(text(&node["column"])).ok_or(BAD)?;
        let key = &field["key"];
        let cell = match kind {
            "rollup" | "relation" => return Ok(None),
            "date" => {
                let Some(v) = dates::default_for_row(node, key, self.now)? else {
                    return Ok(None);
                };
                json!({"date":v})
            }
            "block" | "text" | "url" | "phone" | "email" => {
                let s = match op {
                    "=" | "Contains" | "Starts with" | "Ends with" => text(&value[kind]["content"]),
                    "!=" | NOT_CONTAINS | EMPTY => "",
                    FILLED => {
                        // Only copy plain values, never rich sources, links or
                        // bound block metadata from the neighbouring row.
                        let Some(prev) = self.previous else {
                            return Ok(None);
                        };
                        let Some(cell) = array(&field["values"])
                            .iter()
                            .find(|c| c["blockID"] == prev)
                        else {
                            return Ok(None);
                        };
                        let s = text(&cell[kind]["content"]);
                        if s.len() > 4096
                            || !cell[kind]["rich"].is_null()
                            || !text(&cell[kind]["richBlockDOM"]).is_empty()
                        {
                            return Err(BAD);
                        }
                        s
                    }
                    _ => return Err(BAD),
                };
                json!({(kind):{"content":s}})
            }
            "number" => {
                let n = value["number"]["content"].as_f64().unwrap_or(0.);
                let amount = match op {
                    "=" | ">=" | "<=" => n,
                    ">" => n + 1.,
                    "<" => n - 1.,
                    "!=" | EMPTY | FILLED => 0.,
                    _ => return Err(BAD),
                };
                if !amount.is_finite() {
                    return Err(BAD);
                }
                json!({"number":{"isNotEmpty":!matches!(op,"!="|EMPTY),"content":amount,"formattedContent":"","format":text(&key["numberFormat"])}})
            }
            "checkbox" => json!({"checkbox":{"checked":match op{
                "Is true"=>true,"Is false"=>false,"="|"!="=>value["checkbox"]["checked"].as_bool().ok_or(BAD)?,
                _=>return Err(BAD)
            }}}),
            "select" | "mSelect" => {
                let name = match op {
                    "=" | "Contains" => text(&value["mSelect"][0]["content"]),
                    FILLED => text(&key["options"][0]["name"]),
                    "!=" | NOT_CONTAINS | EMPTY => return Ok(None),
                    _ => return Err(BAD),
                };
                if name.is_empty() {
                    return Ok(None);
                }
                let catalog = choices::catalog(key).ok_or(BAD)?;
                let color = catalog.get(name).ok_or(BAD)?;
                json!({"mSelect":[{"content":name,"color":color}]})
            }
            _ => return Err(BAD),
        };
        Ok(Some(cell))
    }
}

fn needs_neighbour(nodes: &[Value]) -> bool {
    nodes.iter().any(|node| {
        (node["operator"] == FILLED
            && matches!(
                text(&node["value"]["type"]),
                "block" | "text" | "url" | "phone" | "email"
            ))
            || needs_neighbour(array(&node["filters"]))
    })
}

pub(in crate::av) fn initial_values<'a>(
    doc: &Value,
    view: &Value,
    now: i64,
    neighbour: impl FnOnce() -> Result<Option<&'a str>>,
) -> Result<Defaults> {
    let rules = rules(view);
    if !safe_defaults(rules) {
        return Err(BAD);
    }
    let fields = array(&doc["keyValues"])
        .iter()
        .map(|f| (text(&f["key"]["id"]), f))
        .collect();
    // Constant defaults do not require sorting or reading a neighbouring row.
    let previous = if needs_neighbour(array(rules)) {
        neighbour()?
    } else {
        None
    };
    let today = chrono::DateTime::from_timestamp_millis(now)
        .ok_or(BAD)?
        .with_timezone(&chrono::Local)
        .date_naive();
    let plan = Plan {
        fields,
        previous,
        now,
        today,
    };
    let mut values = Defaults::new();
    plan.apply(array(rules), false, &mut values)?;
    Ok(values)
}
