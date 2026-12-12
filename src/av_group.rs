//! Stored select/mSelect groups. The cache controls presentation and order,
//! never membership: a stale groupItemIds array cannot hide a changed row.
use super::{Row, array, text};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub(super) const DEFAULT: &str = "_@default@_";
const INVALID: Error = Error::Invalid("数据库分组信息缺失或有歧义");
const UNSUPPORTED: Error = Error::Invalid("仅支持按单选或多选字段的原始值分组");

#[derive(Debug, Serialize)]
pub struct Grouping {
    pub field: String,
    pub name: String,
    pub hide_empty: bool,
    pub groups: Vec<Group>,
}

#[derive(Debug, Serialize, Default)]
pub struct Group {
    pub id: String,
    pub label: String,
    pub empty: bool,
    pub hidden: bool,
    pub folded: bool,
    pub rows: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rule<'a> {
    #[serde(default)]
    field: &'a str,
    #[serde(default)]
    value_source: &'a str,
    #[serde(default)]
    method: i64,
    #[serde(default)]
    order: i64,
    #[serde(default)]
    hide_empty: bool,
}

fn list(value: &Value) -> Result<&[Value]> {
    match value {
        Value::Null => Ok(&[]),
        Value::Array(values) => Ok(values),
        _ => Err(INVALID),
    }
}

fn required(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
        .ok_or(INVALID)
}

pub(super) fn label(group: &Value) -> Result<&str> {
    let value = &group["groupVal"];
    match text(&value["type"]) {
        "text" => required(&value["text"]["content"]),
        "select" | "mSelect" => {
            let [item] = list(&value["mSelect"])? else {
                return Err(INVALID);
            };
            let name = required(&item["content"])?;
            if name == DEFAULT {
                return Err(INVALID);
            }
            Ok(name)
        }
        _ => Err(INVALID),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct State<'a> {
    id: &'a str,
    #[serde(default)]
    group_sort: Option<i64>,
    #[serde(default)]
    group_hidden: u8,
    #[serde(default)]
    group_folded: bool,
    #[serde(default, borrow)]
    group_item_ids: Option<Vec<&'a str>>,
}

fn states<'a>(view: &'a Value, key: &Value) -> Result<HashMap<&'a str, (usize, State<'a>)>> {
    let mut ids = HashSet::new();
    let mut states = HashMap::new();
    for (index, cached) in list(&view["groups"])?.iter().enumerate() {
        let state = State::deserialize(cached).map_err(|_| INVALID)?;
        if state.id.trim().is_empty()
            || !ids.insert(state.id)
            || cached.get("type").is_some_and(|t| t != &view["type"])
            || (!cached["groupKey"].is_null()
                && (cached["groupKey"]["id"] != key["id"]
                    || cached["groupKey"]
                        .get("type")
                        .is_some_and(|t| t != &key["type"])))
            || !cached["group"].is_null()
            || !list(&cached["groups"])?.is_empty()
            || state.group_hidden > 2
            || state.group_sort.is_some_and(|n| n < -1)
            || states.insert(label(cached)?, (index, state)).is_some()
        {
            return Err(INVALID);
        }
    }
    Ok(states)
}

fn members<'a>(
    column: &'a Value,
    rows: &[&str],
    manual: bool,
) -> Result<HashMap<&'a str, Vec<String>>> {
    let key = &column["key"];
    let mut groups = HashMap::from([(DEFAULT, Vec::new())]);
    for option in list(&key["options"])? {
        let name = required(&option["name"])?;
        if groups.insert(name, Vec::new()).is_some() {
            return Err(INVALID);
        }
    }
    let mut values = HashMap::new();
    for cell in list(&column["values"])? {
        let id = required(&cell["blockID"])?;
        if values.insert(id, cell).is_some() {
            return Err(INVALID);
        }
    }
    let mut items = Vec::with_capacity(rows.len());
    let mut seen = HashSet::new();
    for &row in rows {
        if row.is_empty() || !seen.insert(row) {
            return Err(INVALID);
        }
        let mut names = Vec::new();
        if let Some(cell) = values.get(row) {
            if cell["type"] != key["type"] || cell.get("keyID").is_some_and(|v| v != &key["id"]) {
                return Err(INVALID);
            }
            let selected = list(&cell["mSelect"])?;
            if key["type"] == "select" && selected.len() > 1 {
                return Err(INVALID);
            }
            let mut unique = HashSet::new();
            for value in selected {
                let name = required(&value["content"])?;
                if name == DEFAULT || !groups.contains_key(name) || !unique.insert(name) {
                    return Err(INVALID);
                }
                names.push(name);
            }
        }
        // Value.String(false) joins a multi-selection in stored order.
        let sort = if manual {
            String::new()
        } else {
            names.join(" ")
        };
        if names.is_empty() {
            names.push(DEFAULT);
        }
        items.push((sort, row, names));
    }
    if !manual {
        items.sort_by(|a, b| a.0.cmp(&b.0));
    }
    let mut remaining = 32 * 1024 * 1024usize;
    for (_, row, names) in items {
        for name in names {
            remaining = remaining
                .checked_sub(row.len() + 24)
                .ok_or(Error::Invalid("分组内容过大"))?;
            groups.get_mut(name).ok_or(INVALID)?.push(row.to_owned());
        }
    }
    Ok(groups)
}

pub(super) fn build(doc: &Value, view: &Value, rows: &[&str]) -> Result<Option<Grouping>> {
    if view["group"].is_null() {
        return Ok(None);
    }
    if !view["group"].is_object() {
        return Err(INVALID);
    }
    let rule = Rule::deserialize(&view["group"]).map_err(|_| INVALID)?;
    if rule.field.is_empty() {
        return Ok(None);
    }
    if rule.method != 0
        || !matches!(rule.value_source, "" | "stored")
        || doc["subItems"]["enabled"] == true
        || view["subItemsDisplay"] == "nested"
        || !(0..=3).contains(&rule.order)
        || !matches!(text(&view["type"]), "table" | "gallery" | "kanban")
    {
        return Err(UNSUPPORTED);
    }
    let mut cols = list(&doc["keyValues"])?
        .iter()
        .filter(|c| c["key"]["id"] == rule.field);
    let column = cols.next().ok_or(INVALID)?;
    if cols.next().is_some() {
        return Err(INVALID);
    }
    let key = &column["key"];
    if !matches!(text(&key["type"]), "select" | "mSelect") {
        return Err(UNSUPPORTED);
    }
    let mut cache = states(view, key)?;
    let mut grouped = members(column, rows, rule.order == 2)?;
    let mut ordered = Vec::with_capacity(grouped.len());
    for option in list(&key["options"])?
        .iter()
        .map(|v| text(&v["name"]))
        .chain([DEFAULT])
    {
        let empty = option == DEFAULT;
        let mut group = Group {
            label: if empty {
                String::new()
            } else {
                option.to_owned()
            },
            empty,
            rows: grouped.remove(option).ok_or(INVALID)?,
            ..Group::default()
        };
        let mut position = usize::MAX;
        let mut sort = None;
        if let Some((index, state)) = cache.remove(option) {
            group.id = state.id.to_owned();
            group.folded = state.group_folded;
            group.hidden = state.group_hidden == 2;
            position = index;
            sort = state.group_sort.filter(|n| *n != -1);
            if let Some(ids) = state.group_item_ids {
                // Go's map lookup assigns rank zero to a newly joined row.
                let ranks: HashMap<_, _> =
                    ids.into_iter().enumerate().map(|(i, id)| (id, i)).collect();
                group
                    .rows
                    .sort_by_key(|id| ranks.get(id.as_str()).copied().unwrap_or_default());
            }
        }
        group.hidden |= rule.hide_empty && group.rows.is_empty();
        ordered.push((position, sort, group));
    }
    match rule.order {
        0 | 1 => ordered.sort_by(|(_, _, a), (_, _, b)| {
            a.empty.cmp(&b.empty).then_with(|| {
                let order = crate::api::natural_values(&a.label, &b.label);
                if rule.order == 1 {
                    order.reverse()
                } else {
                    order
                }
            })
        }),
        2 => {
            // Native regeneration keeps known positions, appends missing
            // groups lexically and assigns an unranked default group last.
            ordered.sort_by(|(i, sa, a), (j, sb, b)| {
                (a.empty && sa.is_none(), i, &a.label).cmp(&(b.empty && sb.is_none(), j, &b.label))
            });
            for (index, (_, sort, _)) in ordered.iter_mut().enumerate() {
                sort.get_or_insert(index as i64);
            }
            ordered.sort_by_key(|(_, sort, _)| *sort);
        }
        _ => {} // Already in option order with the default group last.
    }
    Ok(Some(Grouping {
        field: rule.field.to_owned(),
        name: text(&key["name"]).to_owned(),
        hide_empty: rule.hide_empty,
        groups: ordered.into_iter().map(|(_, _, group)| group).collect(),
    }))
}

pub(super) fn read(doc: &Value, view: &Value, rows: &[Row]) -> Result<Option<Grouping>> {
    if view["group"].is_null() {
        return Ok(None);
    }
    let ids = rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>();
    let mut result = build(doc, view, &ids)?;
    // The native renderer applies explicit view sorts after restoring the
    // group's manual order. Gallery rows have already been sorted by av.rs.
    if let Some(grouping) = &mut result
        && (view["type"] == "gallery" || view["type"] == "kanban")
        && (!array(&view["sorts"]).is_empty()
            || !array(&view[text(&view["type"])]["sorts"]).is_empty())
    {
        let rank: HashMap<_, _> = ids.into_iter().enumerate().map(|(i, id)| (id, i)).collect();
        for group in &mut grouping.groups {
            group.rows.sort_by_key(|id| rank[id.as_str()]);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn data() -> Value {
        json!({"keyValues":[{"key":{"id":"choice","name":"分类","type":"mSelect","options":[
            {"name":"B10"},{"name":"B2"},{"name":"A"}]},
            "values":[{"type":"mSelect","blockID":"one","mSelect":[{"content":"A"},{"content":"B2"}]},
            {"type":"mSelect","blockID":"two","mSelect":[{"content":"A"}]},
            {"type":"mSelect","blockID":"three","mSelect":[{"content":"B2"}]}]}]})
    }
    const ROWS: &[&str] = &["one", "two", "three", "empty"];

    #[test]
    fn stale_cache_restores_only_presentation_and_ranks() {
        let doc = data();
        let mut view = json!({"type":"table","group":{"field":"choice","order":0,"hideEmpty":true},
            "groups":[{"id":"alpha","groupHidden":1,"groupFolded":true,
            "groupVal":{"type":"select","mSelect":[{"content":"A"}]},
            "groupItemIds":["gone","three","one","two"]},
            {"id":"removed","groupVal":{"type":"select","mSelect":[{"content":"removed"}]},
            "groupItemIds":["empty"]}]});
        let groups = build(&doc, &view, ROWS).unwrap().unwrap().groups;
        assert_eq!(
            groups.iter().map(|g| g.label.as_str()).collect::<Vec<_>>(),
            ["A", "B2", "B10", ""]
        );
        assert!(groups[0].folded && !groups[0].hidden);
        assert_eq!(groups[0].id, "alpha");
        assert_eq!(groups[0].rows, ["one", "two"]);
        assert!(groups[1].id.is_empty());
        assert_eq!(groups[1].rows, ["one", "three"]);
        assert!(groups[2].hidden);
        assert!(groups[3].empty);
        assert_eq!(groups[3].rows, ["empty"]);
        view["group"]["order"] = json!(1);
        view["groups"] = Value::Null;
        let groups = build(&doc, &view, ROWS).unwrap().unwrap().groups;
        assert_eq!(
            groups.iter().map(|g| g.label.as_str()).collect::<Vec<_>>(),
            ["B10", "B2", "A", ""]
        );
        assert_eq!(groups[2].rows, ["two", "one"]);
    }

    #[test]
    fn explicit_gallery_sort_overrides_group_rank_without_changing_stored_order() {
        let doc = data();
        let view = json!({"type":"gallery","gallery":{"sorts":[{"column":"text","order":"DESC"}]},
            "group":{"field":"choice","method":0,"order":3,"valueSource":"stored"},
            "groups":[{"id":"alpha","groupHidden":2,"groupVal":{"type":"select","mSelect":[{"content":"A"}]},
                "groupItemIds":["two","one"]}]});
        let rows = ROWS
            .iter()
            .map(|id| Row {
                id: (*id).into(),
                has_cover: false,
                cells: vec![],
            })
            .collect::<Vec<_>>();
        let built = build(&doc, &view, ROWS).unwrap().unwrap();
        assert_eq!(built.groups[2].rows, ["two", "one"]);
        let rendered = read(&doc, &view, &rows).unwrap().unwrap();
        assert_eq!(rendered.groups[2].rows, ["one", "two"]);
        assert!(rendered.groups[2].hidden);
    }

    #[test]
    fn unsupported_or_ambiguous_grouping_never_returns_an_incomplete_tree() {
        let doc = data();
        let mut view = json!({"type":"table"});
        assert!(build(&doc, &view, ROWS).unwrap().is_none());
        for rule in [
            json!({"field":"missing"}),
            json!({"field":"choice","method":1}),
            json!({"field":"choice","valueSource":"rendered"}),
            json!({"field":"choice","order":9}),
        ] {
            view["group"] = rule;
            assert!(build(&doc, &view, ROWS).is_err());
        }
        view["group"] = json!({"field":"choice"});
        for name in ["B2", DEFAULT, ""] {
            let mut bad = doc.clone();
            bad["keyValues"][0]["key"]["options"][0]["name"] = json!(name);
            assert!(build(&bad, &view, ROWS).is_err());
        }
        view["groups"] = json!([{"id":"dup","groupVal":{"type":"text","text":{"content":"A"}}},
            {"id":"dup","groupVal":{"type":"text","text":{"content":"B2"}}}]);
        assert!(build(&doc, &view, ROWS).is_err());
    }

    #[test]
    fn natural_group_order_compares_the_raw_option_instead_of_html() {
        let doc = json!({"keyValues":[{"key":{"id":"choice","type":"select","options":[
            {"name":"<demo>"},{"name":"10"},{"name":"2"},{"name":"A&B"}]}}]});
        let view = json!({"type":"gallery","group":{"field":"choice","order":0}});
        let tree = build(&doc, &view, &[]).unwrap().unwrap();
        assert_eq!(
            tree.groups
                .iter()
                .map(|g| g.label.as_str())
                .collect::<Vec<_>>(),
            ["2", "10", "<demo>", "A&B", ""]
        );
    }
}
