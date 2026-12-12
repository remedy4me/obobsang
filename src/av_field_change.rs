//! Preview destructive schema changes and replay that exact request against the
//! same dependency graph. No operation here can unlink a relation or edit its IDs.
use super::{Store, array, fields, formula, group_write, option_refs, options, relations, text};
use crate::{Error, Result};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const INVALID: Error = Error::Invalid("字段、选项或依赖配置不完整，无法安全修改");
const LARGE: Error = Error::Invalid("受影响的数据库内容超过 64 MiB");
const RELATED: Error = Error::Invalid("依赖数据库已关闭、缺失、重复或不可编辑");

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FieldChange {
    Merge {
        field: String,
        old: String,
        into: String,
        remove_old: bool,
    },
    Delete {
        field: String,
    },
    Convert {
        field: String,
        into: String,
    },
}

#[derive(Default, Debug, Serialize)]
pub struct FieldPlan {
    pub name: String,
    pub rows: usize,
    pub cells: usize,
    pub duplicates: usize,
    pub options: usize,
    pub impacts: Vec<String>,
    pub blockers: Vec<String>,
    pub token: Option<[u8; 32]>,
}

fn title(v: &Value) -> &str {
    let name = text(&v["name"]);
    if name.is_empty() {
        text(&v["id"])
    } else {
        name
    }
}

fn mentions(v: &Value, field: &str) -> bool {
    let hits = |s: &str| s == field || field.len() >= 14 && s.contains(field);
    match v {
        Value::String(s) => hits(s),
        Value::Object(map) => map.iter().any(|(k, v)| hits(k) || mentions(v, field)),
        Value::Array(items) => items.iter().any(|v| mentions(v, field)),
        _ => false,
    }
}

// SiYuan's decoder accepts case-insensitive aliases. A second spelling
// could otherwise conceal a selector, an option or the actual field type.
fn check_schema(doc: &Value) -> Result<()> {
    fields::check(doc)?;
    if !fields::canonical(doc, &["newItemTemplates"]) {
        return Err(INVALID);
    }
    for f in array(&doc["keyValues"]) {
        let key = &f["key"];
        if !fields::canonical(key, &["template", "renderTemplate", "options"])
            || !key["relation"].is_null()
                && !fields::canonical(&key["relation"], &["candidateFilters"])
            || !key["rollup"].is_null()
                && !fields::canonical(&key["rollup"], &["filters", "keyID", "relationKeyID"])
        {
            return Err(INVALID);
        }
    }
    Ok(())
}

fn check_column(column: &Value, primary: &Value) -> Result<()> {
    let key = &column["key"];
    let kind = text(&key["type"]);
    if !fields::TYPES.contains(&kind) && kind != "template" {
        return Ok(());
    }
    if !key["relation"].is_null()
        || !key["rollup"].is_null()
        || !key["options"].is_null() && !key["options"].is_array()
    {
        return Err(INVALID);
    }
    let rows: HashSet<_> = array(&primary["values"])
        .iter()
        .map(|v| text(&v["blockID"]))
        .collect();
    let mut ids = HashSet::new();
    for cell in array(&column["values"]) {
        let id = text(&cell["id"]);
        if !fields::canonical(
            cell,
            &["id", "type", "keyID", "blockID", "mSelect", "isDetached"],
        ) || id.is_empty()
            || !ids.insert(id)
            || !rows.contains(text(&cell["blockID"]))
            || cell["keyID"] != key["id"]
            || cell["isDetached"] == true
            || !cell["relation"].is_null()
            || !cell["rollup"].is_null()
        {
            return Err(INVALID);
        }
        for item in array(&cell["mSelect"]) {
            if !fields::canonical(item, &["content", "color", "resolvedColor"]) {
                return Err(INVALID);
            }
        }
    }
    if matches!(kind, "select" | "mSelect") {
        for item in array(&key["options"]) {
            if !fields::canonical(item, &["name", "color", "desc"]) {
                return Err(INVALID);
            }
        }
        options::describe(column).ok_or(INVALID)?;
    }
    Ok(())
}

fn list_mut<'a>(obj: &'a mut Value, key: &str) -> Result<&'a mut [Value]> {
    match obj.get_mut(key) {
        None | Some(Value::Null) => Ok(&mut []),
        Some(Value::Array(a)) => Ok(a),
        _ => Err(INVALID),
    }
}

fn prune_filters(node: &mut Value, field: &str, depth: usize) -> Result<usize> {
    if depth > 16 {
        return Err(INVALID);
    }
    if node["filters"].is_null() {
        return Ok(0);
    }
    let items = node["filters"].as_array_mut().ok_or(INVALID)?;
    let mut count = 0;
    let mut keep = Vec::new();
    for mut item in items.drain(..) {
        if !fields::canonical(
            &item,
            &["column", "filters", "operator", "value", "combination"],
        ) {
            return Err(INVALID);
        }
        if item["column"] == field {
            if !item["filters"].is_null() && item["filters"] != json!([]) {
                return Err(INVALID);
            }
            count += 1;
            continue;
        }
        let nested = prune_filters(&mut item, field, depth + 1)?;
        if nested > 0 {
            if !matches!(text(&item["combination"]), "and" | "or")
                || !text(&item["column"]).is_empty()
            {
                return Err(INVALID);
            }
            count += nested;
            if array(&item["filters"]).is_empty() {
                continue;
            }
        }
        keep.push(item);
    }
    *items = keep;
    if depth == 0 && count > 0 && items.is_empty() {
        items.push(json!({"combination":"and","column":"","operator":"","value":null}));
    }
    Ok(count)
}
fn remove_in(list: &mut Value, key: &str, field: &str) -> Result<usize> {
    if list.is_null() {
        return Ok(0);
    }
    let items = list.as_array_mut().ok_or(INVALID)?;
    let before = items.len();
    items.retain(|v| v[key] != field);
    Ok(before - items.len())
}

fn remove_sorts(owner: &mut Value, field: &str) -> Result<usize> {
    if owner["sorts"].is_null() {
        return Ok(0);
    }
    let count = remove_in(&mut owner["sorts"], "column", field)?;
    if count > 0 && array(&owner["sorts"]).is_empty() {
        owner.as_object_mut().ok_or(INVALID)?.remove("sorts");
    }
    Ok(count)
}

fn drop_field(
    db: &Connection,
    doc: &mut Value,
    index: usize,
    field: &str,
    plan: &mut FieldPlan,
) -> Result<()> {
    let column = &doc["keyValues"][index];
    let kind = text(&column["key"]["type"]);
    if !fields::TYPES.contains(&kind) && kind != "template" {
        plan.blockers
            .push("只支持删除普通字段和模板字段。主键、关联、汇总和系统字段受保护。".into());
        return Ok(());
    }
    plan.options = array(&column["key"]["options"]).len();
    plan.cells = array(&column["values"]).len();
    plan.blockers
        .extend(formula::removal_dependencies(doc, field));
    doc["keyValues"]
        .as_array_mut()
        .ok_or(INVALID)?
        .remove(index);
    if let Some(ids) = doc["keyIDs"].as_array_mut() {
        ids.retain(|v| v != field);
    }
    let mut refresh = HashSet::new();
    for view in list_mut(doc, "views")? {
        let mut layouts = 0;
        let mut sorts = 0;
        let mut filters = 0;
        for (kind, key) in fields::LAYOUTS {
            if view[kind].is_null() {
                continue;
            }
            if !view[kind][key].is_null() {
                layouts += remove_in(&mut view[kind][key], "id", field)?;
            }
            sorts += remove_sorts(&mut view[kind], field)?;
            filters += prune_filters(&mut view[kind], field, 0)?;
        }
        sorts += remove_sorts(view, field)?;
        filters += prune_filters(view, field, 0)?;
        let name = title(view);
        if layouts + sorts + filters > 0 {
            plan.impacts.push(format!(
                "视图「{name}」移除 {layouts} 处布局、{filters} 个筛选条件、{sorts} 个排序条件"
            ));
        }
        if view["group"]["field"] == field {
            plan.blockers
                .push(format!("视图「{name}」正按此字段分组，请先切换或取消分组"));
        } else if mentions(view, field) {
            plan.blockers.push(format!(
                "视图「{name}」有条件颜色、日历、分组缓存或其他依赖，请先解除"
            ));
        } else if filters > 0 && view["group"]["hideEmpty"] == true {
            refresh.insert(text(&view["group"]["field"]).to_owned());
        }
    }
    for template in list_mut(doc, "newItemTemplates")? {
        if template["fieldValues"].is_null() {
            continue;
        }
        let values = template["fieldValues"].as_object_mut().ok_or(INVALID)?;
        if values.remove(field).is_some() {
            if values.is_empty() {
                template
                    .as_object_mut()
                    .ok_or(INVALID)?
                    .remove("fieldValues");
            }
            plan.impacts.push(format!(
                "新增条目模板「{}」移除此字段默认值",
                title(template)
            ));
        }
    }
    for f in array(&doc["keyValues"]) {
        if mentions(&f["key"], field) {
            plan.blockers
                .push(format!("字段「{}」仍引用此字段", title(&f["key"])));
        }
    }
    for (k, v) in doc.as_object().ok_or(INVALID)? {
        if !matches!(k.as_str(), "views" | "keyValues") && mentions(v, field) {
            plan.blockers
                .push("其他配置仍引用此字段，请先解除依赖".into());
            break;
        }
    }
    if !plan.blockers.is_empty() {
        return Ok(());
    }
    fields::check(doc)?;
    for view in array(&doc["views"]) {
        if fields::checked_settings(doc, view)?
            .iter()
            .all(|v| v.hidden)
        {
            plan.blockers
                .push(format!("视图「{}」需要保留至少一个可见字段", title(view)));
        }
    }
    if !refresh.is_empty() {
        group_write::refresh(db, doc, &refresh)?;
    }
    Ok(())
}

// Changing Type alone is only lossless for an entirely empty ordinary
// field or two types that both use Value.MSelect. Never move a text payload
// into a typed slot or discard secondary choices, formats or calculated data.
fn convert(
    doc: &mut Value,
    index: usize,
    field: &str,
    into: &str,
    plan: &mut FieldPlan,
) -> Result<()> {
    let column = &doc["keyValues"][index];
    let key = &column["key"];
    let from = text(&key["type"]);
    let is_choice = |k: &str| matches!(k, "select" | "mSelect");
    if from == into || !fields::TYPES.contains(&from) || !fields::TYPES.contains(&into) {
        return Err(INVALID);
    }
    if key
        .as_object()
        .ok_or(INVALID)?
        .iter()
        .any(|(k, v)| match k.as_str() {
            "id" | "type" | "name" | "icon" | "desc" | "attributePanelVisibility" => !v.is_string(),
            "numberFormat" | "template" | "renderTemplate" | "dateFormat" => {
                !v.is_null() && v != ""
            }
            "options" => !v.is_null() && !v.is_array(),
            _ => true,
        })
    {
        plan.blockers
            .push("字段包含专用格式、公式或暂不支持的配置".into());
    }
    plan.cells = array(&column["values"]).len();
    plan.options = array(&key["options"]).len();
    if is_choice(from) && is_choice(into) {
        if array(&column["values"])
            .iter()
            .any(|cell| array(&cell["mSelect"]).len() > 1)
        {
            plan.blockers
                .push("存在同时选择多个选项的记录，请先手动调整".into());
        }
    } else if plan.cells > 0 || plan.options > 0 {
        plan.blockers
            .push("此类型转换要求字段没有任何已存单元格和选项".into());
    }
    plan.blockers
        .extend(formula::removal_dependencies(doc, field));
    for f in array(&doc["keyValues"]) {
        if f["key"]["id"] != field && mentions(&f["key"], field) {
            plan.blockers
                .push(format!("字段「{}」引用此字段", title(&f["key"])));
        }
    }
    for (k, v) in doc.as_object().ok_or(INVALID)? {
        if !matches!(k.as_str(), "views" | "keyIDs" | "keyValues") && mentions(v, field) {
            plan.blockers
                .push("新增条目模板或其他配置仍引用此字段".into());
            break;
        }
    }
    for view in array(&doc["views"]) {
        let mut usage = view.clone();
        let mut linked = false;
        for (kind, key) in fields::LAYOUTS {
            for col in array(&view[kind][key]).iter().filter(|v| v["id"] == field) {
                linked = true;
                if !col["calc"].is_null() {
                    plan.blockers
                        .push(format!("视图「{}」包含列统计", title(view)));
                }
            }
            if !usage[kind][key].is_null() {
                remove_in(&mut usage[kind][key], "id", field)?;
            }
        }
        if mentions(&usage, field) {
            plan.blockers.push(format!(
                "视图「{}」包含筛选、排序、分组或其他依赖",
                title(view)
            ));
        } else if linked {
            plan.impacts
                .push(format!("视图「{}」保留列顺序与显示设置", title(view)));
        }
    }
    if plan.blockers.is_empty() {
        let column = &mut doc["keyValues"][index];
        column["key"]["type"] = json!(into);
        for cell in list_mut(column, "values")? {
            cell["type"] = json!(into);
        }
        fields::check(doc)?;
    }
    Ok(())
}

struct Merge<'a> {
    target: &'a str,
    field: &'a str,
    old: &'a str,
    into: &'a str,
    color: String,
    remove_old: bool,
}
impl Merge<'_> {
    fn cells(&mut self, column: &mut Value, plan: &mut FieldPlan) -> Result<()> {
        let def = options::describe(column).ok_or(INVALID)?;
        let clean = |s: &str| s.trim() == s && !s.is_empty() && !s.chars().any(char::is_control);
        if self.old == self.into || !clean(self.old) || !clean(self.into) {
            return Err(INVALID);
        }
        let old = def
            .options
            .iter()
            .position(|o| o.name == self.old)
            .ok_or(INVALID)?;
        let dest = def
            .options
            .iter()
            .find(|o| o.name == self.into)
            .ok_or(INVALID)?;
        self.color = dest.color.clone();
        if self.remove_old {
            column["key"]["options"]
                .as_array_mut()
                .ok_or(INVALID)?
                .remove(old);
            plan.options = 1;
        }
        for cell in list_mut(column, "values")? {
            if cell["mSelect"].is_null() {
                continue;
            }
            let items = cell["mSelect"].as_array_mut().ok_or(INVALID)?;
            let Some(position) = items.iter().position(|v| v["content"] == self.old) else {
                continue;
            };
            plan.cells += 1;
            if items.iter().any(|v| v["content"] == self.into) {
                if !option_refs::simple_selection(&items[position]) {
                    return Err(INVALID);
                }
                items.remove(position);
                plan.duplicates += 1;
            } else {
                let v = &mut items[position];
                v["content"] = json!(self.into);
                v["color"] = json!(self.color);
                v.as_object_mut().ok_or(INVALID)?.remove("resolvedColor");
            }
        }
        Ok(())
    }

    fn rewrite(&self, doc: &mut Value, source: bool, plan: &mut FieldPlan) -> Result<bool> {
        let before = doc.clone();
        let changed = option_refs::merge(
            doc,
            source,
            self.target,
            self.field,
            self.old,
            (self.into, &self.color),
        )?;
        if changed {
            let name = title(doc);
            for (a, b) in array(&before["keyValues"])
                .iter()
                .zip(array(&doc["keyValues"]))
            {
                if a["key"] != b["key"] {
                    plan.impacts.push(format!(
                        "数据库「{name}」更新「{}」的关联或汇总筛选",
                        title(&b["key"])
                    ));
                }
            }
            for (a, b) in array(&before["views"]).iter().zip(array(&doc["views"])) {
                if a != b {
                    plan.impacts
                        .push(format!("视图「{}」更新筛选或条件颜色", title(b)));
                }
            }
            for (a, b) in array(&before["newItemTemplates"])
                .iter()
                .zip(array(&doc["newItemTemplates"]))
            {
                if a != b {
                    plan.impacts
                        .push(format!("新增条目模板「{}」更新默认选项", title(b)));
                }
            }
        }
        Ok(changed)
    }
}

fn digest(
    hash: &mut Sha256,
    id: i64,
    revision: i64,
    doc: &Value,
    budget: &mut usize,
) -> Result<()> {
    let bytes = serde_json::to_vec(doc).map_err(|_| INVALID)?;
    *budget = budget.checked_sub(bytes.len()).ok_or(LARGE)?;
    hash.update(id.to_le_bytes());
    hash.update(revision.to_le_bytes());
    hash.update(Sha256::digest(bytes));
    Ok(())
}

impl Store {
    pub fn preview_field_change(
        &self,
        id: i64,
        revision: i64,
        request: FieldChange,
    ) -> Result<FieldPlan> {
        self.change_field(id, revision, request, None)
    }

    pub fn apply_field_change(
        &self,
        id: i64,
        revision: i64,
        request: FieldChange,
        token: [u8; 32],
    ) -> Result<FieldPlan> {
        self.change_field(id, revision, request, Some(token))
    }

    fn change_field(
        &self,
        id: i64,
        revision: i64,
        request: FieldChange,
        token: Option<[u8; 32]>,
    ) -> Result<FieldPlan> {
        let transaction = Transaction::new_unchecked(
            &self.0,
            if token.is_some() {
                TransactionBehavior::Immediate
            } else {
                TransactionBehavior::Deferred
            },
        )?;
        let plan = self.change_field_in_batch(id, revision, request, token)?;
        if token.is_some() {
            transaction.commit()?;
        }
        Ok(plan)
    }
    pub(super) fn renderer_change_field(
        &self,
        id: i64,
        revision: i64,
        request: FieldChange,
    ) -> Result<()> {
        debug_assert!(!self.0.is_autocommit());
        let plan = self.change_field_in_batch(id, revision, request.clone(), None)?;
        let token = plan
            .token
            .ok_or(crate::Error::Invalid("字段可能仍被引用，无法删除"))?;
        self.change_field_in_batch(id, revision, request, Some(token))?;
        Ok(())
    }

    fn change_field_in_batch(
        &self,
        id: i64,
        revision: i64,
        request: FieldChange,
        token: Option<[u8; 32]>,
    ) -> Result<FieldPlan> {
        let (workspace, mut doc) = self.field_source(id, revision)?;
        check_schema(&doc)?;
        let target = text(&doc["id"]).to_owned();
        let field = match &request {
            FieldChange::Merge { field, .. }
            | FieldChange::Delete { field }
            | FieldChange::Convert { field, .. } => field.as_str(),
        };
        let columns = array(&doc["keyValues"]);
        let index = columns
            .iter()
            .position(|f| f["key"]["id"] == field)
            .ok_or(INVALID)?;
        let primary = columns
            .iter()
            .find(|f| f["key"]["type"] == "block")
            .ok_or(INVALID)?;
        check_column(&columns[index], primary)?;
        let mut plan = FieldPlan {
            name: title(&columns[index]["key"]).into(),
            rows: array(&primary["values"]).len(),
            ..Default::default()
        };
        let mut hash = Sha256::new();
        hash.update(serde_json::to_vec(&(workspace, &request)).map_err(|_| INVALID)?);
        let mut budget = 64 * 1024 * 1024;
        digest(&mut hash, id, revision, &doc, &mut budget)?;
        let mut pending = Vec::new();
        let mut merge = match &request {
            FieldChange::Merge {
                old,
                into,
                remove_old,
                ..
            } => Some(Merge {
                target: &target,
                field,
                old,
                into,
                color: String::new(),
                remove_old: *remove_old,
            }),
            FieldChange::Delete { .. } | FieldChange::Convert { .. } => None,
        };
        if let Some(change) = &mut merge {
            for f in columns {
                if f["key"]["relation"]["avID"] == target {
                    relations::check_filter_pair(&doc, &f["key"], &doc)?;
                }
            }
            if mentions(&doc["automations"], field) {
                plan.blockers.push("自动化规则仍引用此字段".into());
            }
            change.cells(&mut doc["keyValues"][index], &mut plan)?;
            change.rewrite(&mut doc, true, &mut plan)?;
            let mut affected = HashSet::new();
            for view in array(&doc["views"]) {
                if view["group"]["field"] == field && (plan.cells > 0 || change.remove_old) {
                    plan.impacts
                        .push(format!("视图「{}」更新分组成员", title(view)));
                }
                if mentions(super::filter::rules(view), field) {
                    affected.insert(text(&view["id"]).to_owned());
                }
            }
            if plan.cells > 0 || change.remove_old || !affected.is_empty() {
                group_write::option_changed(
                    &self.0,
                    &mut doc,
                    field,
                    change.remove_old.then_some(change.old),
                    None,
                    &affected,
                )?;
            }
        } else if let FieldChange::Convert { into, .. } = &request {
            convert(&mut doc, index, field, into, &mut plan)?;
        } else {
            drop_field(&self.0, &mut doc, index, field, &mut plan)?;
        }
        for (peer, key) in self.option_sources(workspace, id, &target, true)? {
            let (_, version, mut related) = self.av(peer).map_err(|_| RELATED)?;
            let mut linked = false;
            for f in array(&related["keyValues"]) {
                let k = &f["key"];
                if k["relation"]["avID"] == target {
                    linked = true;
                    if merge.is_some() {
                        relations::check_filter_pair(&related, k, &doc)?;
                    }
                }
            }
            if !linked {
                if mentions(&related, &target) && mentions(&related, field) {
                    return Err(RELATED);
                }
                continue;
            }
            if related["id"] != key || self.linked_file(workspace, &key)? != Some(peer) {
                return Err(RELATED);
            }
            check_schema(&related)?;
            digest(&mut hash, peer, version, &related, &mut budget)?;
            if let Some(change) = &merge {
                if change.rewrite(&mut related, false, &mut plan)? {
                    pending.push((peer, version, related));
                }
            } else if mentions(&related, field) {
                plan.blockers.push(format!(
                    "数据库「{}」仍有关联、汇总或其他配置引用此字段",
                    title(&related)
                ));
            }
        }
        if merge.is_some() && plan.cells + plan.options == 0 && plan.impacts.is_empty() {
            plan.blockers.push("原选项没有可转移的选择或引用".into());
        }
        if plan.blockers.is_empty() {
            plan.token = Some(hash.finalize().into());
        }
        if let Some(expected) = token {
            if plan.token != Some(expected) {
                return Err(Error::Conflict);
            }
            for (file, version, peer) in pending {
                self.write_table(file, version, &peer)?;
            }
            self.write_table(id, revision, &doc)?;
        }
        Ok(plan)
    }
}
