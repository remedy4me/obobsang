#[path = "av_renderer.rs"]
mod renderer;
pub(crate) use renderer::{api_defaults, api_order, primary_dom};
#[path = "av_rows.rs"]
mod rows;
pub use rows::{RowActions, RowChange, RowOperation, RowPlan};
#[path = "av_field_change.rs"]
mod field_change;
pub use field_change::{FieldChange, FieldPlan};
#[path = "av_manage.rs"]
mod manage;
pub use manage::{ViewAction, ViewChange, ViewContext, ViewImpact, ViewPlan};
#[path = "av_create.rs"]
mod create;
pub use create::{DatabaseCatalog, DatabaseEntry, DatabaseSource, InsertView, InsertedDatabase};
#[path = "av_formula.rs"]
mod formula;
pub use formula::{FormulaEdit, FormulaPreview, FormulaStatus};
#[path = "av_visual.rs"]
mod visual;
pub use visual::{BoardMove, CalendarSettings, NewCard, Visual, VisualConfig};
#[path = "av_block.rs"]
mod block_view;
pub use block_view::DatabaseView;
#[path = "av_cover.rs"]
mod cover;
pub(crate) use cover::CoverCache;
pub use cover::CoverSettings;
#[path = "av_group.rs"]
mod groups;
pub use groups::{Group, Grouping};
#[path = "av_choices.rs"]
mod choices;
#[path = "av_option_refs.rs"]
mod option_refs;
#[path = "av_options.rs"]
mod options;
pub use options::{ChoiceOption, OptionEdit, OptionField};
#[path = "av_date.rs"]
mod date;
pub use date::DateCell;
#[path = "av_filter.rs"]
mod filter;
pub use filter::LinkedField;
use filter::has_filters;
#[path = "av_fields.rs"]
mod fields;
#[path = "av_filter_write.rs"]
mod filter_write;
#[path = "av_group_write.rs"]
mod group_write;
pub use fields::{Destination, FieldEdit, FieldSettings, Placement, TargetColumn};
#[path = "av_rollup.rs"]
mod rollup;
pub use rollup::RollupSettings;
#[path = "av_links.rs"]
mod links;
#[path = "av_relation_candidates.rs"]
mod relation_candidates;
pub use relation_candidates::{RelationCandidates, RelationItem};
#[path = "av_relation_cells.rs"]
mod relation_cells;
#[path = "av_relations.rs"]
mod relations;
use crate::{Error, Result, Store, blocks};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Serialize, Debug)]
pub struct Column {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked: Option<LinkedField>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rollup: Option<RollupSettings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_format: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    pub id: String,
    pub name: String,
    pub kind: String,
}
impl Column {
    fn from_key(key: &Value) -> Self {
        Self {
            rollup: None,
            linked: None,
            id: text(&key["id"]).into(),
            name: text(&key["name"]).into(),
            kind: text(&key["type"]).into(),
            options: choices::options(key),
            date_format: key["dateFormat"].as_str().map(str::to_owned),
        }
    }
}
#[derive(Serialize, Debug)]
pub struct Cell {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stored: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<Box<DateCell>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub selected: Vec<String>,
    pub text: String,
    pub editable: bool,
}
#[derive(Serialize, Debug)]
pub struct Row {
    pub has_cover: bool,
    pub id: String,
    pub cells: Vec<Cell>,
}
#[derive(Serialize, Debug)]
pub struct TableView {
    pub id: String,
    pub name: String,
}
#[derive(Serialize, Debug)]
pub struct Gallery {
    pub cover: Option<CoverSettings>,
    pub width: u64,
    pub compact: bool,
    pub full_rows: Vec<String>,
    pub show_labels: bool,
    pub show_empty: bool,
    pub has_rules: bool,
}
#[derive(Serialize, Debug)]
pub struct Table {
    pub row_actions: RowActions,
    pub view_order: Vec<String>,
    pub formulas: Vec<FormulaStatus>,
    pub visual: Option<Visual>,
    pub boards: Vec<TableView>,
    pub calendars: Vec<TableView>,
    pub fields: Vec<FieldSettings>,
    pub option_fields: Vec<OptionField>,
    pub total_rows: usize,
    pub filter_error: Option<String>,
    pub filters: Value,
    pub filter_fields: Vec<Column>,
    pub can_edit_filters: bool,
    pub grouping: Option<Grouping>,
    pub group_fields: Vec<TableView>,
    pub group_error: Option<String>,
    pub has_filters: bool,
    pub gallery: Option<Gallery>,
    pub galleries: Vec<TableView>,
    pub view: String,
    pub views: Vec<TableView>,
    pub can_add_view: bool,
    pub revision: i64,
    pub name: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    pub can_add_row: bool,
}
#[derive(Deserialize)]
pub struct CellEdit {
    pub column: String,
    pub row: String,
    pub text: String,
}

fn invalid() -> Error {
    Error::Invalid("数据库视图格式或单元格无效")
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn content(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(_) | Value::Bool(_) => v.to_string(),
        _ => String::new(),
    }
}
fn is_editable(cell: &Value) -> bool {
    let kind = text(&cell["type"]);
    if !cell[kind]["rich"].is_null() || !text(&cell[kind]["richBlockDOM"]).is_empty() {
        return false;
    }
    match kind {
        "block" => cell["isDetached"] == true && cell["block"]["content"].is_string(),
        "number" => cell["number"].is_object(),
        "checkbox" => fields::checkbox_editable(cell),
        "text" | "url" | "email" | "phone" => cell[text(&cell["type"])]["content"].is_string(),
        _ => false,
    }
}
fn cell_text(key: &Value, value: &Value, links: &links::Links) -> String {
    let kind = text(&key["type"]);
    match kind {
        "date" => date::display(key, value),
        "relation" => array(&value["relation"]["blockIDs"])
            .iter()
            .map(|id| links.label(text(&key["relation"]["avID"]), text(id)))
            .collect::<Vec<_>>()
            .join("、"),
        "select" | "mSelect" | "mAsset" => array(
            &value[if kind == "mAsset" {
                "mAsset"
            } else {
                "mSelect"
            }],
        )
        .iter()
        .map(|v| text(&v["content"]))
        .collect::<Vec<_>>()
        .join("、"),
        "number" if value["number"]["isNotEmpty"] == false => String::new(),
        "checkbox" => if value["checkbox"]["checked"] == true {
            "☑"
        } else {
            "☐"
        }
        .into(),
        _ => content(&value[kind]["content"]),
    }
}

fn row_order(view: &Value) -> &[Value] {
    if !array(&view["itemIds"]).is_empty() {
        return array(&view["itemIds"]);
    }
    match text(&view["type"]) {
        "gallery" | "kanban" => array(&view[text(&view["type"])]["cardIds"]),
        "calendar" => array(&view["calendar"]["rowIds"]),
        _ => array(&view["table"]["rowIds"]),
    }
}

fn table_layout(view: &Value) -> bool {
    view["type"] == "table" && view["table"].is_object()
}

fn gallery_layout(view: &Value) -> bool {
    view["type"] == "gallery" && view["gallery"].is_object()
}

fn board_layout(view: &Value) -> bool {
    view["type"] == "kanban" && view["kanban"].is_object()
}
fn calendar_layout(view: &Value) -> bool {
    view["type"] == "calendar" && view["calendar"].is_object()
}
fn visual_layout(view: &Value) -> bool {
    board_layout(view) || calendar_layout(view)
}
fn supported_layout(view: &Value) -> bool {
    table_layout(view) || gallery_layout(view) || visual_layout(view)
}

fn writable_view_index(doc: &Value, view: &str) -> Result<usize> {
    if view.trim().is_empty()
        || view.contains('\0')
        || !matches!(doc["spec"].as_u64(), Some(1..=17))
    {
        return Err(invalid());
    }
    let mut found = array(&doc["views"])
        .iter()
        .enumerate()
        .filter(|(_, v)| v["id"] == view);
    let (i, v) = found.next().ok_or_else(invalid)?;
    if found.next().is_some() || !supported_layout(v) {
        return Err(invalid());
    }
    Ok(i)
}

fn gallery_settings(view: &Value) -> Gallery {
    let config = &view[text(&view["type"])];
    let preset = match config["cardSize"].as_u64() {
        Some(0) => 180,
        Some(2) => 320,
        _ => 260,
    };
    let width = config["cardWidth"]
        .as_u64()
        .filter(|w| *w > 0)
        .unwrap_or(preset)
        .clamp(140, 600);
    Gallery {
        cover: cover::settings(view),
        width,
        compact: config["cardLayout"] == 1,
        full_rows: array(&config["fields"])
            .iter()
            .filter(|f| f["fullRow"] == true)
            .map(|f| text(&f["id"]).to_owned())
            .collect(),
        show_labels: config["displayFieldName"] == true,
        show_empty: config["displayEmptyFields"] == true,
        has_rules: !view["group"].is_null() || has_filters(view),
    }
}

// Stable order preserves manual card ordering for ties. Empty cells sort last
// in both directions. Hidden sort keys are removed before returning the result.
fn sort_cards(rows: &mut [Row], columns: &[Column], sorts: &[Value]) {
    let rules: Vec<_> = sorts
        .iter()
        .filter_map(|rule| {
            let index = columns.iter().position(|c| c.id == rule["column"])?;
            let descending = match text(&rule["order"]) {
                "DESC" => true,
                "ASC" => false,
                _ => return None,
            };
            Some((
                index,
                descending,
                rule["dateEndpoint"] == "end",
                rule["valueSource"] == "rendered",
            ))
        })
        .collect();
    if rules.is_empty() {
        return;
    }
    rows.sort_by(|a, b| {
        for &(index, desc, end, rendered) in &rules {
            if !rendered && columns[index].kind == "date" {
                let timestamp = |row: &Row| {
                    let d = row.cells[index].date.as_ref()?;
                    if end { d.end.or(d.start) } else { d.start }
                };
                let cmp = match (timestamp(a), timestamp(b)) {
                    (Some(x), Some(y)) => x.cmp(&y),
                    (Some(_), None) => return std::cmp::Ordering::Less,
                    (None, Some(_)) => return std::cmp::Ordering::Greater,
                    (None, None) => continue,
                };
                if !cmp.is_eq() {
                    return if desc { cmp.reverse() } else { cmp };
                }
                continue;
            }
            fn value(cell: &Cell, rendered: bool) -> &str {
                if rendered {
                    &cell.text
                } else {
                    cell.stored.as_deref().unwrap_or(&cell.text)
                }
            }
            let left = value(&a.cells[index], rendered);
            let right = value(&b.cells[index], rendered);
            let empty = left.is_empty().cmp(&right.is_empty());
            if !empty.is_eq() {
                return empty;
            }
            let cmp = if !rendered
                && matches!(
                    columns[index].kind.as_str(),
                    "number" | "rollup" | "created" | "updated"
                ) {
                match (left.parse::<f64>(), right.parse::<f64>()) {
                    (Ok(x), Ok(y)) => x.total_cmp(&y),
                    (Ok(_), Err(_)) => std::cmp::Ordering::Less,
                    (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
                    _ => left.cmp(right),
                }
            } else {
                left.cmp(right)
            };
            if !cmp.is_eq() {
                return if desc { cmp.reverse() } else { cmp };
            }
        }
        std::cmp::Ordering::Equal
    });
}

fn checked_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.len() > 4096 || name.chars().any(char::is_control) {
        return Err(Error::Invalid("请输入有效的视图名称"));
    }
    Ok(name)
}

fn can_add_view(doc: &Value) -> bool {
    let views = array(&doc["views"]);
    let mut ids = HashSet::new();
    let mut primary = 0;
    if !matches!(doc["spec"].as_u64(), Some(1..=17)) || views.is_empty() {
        return false;
    }
    for field in array(&doc["keyValues"]) {
        let id = text(&field["key"]["id"]);
        if id.is_empty() || !ids.insert(id) {
            return false;
        }
        primary += usize::from(field["key"]["type"] == "block");
    }
    let mut view_ids = HashSet::new();
    primary == 1
        && views.iter().all(|v| {
            let id = text(&v["id"]);
            !id.is_empty() && view_ids.insert(id)
        })
        && supported_layout(&views[0])
}

// Old schemas store the row order in the layout; later versions use view.itemIds.
// New views inherit the first view's field order, column widths and alignment,
// but not its hidden columns, sorting, filters or grouping.
fn new_table_view(doc: &Value, id: &str, layout: &str, name: &str) -> Result<Value> {
    let spec = doc["spec"].as_u64().ok_or_else(invalid)?;
    let source = &doc["views"][0];
    let from_table = table_layout(source) || calendar_layout(source);
    let mut cols = vec![];
    let fields = array(&doc["keyValues"]);
    let keys: HashSet<_> = fields.iter().map(|f| text(&f["key"]["id"])).collect();
    let mut seen = HashSet::new();
    let configs = if from_table {
        array(&source[text(&source["type"])]["columns"])
    } else {
        array(&source[text(&source["type"])]["fields"])
    };
    for config in configs {
        let key = text(&config["id"]);
        if !keys.contains(key) || !seen.insert(key) {
            return Err(invalid());
        }
        let mut col = json!({"id":key,"wrap":false,"hidden":false,"pin":false,"width":""});
        if from_table {
            col["width"] = json!(text(&config["width"]));
            if matches!(text(&config["align"]), "left" | "center" | "right") {
                col["align"] = config["align"].clone();
            }
        }
        cols.push(col);
    }
    for field in fields {
        let key = text(&field["key"]["id"]);
        if seen.insert(key) {
            cols.push(json!({"id":key,"wrap":false,"hidden":false,"pin":false,"width":""}));
        }
    }
    let mut rows = row_order(source).to_vec();
    if rows.is_empty() {
        let primary = fields
            .iter()
            .find(|f| f["key"]["type"] == "block")
            .ok_or_else(invalid)?;
        rows.extend(
            array(&primary["values"])
                .iter()
                .map(|cell| cell["blockID"].clone()),
        );
    }
    if rows.iter().any(|r| text(r).is_empty()) {
        return Err(invalid());
    }
    let mut view = json!({
        "id":id,"name":name,"type":"table","icon":"","hideAttrViewName":false,"desc":"",
        "table":{"id":layout,"spec":0,"showIcon":true,"wrapField":false,"columns":cols}
    });
    if spec < 3 {
        view["table"]["rowIds"] = Value::Array(rows);
    } else {
        view["itemIds"] = Value::Array(rows);
    }
    let container = if spec < 2 {
        &mut view["table"]
    } else {
        &mut view
    };
    container["pageSize"] = json!(50);
    container["sorts"] = json!([]);
    container["filters"] = if spec < 5 {
        json!([])
    } else {
        json!([{"column":"","operator":"","value":null,"combination":"and"}])
    };
    Ok(view)
}

// Only handle layouts where appending a detached item needs no group or filter defaults.
fn can_add_row(doc: &Value) -> bool {
    can_insert(doc, None)
}
fn can_insert(doc: &Value, active: Option<&str>) -> bool {
    if !fields::canonical(doc, &["defaultTemplateID"])
        || !doc["defaultTemplateID"].is_null() && doc["defaultTemplateID"] != ""
        || array(&doc["automations"]["rules"])
            .iter()
            .any(|r| r["enabled"] != false)
    {
        return false;
    }
    let mut primary = 0;
    let mut keys = std::collections::HashSet::new();
    for field in array(&doc["keyValues"]) {
        let key = &field["key"];
        let id = text(&key["id"]);
        if id.is_empty()
            || !keys.insert(id)
            || !fields::canonical(key, &["date"])
            || !key["date"].is_null()
                && (!fields::canonical(&key["date"], &["autoFillNow", "fillSpecificTime"])
                    || ["autoFillNow", "fillSpecificTime"]
                        .iter()
                        .any(|k| key["date"].get(k).is_some_and(|v| !v.is_boolean()))
                    || active.is_none() && key["date"]["autoFillNow"] == true)
            || (!field["values"].is_null() && !field["values"].is_array())
        {
            return false;
        }
        primary += usize::from(key["type"] == "block");
    }
    let views = array(&doc["views"]);
    primary == 1
        && matches!(doc["spec"].as_u64(), Some(1..=17))
        && doc["subItems"]["enabled"] != true
        && views
            .iter()
            .any(|v| table_layout(v) || active.is_some() && supported_layout(v))
        && views.iter().all(|v| {
            let kind = text(&v["type"]);
            supported_layout(v)
                && v[kind].is_object()
                && group_write::check_rule(doc, v).is_ok()
                && (v["group"].is_null() || !text(&v["id"]).is_empty())
                && (active.is_some()
                    || !has_filters(v)
                        && array(&v[kind]["filters"]).is_empty()
                        && array(&v["filters"]).iter().all(|f| {
                            f["column"] == ""
                                && f["operator"] == ""
                                && f["value"].is_null()
                                && array(&f["filters"]).is_empty()
                        }))
        })
}

// Rendering indexes cells by (key ID, row ID) while edits locate them in
// the original arrays. Reject ambiguous addresses before either path runs.
pub(crate) fn validate_addresses(doc: &Value) -> Result<()> {
    let mut columns = HashSet::new();
    for field in doc["keyValues"].as_array().ok_or_else(invalid)? {
        let column = text(&field["key"]["id"]);
        if column.is_empty() || !columns.insert(column) {
            return Err(Error::Invalid("数据库列 ID 缺失或重复"));
        }
        if field["values"].is_null() {
            continue;
        }
        let mut rows = HashSet::new();
        for cell in field["values"].as_array().ok_or_else(invalid)? {
            let row = text(&cell["blockID"]);
            if row.is_empty() || !rows.insert(row) {
                return Err(Error::Invalid("数据库同一列中存在缺失或重复的行 ID"));
            }
            if cell.get("keyID").is_some_and(|key| key != column) {
                return Err(Error::Invalid("数据库单元格与所属列 ID 不一致"));
            }
        }
    }
    Ok(())
}

impl Store {
    fn av(&self, id: i64) -> Result<(i64, i64, Value)> {
        let (workspace,revision,bytes):(i64,i64,Vec<u8>)=self.0.query_row(
    "SELECT workspace,revision,coalesce(edited,data) FROM accessible_resources WHERE id=? AND ('/'||path) LIKE '%/storage/av/%.json'",
    [id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        // A rewrite of a duplicate-key file would silently discard one of
        // the group's settings before we could check or preserve it.
        let raw = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
        crate::unique_json::check(raw)?;
        let doc: Value =
            serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| invalid())?;
        validate_addresses(&doc)?;
        Ok((workspace, revision, doc))
    }
    pub fn table(&self, id: i64) -> Result<Table> {
        self.table_view(id, "")
    }
    // The selected view belongs to the caller's window. SiYuan removed the
    // database-wide selection in spec 7, so switching never rewrites the file.
    pub fn table_view(&self, id: i64, view: &str) -> Result<Table> {
        self.read_view(id, view, "table")
    }
    pub fn gallery_view(&self, id: i64, view: &str) -> Result<Table> {
        self.read_view(id, view, "gallery")
    }
    pub fn visual_view(&self, id: i64, view: &str) -> Result<Table> {
        self.read_view(id, view, "visual")
    }
    fn read_view(&self, id: i64, view: &str, mode: &str) -> Result<Table> {
        let _read = self.0.unchecked_transaction()?;
        self.project_view(id, view, mode)
    }
    fn project_view(&self, id: i64, view: &str, mode: &str) -> Result<Table> {
        let gallery = mode != "table";
        // Option changes may update both sides of a relation. A single
        // snapshot prevents mixing pre-edit filters and post-edit values.
        let (workspace, revision, doc) = self.av(id)?;
        let layouts = array(&doc["views"]);
        let list = |accept: fn(&Value) -> bool| {
            layouts
                .iter()
                .filter(|v| accept(v) && !text(&v["id"]).is_empty())
                .map(|v| TableView {
                    id: text(&v["id"]).into(),
                    name: text(&v["name"]).into(),
                })
                .collect()
        };
        let views = list(table_layout);
        let galleries = list(gallery_layout);
        let boards = list(board_layout);
        let calendars = list(calendar_layout);
        let accept: fn(&Value) -> bool = match mode {
            "gallery" => gallery_layout,
            "visual" => visual_layout,
            _ => table_layout,
        };
        let selected = if view.is_empty() {
            let legacy = doc["spec"].as_u64().is_some_and(|spec| spec < 7);
            layouts
                .iter()
                .find(|v| legacy && accept(v) && v["id"].is_string() && v["id"] == doc["viewID"])
                .or_else(|| layouts.iter().find(|v| accept(v)))
        } else {
            let mut matches = layouts.iter().filter(|v| v["id"] == view);
            let chosen = matches
                .next()
                .filter(|v| accept(v))
                .ok_or(Error::Invalid("未找到对应的数据库视图"))?;
            if matches.next().is_some() {
                return Err(invalid());
            }
            Some(chosen)
        };
        let gallery_view = if gallery {
            Some(selected.ok_or(Error::Invalid("未找到画廊视图"))?)
        } else {
            None
        };
        let fields = array(&doc["keyValues"]);
        let mut columns = Vec::new();
        let mut cells = HashMap::new();
        let mut order = Vec::new();
        let mut seen = std::collections::HashSet::new();
        if let Some(table) = selected {
            for row in row_order(table) {
                if row.is_string() && seen.insert(text(row)) {
                    order.push(text(row))
                }
            }
        }
        // Keep hidden fields available to dependent rollups.
        let mut by_id = HashMap::new();
        for field in fields {
            let key_id = text(&field["key"]["id"]);
            by_id.insert(key_id, field);
            for cell in array(&field["values"]) {
                let row = text(&cell["blockID"]);
                if row.is_empty() {
                    continue;
                }
                if seen.insert(row) {
                    order.push(row)
                }
                cells.insert((key_id, row), cell);
            }
        }
        if gallery {
            let primary = fields
                .iter()
                .find(|f| f["key"]["type"] == "block")
                .ok_or_else(invalid)?;
            let primary_id = text(&primary["key"]["id"]);
            order.retain(|row| cells.contains_key(&(primary_id, *row)));
        }
        // Only project the rows for this view. In particular, do not remove
        // filtered items from either itemIds or the stored groups' order.
        let total_rows = order.len();
        let catalog = self.filter_catalog(workspace, id, &doc)?;
        let filtered = selected.filter(|v| has_filters(v));
        let mut filter_error = None;
        if let Some(v) = filtered {
            match filter::with_links(&doc, v, Some(&catalog)) {
                Ok(ids) => order.retain(|id| ids.contains(*id)),
                Err(e) => filter_error = Some(e.to_string()),
            }
        }
        let filters = filtered
            .filter(|_| filter_error.is_none())
            .map(filter::rules)
            .filter(|rules| rules.is_array())
            .cloned()
            .unwrap_or_else(|| json!([]));
        let filter_fields = filter_write::fields(&doc, &catalog);
        let can_edit_filters = filter_error.is_none()
            && !filter_fields.is_empty()
            && selected.is_some_and(|v| filter_write::editable(&doc, v, &catalog));
        let mut ordered = Vec::new();
        let configs = match (gallery_view, selected) {
            (Some(v), _) if calendar_layout(v) => array(&v["calendar"]["columns"]),
            (Some(v), _) => array(&v[text(&v["type"])]["fields"]),
            (_, Some(v)) => array(&v["table"]["columns"]),
            _ => &[],
        };
        let mut configured = HashSet::new();
        for config in configs {
            let key = text(&config["id"]);
            if let Some(&field) = by_id.get(key)
                && configured.insert(key)
                && config["hidden"] != true
            {
                ordered.push(field);
            }
        }
        if !gallery || configs.is_empty() {
            for field in fields {
                if configured.insert(text(&field["key"]["id"])) {
                    ordered.push(field);
                }
            }
        }
        let visible = ordered.len();
        let sorts = gallery_view
            .map(|v| {
                let rules = array(&v["sorts"]);
                if rules.is_empty() {
                    array(&v[text(&v["type"])]["sorts"])
                } else {
                    rules
                }
            })
            .unwrap_or_default();
        let mut needed: HashSet<_> = ordered
            .iter()
            .map(|field| text(&field["key"]["id"]))
            .collect();
        for rule in sorts {
            let key = text(&rule["column"]);
            if let Some(&field) = by_id.get(key)
                && needed.insert(key)
            {
                ordered.push(field);
            }
        }
        let mut requested = ordered.clone();
        if formula::has_formulas(&doc) {
            requested.extend(fields.iter().filter(|f| {
                f["key"]["type"] == "relation" && !needed.contains(text(&f["key"]["id"]))
            }));
        }
        let mut links = self.cached_view_links(workspace, id, &doc, &requested, Some(&catalog))?;
        drop(catalog);
        let formulas = formula::evaluate(&self.0, &doc, &cells, &links);
        for field in &ordered {
            let key = &field["key"];
            let mut column = Column::from_key(key);
            column.rollup = links.settings(&column.id);
            columns.push(column);
        }
        let primary = fields
            .iter()
            .find(|f| f["key"]["type"] == "block")
            .map(|f| text(&f["key"]["id"]));
        let sparse = fields::sparse_fields(&doc);
        let catalogs: Vec<_> = ordered
            .iter()
            .map(|field| choices::catalog(&field["key"]))
            .collect();
        let mut rows: Vec<Row> = order
            .into_iter()
            .map(|row| {
                let values = ordered
                    .iter()
                    .enumerate()
                    .map(|(i, field)| {
                        let key = &field["key"];
                        let cell = cells
                            .get(&(text(&key["id"]), row))
                            .copied()
                            .unwrap_or(&Value::Null);
                        let value = if key["type"] == "rollup" {
                            let relation = cells.get(&(text(&key["rollup"]["relationKeyID"]), row));
                            links.rollup(key, row, relation.copied())
                        } else {
                            cell_text(key, cell, &links)
                        };
                        let date = if key["type"] == "date" {
                            date::read_stored(key, cell).map(Box::new)
                        } else {
                            None
                        };
                        let computed = formulas.get(text(&key["id"]), row);
                        let (value, stored) = if key["type"] == "template" {
                            (computed.unwrap_or("⚠ 公式错误").to_owned(), None)
                        } else if let Some(shown) = computed {
                            (shown.to_owned(), Some(value))
                        } else {
                            (value, None)
                        };
                        Cell {
                            stored,
                            text: value,
                            selected: choices::selected(cell),
                            editable: mode != "gallery"
                                && ((cell["type"] == key["type"] && is_editable(cell))
                                    || primary.is_some_and(|key| cells.contains_key(&(key, row)))
                                        && (cell.is_null()
                                            && sparse.contains(text(&key["id"]))
                                            && primary
                                                .and_then(|p| cells.get(&(p, row)))
                                                .is_some_and(|v| {
                                                    v["type"] == "block" && v["block"].is_object()
                                                })
                                            || date.is_some()
                                                && key
                                                    .get("renderTemplate")
                                                    .is_none_or(|t| t == "")
                                            || links.editable.contains(text(&key["id"]))
                                            || choices::editable(key, cell, catalogs[i].as_ref()))),
                            date,
                        }
                    })
                    .collect();
                Row {
                    has_cover: false,
                    id: row.into(),
                    cells: values,
                }
            })
            .collect();
        if let Some(view) = gallery_view {
            cover::mark(self, id, revision, &doc, view, &mut rows);
            sort_cards(&mut rows, &columns, sorts);
            columns.truncate(visible);
            for row in &mut rows {
                row.cells.truncate(visible);
            }
        }
        // A multi-select row may be present in several groups. Keep a single
        // canonical row for editing, even if the grouping is unsupported.
        let (grouping, group_error) = match selected.map(|v| groups::read(&doc, v, &rows)) {
            Some(Ok(value)) => (value, None),
            Some(Err(error)) => (None, Some(error.to_string())),
            None => (None, None),
        };
        let mut visual = selected
            .filter(|v| visual_layout(v))
            .map(|v| {
                visual::project(
                    &doc,
                    v,
                    &rows,
                    &formulas,
                    filter_error.is_none() && group_error.is_none(),
                )
            })
            .transpose()?;
        let can_add_view = can_add_view(&doc);
        let group_fields = if can_add_view
            && group_error.is_none()
            && doc["subItems"]["enabled"] != true
            && selected.is_some_and(|v| v["subItemsDisplay"] != "nested")
        {
            fields
                .iter()
                .map(|field| &field["key"])
                .filter(|key| {
                    choices::catalog(key).is_some_and(|o| !o.contains_key(groups::DEFAULT))
                })
                .map(|key| TableView {
                    id: text(&key["id"]).to_owned(),
                    name: text(&key["name"]).to_owned(),
                })
                .collect()
        } else {
            vec![]
        };
        let row_actions = selected
            .map(|v| rows::controls(&doc, v, can_edit_filters && group_error.is_none()))
            .unwrap_or_default();
        if let Some(v) = visual.as_mut() {
            v.can_add &= row_actions.add;
        }
        Ok(Table {
            row_actions,
            view_order: layouts
                .iter()
                .filter(|v| supported_layout(v))
                .map(|v| text(&v["id"]).to_owned())
                .collect(),
            formulas: formulas.status,
            visual,
            boards,
            calendars,
            fields: selected
                .and_then(|v| fields::settings(&doc, v).ok())
                .unwrap_or_default(),
            option_fields: options::fields(&doc),
            total_rows,
            filters,
            filter_fields,
            filter_error,
            can_edit_filters,
            grouping,
            group_fields,
            group_error,
            has_filters: filtered.is_some(),
            gallery: gallery_view
                .filter(|v| gallery_layout(v))
                .map(gallery_settings),
            galleries,
            view: selected.map(|v| text(&v["id"])).unwrap_or_default().into(),
            views,
            can_add_view,
            name: text(&doc["name"]).into(),
            columns,
            rows,
            can_add_row: !gallery && can_add_row(&doc),
            revision,
        })
    }
    pub fn add_table_view(&self, id: i64, revision: i64, name: &str) -> Result<String> {
        let (_, current, mut doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        if !can_add_view(&doc) {
            return Err(Error::Invalid("此数据库暂不支持添加视图"));
        }
        let name = checked_name(name)?;
        let stamp = blocks::stamp(&self.0)?;
        let view = blocks::new_id(&self.0, &stamp)?;
        let layout = blocks::new_id(&self.0, &stamp)?;
        if view == layout
            || array(&doc["views"])
                .iter()
                .any(|v| v["id"] == view || v["table"]["id"] == layout)
        {
            return Err(invalid());
        }
        let added = new_table_view(&doc, &view, &layout, name)?;
        doc["views"].as_array_mut().ok_or_else(invalid)?.push(added);
        self.write_table(id, revision, &doc)?;
        Ok(view)
    }

    pub fn rename_table_view(&self, id: i64, revision: i64, view: &str, name: &str) -> Result<()> {
        let (_, current, mut doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        let name = checked_name(name)?;
        if view.is_empty() || !matches!(doc["spec"].as_u64(), Some(1..=17)) {
            return Err(invalid());
        }
        let mut matches = doc["views"]
            .as_array_mut()
            .ok_or_else(invalid)?
            .iter_mut()
            .filter(|v| v["id"] == view);
        let selected = matches
            .next()
            .filter(|v| table_layout(v))
            .ok_or(Error::Invalid("未找到表格视图"))?;
        if matches.next().is_some() {
            return Err(invalid());
        }
        selected["name"] = json!(name);
        self.write_table(id, revision, &doc)
    }
    pub fn save_table(&self, id: i64, revision: i64, edits: Vec<CellEdit>) -> Result<()> {
        let (_, current, mut doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        self.apply_table_edits(&mut doc, edits)?;
        self.write_table(id, revision, &doc)
    }
    fn apply_table_edits(&self, doc: &mut Value, edits: Vec<CellEdit>) -> Result<i64> {
        let mut unique = HashSet::new();
        if edits.is_empty()
            || edits.len() > 4096
            || edits
                .iter()
                .any(|edit| !unique.insert((&edit.column, &edit.row)))
        {
            return Err(invalid());
        }
        let now: i64 = self.0.query_row(
            "SELECT CAST(unixepoch('subsec')*1000 AS INTEGER)",
            [],
            |r| r.get(0),
        )?;
        let changed: HashSet<_> = edits.iter().map(|edit| edit.column.clone()).collect();
        fields::insert_missing(&self.0, doc, &edits, now)?;
        for edit in edits {
            if edit.text.contains('\0') || edit.text.len() > 1024 * 1024 {
                return Err(invalid());
            }
            if choices::apply(&self.0, doc, &edit, now)? || date::apply(&self.0, doc, &edit, now)? {
                continue;
            }
            let field = doc["keyValues"]
                .as_array_mut()
                .ok_or_else(invalid)?
                .iter_mut()
                .find(|f| f["key"]["id"] == edit.column)
                .ok_or_else(invalid)?;
            let kind = text(&field["key"]["type"]).to_owned();
            let cell = field["values"]
                .as_array_mut()
                .ok_or_else(invalid)?
                .iter_mut()
                .find(|v| v["blockID"] == edit.row)
                .ok_or_else(invalid)?;
            if !is_editable(cell) || cell["type"] != kind {
                return Err(invalid());
            }
            cell["updatedAt"] = json!(if cell["createdAt"] == now {
                now + 1000
            } else {
                now
            });
            if kind == "checkbox" {
                cell["checkbox"]["checked"] = json!(match edit.text.as_str() {
                    "true" => true,
                    "false" => false,
                    _ => return Err(invalid()),
                });
            } else if kind == "number" {
                let raw = edit.text.trim();
                let number = if raw.is_empty() {
                    0.0
                } else {
                    raw.parse::<f64>()
                        .map_err(|_| Error::Invalid("请输入数字"))?
                };
                if !number.is_finite() {
                    return Err(invalid());
                }
                cell["number"]["content"] = json!(number);
                cell["number"]["isNotEmpty"] = json!(!raw.is_empty());
                cell["number"]["formattedContent"] = json!("");
            } else {
                cell[&kind]["content"] = json!(edit.text);
                if kind == "block" {
                    cell["block"]["updated"] = json!(now)
                }
            }
        }
        // Update every dependent group in the same in-memory document.
        // The revision-checked UPDATE persists both cells and membership.
        group_write::refresh(&self.0, doc, &changed)?;
        Ok(now)
    }
    pub fn add_table_row(&self, id: i64, revision: i64, title: &str) -> Result<String> {
        self.insert_card(id, revision, title, None, None, &HashMap::new())
    }
    pub fn add_visual_card(
        &self,
        id: i64,
        revision: i64,
        title: &str,
        view: &str,
        card: NewCard,
    ) -> Result<String> {
        self.insert_card(id, revision, title, Some(view), Some(card), &HashMap::new())
    }
    fn insert_card(
        &self,
        id: i64,
        revision: i64,
        title: &str,
        active: Option<&str>,
        card: Option<NewCard>,
        versions: &HashMap<String, String>,
    ) -> Result<String> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let (workspace, current, mut doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        let title = title.trim();
        if title.is_empty() || title.len() > 4096 || title.contains(['\0', '\r', '\n']) {
            return Err(Error::Invalid("请填写有效的行标题"));
        }
        let initial = if let Some(view) = active {
            let v = &doc["views"][writable_view_index(&doc, view)?];
            if visual_layout(v) != card.is_some() {
                return Err(invalid());
            }
            card.map(|card| visual::initial_value(&doc, view, card))
                .transpose()?
        } else {
            None
        };
        if !can_insert(&doc, active) {
            return Err(Error::Invalid("此视图暂不支持添加独立行"));
        }
        let stamp = blocks::stamp(&self.0)?;
        let row = blocks::new_id(&self.0, &stamp)?;
        let now: i64 = self.0.query_row(
            "SELECT CAST(unixepoch('subsec')*1000 AS INTEGER)",
            [],
            |r| r.get(0),
        )?;
        let mut defaults = if let Some(view) = active {
            rows::defaults(self, workspace, id, &doc, view, versions, now)?
        } else {
            HashMap::new()
        };
        let spec = doc["spec"].as_u64().ok_or_else(invalid)?;
        let mut order = Vec::new();
        for field in doc["keyValues"].as_array_mut().ok_or_else(invalid)? {
            let key = &field["key"];
            let kind = text(&key["type"]);
            let payload = if kind == "select" { "mSelect" } else { kind };
            let value = if initial.as_ref().is_some_and(|(col, _)| key["id"] == *col) {
                continue;
            } else if kind == "date" && key["date"]["autoFillNow"] == true {
                json!({"content":now,"isNotEmpty":true,"content2":0,"hasEndDate":false,
                    "isNotEmpty2":false,"isNotTime":key["date"]["fillSpecificTime"]!=true,"formattedContent":""})
            } else if kind != "block"
                && let Some(mut initial) = defaults.remove(text(&key["id"]))
            {
                initial[payload].take()
            } else {
                match kind {
                    "block" => {
                        let mut block = json!({"content":title,"created":now,"updated":now});
                        for item in array(&field["values"]) {
                            let existing = text(&item["blockID"]);
                            if existing.is_empty() || existing == row {
                                return Err(invalid());
                            }
                            order.push(json!(existing));
                            // Legacy detached values may mirror the row ID into block.id.
                            if spec < 4
                                && item["isDetached"] == true
                                && item["block"]["id"] == existing
                            {
                                block["id"] = json!(row);
                            }
                        }
                        block
                    }
                    "number" => {
                        json!({"content":0,"isNotEmpty":false,"format":text(&key["numberFormat"]),"formattedContent":""})
                    }
                    "text" | "url" | "email" | "phone" => json!({"content":""}),
                    _ => continue,
                }
            };
            let mut cell = json!({"id":blocks::new_id(&self.0,&stamp)?,"keyID":key["id"],"blockID":row,
                "type":kind,"createdAt":now,"updatedAt":now,(payload):value});
            if kind == "block" {
                cell["isDetached"] = json!(true);
            }
            if field["values"].is_null() {
                field["values"] = json!([]);
            }
            field["values"]
                .as_array_mut()
                .ok_or_else(invalid)?
                .push(cell);
        }
        if let Some((column, text)) = initial {
            let edit = CellEdit {
                column,
                row: row.clone(),
                text,
            };
            if !choices::apply(&self.0, &mut doc, &edit, now)?
                && !date::apply(&self.0, &mut doc, &edit, now)?
            {
                return Err(invalid());
            }
        }
        let mut grouped = HashSet::new();
        for view in doc["views"].as_array_mut().ok_or_else(invalid)? {
            if let Some(field) = view["group"]["field"].as_str() {
                grouped.insert(field.to_owned());
            }
            let (layout, legacy) = match text(&view["type"]) {
                "kanban" => ("kanban", "cardIds"),
                "calendar" => ("calendar", "rowIds"),
                "gallery" => ("gallery", "cardIds"),
                _ => ("table", "rowIds"),
            };
            let mut ids = row_order(view).to_vec();
            if ids.len() < order.len() {
                let present: HashSet<_> = ids.iter().map(|v| text(v).to_owned()).collect();
                ids.extend(
                    order
                        .iter()
                        .filter(|id| !present.contains(text(id)))
                        .cloned(),
                );
            }
            if ids.iter().any(|v| !v.is_string() || v == &row) {
                return Err(invalid());
            }
            ids.push(json!(row));
            if spec < 3 && !visual_layout(view) || view[layout][legacy].is_array() {
                view[layout][legacy] = json!(ids);
            }
            if spec >= 3 || visual_layout(view) || view["itemIds"].is_array() {
                view["itemIds"] = Value::Array(ids);
            }
        }
        // Filter and card defaults can assign options, including ones
        // used by groups in other views.
        group_write::refresh(&self.0, &mut doc, &grouped)?;
        self.write_table(id, revision, &doc)?;
        tx.commit()?;
        Ok(row)
    }
    fn write_table(&self, id: i64, revision: i64, doc: &Value) -> Result<()> {
        validate_addresses(doc)?;
        let bytes = serde_json::to_vec_pretty(doc).map_err(|_| invalid())?;
        if self.0.execute(
            "UPDATE resources SET edited=?, revision=revision+1 WHERE id=? AND revision=?",
            params![bytes, id, revision],
        )? != 1
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}

// The read-only API already holds a snapshot. Reuse the stored-value
// readers without starting a nested transaction or materializing a UI table.
pub(crate) fn api_members(
    doc: &Value,
    view: &Value,
    order: &[&str],
) -> Result<(std::collections::HashSet<String>, Option<Grouping>)> {
    let mask = filter::evaluate(doc, view)?;
    let ordered = order
        .iter()
        .copied()
        .filter(|id| mask.contains(*id))
        .collect::<Vec<_>>();
    Ok((mask, groups::build(doc, view, &ordered)?))
}

// Use the same offline evaluator as the editor. API callers supply only
// the already-authorized, schema-projected AV and never follow cached links.
pub(crate) use cover::{local_image as api_cover, ratio as api_ratio};
pub(crate) use formula::Projection as ApiFormulas;
pub(crate) fn api_formulas<'a>(db: &rusqlite::Connection, doc: &'a Value) -> ApiFormulas<'a> {
    if !formula::has_formulas(doc) {
        return ApiFormulas::default();
    }
    let mut cells = HashMap::new();
    for f in array(&doc["keyValues"]) {
        for cell in array(&f["values"]) {
            cells.insert((text(&f["key"]["id"]), text(&cell["blockID"])), cell);
        }
    }
    formula::evaluate(db, doc, &cells, &links::Links::default())
}
