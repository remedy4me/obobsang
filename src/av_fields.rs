//! Field definitions are shared. Visibility and field order belong to a single
//! view. Keep the layout objects (width, pin, alignment, calc, extensions) intact.
#[path = "av_relation_index.rs"]
mod index;
use super::{CellEdit, Store, array, can_add_view, relations, rollup, text, writable_view_index};
use crate::{Error, Result, blocks};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const BAD: Error = Error::Invalid("数据库字段配置缺失、重复或不支持修改");
const TARGET: Error = Error::Invalid("关联目标不存在、重复或不在同一工作空间的共享存储中");
const MAX_FIELDS: usize = 1024;
pub(super) const TYPES: &[&str] = &[
    "text", "number", "checkbox", "url", "email", "phone", "date", "select", "mSelect",
];
pub(super) const LAYOUTS: [(&str, &str); 5] = [
    ("table", "columns"),
    ("gallery", "fields"),
    ("calendar", "columns"),
    ("list", "columns"),
    ("kanban", "fields"),
];

#[derive(Debug, Serialize)]
pub struct FieldSettings {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub hidden: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub id: String,
    pub name: String,
    pub hidden: bool,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum FieldEdit {
    Layout {
        fields: Vec<Placement>,
    },
    Create {
        kind: String,
        name: String,
    },
    Rollup {
        name: String,
        relation: String,
        column: String,
        operator: String,
        target_revision: i64,
    },
    Relation {
        name: String,
        target: String,
        target_revision: i64,
        back_name: Option<String>,
    },
}

#[derive(Debug, Serialize)]
pub struct TargetColumn {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub operators: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
pub struct Destination {
    pub id: String,
    pub name: String,
    pub revision: i64,
    pub columns: Vec<TargetColumn>,
}

// Go accepts case-insensitive JSON aliases. Only write canonical fields.
pub(super) fn canonical(node: &Value, keys: &[&str]) -> bool {
    node.as_object().is_some_and(|obj| {
        obj.keys()
            .all(|k| !keys.iter().any(|s| *s != k && k.eq_ignore_ascii_case(s)))
    })
}

pub(super) fn check(doc: &Value) -> Result<()> {
    let fields = array(&doc["keyValues"]);
    let rules = &doc["automations"]["rules"];
    if !can_add_view(doc)
        || fields.len() > MAX_FIELDS
        || text(&doc["id"]).is_empty()
        || !canonical(
            doc,
            &[
                "id",
                "spec",
                "keyValues",
                "keyIDs",
                "views",
                "automations",
                "subItems",
            ],
        )
        || !doc["subItems"].is_null()
            && (!canonical(&doc["subItems"], &["enabled"])
                || doc["subItems"].get("enabled").is_some_and(|v| v != false))
        || !doc["automations"].is_null() && !canonical(&doc["automations"], &["rules"])
        || !rules.is_null()
            && (!rules.is_array() || array(rules).iter().any(|r| r["enabled"] != false))
    {
        return Err(BAD);
    }
    let mut ids = HashSet::new();
    for f in fields {
        let key = &f["key"];
        if !canonical(f, &["key", "values"])
            || !canonical(key, &["id", "name", "type", "relation", "rollup"])
            || !key["relation"].is_null()
                && !canonical(&key["relation"], &["avID", "backKeyID", "isTwoWay"])
            || text(&key["type"]).is_empty()
            || key.get("name").is_some_and(|v| !v.is_string())
            || array(&f["values"]).iter().any(|v| v["type"] != key["type"])
        {
            return Err(BAD);
        }
        ids.insert(text(&key["id"]));
    }
    let mut seen = HashSet::new();
    if !doc["keyIDs"].is_null() {
        for id in doc["keyIDs"].as_array().ok_or(BAD)? {
            if !ids.contains(text(id)) || !seen.insert(text(id)) {
                return Err(BAD);
            }
        }
    }
    for view in array(&doc["views"]) {
        if !canonical(
            view,
            &[
                "id", "type", "table", "list", "gallery", "kanban", "calendar",
            ],
        ) || !LAYOUTS
            .iter()
            .any(|(name, _)| view["type"] == *name && view[*name].is_object())
        {
            return Err(BAD);
        }
        for (kind, key) in LAYOUTS {
            let layout = &view[kind];
            if layout.is_null() {
                continue;
            }
            if !canonical(layout, &[key, "wrapField"])
                || layout.get("wrapField").is_some_and(|v| !v.is_boolean())
            {
                return Err(BAD);
            }
            if layout[key].is_null() {
                continue;
            }
            seen.clear();
            for col in layout[key].as_array().ok_or(BAD)? {
                let id = text(&col["id"]);
                if !ids.contains(id)
                    || !seen.insert(id)
                    || !canonical(col, &["id", "hidden"])
                    || col.get("hidden").is_some_and(|v| !v.is_boolean())
                {
                    return Err(BAD);
                }
            }
        }
    }
    Ok(())
}

fn layout(view: &Value) -> (&'static str, &'static str) {
    match text(&view["type"]) {
        "gallery" => ("gallery", "fields"),
        "kanban" => ("kanban", "fields"),
        "calendar" => ("calendar", "columns"),
        _ => ("table", "columns"),
    }
}

pub(super) fn settings(doc: &Value, view: &Value) -> Result<Vec<FieldSettings>> {
    check(doc)?;
    checked_settings(doc, view)
}

pub(super) fn checked_settings(doc: &Value, view: &Value) -> Result<Vec<FieldSettings>> {
    let (kind, prop) = layout(view);
    let cols = array(&view[kind][prop]);
    let fields = array(&doc["keyValues"]);
    let mut keys: HashMap<_, _> = fields
        .iter()
        .map(|f| (text(&f["key"]["id"]), &f["key"]))
        .collect();
    let mut result = Vec::new();
    let mut push = |k: &Value, hidden| {
        result.push(FieldSettings {
            id: text(&k["id"]).into(),
            name: text(&k["name"]).into(),
            kind: text(&k["type"]).into(),
            hidden,
        })
    };
    for c in cols {
        push(keys.remove(text(&c["id"])).ok_or(BAD)?, c["hidden"] == true)
    }
    for field in fields {
        let key = &field["key"];
        if keys.contains_key(text(&key["id"])) {
            push(key, kind != "table" && !cols.is_empty())
        }
    }
    Ok(result)
}

fn base(id: &str, kind: &str, wrap: bool) -> Value {
    let mut c = json!({"id":id,"wrap":wrap,"hidden":matches!(kind,"calendar"|"list")});
    match kind {
        "gallery" | "kanban" => c["fullRow"] = json!(false),
        "table" | "calendar" | "list" => {
            c["pin"] = json!(false);
            c["width"] = json!("");
        }
        _ => {}
    }
    c
}

fn checked(name: &str) -> Result<&str> {
    if name.chars().any(char::is_control) || name.trim().is_empty() || name.len() > 4096 {
        return Err(Error::Invalid("请输入有效字段名称"));
    }
    Ok(name.trim())
}

pub(super) fn apply_layout(
    doc: &mut Value,
    view: usize,
    fields: Vec<Placement>,
    before: &[FieldSettings],
) -> Result<bool> {
    if fields.len() != before.len() || !fields.iter().any(|f| !f.hidden) {
        return Err(Error::Invalid("至少保留一个可见字段"));
    }
    let mut positions: HashMap<_, _> = array(&doc["keyValues"])
        .iter()
        .enumerate()
        .map(|(i, f)| (text(&f["key"]["id"]).to_owned(), i))
        .collect();
    let mut names = HashSet::new();
    let mut renamed = HashSet::new();
    super::formula::check_renames(doc, &fields)?;
    let doc_type_calendar = super::calendar_layout(&doc["views"][view]);
    for field in &fields {
        let i = positions.remove(&field.id).ok_or(BAD)?;
        let key = &mut doc["keyValues"][i]["key"];
        if doc_type_calendar && key["type"] == "block" && field.hidden {
            return Err(Error::Invalid("日历须保留主键字段"));
        }
        let old = text(&key["name"]);
        let name = if old != field.name {
            let new = checked(&field.name)?;
            if new != old {
                renamed.insert(new);
                key["name"] = json!(new);
            }
            new
        } else {
            &field.name
        };
        if !names.insert(name.trim()) && renamed.contains(name.trim()) {
            return Err(Error::Invalid("字段名已存在"));
        }
    }
    let moved = fields
        .iter()
        .zip(before)
        .any(|(a, b)| a.id != b.id || a.hidden != b.hidden);
    if !moved {
        return Ok(!renamed.is_empty());
    }
    let v = &mut doc["views"][view];
    let (kind, prop) = layout(v);
    let wrap = v[kind]["wrapField"] == true;
    let old = match v[kind][prop].take() {
        Value::Array(cols) => cols,
        Value::Null => vec![],
        _ => return Err(BAD),
    };
    let mut cols: HashMap<_, _> = old
        .into_iter()
        .map(|c| (text(&c["id"]).to_owned(), c))
        .collect();
    let mut output = vec![];
    for f in fields {
        let mut col = cols
            .remove(&f.id)
            .unwrap_or_else(|| base(&f.id, kind, wrap));
        if (col["hidden"] == true) != f.hidden {
            col["hidden"] = json!(f.hidden)
        }
        output.push(col);
    }
    v[kind][prop] = Value::Array(output);
    Ok(true)
}

pub(super) fn append(doc: &mut Value, key: Value, after: Option<&str>) -> Result<()> {
    let name = checked(text(&key["name"]))?;
    let id = text(&key["id"]);
    let keys = array(&doc["keyValues"]);
    if keys.len() >= MAX_FIELDS
        || keys
            .iter()
            .any(|v| v["key"]["id"] == id || text(&v["key"]["name"]).trim() == name)
    {
        return Err(Error::Invalid("字段名重复或字段数已达到上限"));
    }
    let ids: Vec<_> = keys
        .iter()
        .map(|f| text(&f["key"]["id"]).to_owned())
        .collect();
    for view in doc["views"].as_array_mut().ok_or(BAD)? {
        for (kind, prop) in LAYOUTS {
            if view[kind].is_null() {
                continue;
            }
            let layout = &mut view[kind];
            let wrap = layout["wrapField"] == true;
            if layout[prop].is_null() {
                layout[prop] = json!([])
            }
            let cols = layout[prop].as_array_mut().ok_or(BAD)?;
            // An empty layout implicitly displayed the existing fields.
            if cols.is_empty() && matches!(kind, "table" | "gallery" | "kanban" | "calendar") {
                cols.extend(ids.iter().map(|id| {
                    let mut previous = base(id, kind, wrap);
                    previous["hidden"] = json!(false);
                    previous
                }));
            }
            let index = after
                .and_then(|prev| cols.iter().position(|c| c["id"] == prev))
                .map_or(cols.len(), |i| i + 1);
            cols.insert(index, base(id, kind, wrap));
        }
    }
    // AddAttributeViewKey leaves the independent global keyIDs order alone.
    doc["keyValues"]
        .as_array_mut()
        .ok_or(BAD)?
        .push(json!({"key":key}));
    Ok(())
}

// Newly added columns are hidden on every calendar except the one that
// initiated the edit. Other layouts keep the native defaults.
pub(super) fn reveal_calendar_column(view: &mut Value, field: &str) -> Result<()> {
    if super::calendar_layout(view) {
        let col = view["calendar"]["columns"]
            .as_array_mut()
            .ok_or(BAD)?
            .iter_mut()
            .find(|c| c["id"] == field)
            .ok_or(BAD)?;
        col["hidden"] = json!(false);
    }
    Ok(())
}

pub(super) fn key(id: &str, name: &str, kind: &str) -> Result<Value> {
    Ok(
        json!({"id":id,"type":kind,"name":checked(name)?,"icon":"","desc":"","numberFormat":"","template":""}),
    )
}

fn relation_key(id: &str, name: &str, target: &str, back: Option<&str>) -> Result<Value> {
    let mut k = key(id, name, "relation")?;
    k["relation"] =
        json!({"avID":target,"isTwoWay":back.is_some(),"backKeyID":back.unwrap_or_default()});
    Ok(k)
}

pub(super) fn checkbox_editable(cell: &Value) -> bool {
    cell["checkbox"]["checked"].is_boolean()
        && canonical(
            cell,
            &["id", "keyID", "type", "blockID", "checkbox", "updatedAt"],
        )
        && canonical(&cell["checkbox"], &["checked"])
        && cell["isDetached"] != true
}

// Plain fields start without values. Create a cell only when the user actually
// supplies one, otherwise Count values and rollup filters would see extra rows.
pub(super) fn sparse_fields(doc: &Value) -> HashSet<&str> {
    if !can_add_view(doc) || !canonical(doc, &["keyValues", "views", "spec"]) {
        return HashSet::new();
    }
    array(&doc["keyValues"])
        .iter()
        .filter(|f| canonical(f, &["key", "values"]))
        .map(|f| &f["key"])
        .filter(|k| {
            matches!(
                text(&k["type"]),
                "text" | "number" | "url" | "email" | "phone" | "checkbox"
            ) && canonical(
                k,
                &["id", "type", "template", "renderTemplate", "numberFormat"],
            ) && k.get("renderTemplate").is_none_or(|v| v == "")
                && k.get("template").is_none_or(|v| v == "")
                && k.get("numberFormat").is_none_or(Value::is_string)
        })
        .map(|k| text(&k["id"]))
        .collect()
}

pub(super) fn insert_missing(
    db: &Connection,
    doc: &mut Value,
    edits: &[CellEdit],
    now: i64,
) -> Result<()> {
    let eligible = sparse_fields(doc);
    let keys = array(&doc["keyValues"]);
    let mut grouped = HashMap::<_, Vec<_>>::new();
    for e in edits {
        if eligible.contains(e.column.as_str()) {
            grouped
                .entry(e.column.as_str())
                .or_default()
                .push(e.row.as_str());
        }
    }
    if grouped.is_empty() {
        return Ok(());
    }
    let primary = keys
        .iter()
        .find(|f| f["key"]["type"] == "block")
        .ok_or(BAD)?;
    let rows: HashSet<_> = array(&primary["values"])
        .iter()
        .filter(|v| v["type"] == "block" && v["block"].is_object())
        .map(|v| text(&v["blockID"]).to_owned())
        .collect();
    let stamp = blocks::stamp(db)?;
    for field in doc["keyValues"].as_array_mut().ok_or(BAD)? {
        let key = &field["key"];
        let id = text(&key["id"]);
        let Some(requested) = grouped.get(id) else {
            continue;
        };
        let kind = text(&key["type"]);
        let existing: HashSet<_> = array(&field["values"])
            .iter()
            .map(|v| text(&v["blockID"]))
            .collect();
        let mut used = HashSet::new();
        let mut added = vec![];
        for row in requested {
            if !rows.contains(*row) {
                return Err(BAD);
            }
            if existing.contains(*row) {
                continue;
            }
            let payload = match kind {
                "number" => {
                    json!({"content":0,"isNotEmpty":false,"formattedContent":"","format":text(&key["numberFormat"])})
                }
                "checkbox" => json!({"checked":false}),
                _ => json!({"content":""}),
            };
            if added.is_empty() {
                used.extend(
                    array(&field["values"])
                        .iter()
                        .map(|v| text(&v["id"]).to_owned()),
                );
            }
            let mut cell_id = blocks::new_id(db, &stamp)?;
            while !used.insert(cell_id.clone()) {
                cell_id = blocks::new_id(db, &stamp)?;
            }
            added.push(json!({"id":cell_id,"keyID":id,"type":kind,"blockID":row,
                    "createdAt":now,"updatedAt":now,(kind):payload}));
        }
        if !added.is_empty() {
            if field["values"].is_null() {
                field["values"] = json!([])
            }
            field["values"].as_array_mut().ok_or(BAD)?.extend(added);
        }
    }
    Ok(())
}

impl Store {
    pub(super) fn field_source(&self, id: i64, revision: i64) -> Result<(i64, Value)> {
        let (workspace, current, doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        if self.linked_file(workspace, text(&doc["id"]))? != Some(id) {
            return Err(BAD);
        }
        Ok((workspace, doc))
    }
    fn shared_av(&self, workspace: i64, id: i64, name: &str) -> Result<()> {
        let shared: bool = self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM resources r JOIN workspace_origins w ON w.workspace=r.workspace
                WHERE r.id=? AND r.workspace=? AND r.path=? AND w.full_import=1)",
            params![id,workspace,format!("storage/av/{name}.json")], |r|r.get(0))?;
        if !shared {
            return Err(TARGET);
        }
        Ok(())
    }

    /// Resolve rollup columns on demand, including fields hidden in every
    /// target layout. Never take a resource ID or storage path from the UI.
    pub fn field_targets(
        &self,
        id: i64,
        revision: i64,
        relation: Option<&str>,
    ) -> Result<Vec<Destination>> {
        let _tx = self.0.unchecked_transaction()?;
        let (workspace, doc) = self.field_source(id, revision)?;
        check(&doc)?;
        if let Some(relation) = relation {
            let key = &array(&doc["keyValues"])
                .iter()
                .find(|f| f["key"]["id"] == relation)
                .ok_or(BAD)?["key"];
            let target = text(&key["relation"]["avID"]);
            let file = self.linked_file(workspace, target)?.ok_or(TARGET)?;
            let (_, rev, dest) = self.av(file)?;
            check(&dest)?;
            relations::check_pair(&doc, key, &dest)?;
            let columns = array(&dest["keyValues"])
                .iter()
                .filter_map(|f| {
                    let k = &f["key"];
                    let kind = text(&k["type"]);
                    let ops = rollup::operators(kind);
                    if ops.is_empty() || kind == "date" && !super::date::supported_format(k) {
                        return None;
                    }
                    Some(TargetColumn {
                        id: text(&k["id"]).into(),
                        name: text(&k["name"]).into(),
                        kind: kind.into(),
                        operators: ops,
                    })
                })
                .collect();
            return Ok(vec![Destination {
                id: target.into(),
                name: text(&dest["name"]).into(),
                revision: rev,
                columns,
            }]);
        }
        self.shared_av(workspace, id, text(&doc["id"]))?;
        let mut stmt = self.0.prepare(
            "WITH files AS (
            SELECT path,revision,CAST(coalesce(edited,data) AS TEXT) AS doc FROM resources
            WHERE workspace=? AND path GLOB 'storage/av/*.json'
            AND instr(substr(path,12),'/')=0)
            SELECT path,revision,CASE WHEN json_valid(doc) THEN json_extract(doc,'$.id') END,
                CASE WHEN json_valid(doc) THEN json_extract(doc,'$.name') END
            FROM files ORDER BY path",
        )?;
        let mut rows = stmt.query([workspace])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let (Ok(name), Ok(av)) = (r.get::<_, Option<String>>(3), r.get::<_, String>(2)) else {
                continue;
            };
            if av.is_empty()
                || r.get::<_, String>(0)? != format!("storage/av/{av}.json")
                || self.linked_file(workspace, &av)?.is_none()
            {
                continue;
            }
            out.push(Destination {
                id: av,
                name: name.unwrap_or_default(),
                revision: r.get(1)?,
                columns: vec![],
            });
        }
        Ok(out)
    }

    /// A two-way relation changes two AVs and their shared MessagePack
    /// reverse index. All three writes share a single immediate transaction.
    pub fn edit_table_fields(
        &self,
        id: i64,
        revision: i64,
        view: &str,
        edit: FieldEdit,
    ) -> Result<Option<String>> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let (workspace, mut doc) = self.field_source(id, revision)?;
        let source = text(&doc["id"]).to_owned();
        let current = writable_view_index(&doc, view)?;
        let before = settings(&doc, &doc["views"][current])?;
        let last = before.last().map(|f| f.id.as_str());
        let stamp = blocks::stamp(&tx)?;
        let new = blocks::new_id(&tx, &stamp)?;
        let created = match edit {
            FieldEdit::Layout { fields } => {
                if !apply_layout(&mut doc, current, fields, &before)? {
                    return Ok(None);
                }
                None
            }
            FieldEdit::Create { kind, name } => {
                if !TYPES.contains(&kind.as_str()) {
                    return Err(BAD);
                }
                append(&mut doc, key(&new, &name, &kind)?, last)?;
                Some(new)
            }
            FieldEdit::Rollup {
                name,
                relation,
                column,
                operator,
                target_revision,
            } => {
                let mut field = key(&new, &name, "rollup")?;
                field["rollup"] = json!({"relationKeyID":relation,"keyID":column,"calc":{"operator":operator,"result":null}});
                append(&mut doc, field, last)?;
                let item = array(&doc["keyValues"]).last().ok_or(BAD)?;
                let info = self
                    .view_links(workspace, id, &doc, &[item])?
                    .settings(&new)
                    .ok_or(BAD)?;
                if info.target_revision != target_revision {
                    return Err(Error::Conflict);
                }
                Some(new)
            }
            FieldEdit::Relation {
                name,
                target,
                target_revision,
                back_name,
            } => {
                self.shared_av(workspace, id, &source)?;
                let file = self.linked_file(workspace, &target)?.ok_or(TARGET)?;
                self.shared_av(workspace, file, &target)?;
                let back = back_name
                    .as_ref()
                    .map(|_| blocks::new_id(&tx, &stamp))
                    .transpose()?;
                let field = relation_key(&new, &name, &target, back.as_deref())?;
                let reverse = match (&back, back_name) {
                    (Some(k), Some(name)) => Some(relation_key(k, &name, &source, Some(&new))?),
                    _ => None,
                };
                append(&mut doc, field.clone(), last)?;
                if file == id {
                    if target_revision != revision {
                        return Err(Error::Conflict);
                    }
                    if let Some(reverse) = reverse {
                        append(&mut doc, reverse, None)?;
                    }
                    relations::check_pair(&doc, &field, &doc)?;
                } else {
                    let (_, rev, mut dest) = self.av(file)?;
                    if rev != target_revision {
                        return Err(Error::Conflict);
                    }
                    if dest["id"] != target {
                        return Err(TARGET);
                    }
                    check(&dest)?;
                    if let Some(reverse) = reverse {
                        append(&mut dest, reverse, None)?;
                        self.write_table(file, rev, &dest)?;
                    }
                    relations::check_pair(&doc, &field, &dest)?;
                }
                index::update(&tx, workspace, &source, &target, back.is_some())?;
                Some(new)
            }
        };
        if let Some(field) = &created {
            reveal_calendar_column(&mut doc["views"][current], field)?;
        }
        check(&doc)?;
        self.write_table(id, revision, &doc)?;
        tx.commit()?;
        Ok(created)
    }
}
