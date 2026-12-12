//! Relation candidates come from the entire target AV, independent of any
//! view's hidden columns, ordering, pagination or filters.
use super::{array, date, filter, text};
use crate::{Error, Result};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const UNTITLED: &str = "未命名";
const PAGE_SIZE: usize = 50;
const INVALID: Error = Error::Invalid("关联候选条目或筛选配置无效");

#[derive(Debug, Serialize)]
pub struct RelationCandidates {
    pub target_revision: i64,
    pub target_name: String,
    pub two_way: bool,
    pub selected: Vec<RelationItem>,
    pub items: Vec<RelationItem>,
    pub page: usize,
    pub total: usize,
    pub has_more: bool,
}

#[derive(Debug, Serialize)]
pub struct RelationItem {
    pub id: String,
    pub label: String,
}

// The native candidate picker discards empty groups (even an empty OR).
// Never discard a condition naming a missing column: that would silently
// broaden the set of allowed new links when the target schema changes.
fn prune_empty(node: &mut Value) -> bool {
    let Some(fields) = node.as_object_mut() else {
        return true;
    };
    if let Some(Value::Array(children)) = fields.get_mut("filters") {
        children.retain_mut(prune_empty);
    }
    !fields.iter().all(|(key, v)| match key.as_str() {
        "column" | "operator" => v == "",
        "combination" => matches!(v.as_str(), Some("" | "and" | "or")),
        "filters" => v.is_null() || v.as_array().is_some_and(Vec::is_empty),
        "value" => v.is_null(),
        _ => false,
    })
}

pub(super) fn eligible(target: &Value, config: &Value) -> Result<Option<HashSet<String>>> {
    if !config.is_object() {
        return Err(INVALID);
    }
    eligible_filters(target, &config["candidateFilters"])
}

pub(super) fn eligible_filters(target: &Value, filters: &Value) -> Result<Option<HashSet<String>>> {
    if filters.is_null() {
        return Ok(None);
    }
    let mut view = json!({"filters":filters});
    let roots = view["filters"].as_array_mut().ok_or(INVALID)?;
    roots.retain_mut(prune_empty);
    if roots.is_empty() {
        return Ok(None);
    }
    filter::evaluate(target, &view).map(Some)
}

fn label<'a>(key: &Value, cell: &'a Value) -> &'a str {
    let name = text(&cell["block"]["content"]);
    if name.is_empty()
        && text(&key["renderTemplate"]).trim().is_empty()
        && cell["hasRenderTemplate"] != true
        && text(&cell["renderedContent"]).is_empty()
    {
        UNTITLED
    } else {
        name
    }
}

// Follow av.Value.String(true) for persisted cells. Computed fields are
// searchable only when their results are available in the snapshot.
fn searchable(key: &Value, cell: &Value, depth: usize) -> String {
    let kind = cell["type"].as_str().unwrap_or_else(|| text(&key["type"]));
    let v = &cell[kind];
    match kind {
        "block" => label(key, cell).into(),
        "text" | "url" | "phone" | "email" | "template" => text(&v["content"]).into(),
        "number" if v["isNotEmpty"] == false => String::new(),
        "number" if text(&v["formattedContent"]).is_empty() => super::content(&v["content"]),
        "created" | "updated" | "number" => text(&v["formattedContent"]).into(),
        "date" if text(&v["formattedContent"]).is_empty() => date::display(key, cell),
        "date" => text(&v["formattedContent"]).into(),
        "select" => text(&cell["mSelect"][0]["content"]).into(),
        "mSelect" => array(&cell["mSelect"])
            .iter()
            .map(|x| text(&x["content"]))
            .collect::<Vec<_>>()
            .join(" "),
        "mAsset" => array(v)
            .iter()
            .flat_map(|x| [text(&x["name"]), text(&x["content"])])
            .collect::<Vec<_>>()
            .join(" "),
        "checkbox" if v["checked"] == true => "√".into(),
        "relation" | "rollup" if depth < 4 => array(&v["contents"])
            .iter()
            .map(|child| searchable(&Value::Null, child, depth + 1))
            .collect::<Vec<_>>()
            .join(", "),
        "location" => {
            let name = text(&v["name"]).trim();
            if let (Some(lat), Some(lon)) = (v["latitude"].as_f64(), v["longitude"].as_f64()) {
                let separator = if name.is_empty() { "" } else { "; " };
                format!("{name}{separator}{lat}, {lon} [WGS84]")
            } else {
                name.into()
            }
        }
        _ => String::new(),
    }
}

fn lower(s: &str) -> String {
    // Go strings.ToLower performs simple Unicode case mapping.
    s.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

pub(super) fn page(
    target: &Value,
    config: &Value,
    selected: &[String],
    keyword: &str,
    page: usize,
    target_revision: i64,
) -> Result<RelationCandidates> {
    if keyword.len() > 4096 || keyword.split_whitespace().count() > 32 {
        return Err(Error::Invalid("关联搜索词过长或过多"));
    }
    let terms: Vec<_> = keyword.split_whitespace().map(lower).collect();
    let allowed = eligible(target, config)?;
    let fields = array(&target["keyValues"]);
    let mut blocks = fields
        .iter()
        .filter(|field| field["key"]["type"] == "block");
    let primary = blocks.next().ok_or(INVALID)?;
    if blocks.next().is_some() {
        return Err(INVALID);
    }
    let cells = array(&primary["values"]);
    if cells.len() > 500_000 {
        return Err(Error::Invalid("关联候选条目过多"));
    }
    // Store::av already validated unique addresses. Keep only borrowed
    // sort keys, indexing all candidate IDs only when there is a search.
    let mut labels: HashMap<_, _> = selected.iter().map(|id| (id.as_str(), None)).collect();
    let mut matches = Vec::with_capacity(allowed.as_ref().map_or(cells.len(), HashSet::len));
    for cell in cells {
        let id = text(&cell["blockID"]);
        let name = label(&primary["key"], cell);
        if let Some(slot) = labels.get_mut(id) {
            *slot = Some(name);
        }
        if allowed.as_ref().is_some_and(|ids| !ids.contains(id)) {
            continue;
        }
        let created = cell["createdAt"]
            .as_i64()
            .filter(|n| *n > 0)
            .or_else(|| cell["block"]["created"].as_i64())
            .unwrap_or(0);
        matches.push((created, id, name));
    }
    drop(allowed);
    let item = |id: &str, label: &str| RelationItem {
        id: id.into(),
        label: label.into(),
    };
    // Selected rows are independent of search, filtering and pagination.
    let selected = selected
        .iter()
        .map(|id| {
            let name = labels[id.as_str()].ok_or(INVALID)?;
            Ok(item(id, name))
        })
        .collect::<Result<Vec<_>>>()?;
    if !terms.is_empty() {
        let mut unmatched: HashSet<_> = matches.iter().map(|(_, id, _)| *id).collect();
        for field in fields {
            if unmatched.is_empty() {
                break;
            }
            let key = &field["key"];
            if key["type"] == "lineNumber" {
                continue;
            }
            for cell in array(&field["values"]) {
                let id = text(&cell["blockID"]);
                if unmatched.contains(id) {
                    let value = lower(&searchable(key, cell, 0));
                    if terms.iter().all(|term| value.contains(term)) {
                        unmatched.remove(id);
                    }
                }
            }
        }
        matches.retain(|(_, id, _)| !unmatched.contains(id));
    }
    let total = matches.len();
    let page = page.max(1);
    let start = (page - 1).saturating_mul(PAGE_SIZE).min(total);
    let end = (start + PAGE_SIZE).min(total);
    // Partition around this page in linear time, then sort at most 50 rows.
    if end < total {
        matches.select_nth_unstable_by(end, |a, b| b.cmp(a));
    }
    if start > 0 && start < end {
        matches[..end].select_nth_unstable_by(start, |a, b| b.cmp(a));
    }
    matches[start..end].sort_unstable_by(|a, b| b.cmp(a));
    let items = matches[start..end]
        .iter()
        .map(|(_, id, name)| item(id, name))
        .collect();
    let name = text(&target["name"]).trim();
    Ok(RelationCandidates {
        target_revision,
        target_name: if name.is_empty() { UNTITLED } else { name }.into(),
        two_way: config["isTwoWay"] == true,
        selected,
        items,
        page,
        total,
        has_more: end < total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Value {
        json!({"name":" 任务 ","views":[{"itemIds":["a"],"filters":[{"column":"unused"}]}],
        "keyValues":[
            {"key":{"type":"block","id":"title"},"values":[
                {"type":"block","blockID":"a","createdAt":2,"block":{"content":"Alpha","created":99}},
                {"type":"block","blockID":"b","createdAt":0,"block":{"content":"Beta","created":2}},
                {"type":"block","blockID":"c","block":{"content":"","created":4}}
            ]},
            {"key":{"type":"text","id":"detail"},"values":[
                {"type":"text","blockID":"a","text":{"content":"Blue 杏子"}},
                {"type":"text","blockID":"b","text":{"content":"BLUE"}}
            ]},
            {"key":{"type":"lineNumber","id":"line"},"values":[
                {"type":"number","blockID":"a","number":{"content":123,"formattedContent":"123"}}
            ]}
        ]})
    }

    fn ids(items: &[RelationItem]) -> Vec<&str> {
        items.iter().map(|row| row.id.as_str()).collect()
    }

    #[test]
    fn native_order_includes_all_primary_rows_and_search_is_within_one_cell() {
        let mut target = sample();
        for (term, expected) in [
            (" ", vec!["c", "b", "a"]),
            ("未命名", vec!["c"]),
            (" blUE ", vec!["b", "a"]),
            ("杏 子\tBlUe", vec!["a"]),
            ("Alpha blue", vec![]),
            ("123", vec![]),
        ] {
            let result = page(&target, &json!({}), &[], term, 0, 1).unwrap();
            assert_eq!(ids(&result.items), expected, "{term}");
            assert_eq!(result.page, 1);
        }
        target["keyValues"][0]["key"]["renderTemplate"] = json!("template");
        assert_eq!(
            page(&target, &json!({}), &[], "未命名", 1, 1)
                .unwrap()
                .total,
            0
        );
    }

    #[test]
    fn selected_order_is_independent_of_filter_and_search() {
        let target = sample();
        let config = json!({"isTwoWay":true,"candidateFilters":[{"combination":"and","filters":[
            {"column":"detail","operator":"Contains","value":{"type":"text","text":{"content":"blue"}}},
            {"combination":"or","filters":[]}
        ]}]});
        let allowed = eligible(&target, &config).unwrap().unwrap();
        assert_eq!(allowed, HashSet::from(["a".into(), "b".into()]));
        let result = page(
            &target,
            &config,
            &["c".into(), "a".into(), "b".into()],
            "杏",
            1,
            9,
        )
        .unwrap();
        assert_eq!(result.target_revision, 9);
        assert_eq!(result.target_name, "任务");
        assert!(result.two_way);
        assert_eq!(ids(&result.selected), ["c", "a", "b"]);
        assert_eq!(result.selected[0].label, "未命名");
        assert_eq!(ids(&result.items), ["a"]);
        assert_eq!(result.total, 1);
    }

    #[test]
    fn pagination_is_bounded_and_overflow_safe() {
        let mut target = sample();
        target["keyValues"][0]["values"] = (0..51)
            .map(|i| {
                json!({
                    "type":"block","blockID":i.to_string(),"createdAt":i,"block":{"content":"x"}
                })
            })
            .collect();
        let get = |p| page(&target, &json!({}), &["0".into()], "", p, 1).unwrap();
        let a = get(1);
        assert_eq!(a.total, 51);
        assert_eq!(a.items.len(), 50);
        assert_eq!(a.items[0].id, "50");
        assert_eq!(a.selected[0].id, "0");
        assert!(a.has_more);
        let b = get(2);
        assert!(!b.has_more);
        assert_eq!(ids(&b.items), ["0"]);
        let c = get(usize::MAX);
        assert!(!c.has_more && c.items.is_empty());
        assert_eq!(c.total, 51);
    }

    #[test]
    fn interior_pages_match_a_full_sort_with_repeated_creation_times() {
        let mut target = sample();
        let mut rows = (0..213)
            .map(|i| (i % 13, format!("row{i}")))
            .collect::<Vec<_>>();
        target["keyValues"][0]["values"] = rows
            .iter()
            .map(|(created, id)| {
                json!({
                    "type":"block","blockID":id,"createdAt":created,"block":{"content":"v"}
                })
            })
            .collect();
        rows.sort_unstable_by(|a, b| b.cmp(a));
        for (index, expected) in rows.chunks(PAGE_SIZE).enumerate() {
            let result = page(&target, &json!({}), &[], "v", index + 1, 2).unwrap();
            assert!(
                ids(&result.items)
                    .into_iter()
                    .eq(expected.iter().map(|(_, id)| id.as_str()))
            );
        }
    }

    #[test]
    fn invalid_rules_are_not_treated_as_unrestricted() {
        let target = sample();
        for bad in [
            json!(1),
            json!([{"column":"missing"}]),
            json!([{"combination":"xor"}]),
            json!([null]),
        ] {
            assert!(eligible(&target, &json!({"candidateFilters":bad})).is_err());
        }
        for empty in [
            Value::Null,
            json!([]),
            json!([{"combination":"or","column":"","operator":"","value":null}]),
        ] {
            assert!(
                eligible(&target, &json!({"candidateFilters":empty}))
                    .unwrap()
                    .is_none()
            );
        }
    }
}
