//! Native Kanban and Calendar layouts share field definitions, row IDs,
//! revision checks, choice/date encoders and filters with tables.
use super::{
    CellEdit, DateCell, Gallery, Row, Store, array, blocks, can_insert, checked_name, choices,
    date, fields, filter, gallery_settings, group_write, groups, has_filters, new_table_view, text,
    writable_view_index,
};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const INVALID: Error = Error::Invalid("看板或日历设置无效，无法安全保存");
const MOVE: Error = Error::Invalid("卡片、分组或目标位置已改变，请重新打开看板");

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VisualConfig {
    Kanban {
        field: String,
        new_field: Option<String>,
        hide_empty: bool,
        width: u16,
        fill: bool,
        labels: bool,
        empty: bool,
    },
    Calendar {
        date: String,
        new_field: Option<String>,
        color: String,
        week_start: u8,
        row_limit: i8,
        labels: bool,
    },
}
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NewCard {
    Kanban { group: String },
    Calendar { day: i64 },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardMove {
    pub row: String,
    pub from: String,
    pub to: String,
    /// ID of the preceding item. Empty means first.
    pub after: String,
}

#[derive(Debug, Serialize)]
pub struct CalendarSettings {
    pub date: String,
    pub color: String,
    pub week_start: u8,
    pub row_limit: i8,
    pub labels: bool,
    pub available: bool,
    pub computed: bool,
}

#[derive(Debug, Serialize)]
pub struct Card {
    pub title: String,
    pub date: Option<DateCell>,
    pub date_editable: bool,
    pub color: String,
}

#[derive(Debug, Serialize)]
pub struct Visual {
    pub kind: String,
    pub name: String,
    pub cards: Gallery,
    pub fill: bool,
    pub conditional: bool,
    pub color_warning: bool,
    pub calendar: Option<CalendarSettings>,
    pub items: HashMap<String, Card>,
    pub can_add: bool,
    pub can_move: bool,
    pub can_edit: bool,
}

fn column<'a>(doc: &'a Value, id: &str) -> Option<&'a Value> {
    array(&doc["keyValues"])
        .iter()
        .find(|f| f["key"]["id"] == id)
}
fn by_row(field: &Value) -> HashMap<&str, &Value> {
    array(&field["values"])
        .iter()
        .map(|v| (text(&v["blockID"]), v))
        .collect()
}

fn safe_layout(view: &Value) -> bool {
    let config = &view[text(&view["type"])];
    if !fields::canonical(view, &["name", "conditionalColors", "groupCreated"])
        || view.get("name").is_some_and(|v| !v.is_string())
        || [
            &view["filters"],
            &view["sorts"],
            &view["itemIds"],
            &config["sorts"],
            &config["filters"],
            &view["conditionalColors"],
        ]
        .into_iter()
        .any(|v| !v.is_null() && !v.is_array())
    {
        return false;
    }
    if super::board_layout(view) {
        return config.get("cardWidth").is_none_or(Value::is_u64)
            && [
                "fillColBackgroundColor",
                "displayFieldName",
                "displayEmptyFields",
            ]
            .iter()
            .all(|key| config.get(*key).is_none_or(Value::is_boolean));
    }
    let s = &config["settings"];
    s.is_null()
        || fields::canonical(
            s,
            &[
                "dateKeyID",
                "colorKeyID",
                "weekStart",
                "rowLimit",
                "displayFieldName",
            ],
        ) && ["dateKeyID", "colorKeyID"]
            .iter()
            .all(|key| s.get(*key).is_none_or(Value::is_string))
            && s.get("displayFieldName").is_none_or(Value::is_boolean)
            && s.get("weekStart")
                .is_none_or(|v| v.as_u64().is_some_and(|n| n < 7))
            && s.get("rowLimit")
                .is_none_or(|v| v.as_i64().is_some_and(limit))
}

fn writable(doc: &Value, view: &Value) -> bool {
    safe_layout(view)
        && fields::check(doc).is_ok()
        && writable_view_index(doc, text(&view["id"])).is_ok()
        && fields::canonical(doc, &["defaultTemplateID"])
        && fields::canonical(
            view,
            &[
                "subItemsDisplay",
                "group",
                "groups",
                "itemIds",
                "filters",
                "sorts",
            ],
        )
        && fields::canonical(
            &view[text(&view["type"])],
            &["filters", "sorts", "settings"],
        )
        && array(&view["groups"]).iter().all(|g| {
            fields::canonical(
                g,
                &[
                    "id",
                    "groupKey",
                    "groupVal",
                    "groupFolded",
                    "groupItemIds",
                    "groupHidden",
                    "groupSort",
                ],
            )
        })
        && view["subItemsDisplay"] != "nested"
        && group_write::check_rule(doc, view).is_ok()
}
fn sortable(v: &Value) -> bool {
    [&v["sorts"], &v[text(&v["type"])]["sorts"]]
        .into_iter()
        .all(|x| x.is_null() || x.as_array().is_some_and(Vec::is_empty))
}
fn supported_date(k: &Value) -> bool {
    matches!(text(&k["type"]), "date" | "created" | "updated")
        && (k["type"] == "date" || text(&k["renderTemplate"]).is_empty())
        && text(&k["template"]).is_empty()
}
fn limit(n: i64) -> bool {
    matches!(n, -1 | 0 | 3 | 5 | 10)
}

// Match CalendarInterval: a lone second endpoint is a point and a reversed
// interval displays on its start date. Invalid/partial dates stay read-only.
fn interval(key: &Value, cell: &Value, primary: &Value) -> Option<DateCell> {
    let valid = |n: &Value| n.as_i64().filter(|n| date::TIMESTAMP_RANGE.contains(n));
    let kind = text(&key["type"]);
    if matches!(kind, "created" | "updated") {
        let ms = valid(&primary["block"][kind]).filter(|n| *n != 0)?;
        return Some(DateCell {
            start: Some(ms),
            end: None,
            date_only: key[kind]["includeTime"] != true,
        });
    }
    let d = &cell["date"];
    if cell.is_null() || d.is_null() {
        return Some(DateCell {
            start: None,
            end: None,
            date_only: true,
        });
    }
    if !d.is_object() || cell["type"] != "date" {
        return None;
    }
    let mut start = if d["isNotEmpty"] == true {
        Some(valid(&d["content"])?)
    } else {
        None
    };
    let mut end = if d["hasEndDate"] == true && d["isNotEmpty2"] == true {
        Some(valid(&d["content2"])?)
    } else {
        None
    };
    if start.is_none() {
        start = end.take()
    }
    if end < start {
        end = None
    }
    Some(DateCell {
        start,
        end,
        date_only: d["isNotTime"] == true,
    })
}

// EffectiveConditionalColors: an explicit empty list overrides the legacy
// calendar colorKeyID. Only table layouts honor property-level rules. The
// first matching item rule wins even when it specifies the default color.
fn item_colors(doc: &Value, view: &Value, primary_len: usize) -> Result<HashMap<String, String>> {
    let mut colors = HashMap::new();
    let rules = &view["conditionalColors"];
    if rules.is_null() {
        let key = text(&view["calendar"]["settings"]["colorKeyID"]);
        if let Some(field) = column(doc, key).filter(|v| v["key"]["type"] == "select") {
            let catalog = choices::catalog(&field["key"]).unwrap_or_default();
            for cell in array(&field["values"]) {
                let item = &cell["mSelect"][0];
                if let Some(color) = catalog.get(text(&item["content"])) {
                    colors.insert(text(&cell["blockID"]).to_owned(), (*color).to_owned());
                }
            }
        }
        return Ok(colors);
    }
    let rules = rules.as_array().ok_or(INVALID)?;
    if rules.len() > 100 || primary_len.saturating_mul(rules.len()) > 2_000_000 {
        return Err(INVALID);
    }
    for rule in rules {
        let mut leaf = rule["filter"].clone();
        let op = text(&leaf["operator"]);
        if rule["target"] != "item" || op.is_empty() || !text(&leaf["combination"]).is_empty() {
            continue;
        }
        let Some(field) = column(doc, text(&leaf["column"])) else {
            continue;
        };
        let kind = text(&field["key"]["type"]);
        let value = &leaf["value"];
        if !value.is_null() && value["type"] != kind {
            continue;
        }
        if matches!(op, "Is empty" | "Is not empty" | "Is true" | "Is false") {
            if value.is_null() {
                leaf["value"] = json!({"type":kind});
            }
        } else if leaf["relativeDate"].is_null()
            && match kind {
                "select" | "mSelect" => array(&value["mSelect"]).is_empty(),
                "checkbox" => value.is_null(),
                "number" | "date" => value[kind]["isNotEmpty"] != true,
                _ => text(&value[kind]["content"]).is_empty(),
            }
        {
            continue;
        }
        let matched = filter::evaluate(doc, &json!({"filters":[leaf]}))?;
        if rule["matchOption"] == true {
            if !matches!(kind, "select" | "mSelect") {
                continue;
            }
            for cell in array(&field["values"]) {
                let id = text(&cell["blockID"]);
                if matched.contains(id)
                    && let Some(item) = array(&cell["mSelect"]).first()
                {
                    colors
                        .entry(id.to_owned())
                        .or_insert_with(|| text(&item["color"]).into());
                }
            }
        } else {
            let color = text(&rule["color"]["color"]);
            if color.len() > 8 {
                return Err(INVALID);
            }
            for id in matched {
                colors.entry(id).or_insert_with(|| color.into());
            }
        }
    }
    Ok(colors)
}

pub(super) fn project(
    doc: &Value,
    v: &Value,
    rows: &[Row],
    formulas: &super::formula::Projection,
    valid: bool,
) -> Result<Visual> {
    let primary = array(&doc["keyValues"])
        .iter()
        .find(|f| f["key"]["type"] == "block")
        .ok_or(INVALID)?;
    let titles = by_row(primary);
    let calendar = super::calendar_layout(v);
    let settings = &v["calendar"]["settings"];
    let date_id = text(&settings["dateKeyID"]);
    let color_id = text(&settings["colorKeyID"]);
    let field = column(doc, date_id).filter(|f| supported_date(&f["key"]));
    let date_key = &field.unwrap_or(&Value::Null)["key"];
    let computed = !text(&date_key["renderTemplate"]).trim().is_empty();
    let dates = field.map(by_row).unwrap_or_default();
    let colors = item_colors(doc, v, titles.len());
    let color_warning = colors.is_err();
    let mut colors = colors.unwrap_or_default();
    let can_edit = valid && writable(doc, v) && (!calendar || v["group"].is_null());
    let can_move = can_edit && !calendar && sortable(v) && !text(&v["group"]["field"]).is_empty();
    let can_add = can_edit
        && can_insert(doc, Some(text(&v["id"])))
        && (doc["defaultTemplateID"].is_null() || doc["defaultTemplateID"] == "")
        && if calendar {
            date::read(date_key, &Value::Null).is_some()
        } else {
            v["group"]["field"].is_string()
        };
    let calendar = calendar.then(|| CalendarSettings {
        date: date_id.into(),
        color: color_id.into(),
        week_start: settings["weekStart"]
            .as_u64()
            .filter(|n| *n < 7)
            .unwrap_or(1) as u8,
        row_limit: settings["rowLimit"]
            .as_i64()
            .filter(|n| limit(*n))
            .unwrap_or(0) as i8,
        labels: settings["displayFieldName"] == true,
        available: field.is_some(),
        computed,
    });
    let mut items = HashMap::new();
    for row in rows {
        let pk = *titles.get(row.id.as_str()).ok_or(INVALID)?;
        let cell = dates.get(row.id.as_str()).copied().unwrap_or(&Value::Null);
        let color = colors.remove(&row.id).unwrap_or_default();
        let editable = date::read(date_key, cell);
        let date = if computed {
            formulas
                .get(date_id, &row.id)
                .and_then(|s| super::formula::calendar_date(date_key, s))
        } else if calendar.is_some() && field.is_some() {
            interval(date_key, cell, pk).map(|mut d| {
                if d.start.is_none()
                    && let Some(default) = editable
                {
                    d = default
                }
                d
            })
        } else {
            None
        };
        items.insert(
            row.id.clone(),
            Card {
                title: formulas
                    .get(text(&primary["key"]["id"]), &row.id)
                    .unwrap_or_else(|| text(&pk["block"]["content"]))
                    .into(),
                date,
                date_editable: can_edit && editable.is_some(),
                color,
            },
        );
    }
    Ok(Visual {
        kind: text(&v["type"]).into(),
        name: text(&v["name"]).into(),
        cards: gallery_settings(v),
        fill: v["kanban"]["fillColBackgroundColor"] == true,
        conditional: !v["conditionalColors"].is_null(),
        color_warning,
        calendar,
        items,
        can_move,
        can_edit,
        can_add,
    })
}

pub(super) fn board_layout() -> Value {
    json!({"spec":0,"showIcon":true,"wrapField":false,"fields":null,
        "cardAspectRatio":0,"cardAspectRatioValue":16.0/9.0,"cardLayout":0,"cardSize":1,
        "cardWidth":260,"coverFrom":1,"displayEmptyFields":false,"displayFieldName":false,
        "fitImage":false,"fillColBackgroundColor":false})
}

// SiYuan interprets preset sizes on every pre-6 file, overwriting a
// user-defined Kanban width. Advance the layout format only on an explicit
// settings write. Keep legacy row IDs and unknown extensions intact.
fn migrate_layout(doc: &mut Value, calendar: bool) -> Result<()> {
    let spec = doc["spec"].as_u64().ok_or(INVALID)?;
    if spec < 4 {
        for field in doc["keyValues"].as_array_mut().ok_or(INVALID)? {
            let k = &mut field["key"];
            if !fields::canonical(k, &["created", "updated"]) {
                return Err(INVALID);
            }
            for ty in ["created", "updated"] {
                if k["type"] == ty && k[ty].is_null() {
                    k[ty] = json!({"includeTime":true});
                }
            }
        }
    }
    if spec < 6 {
        for v in doc["views"].as_array_mut().ok_or(INVALID)? {
            let kind = text(&v["type"]).to_owned();
            let k = kind.as_str();
            let layout = &v[k];
            if !fields::canonical(v, &["filters", "sorts", "itemIds", "pageSize"])
                || !fields::canonical(
                    layout,
                    &[
                        "filters",
                        "sorts",
                        "cardIds",
                        "rowIds",
                        "pageSize",
                        "showIcon",
                        "cardWidth",
                        "cardAspectRatioValue",
                    ],
                )
            {
                return Err(INVALID);
            }
            if spec < 2 && k == "table" {
                if v[k].get("showIcon").is_some_and(|a| !a.is_boolean())
                    || [&v[k]["pageSize"], &v["pageSize"]]
                        .into_iter()
                        .any(|a| !a.is_null() && !a.is_u64())
                {
                    return Err(INVALID);
                }
                v[k]["showIcon"] = json!(true);
                let size = v[k]["pageSize"]
                    .as_u64()
                    .filter(|n| *n > 0)
                    .or_else(|| v["pageSize"].as_u64().filter(|n| *n > 0))
                    .unwrap_or(50);
                v["pageSize"] = json!(size);
            }
            if spec < 3 && array(&v["itemIds"]).is_empty() {
                if !v["itemIds"].is_null() && !v["itemIds"].is_array() {
                    return Err(INVALID);
                }
                v["itemIds"] = json!(super::row_order(v));
            }
            for field in ["filters", "sorts"] {
                if [&v[field], &v[k][field]]
                    .into_iter()
                    .any(|a| !a.is_null() && !a.is_array())
                {
                    return Err(INVALID);
                }
                if !array(&v[k][field]).is_empty() {
                    if !array(&v[field]).is_empty() && v[field] != v[k][field] {
                        return Err(INVALID);
                    }
                    v[field] = v[k]
                        .as_object_mut()
                        .ok_or(INVALID)?
                        .remove(field)
                        .ok_or(INVALID)?;
                }
            }
            if spec < 5 {
                let old = array(&v["filters"]);
                if old.len() != 1 || !matches!(text(&old[0]["combination"]), "and" | "or") {
                    let mut root =
                        json!({"column":"","operator":"","value":null,"combination":"and"});
                    if !old.is_empty() {
                        root["filters"] = json!(old);
                    }
                    v["filters"] = json!([root]);
                }
            }
            if k == "gallery" || k == "kanban" {
                let width = gallery_settings(v).width;
                let ratio = super::cover::ratio(&v[k]);
                if v[k]["cardWidth"].is_null() || v[k]["cardWidth"] == 0 {
                    v[k]["cardWidth"] = json!(width);
                }
                if v[k]["cardAspectRatioValue"].is_null() || v[k]["cardAspectRatioValue"] == 0 {
                    v[k]["cardAspectRatioValue"] = json!(ratio);
                }
            }
        }
    }
    doc["spec"] = json!(spec.max(if calendar { 10 } else { 8 }));
    Ok(())
}

fn create(db: &rusqlite::Connection, doc: &mut Value, kind: &str, name: &str) -> Result<usize> {
    let stamp = blocks::stamp(db)?;
    let id = blocks::new_id(db, &stamp)?;
    let layout = blocks::new_id(db, &stamp)?;
    if id == layout
        || array(&doc["views"])
            .iter()
            .any(|v| v["id"] == id || v[kind]["id"] == layout)
    {
        return Err(INVALID);
    }
    let template = new_table_view(doc, &id, &layout, name)?;
    let primary = array(&doc["keyValues"])
        .iter()
        .find(|f| f["key"]["type"] == "block")
        .ok_or(INVALID)?;
    let mut added = json!({"id":id,"name":name,"type":kind,"icon":"","desc":"","hideAttrViewName":false,
        "conditionalColors":null,"pageSize":50,"filters":[{"column":"","operator":"","value":null,"combination":"and"}],
        "groupCreated":0,"groupFolded":false,"groupHidden":0,"groupItemIds":null,"groupSort":0,
        "itemIds":super::row_order(&template)});
    let columns = array(&template["table"]["columns"]);
    if kind == "kanban" {
        let cols: Vec<_> = columns
            .iter()
            .map(|c| json!({"id":c["id"],"wrap":false,"hidden":false,"fullRow":false}))
            .collect();
        added[kind] = board_layout();
        added[kind]["fields"] = Value::Array(cols);
    } else {
        let cols:Vec<_>=columns.iter().map(|c|json!({"id":c["id"],"wrap":false,"hidden":c["id"]!=primary["key"]["id"],"pin":false,"width":""})).collect();
        added[kind] =
            json!({"spec":0,"showIcon":true,"wrapField":false,"columns":cols,"settings":{}});
    }
    added[kind]["id"] = json!(layout);
    added[kind]["showRelationIcon"] = json!(true);
    let views = doc["views"].as_array_mut().ok_or(INVALID)?;
    views.push(added);
    Ok(views.len() - 1)
}

impl Store {
    pub fn configure_visual(
        &self,
        id: i64,
        revision: i64,
        view: Option<&str>,
        name: &str,
        mut config: VisualConfig,
    ) -> Result<String> {
        let (_, current, mut doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        fields::check(&doc)?;
        let name = checked_name(name)?;
        let kind = if matches!(config, VisualConfig::Kanban { .. }) {
            "kanban"
        } else {
            "calendar"
        };
        migrate_layout(&mut doc, kind == "calendar")?;
        let (binding, new_name) = match &mut config {
            VisualConfig::Kanban {
                field, new_field, ..
            } => (field, new_field),
            VisualConfig::Calendar {
                date, new_field, ..
            } => (date, new_field),
        };
        if let Some(new_name) = new_name {
            if !binding.is_empty() {
                return Err(INVALID);
            }
            *binding = blocks::new_id(&self.0, &blocks::stamp(&self.0)?)?;
            let mut key = fields::key(
                binding,
                new_name,
                if kind == "kanban" { "select" } else { "date" },
            )?;
            if kind == "kanban" {
                key["options"] = json!([{"name":"待办","color":"1","desc":""},{"name":"进行中","color":"5","desc":""},{"name":"已完成","color":"6","desc":""}]);
            }
            fields::append(&mut doc, key, None)?;
        }
        let index = if let Some(view) = view {
            writable_view_index(&doc, view)?
        } else {
            create(&self.0, &mut doc, kind, name)?
        };
        let v = &doc["views"][index];
        if v["type"] != kind || !writable(&doc, v) {
            return Err(INVALID);
        }
        let view_id = text(&v["id"]).to_string();
        match config {
            VisualConfig::Kanban {
                field,
                new_field: _,
                hide_empty,
                width,
                fill,
                labels,
                empty,
            } => {
                if !(140..=600).contains(&width)
                    || !fields::canonical(
                        &v[kind],
                        &[
                            "cardWidth",
                            "fillColBackgroundColor",
                            "displayFieldName",
                            "displayEmptyFields",
                        ],
                    )
                {
                    return Err(INVALID);
                }
                group_write::assign(&self.0, &mut doc, index, Some(&field), hide_empty)?;
                let board = &mut doc["views"][index][kind];
                board["cardWidth"] = json!(width);
                board["fillColBackgroundColor"] = json!(fill);
                board["displayFieldName"] = json!(labels);
                board["displayEmptyFields"] = json!(empty);
            }
            VisualConfig::Calendar {
                date,
                new_field: _,
                color,
                week_start,
                row_limit,
                labels,
            } => {
                if !column(&doc, &date).is_some_and(|f| supported_date(&f["key"]))
                    || !v["conditionalColors"].is_null()
                        && color != text(&v[kind]["settings"]["colorKeyID"])
                    || !color.is_empty()
                        && color != text(&v[kind]["settings"]["colorKeyID"])
                        && !column(&doc, &color).is_some_and(|f| f["key"]["type"] == "select")
                    || week_start > 6
                    || !limit(i64::from(row_limit))
                    || !v["group"].is_null()
                {
                    return Err(INVALID);
                }
                let settings = &mut doc["views"][index][kind]["settings"];
                if settings.is_null() {
                    *settings = json!({})
                }
                settings["dateKeyID"] = json!(date);
                settings["colorKeyID"] = json!(color);
                settings["weekStart"] = json!(week_start);
                let props = settings.as_object_mut().ok_or(INVALID)?;
                if row_limit != 0 {
                    props.insert("rowLimit".into(), json!(row_limit));
                } else {
                    props.remove("rowLimit");
                }
                if labels {
                    props.insert("displayFieldName".into(), json!(true));
                } else {
                    props.remove("displayFieldName");
                }
            }
        }
        doc["views"][index]["name"] = json!(name);
        self.write_table(id, revision, &doc)?;
        Ok(view_id)
    }
}

pub(super) fn initial_value(doc: &Value, view: &str, card: NewCard) -> Result<(String, String)> {
    let i = writable_view_index(doc, view)?;
    let v = &doc["views"][i];
    if !writable(doc, v) || (!doc["defaultTemplateID"].is_null() && doc["defaultTemplateID"] != "")
    {
        return Err(INVALID);
    }
    match card {
        NewCard::Kanban { group } if super::board_layout(v) => {
            let g = array(&v["groups"])
                .iter()
                .find(|g| g["id"] == group)
                .ok_or(MOVE)?;
            let label = groups::label(g)?;
            if group.is_empty() || g["groupHidden"] == 2 || g["groupFolded"] == true {
                return Err(MOVE);
            }
            Ok((
                text(&v["group"]["field"]).into(),
                if label == groups::DEFAULT {
                    "[]".into()
                } else {
                    json!([label]).to_string()
                },
            ))
        }
        NewCard::Calendar { day } if super::calendar_layout(v) && v["group"].is_null() => {
            let key = text(&v["calendar"]["settings"]["dateKeyID"]);
            if !column(doc, key).is_some_and(|f| f["key"]["type"] == "date") {
                return Err(INVALID);
            }
            Ok((
                key.into(),
                json!({"start":day,"end":null,"date_only":true}).to_string(),
            ))
        }
        _ => Err(INVALID),
    }
}

// Validate against live membership (including hidden rows), not stale
// groupItemIds. A filtered drag may reference only visible anchors, but
// preserves the full relative order of all other cards.
impl Store {
    pub fn move_board_card(
        &self,
        id: i64,
        revision: i64,
        view: &str,
        edit: BoardMove,
    ) -> Result<()> {
        // Keep relation-driven visibility and the card move on one snapshot.
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let (workspace, current, mut doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        let index = writable_view_index(&doc, view)?;
        if !super::board_layout(&doc["views"][index]) {
            return Err(MOVE);
        }
        self.move_group_card(workspace, id, &mut doc, index, edit)?;
        self.write_table(id, revision, &doc)?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn move_group_card(
        &self,
        workspace: i64,
        id: i64,
        doc: &mut Value,
        index: usize,
        edit: BoardMove,
    ) -> Result<()> {
        let v = &doc["views"][index];
        if !matches!(text(&v["type"]), "table" | "gallery" | "kanban")
            || !writable(doc, v)
            || !sortable(v)
            || edit.from.is_empty()
            || edit.to.is_empty()
            || edit.row == edit.after
        {
            return Err(MOVE);
        }
        let all = group_write::rows(doc, v)?;
        let grouping = groups::build(doc, v, &all)?.ok_or(MOVE)?;
        let source = grouping
            .groups
            .iter()
            .find(|g| g.id == edit.from)
            .ok_or(MOVE)?;
        let dest = grouping
            .groups
            .iter()
            .find(|g| g.id == edit.to)
            .ok_or(MOVE)?;
        if source.hidden
            || dest.hidden
            || source.folded
            || dest.folded
            || !source.rows.contains(&edit.row)
            || source.id != dest.id && dest.rows.contains(&edit.row)
        {
            return Err(MOVE);
        }
        if has_filters(v) {
            let catalog = self.filter_catalog(workspace, id, doc)?;
            let visible = filter::with_links(doc, v, Some(&catalog))?;
            if !visible.contains(&edit.row)
                || !edit.after.is_empty() && !visible.contains(&edit.after)
                || grouping.hide_empty && !dest.rows.iter().any(|r| visible.contains(r))
            {
                return Err(MOVE);
            }
        }
        let mut order = dest.rows.clone();
        order.retain(|r| r != &edit.row);
        let pos = if edit.after.is_empty() {
            0
        } else {
            order.iter().position(|r| r == &edit.after).ok_or(MOVE)? + 1
        };
        order.insert(pos, edit.row.clone());
        if source.id == dest.id {
            if dest.rows == order {
                return Ok(());
            }
        } else {
            let field = column(doc, &grouping.field).ok_or(MOVE)?;
            let cell = array(&field["values"])
                .iter()
                .find(|c| c["blockID"] == edit.row);
            let mut selected = vec![];
            if !dest.empty {
                if field["key"]["type"] == "mSelect"
                    && let Some(cell) = cell
                {
                    selected = choices::selected(cell);
                    selected.retain(|s| s != &source.label);
                }
                selected.push(dest.label.clone());
            }
            let now: i64 = self.0.query_row(
                "SELECT CAST(unixepoch('subsec')*1000 AS INTEGER)",
                [],
                |r| r.get(0),
            )?;
            let change = CellEdit {
                column: grouping.field.clone(),
                row: edit.row.clone(),
                text: json!(selected).to_string(),
            };
            if !choices::apply(&self.0, doc, &change, now)? {
                return Err(MOVE);
            }
            let primary = doc["keyValues"]
                .as_array_mut()
                .ok_or(MOVE)?
                .iter_mut()
                .find(|f| f["key"]["type"] == "block")
                .ok_or(MOVE)?;
            let pk = primary["values"]
                .as_array_mut()
                .ok_or(MOVE)?
                .iter_mut()
                .find(|v| v["blockID"] == edit.row)
                .ok_or(MOVE)?;
            if !fields::canonical(pk, &["block", "updatedAt", "createdAt"])
                || !fields::canonical(&pk["block"], &["updated"])
                || [&pk["createdAt"], &pk["updatedAt"], &pk["block"]["updated"]]
                    .iter()
                    .any(|v| !v.is_null() && !v.is_i64())
            {
                return Err(MOVE);
            }
            pk["updatedAt"] = json!(if pk["createdAt"] == now {
                now + 1000
            } else {
                now
            });
            pk["block"]["updated"] = json!(now);
            group_write::refresh(&self.0, doc, &HashSet::from([grouping.field]))?;
        }
        let cache = doc["views"][index]["groups"]
            .as_array_mut()
            .ok_or(MOVE)?
            .iter_mut()
            .find(|g| g["id"] == edit.to)
            .ok_or(MOVE)?;
        if !fields::canonical(cache, &["groupItemIds"]) {
            return Err(MOVE);
        }
        cache["groupItemIds"] = json!(order);
        Ok(())
    }
}
