//! Maintain the native per-view group cache without rebuilding the layout.
//! The caller stages edits in memory and saves by revision compare-and-swap.
use super::{
    array, choices, filter, groups, has_filters, invalid, row_order, table_layout, text,
    writable_view_index,
};
use crate::{Error, Result, Store, blocks};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const RULE: Error = Error::Invalid("此视图的分组规则暂不支持修改");
const EXTRA: Error = Error::Invalid("分组包含额外配置，无法安全删除或替换");
const FILTERED: Error = Error::Invalid("未应用原生筛选，无法自动隐藏空组，请关闭隐藏空组后重试");
const CACHE_LIMIT: usize = 16 * 1024 * 1024;
const LARGE: Error = Error::Invalid("数据库分组缓存过大");

fn key<'a>(doc: &'a Value, field: &str) -> Result<&'a Value> {
    if field.trim().is_empty() || field.contains('\0') {
        return Err(RULE);
    }
    let field = array(&doc["keyValues"])
        .iter()
        .find(|f| f["key"]["id"] == field)
        .ok_or(RULE)?;
    let key = &field["key"];
    let colors = choices::catalog(key).ok_or(RULE)?;
    if colors.contains_key(groups::DEFAULT) {
        return Err(RULE);
    }
    Ok(key)
}

pub(super) fn rows<'a>(doc: &'a Value, view: &'a Value) -> Result<Vec<&'a str>> {
    let mut primary = array(&doc["keyValues"])
        .iter()
        .filter(|f| f["key"]["type"] == "block");
    let values = &primary.next().ok_or_else(invalid)?["values"];
    if primary.next().is_some() || (!values.is_null() && !values.is_array()) {
        return Err(invalid());
    }
    let mut available = HashSet::new();
    for cell in array(values) {
        if cell["type"] != "block"
            || !cell["block"].is_object()
            || !available.insert(text(&cell["blockID"]))
        {
            return Err(invalid());
        }
    }
    let field = array(&doc["keyValues"])
        .iter()
        .find(|f| f["key"]["id"] == view["group"]["field"])
        .ok_or(RULE)?;
    if array(&field["values"])
        .iter()
        .any(|c| !available.contains(text(&c["blockID"])))
    {
        return Err(Error::Invalid("分组列含有未匹配到主键的行"));
    }
    let mut result = Vec::with_capacity(available.len());
    if !view["itemIds"].is_null() && !view["itemIds"].is_array() {
        return Err(invalid());
    }
    for item in row_order(view) {
        let id = text(item);
        if !available.remove(id) {
            return Err(invalid());
        }
        result.push(id);
    }
    for cell in array(values) {
        let id = text(&cell["blockID"]);
        if available.remove(id) {
            result.push(id);
        }
    }
    Ok(result)
}

fn known(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|m| m.keys().all(|k| keys.contains(&k.as_str())))
}

pub(super) fn check_rule(doc: &Value, view: &Value) -> Result<()> {
    let rule = &view["group"];
    if !view["groups"].is_null() && !view["groups"].is_array() {
        return Err(RULE);
    }
    if rule.is_null() {
        return if array(&view["groups"]).is_empty() {
            Ok(())
        } else {
            Err(RULE)
        };
    }
    if !known(
        rule,
        &[
            "field",
            "method",
            "order",
            "range",
            "valueSource",
            "hideEmpty",
        ],
    ) || rule.get("method").is_some_and(|m| m != 0)
        || rule
            .get("order")
            .is_some_and(|o| !matches!(o.as_u64(), Some(0..=3)))
        || !rule["range"].is_null()
        || rule
            .get("valueSource")
            .is_some_and(|s| s != "" && s != "stored")
        || rule.get("hideEmpty").is_some_and(|h| !h.is_boolean())
        || view.get("groupCreated").is_some_and(|n| !n.is_i64())
        || doc["subItems"]["enabled"] == true
        || view
            .get("subItemsDisplay")
            .is_some_and(|v| v != "" && v != "flat")
    {
        return Err(RULE);
    }
    let field = key(doc, text(&rule["field"]))?;
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for group in array(&view["groups"]) {
        let id = text(&group["id"]);
        let name = groups::label(group)?;
        if id.trim().is_empty()
            || id.contains('\0')
            || !ids.insert(id)
            || !names.insert(name)
            || group.get("type").is_some_and(|t| t != &view["type"])
            || group.get("groupKey").is_some_and(|k| {
                !k.is_null()
                    && (k["id"] != field["id"]
                        || k.get("type").is_some_and(|t| t != &field["type"]))
            })
            || group.get("groupFolded").is_some_and(|v| !v.is_boolean())
            || group
                .get("groupSort")
                .is_some_and(|v| v.as_i64().is_none_or(|n| n < -1))
            || group
                .get("groupHidden")
                .is_some_and(|v| !matches!(v.as_u64(), Some(0..=2)))
            || !group["group"].is_null()
            || !group["groups"].is_null()
            || !group["subItemsItemIds"].is_null()
            || (!group["groupItemIds"].is_null() && !group["groupItemIds"].is_array())
        {
            return Err(RULE);
        }
        let mut members = HashSet::new();
        for item in array(&group["groupItemIds"]) {
            if text(item).is_empty() || !members.insert(text(item)) {
                return Err(RULE);
            }
        }
    }
    Ok(())
}

// A refresh keeps every unknown field. Replacing/removing a rule discards
// its derived views, so only discard recognized native cache structures.
fn removable(view: &Value, field: &Value, groups: &[Value]) -> Result<()> {
    let layout = text(&view["type"]);
    for group in groups {
        if !known(
            group,
            &[
                "id",
                "name",
                "icon",
                "type",
                "desc",
                "hideAttrViewName",
                "conditionalColors",
                "pageSize",
                "filters",
                "sorts",
                "groupKey",
                "groupVal",
                "groupFolded",
                "groupHidden",
                "groupSort",
                "groupItemIds",
                "groupCreated",
                layout,
            ],
        ) || has_filters(group)
            || !group["sorts"].is_null() && group["sorts"] != json!([])
            || array(&group["filters"]).iter().any(|f| {
                !known(f, &["column", "operator", "value", "combination"]) || !f["value"].is_null()
            })
            || ["name", "icon", "desc"]
                .iter()
                .any(|k| group.get(*k).is_some_and(|v| v != ""))
            || !group["conditionalColors"].is_null()
            || group["groupKey"]
                .as_object()
                .is_some_and(|m| m.iter().any(|(k, v)| field.get(k) != Some(v)))
        {
            return Err(EXTRA);
        }
        let val = &group["groupVal"];
        if !known(val, &["type", "mSelect", "text"])
            || val.get("text").is_some_and(|t| !known(t, &["content"]))
            || array(&val["mSelect"])
                .iter()
                .any(|v| !known(v, &["content", "color"]))
        {
            return Err(EXTRA);
        }
        if let Some(config) = group.get(layout)
            && (!known(config, LAYOUT_KEYS)
                || ["fields", "columns"]
                    .iter()
                    .any(|&k| !config[k].is_null() && config[k] != view[layout][k]))
        {
            return Err(EXTRA);
        }
    }
    Ok(())
}

const LAYOUT_KEYS: &[&str] = &[
    "id",
    "spec",
    "showIcon",
    "showRelationIcon",
    "wrapField",
    "columns",
    "fields",
    "coverFrom",
    "coverFromAssetKeyID",
    "cardAspectRatio",
    "cardAspectRatioValue",
    "cardSize",
    "cardWidth",
    "cardLayout",
    "fitImage",
    "displayFieldName",
    "displayEmptyFields",
    "fillColBackgroundColor",
];

fn layout(view: &Value) -> Value {
    if super::board_layout(view) {
        return super::visual::board_layout();
    }
    if table_layout(view) {
        return json!({"spec":0,"showIcon":true,"wrapField":false,"columns":null});
    }
    // A grouped gallery follows the parent's fields and card settings;
    // legacy card IDs, view-level filters and extensions stay on the parent.
    let mut gallery = json!({});
    for &name in LAYOUT_KEYS {
        if let Some(value) = view["gallery"].get(name) {
            gallery[name] = value.clone();
        }
    }
    gallery["showRelationIcon"] = json!(true);
    gallery
}

fn fresh_id(db: &Connection, stamp: &str, used: &mut HashSet<String>) -> Result<String> {
    let id = blocks::new_id(db, stamp)?;
    if !used.insert(id.clone()) {
        return Err(invalid());
    }
    Ok(id)
}

fn rebuild(
    db: &Connection,
    doc: &mut Value,
    i: usize,
    previous: Vec<Value>,
    preserve_hidden: bool,
    remaining: &mut usize,
) -> Result<()> {
    let view = &doc["views"][i];
    check_rule(doc, view)?;
    // A filter changes automatic visibility, never the persisted group
    // membership or its manual row order. Evaluating once per view also
    // covers rows that appear in more than one multi-select group.
    let matches = if !preserve_hidden && view["group"]["hideEmpty"] == true && has_filters(view) {
        Some(filter::evaluate(doc, view).map_err(|_| FILTERED)?)
    } else {
        None
    };
    let field = key(doc, text(&view["group"]["field"]))?;
    let colors = choices::catalog(field).ok_or(RULE)?;
    let grouping = groups::build(doc, view, &rows(doc, view)?)?.ok_or(RULE)?;
    let stamp = blocks::stamp(db)?;
    let mut used = HashSet::new();
    let kind = text(&view["type"]);
    for v in array(&doc["views"]) {
        for entry in std::iter::once(v).chain(array(&v["groups"])) {
            for id in [
                &entry["id"],
                &entry["table"]["id"],
                &entry["gallery"]["id"],
                &entry["kanban"]["id"],
                &entry["calendar"]["id"],
            ] {
                if !text(id).is_empty() {
                    used.insert(text(id).to_owned());
                }
            }
        }
    }
    let mut old = HashMap::new();
    for (position, g) in array(&view["groups"]).iter().enumerate() {
        old.insert(groups::label(g)?, (position, g));
    }
    let mut shared = HashMap::new();
    for g in &previous {
        shared.insert(groups::label(g)?, g);
        used.insert(text(&g["id"]).to_owned());
        used.insert(text(&g[kind]["id"]).to_owned());
    }
    let mut inherited = layout(view);
    // Option transactions use av.NewLayoutGallery before the renderer
    // projects the parent's card settings onto each derived gallery.
    let native_gallery = preserve_hidden && kind == "gallery";
    let base = if native_gallery {
        json!({"spec":0,"showIcon":true,"wrapField":false,"fields":null,
            "cardAspectRatio":0,"cardAspectRatioValue":(16.0/9.0),"cardLayout":0,
            "cardSize":1,"cardWidth":260,"coverFrom":1,"displayEmptyFields":false,
            "displayFieldName":false,"fitImage":false})
    } else {
        inherited.take()
    };
    // Native groupKey is a full copy, including the options list. Guard
    // against quadratic growth before cloning it for each newly seen option.
    let cost = serde_json::to_vec_pretty(&(field, &base))
        .map_err(|_| invalid())?
        .len()
        + 1024;
    let mut result = Vec::new();
    let mut next = old.len();
    for group in grouping.groups {
        for row in &group.rows {
            *remaining = remaining.checked_sub(row.len() + 24).ok_or(LARGE)?;
        }
        let label = if group.empty {
            groups::DEFAULT
        } else {
            &group.label
        };
        let (position, mut saved) = if let Some((order, g)) = old.remove(label) {
            (order, g.clone())
        } else {
            *remaining = remaining.checked_sub(cost).ok_or(LARGE)?;
            let value = if group.empty {
                json!({"type":"text","text":{"content":groups::DEFAULT}})
            } else {
                let color = colors.get(label).ok_or(RULE)?;
                json!({"type":"select","mSelect":[{"content":label,"color":color}]})
            };
            let mut created = json!({
                "conditionalColors":null,"name":"","icon":"","desc":"","hideAttrViewName":false,"pageSize":50,
                "type":kind,"filters":[{"column":"","operator":"","value":null,"combination":"and"}],
                "groupCreated":0,"groupHidden":1,"groupKey":field,"groupVal":value,"groupSort":next,"groupFolded":false
            });
            if let Some(g) = shared.get(label) {
                for k in ["id", "groupFolded", "groupHidden", kind] {
                    if let Some(value) = g.get(k) {
                        created[k] = value.clone();
                    }
                }
            } else {
                created["id"] = json!(fresh_id(db, &stamp, &mut used)?);
            }
            if created[kind].is_null() {
                created[kind] = base.clone();
                created[kind]["id"] = json!(fresh_id(db, &stamp, &mut used)?);
            }
            next += 1;
            (next, created)
        };
        // Only reset a plain copy. A custom child layout may contain
        // independent settings or metadata that regeneration would discard.
        if native_gallery && !text(&saved[kind]["id"]).is_empty() {
            inherited["id"] = saved[kind]["id"].clone();
            if saved[kind] == inherited {
                saved[kind] = base.clone();
                saved[kind]["id"] = inherited["id"].clone();
            }
        }
        if !preserve_hidden && saved["groupHidden"] != 2 {
            let empty = match &matches {
                Some(ids) => !group.rows.iter().any(|id| ids.contains(id)),
                None => group.rows.is_empty(),
            };
            saved["groupHidden"] = json!(u8::from(grouping.hide_empty && empty));
        }
        saved["groupItemIds"] = Value::Array(group.rows.into_iter().map(Value::String).collect());
        result.push((position, saved));
    }
    if !old.is_empty() {
        return Err(EXTRA);
    }
    result.sort_by_key(|(position, _)| *position);
    let now: i64 = db.query_row(
        "SELECT CAST(unixepoch('subsec')*1000 AS INTEGER)",
        [],
        |r| r.get(0),
    )?;
    doc["views"][i]["groups"] = Value::Array(result.into_iter().map(|(_, v)| v).collect());
    doc["views"][i]["groupCreated"] = json!(now);
    Ok(())
}

fn filter_affected(filters: &Value, changed: &HashSet<String>) -> bool {
    array(filters).iter().any(|filter| {
        changed.contains(text(&filter["column"])) || filter_affected(&filter["filters"], changed)
    })
}

pub(super) fn refresh(db: &Connection, doc: &mut Value, changed: &HashSet<String>) -> Result<()> {
    let mut remaining = CACHE_LIMIT;
    for i in 0..array(&doc["views"]).len() {
        let view = &doc["views"][i];
        if view["group"].is_null() {
            continue;
        }
        let field = text(&view["group"]["field"]);
        if field.is_empty() {
            return Err(RULE);
        }
        // Changes to another column used by a native filter can invalidate
        // automatic hiding too, even if no member switched groups.
        let visibility_changed =
            view["group"]["hideEmpty"] == true && filter_affected(filter::rules(view), changed);
        if changed.contains(field) || visibility_changed {
            writable_view_index(doc, text(&view["id"]))?;
            rebuild(db, doc, i, Vec::new(), false, &mut remaining)?;
        }
    }
    Ok(())
}

// A groupKey is a snapshot of the field, not a reference. Match options by
// name, retaining cache-only extension fields without carrying stale colors.
fn sync_key(cache: &mut Value, key: &Value, old: Option<&str>, new: Option<&str>) -> Result<()> {
    if cache.is_null() {
        *cache = key.clone();
        return Ok(());
    }
    let mut prior = HashMap::new();
    let mut removed = false;
    if !cache["options"].is_null() {
        for value in cache["options"].as_array().ok_or(EXTRA)? {
            let name = value["name"].as_str().ok_or(EXTRA)?;
            if Some(name) == old && new.is_none() {
                if removed {
                    return Err(EXTRA);
                }
                removed = true;
                continue;
            }
            if old != new && Some(name) == new {
                return Err(RULE);
            }
            let name = if Some(name) == old {
                new.ok_or(RULE)?
            } else {
                name
            };
            if prior.insert(name, value).is_some() {
                return Err(RULE);
            }
        }
    }
    let mut result = key["options"].clone();
    for option in result.as_array_mut().ok_or(RULE)? {
        if let Some(existing) = prior.remove(text(&option["name"])) {
            for (k, v) in existing.as_object().ok_or(EXTRA)? {
                if k == "resolvedColor"
                    && option["color"] == existing["color"]
                    && option.get(k).is_none()
                {
                    option[k] = v.clone();
                } else if !matches!(k.as_str(), "name" | "color" | "desc" | "resolvedColor") {
                    if option.get(k).is_some_and(|current| current != v) {
                        return Err(EXTRA);
                    }
                    option[k] = v.clone();
                }
            }
        }
    }
    if !prior.is_empty() {
        return Err(EXTRA);
    }
    cache["options"] = result;
    Ok(())
}

// The caller has already staged the new field, values and filters. Rename
// cached labels before rebuilding so group IDs, user state and row ranks
// follow the option rather than being discarded and regenerated.
pub(super) fn option_changed(
    db: &Connection,
    doc: &mut Value,
    field: &str,
    old: Option<&str>,
    new: Option<&str>,
    affected: &HashSet<String>,
) -> Result<()> {
    let mut remaining = CACHE_LIMIT;
    let mut definition = None;
    for i in 0..array(&doc["views"]).len() {
        let view = &doc["views"][i];
        let grouped = view["group"]["field"] == field;
        if !grouped && !(view["group"]["hideEmpty"] == true && affected.contains(text(&view["id"])))
        {
            if array(&view["groups"])
                .iter()
                .any(|g| g["groupKey"]["id"] == field)
            {
                return Err(RULE);
            }
            continue;
        }
        writable_view_index(doc, text(&view["id"]))?;
        if grouped {
            if definition.is_none() {
                let key = key(doc, field).map_err(|_| {
                    Error::Invalid("无法安全更新分组选项，删除最后一个选项前请取消分组")
                })?;
                let cost = serde_json::to_vec_pretty(key).map_err(|_| invalid())?.len();
                definition = Some((key.clone(), cost));
            }
            let (key, cost) = definition.as_ref().ok_or(RULE)?;
            check_rule(doc, view)?;
            let option = new
                .map(|name| {
                    array(&key["options"])
                        .iter()
                        .find(|o| o["name"] == name)
                        .ok_or(RULE)
                })
                .transpose()?;
            let mut kept = Vec::new();
            for saved in array(&view["groups"]) {
                let name = groups::label(saved)?;
                if old != new && Some(name) == new {
                    return Err(RULE);
                }
                remaining = remaining.checked_sub(*cost).ok_or(LARGE)?;
                let mut group = saved.clone();
                sync_key(&mut group["groupKey"], key, old, new)?;
                if Some(name) == old {
                    let Some(option) = option else {
                        removable(view, key, std::slice::from_ref(&group))?;
                        continue;
                    };
                    let value = &mut group["groupVal"];
                    if value["type"] == "text" {
                        value["text"]["content"] = option["name"].clone();
                    } else {
                        let item = &mut value["mSelect"][0];
                        item["content"] = option["name"].clone();
                        if item["color"] != text(&option["color"]) {
                            item["color"] = json!(text(&option["color"]));
                            item.as_object_mut().ok_or(RULE)?.remove("resolvedColor");
                        }
                    }
                }
                kept.push(group);
            }
            doc["views"][i]["groups"] = Value::Array(kept);
        }
        // Native option edits restore every previous groupHidden value and
        // start new groups at 1. Automatic hiding is resolved when rendering.
        // Other fields affected only through deleted filters need fresh counts.
        rebuild(db, doc, i, Vec::new(), grouped, &mut remaining)?;
    }
    Ok(())
}

pub(super) fn assign(
    db: &Connection,
    doc: &mut Value,
    i: usize,
    field: Option<&str>,
    hide_empty: bool,
) -> Result<()> {
    if super::calendar_layout(&doc["views"][i])
        || super::board_layout(&doc["views"][i]) && field.is_none()
    {
        return Err(RULE);
    }
    let selected = &doc["views"][i];
    check_rule(doc, selected)?;
    let old = selected["group"]["field"].as_str();
    let mut previous = Vec::new();
    if old.is_none() && field.is_none() {
        return Ok(());
    }
    if let Some(old) = old
        && Some(old) != field
    {
        removable(selected, key(doc, old)?, array(&selected["groups"]))?;
        let v = doc["views"][i].as_object_mut().ok_or_else(invalid)?;
        v.remove("group");
        previous = v
            .remove("groups")
            .and_then(|mut g| g.as_array_mut().map(std::mem::take))
            .unwrap_or_default();
        v.insert("groupCreated".into(), json!(0));
    }
    if let Some(field) = field {
        key(doc, field)?;
        let v = &mut doc["views"][i];
        if v["group"].is_null() {
            v["group"] = json!({"field":field,"method":0,"order":3,"hideEmpty":hide_empty});
        } else {
            v["group"]["hideEmpty"] = json!(hide_empty);
        }
        let mut remaining = CACHE_LIMIT;
        rebuild(db, doc, i, previous, false, &mut remaining)?;
    }
    Ok(())
}

impl Store {
    pub fn set_table_group(
        &self,
        id: i64,
        revision: i64,
        view: &str,
        field: Option<&str>,
        hide_empty: bool,
    ) -> Result<()> {
        let (_, current, mut doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        let i = writable_view_index(&doc, view)?;
        if field.is_none() && doc["views"][i]["group"].is_null() {
            check_rule(&doc, &doc["views"][i])?;
            return Ok(());
        }
        assign(&self.0, &mut doc, i, field, hide_empty)?;

        self.write_table(id, revision, &doc)
    }

    pub fn fold_table_group(
        &self,
        id: i64,
        revision: i64,
        view: &str,
        group: &str,
        folded: bool,
    ) -> Result<()> {
        let (_, current, mut doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        let i = writable_view_index(&doc, view)?;
        check_rule(&doc, &doc["views"][i])?;
        let selected = doc["views"][i]["groups"]
            .as_array_mut()
            .ok_or(RULE)?
            .iter_mut()
            .find(|g| g["id"] == group)
            .ok_or(Error::Invalid("未找到对应分组"))?;
        selected["groupFolded"] = json!(folded);
        self.write_table(id, revision, &doc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtered_membership_keeps_manual_order_and_manual_hiding() {
        let db = Connection::open_in_memory().unwrap();
        let mut doc = json!({
            "spec":17,
            "keyValues":[
                {"key":{"id":"title","type":"block"},"values":[
                    {"id":"a","keyID":"title","blockID":"1","type":"block","block":{"content":"A"}},
                    {"id":"b","keyID":"title","blockID":"2","type":"block","block":{"content":"B"}},
                    {"id":"c","keyID":"title","blockID":"3","type":"block","block":{"content":"C"}}
                ]},
                {"key":{"id":"state","type":"select","options":[{"name":"open","color":"2"}]},"values":[
                    {"id":"s1","keyID":"state","blockID":"1","type":"select","mSelect":[{"content":"open","color":"2"}]},
                    {"id":"s2","keyID":"state","blockID":"2","type":"select","mSelect":[{"content":"open","color":"2"}]}
                ]},
                {"key":{"id":"tags","type":"mSelect","options":[{"name":"work","color":"4"}]},"values":[
                    {"id":"t1","keyID":"tags","blockID":"1","type":"mSelect","mSelect":[{"content":"work","color":"4"}]},
                    {"id":"t3","keyID":"tags","blockID":"3","type":"mSelect","mSelect":[{"content":"work","color":"4"}]}
                ]}
            ],
            "views":[{"id":"v","type":"gallery","gallery":{"id":"g"},"itemIds":["1","2","3"],
                "filters":[{"column":"","operator":"","value":null,"combination":"and","filters":[
                    {"column":"tags","operator":"Contains","value":{"type":"mSelect","mSelect":[{"content":"work","color":""}]}}
                ]}],
                "group":{"field":"state","method":0,"order":2,"hideEmpty":true},
                "groups":[
                    {"id":"blank","groupVal":{"type":"text","text":{"content":groups::DEFAULT}},
                     "groupItemIds":["3"],"groupSort":0,"groupHidden":2},
                    {"id":"active","groupVal":{"type":"select","mSelect":[{"content":"open","color":"2"}]},
                     "groupItemIds":["2","1"],"groupSort":1,"groupHidden":0,"groupFolded":true,"extra":{"key":"preserve"}}
                ]
            }]
        });
        let mut expected = doc["views"][0]["groups"].clone();
        let changed = HashSet::from(["tags".to_owned()]);
        // Only row 1 matches in "open". Row 2 still owns the first manual slot.
        refresh(&db, &mut doc, &changed).unwrap();
        assert_eq!(doc["views"][0]["groups"], expected);
        doc["keyValues"][2]["values"][0]["mSelect"] = json!([]);
        refresh(&db, &mut doc, &changed).unwrap();
        expected[1]["groupHidden"] = json!(1);
        assert_eq!(doc["views"][0]["groups"], expected);
    }

    fn options_fixture(db: &Connection) -> Value {
        let mut doc = json!({
            "spec":8, "keyValues":[
                {"key":{"id":"title","type":"block"},"values":[
                    {"blockID":"a","type":"block","block":{}},
                    {"blockID":"b","type":"block","block":{}}
                ]},
                {"key":{"id":"tags","type":"mSelect","options":[{"name":"A","color":"1"},{"name":"B","color":"2"}]},"values":[
                    {"blockID":"a","type":"mSelect","mSelect":[{"content":"A","color":"1"}]},
                    {"blockID":"b","type":"mSelect","mSelect":[{"content":"A","color":"1"},{"content":"B","color":"2"}]}
                ]},
                {"key":{"id":"state","type":"select","options":[{"name":"A","color":"1"}]},"values":[]}
            ],
            "views":[
                {"id":"t","type":"table","table":{},"group":{"field":"tags","order":2,"hideEmpty":true}},
                {"id":"g","type":"gallery","gallery":{},"group":{"field":"tags","order":3,"hideEmpty":true}},
                {"id":"x","type":"table","table":{},"group":{"field":"state","order":3,"hideEmpty":true}}
            ]
        });
        refresh(
            db,
            &mut doc,
            &HashSet::from(["tags".into(), "state".into()]),
        )
        .unwrap();
        doc
    }

    fn named<'a>(view: &'a Value, name: &str) -> &'a Value {
        array(&view["groups"])
            .iter()
            .find(|g| groups::label(g).unwrap() == name)
            .unwrap()
    }

    #[test]
    fn rename_and_recolor_follow_group_identity_across_views() {
        let db = Connection::open_in_memory().unwrap();
        let mut doc = options_fixture(&db);
        let group = &mut doc["views"][0]["groups"][0];
        group["groupItemIds"] = json!(["b", "a"]);
        group["groupFolded"] = json!(true);
        group["groupHidden"] = json!(2);
        group["extra"] = json!(12);
        group["groupKey"]["options"][0]["custom"] = json!("keep");
        group["groupVal"]["mSelect"][0]["extra"] = json!(1);
        doc["views"][1]["groups"][0]["gallery"]["extra"] = json!("keep");
        let before = doc["views"].clone();
        for (old, new, color) in [("A", "改名", "1"), ("改名", "改名", "4")] {
            doc["keyValues"][1]["key"]["options"][0] = json!({"name":new,"color":color});
            for v in doc["keyValues"][1]["values"].as_array_mut().unwrap() {
                v["mSelect"][0] = json!({"content":new,"color":color});
            }
            option_changed(&db, &mut doc, "tags", Some(old), Some(new), &HashSet::new()).unwrap();
            for i in 0..2 {
                let g = named(&doc["views"][i], new);
                let prior = named(&before[i], "A");
                for key in [
                    "id",
                    "groupSort",
                    "groupFolded",
                    "groupHidden",
                    "groupItemIds",
                    "extra",
                    "table",
                    "gallery",
                ] {
                    assert_eq!(g[key], prior[key], "{key}");
                }
                assert_eq!(g["groupVal"]["mSelect"][0]["color"], color);
                assert_eq!(
                    named(&doc["views"][i], groups::DEFAULT)["groupKey"]["options"][0]["name"],
                    new
                );
            }
            let first = named(&doc["views"][0], new);
            assert_eq!(first["groupKey"]["options"][0]["custom"], "keep");
            assert_eq!(first["groupVal"]["mSelect"][0]["extra"], 1);
            assert_eq!(doc["views"][2], before[2]);
        }
    }

    #[test]
    fn option_add_and_delete_rebuild_members_and_affected_filter_visibility() {
        let db = Connection::open_in_memory().unwrap();
        let mut doc = options_fixture(&db);
        doc["views"][0]["group"]["hideEmpty"] = json!(false);
        doc["views"][0]["groups"][0]["groupKey"]["options"][0]["extension"] = json!(12);
        doc["keyValues"][1]["key"]["options"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":"C","color":"3"}));
        option_changed(&db, &mut doc, "tags", None, Some("C"), &HashSet::new()).unwrap();
        let group = named(&doc["views"][0], "C");
        let id = group["id"].clone();
        assert_ne!(id, named(&doc["views"][1], "C")["id"]);
        assert_eq!(named(&doc["views"][1], "C")["gallery"]["cardWidth"], 260);
        assert_eq!(group["groupHidden"], 1);
        assert_eq!(group["groupSort"], 3);
        assert_eq!(group["id"], doc["views"][0]["groups"][3]["id"]);
        doc["views"][2]["groups"][1]["groupHidden"] = json!(1);
        doc["keyValues"][1]["key"]["options"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        for v in doc["keyValues"][1]["values"].as_array_mut().unwrap() {
            v["mSelect"].as_array_mut().unwrap().remove(0);
        }
        let mut unsafe_doc = doc.clone();
        unsafe_doc["views"][0]["groups"][0]["custom"] = json!("keep");
        assert!(
            option_changed(
                &db,
                &mut unsafe_doc,
                "tags",
                Some("A"),
                None,
                &HashSet::new()
            )
            .is_err()
        );
        option_changed(
            &db,
            &mut doc,
            "tags",
            Some("A"),
            None,
            &HashSet::from(["x".into()]),
        )
        .unwrap();
        for view in &array(&doc["views"])[..2] {
            assert_eq!(array(&view["groups"]).len(), 3);
            assert_eq!(named(view, "B")["groupItemIds"], json!(["b"]));
            assert_eq!(named(view, "B")["groupSort"], 1);
            assert_eq!(named(view, "C")["groupHidden"], 1);
            assert_eq!(named(view, groups::DEFAULT)["groupItemIds"], json!(["a"]));
            assert_eq!(named(view, "C")["groupKey"], doc["keyValues"][1]["key"]);
        }
        assert_eq!(named(&doc["views"][0], "C")["id"], id);
        assert_eq!(named(&doc["views"][2], groups::DEFAULT)["groupHidden"], 0);
        doc["keyValues"][2]["key"]["options"] = json!([]);
        assert!(option_changed(&db, &mut doc, "state", Some("A"), None, &HashSet::new()).is_err());
    }
}
