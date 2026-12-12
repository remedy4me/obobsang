//! Operations on detached rows. View-specific commands validate the full
//! stored selection on the transaction snapshot, never a browser row index.
use super::*;
use rusqlite::{Transaction, TransactionBehavior};

const LOCKED: Error = Error::Invalid("此视图的行顺序、默认值或筛选无法安全处理");
const HIDDEN: Error = Error::Invalid("目标行或字段已不在当前视图中，请重新打开");
const UNSAFE: Error = Error::Invalid("只能操作没有绑定、关联或扩展内容的普通独立行");

#[derive(Debug, Serialize, Default)]
pub struct RowActions {
    pub add: bool,
    pub manage: bool,
    pub reorder: bool,
}

fn layout(view: &Value) -> (&str, &str) {
    let kind = text(&view["type"]);
    (
        kind,
        if matches!(kind, "gallery" | "kanban") {
            "cardIds"
        } else {
            "rowIds"
        },
    )
}

fn primary(doc: &Value) -> Result<&Value> {
    array(&doc["keyValues"])
        .iter()
        .find(|f| f["key"]["type"] == "block")
        .ok_or(LOCKED)
}

pub(super) fn orders_ok(doc: &Value) -> Result<()> {
    let rows: HashSet<_> = array(&primary(doc)?["values"])
        .iter()
        .map(|v| text(&v["blockID"]))
        .collect();
    let views = array(&doc["views"]);
    if views.len() > 1024
        || views.len().saturating_mul(rows.len()) > 2_000_000
        || array(&doc["keyValues"]).iter().any(|f| {
            array(&f["values"])
                .iter()
                .any(|c| !rows.contains(text(&c["blockID"])))
        })
    {
        return Err(LOCKED);
    }
    let mut budget = 2_000_000usize;
    for v in array(&doc["views"]) {
        let (kind, legacy) = layout(v);
        if !fields::canonical(v, &["itemIds", "filters", "sorts", "group", "groups"])
            || !fields::canonical(&v[kind], &[legacy, "filters", "sorts"])
        {
            return Err(LOCKED);
        }
        let mut old = None;
        for list in [&v["itemIds"], &v[kind][legacy]] {
            if list.is_null() {
                continue;
            }
            let items = list.as_array().ok_or(LOCKED)?;
            if items.is_empty() {
                continue;
            }
            let mut seen = HashSet::new();
            budget = budget.checked_sub(items.len()).ok_or(LOCKED)?;
            if old.is_some_and(|prev| prev != items)
                || items
                    .iter()
                    .any(|v| !rows.contains(text(v)) || !seen.insert(text(v)))
            {
                return Err(LOCKED);
            }
            old = Some(items);
        }
    }
    Ok(())
}

pub(super) fn controls(doc: &Value, view: &Value, can_filter: bool) -> RowActions {
    let mut result = RowActions::default();
    let (kind, _) = layout(view);
    if !can_filter
        || fields::check(doc).is_err()
        || orders_ok(doc).is_err()
        || !can_insert(doc, Some(text(&view["id"])))
        || !array(&doc["views"]).iter().all(|v| {
            !has_filters(v)
                || v["id"] == view["id"]
                || v["group"]["hideEmpty"] != true
                || filter::evaluate(doc, v).is_ok()
        })
    {
        return result;
    }
    result.add = filter::safe_defaults(filter::rules(view));
    result.manage = matches!(kind, "table" | "gallery") && view["group"].is_null();
    result.reorder = result.manage
        && [&view["sorts"], &view[kind]["sorts"]]
            .iter()
            .all(|s| s.is_null() || s.as_array().is_some_and(Vec::is_empty));
    result
}

pub(super) fn defaults(
    store: &Store,
    workspace: i64,
    id: i64,
    doc: &Value,
    view: &str,
    versions: &HashMap<String, String>,
    now: i64,
) -> Result<HashMap<String, Value>> {
    let v = &doc["views"][writable_view_index(doc, view)?];
    let matched = default_matches(store, workspace, id, doc, v, versions)?;
    if !has_filters(v) {
        return Ok(HashMap::new());
    }
    // The legacy append command targets the end, not Protyle's insert-at-start.
    filter::initial_values(doc, v, now, || {
        Ok(row_order(v)
            .iter()
            .rev()
            .map(text)
            .find(|id| matched.contains(*id)))
    })
}

pub(super) fn default_matches(
    store: &Store,
    workspace: i64,
    id: i64,
    doc: &Value,
    v: &Value,
    versions: &HashMap<String, String>,
) -> Result<HashSet<String>> {
    let catalog = store.filter_catalog(workspace, id, doc)?;
    let supported = filter_write::editable(doc, v, &catalog);
    if !controls(doc, v, supported).add {
        return Err(LOCKED);
    }
    if !has_filters(v) {
        return Ok(HashSet::new());
    }
    filter_write::normalize(doc, v["filters"].clone(), &catalog, Some(versions))?;
    filter::with_links(doc, v, Some(&catalog))
}

impl Store {
    /// Never infer an insertion view from the database-wide legacy viewID.
    pub fn append_view_row(
        &self,
        id: i64,
        revision: i64,
        view: &str,
        title: &str,
        card: Option<NewCard>,
        versions: &HashMap<String, String>,
    ) -> Result<String> {
        self.insert_card(id, revision, title, Some(view), card, versions)
    }

    pub fn save_view_rows(
        &self,
        id: i64,
        revision: i64,
        view: &str,
        edits: Vec<CellEdit>,
        versions: &HashMap<String, String>,
    ) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let (workspace, current, doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        let selected = if view.is_empty() {
            // Some legacy tables have no ID. Never use this fallback
            // to bypass the filter scope of a named or ambiguous view.
            let mut layouts = array(&doc["views"]).iter().filter(|v| table_layout(v));
            let v = layouts.next().ok_or(HIDDEN)?;
            if !text(&v["id"]).is_empty() || layouts.next().is_some() {
                return Err(HIDDEN);
            }
            v
        } else {
            &doc["views"][writable_view_index(&doc, view)?]
        };
        if has_filters(selected) {
            let catalog = self.filter_catalog(workspace, id, &doc)?;
            filter_write::normalize(&doc, selected["filters"].clone(), &catalog, Some(versions))?;
        }
        let mode = if visual_layout(selected) {
            "visual"
        } else if table_layout(selected) {
            "table"
        } else {
            return Err(HIDDEN);
        };
        let table = self.project_view(id, view, mode)?;
        if table.filter_error.is_some() {
            return Err(HIDDEN);
        }
        let indexes: HashMap<_, _> = table
            .columns
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.as_str(), i))
            .collect();
        let field = primary(&doc)?;
        let titles: HashMap<_, _> = array(&field["values"])
            .iter()
            .map(|c| (text(&c["blockID"]), c))
            .collect();
        let visible: HashMap<_, _> = table.rows.iter().map(|r| (r.id.as_str(), r)).collect();
        for edit in &edits {
            let item = visible.get(edit.row.as_str()).ok_or(HIDDEN)?;
            let title = titles.get(edit.row.as_str()).ok_or(HIDDEN)?;
            if field["key"]["id"] == edit.column
                && !title["block"]["id"].is_null()
                && title["block"]["id"] != ""
                && title["block"]["id"] != edit.row
            {
                return Err(UNSAFE);
            }
            if let Some(calendar) = table.visual.as_ref().and_then(|v| v.calendar.as_ref())
                && calendar.date == edit.column
                && table
                    .visual
                    .as_ref()
                    .and_then(|v| v.items.get(&edit.row))
                    .is_some_and(|c| c.date_editable)
            {
                continue;
            }
            let index = *indexes.get(edit.column.as_str()).ok_or(HIDDEN)?;
            if !item.cells[index].editable {
                return Err(HIDDEN);
            }
        }
        self.save_table(id, revision, edits)?;
        tx.commit()?;
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RowOperation {
    Copy,
    Remove,
    Move { after: String },
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct RowChange {
    pub view: String,
    pub row: String,
    pub operation: RowOperation,
    #[serde(default)]
    pub versions: std::collections::BTreeMap<String, String>,
}

#[derive(Serialize, Debug)]
pub struct RowPlan {
    pub title: String,
    pub views: usize,
    pub cells: usize,
    pub token: [u8; 32],
    pub row: String,
}

// A plain row may have cells in hidden columns. Do not silently discard
// annotations, attachments or unknown attributes when cloning/removing it.
fn plain(key: &Value, cell: &Value) -> Result<()> {
    let kind = text(&key["type"]);
    let payload = if kind == "select" { "mSelect" } else { kind };
    let item = &cell[payload];
    filter_write::known(
        cell,
        &[
            "id",
            "type",
            "blockID",
            "keyID",
            "isDetached",
            "createdAt",
            "updatedAt",
            payload,
        ],
    )
    .map_err(|_| UNSAFE)?;
    if cell["keyID"] != key["id"]
        || text(&cell["id"]).is_empty()
        || cell["type"] != kind
        || cell
            .get("isDetached")
            .is_some_and(|b| b != (kind == "block"))
        || ["createdAt", "updatedAt"]
            .iter()
            .any(|k| cell.get(k).is_some_and(|n| !n.is_i64()))
    {
        return Err(UNSAFE);
    }
    let ok = match kind {
        "block" => {
            is_editable(cell)
                && (item["id"].is_null() || item["id"] == "" || item["id"] == cell["blockID"])
                && item.get("icon").is_none_or(Value::is_string)
                && ["created", "updated"]
                    .iter()
                    .all(|k| item.get(k).is_none_or(Value::is_i64))
                && filter_write::known(item, &["id", "content", "icon", "created", "updated"])
                    .is_ok()
        }
        "text" | "url" | "email" | "phone" => {
            is_editable(cell) && filter_write::known(item, &["content"]).is_ok()
        }
        "checkbox" => {
            fields::checkbox_editable(cell) && filter_write::known(item, &["checked"]).is_ok()
        }
        "number" => {
            filter_write::known(
                item,
                &["content", "isNotEmpty", "format", "formattedContent"],
            )
            .is_ok()
                && ["format", "formattedContent"]
                    .iter()
                    .all(|k| item.get(k).is_none_or(Value::is_string))
                && item["content"].is_number()
                && item["isNotEmpty"].is_boolean()
        }
        "date" => {
            date::read_stored(key, cell).is_some()
                && filter_write::known(
                    item,
                    &[
                        "content",
                        "content2",
                        "hasEndDate",
                        "isNotEmpty",
                        "isNotEmpty2",
                        "isNotTime",
                        "formattedContent",
                    ],
                )
                .is_ok()
        }
        "select" | "mSelect" => {
            choices::editable(key, cell, choices::catalog(key).as_ref())
                && array(item)
                    .iter()
                    .all(|opt| filter_write::known(opt, &["content", "color"]).is_ok())
        }
        _ => false,
    };
    if ok { Ok(()) } else { Err(UNSAFE) }
}

pub(super) fn replace_order(v: &mut Value, order: Vec<Value>, spec: u64) -> Result<()> {
    let (kind, legacy) = layout(v);
    let layout_key = kind.to_owned();
    let legacy_key = legacy.to_owned();
    let modern = spec >= 3 || visual_layout(v) || v["itemIds"].is_array();
    if !modern || v[kind][legacy].is_array() {
        v[layout_key][legacy_key] = json!(order);
    }
    if modern {
        v["itemIds"] = Value::Array(order);
    }
    Ok(())
}

fn modify_order(
    v: &mut Value,
    rows: &[Value],
    spec: u64,
    req: &RowChange,
    new_id: &str,
) -> Result<()> {
    if matches!(req.operation, RowOperation::Remove) {
        let (kind, legacy) = layout(v);
        let (kind, legacy) = (kind.to_owned(), legacy.to_owned());
        if let Some(ids) = v.get_mut("itemIds").and_then(Value::as_array_mut) {
            ids.retain(|id| id != &req.row);
        }
        if let Some(ids) = v[kind].get_mut(legacy).and_then(Value::as_array_mut) {
            ids.retain(|id| id != &req.row);
        }
        return Ok(());
    }
    let mut ids = row_order(v).to_vec();
    let mut seen: HashSet<_> = ids.iter().map(|id| text(id).to_owned()).collect();
    for id in rows {
        if seen.insert(text(id).to_owned()) {
            ids.push(id.clone());
        }
    }
    match &req.operation {
        RowOperation::Move { after } => {
            ids.retain(|id| id != &req.row);
            let index = if after.is_empty() {
                0
            } else {
                ids.iter().position(|v| v == after).ok_or(HIDDEN)? + 1
            };
            ids.insert(index, json!(req.row));
        }
        RowOperation::Copy => {
            let at = ids.iter().position(|v| v == &req.row).ok_or(HIDDEN)? + 1;
            ids.insert(at, json!(new_id));
        }
        RowOperation::Remove => return Err(LOCKED),
    }
    replace_order(v, ids, spec)
}

impl Store {
    pub fn preview_row_change(
        &self,
        id: i64,
        revision: i64,
        request: RowChange,
    ) -> Result<RowPlan> {
        self.change_row(id, revision, request, None)
    }
    pub fn apply_row_change(
        &self,
        id: i64,
        revision: i64,
        request: RowChange,
        token: [u8; 32],
    ) -> Result<RowPlan> {
        self.change_row(id, revision, request, Some(token))
    }
    fn change_row(
        &self,
        id: i64,
        revision: i64,
        req: RowChange,
        token: Option<[u8; 32]>,
    ) -> Result<RowPlan> {
        let tx = Transaction::new_unchecked(
            &self.0,
            if token.is_some() {
                TransactionBehavior::Immediate
            } else {
                TransactionBehavior::Deferred
            },
        )?;
        let plan = self.change_row_in_batch(id, revision, req, token)?;
        if token.is_some() {
            tx.commit()?;
        }
        Ok(plan)
    }
    pub(super) fn renderer_change_row(
        &self,
        id: i64,
        revision: i64,
        request: RowChange,
    ) -> Result<()> {
        debug_assert!(!self.0.is_autocommit());
        let plan = self.change_row_in_batch(id, revision, request.clone(), None)?;
        let token = plan.token;
        self.change_row_in_batch(id, revision, request, Some(token))?;
        Ok(())
    }

    fn change_row_in_batch(
        &self,
        id: i64,
        revision: i64,
        req: RowChange,
        token: Option<[u8; 32]>,
    ) -> Result<RowPlan> {
        use sha2::{Digest, Sha256};
        let (workspace, current, mut doc) = self.av(id)?;
        if revision != current {
            return Err(Error::Conflict);
        }
        let index = writable_view_index(&doc, &req.view)?;
        let view = &doc["views"][index];
        let catalog = self.filter_catalog(workspace, id, &doc)?;
        let flags = controls(&doc, view, filter_write::editable(&doc, view, &catalog));
        if !flags.manage || self.linked_file(workspace, text(&doc["id"]))? != Some(id) {
            return Err(LOCKED);
        }
        let moving = matches!(req.operation, RowOperation::Move { .. });
        if !moving && array(&doc["views"]).iter().any(|v| !v["group"].is_null()) {
            return Err(Error::Invalid("复制或移除独立行前请先取消各视图分组"));
        }
        let primary = array(&primary(&doc)?["values"]);
        let rows: Vec<_> = primary.iter().map(|c| c["blockID"].clone()).collect();
        let src = primary
            .iter()
            .find(|v| v["blockID"] == req.row)
            .ok_or(HIDDEN)?;
        let mut plan = RowPlan {
            title: text(&src["block"]["content"]).into(),
            views: if moving {
                1
            } else {
                array(&doc["views"]).len()
            },
            cells: 0,
            token: [0; 32],
            row: req.row.clone(),
        };
        let mut hasher = Sha256::new();
        hasher.update(serde_json::to_vec(&(id, revision, &req)).map_err(|_| LOCKED)?);
        hasher.update(serde_json::to_vec(&doc).map_err(|_| LOCKED)?);
        plan.token = hasher.finalize().into();
        if token.is_some_and(|t| t != plan.token) {
            return Err(Error::Conflict);
        }
        let visible = if has_filters(view) {
            let versions = req
                .versions
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            filter_write::normalize(&doc, view["filters"].clone(), &catalog, Some(&versions))?;
            filter::with_links(&doc, view, Some(&catalog))?
        } else {
            rows.iter().map(|v| text(v).to_owned()).collect()
        };
        if !visible.contains(&req.row) {
            return Err(HIDDEN);
        }
        if let RowOperation::Move { after } = &req.operation
            && (!flags.reorder
                || after == &req.row
                || !after.is_empty() && !visible.contains(after))
        {
            return Err(HIDDEN);
        }
        drop(catalog);
        let spec = doc["spec"].as_u64().ok_or(LOCKED)?;
        if !moving {
            if self.0.prepare_cached("SELECT 1 FROM source_blocks s JOIN main.notes n ON n.id=s.note JOIN main.books b ON b.id=n.book WHERE b.workspace=?1 AND s.block=?2 LIMIT 1")?.exists(rusqlite::params![workspace, &req.row])?{
                return Err(UNSAFE);
            }
            let stamp = blocks::stamp(&self.0)?;
            let now: i64 = self.0.query_row(
                "SELECT CAST(unixepoch('subsec')*1000 AS INTEGER)",
                [],
                |r| r.get(0),
            )?;
            let copy = matches!(req.operation, RowOperation::Copy);
            if copy && token.is_some() {
                plan.row = blocks::new_id(&self.0, &stamp)?;
            }
            let mut ids = HashSet::new();
            for field in array(&doc["keyValues"]) {
                for cell in array(&field["values"]) {
                    let address = text(&cell["id"]);
                    if !address.is_empty() && !ids.insert(address) {
                        return Err(UNSAFE);
                    }
                }
            }
            drop(ids);
            for field in doc["keyValues"].as_array_mut().ok_or(LOCKED)? {
                let Some(values) = field["values"].as_array() else {
                    continue;
                };
                let Some(at) = values.iter().position(|v| v["blockID"] == req.row) else {
                    continue;
                };
                let cell = &values[at];
                plain(&field["key"], cell)?;
                plan.cells += 1;
                if copy {
                    if token.is_none() {
                        continue;
                    }
                    let mut next = cell.clone();
                    next["id"] = json!(blocks::new_id(&self.0, &stamp)?);
                    next["blockID"] = json!(plan.row);
                    next["createdAt"] = json!(now);
                    next["updatedAt"] = json!(now);
                    if next["type"] == "block" {
                        let block = &mut next["block"];
                        if block["id"] == req.row {
                            block["id"] = json!(plan.row);
                        }
                        block["created"] = json!(now);
                        block["updated"] = json!(now);
                    }
                    field["values"]
                        .as_array_mut()
                        .ok_or(LOCKED)?
                        .insert(at + 1, next);
                } else {
                    field["values"].as_array_mut().ok_or(LOCKED)?.remove(at);
                }
            }
        }
        if moving || token.is_some() || matches!(req.operation, RowOperation::Remove) {
            for (i, v) in doc["views"]
                .as_array_mut()
                .ok_or(LOCKED)?
                .iter_mut()
                .enumerate()
            {
                if moving && i != index {
                    continue;
                }
                modify_order(v, &rows, spec, &req, &plan.row)?;
            }
        }
        if matches!(req.operation, RowOperation::Remove) {
            manage::guard_delete(&self.0, workspace, id, &doc, &req.row)
                .map_err(|_| Error::Invalid("其他数据库或配置引用此行，无法移除"))?;
        }
        if token.is_some() {
            self.write_table(id, revision, &doc)?;
        }
        Ok(plan)
    }
}
