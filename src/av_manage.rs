//! Native layout operations. A copy made through a block freezes the other
//! mirrors' visible sets. Removal repairs defaults and restricted lists in
//! the same transaction as the AV, after checking the preview again.
use super::{
    array,
    block_view::{self, DatabaseView, VIEW, VISIBLE},
    blocks, checked_name, fields, text, writable_view_index,
};
use crate::{Draft, Error, Result, Store};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

const BAD: Error = Error::Invalid("视图、镜像或数据库配置不完整，未作修改");
const LINKED: Error = Error::Invalid("其他配置仍引用此视图，请先解除关联或更改依赖");
const INACTIVE: Error =
    Error::Invalid("有需要更新的数据库块位于已关闭笔记本或回收站，请先打开或还原");

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ViewContext {
    pub note: i64,
    pub revision: i64,
    pub block: String,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ViewAction {
    Duplicate { name: String },
    Move { after: Option<String> },
    Rename { name: String },
    Delete,
}
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ViewChange {
    pub view: String,
    pub action: ViewAction,
    pub context: Option<ViewContext>,
}
#[derive(Debug, Serialize)]
pub struct ViewImpact {
    pub note: i64,
    pub title: String,
    pub revision: i64,
    pub blocks: usize,
}
#[derive(Debug, Serialize)]
pub struct ViewPlan {
    pub token: [u8; 32],
    pub name: String,
    pub layout: String,
    pub rows: usize,
    pub remaining: usize,
    pub mirrors: usize,
    pub impacts: Vec<ViewImpact>,
    pub next: String,
    pub next_layout: String,
    pub mapping: Option<DatabaseView>,
}

const LAYOUTS: [&str; 5] = ["table", "gallery", "list", "kanban", "calendar"];
fn duplicate(db: &Connection, doc: &Value, index: usize, name: &str) -> Result<Value> {
    if array(&doc["views"]).len() >= 1024 {
        return Err(Error::Invalid("此数据库已达到可复制的视图数量上限"));
    }
    let stamp = blocks::stamp(db)?;
    let mut used = HashSet::new();
    for source in array(&doc["views"]) {
        for node in std::iter::once(source).chain(array(&source["groups"])) {
            used.insert(text(&node["id"]).to_owned());
            for layout in LAYOUTS {
                used.insert(text(&node[layout]["id"]).to_owned());
            }
        }
    }
    let mut fresh = || {
        let id = blocks::new_id(db, &stamp)?;
        if !used.insert(id.clone()) {
            return Err(BAD);
        }
        Ok(id)
    };
    let mut copy = doc["views"][index].clone();
    copy["name"] = json!(checked_name(name)?);
    let mut regenerate = |node: &mut Value| -> Result<()> {
        if !fields::canonical(
            node,
            &[
                "id", "groups", "table", "calendar", "gallery", "kanban", "list",
            ],
        ) {
            return Err(BAD);
        }
        node["id"] = json!(fresh()?);
        for layout in LAYOUTS {
            if let Some(value) = node.get_mut(layout).filter(|v| !v.is_null()) {
                if !fields::canonical(value, &["id"]) {
                    return Err(BAD);
                }
                value["id"] = json!(fresh()?);
            }
        }
        Ok(())
    };
    regenerate(&mut copy)?;
    if !copy["groups"].is_null() {
        for group in copy["groups"].as_array_mut().ok_or(BAD)? {
            if !group["groups"].is_null() && !group["groups"].as_array().is_some_and(Vec::is_empty)
            {
                return Err(BAD);
            }
            regenerate(group)?;
        }
    }
    Ok(copy)
}

// Includes relation.detailView.viewID, saved rules and future references.
// Never silently replace a referenced ID with a similarly named view.
fn references(value: &Value, id: &str) -> bool {
    let matches = |s: &str| s == id || id.len() >= 14 && s.contains(id);
    match value {
        Value::String(s) => matches(s),
        Value::Object(map) => map.iter().any(|(key, v)| matches(key) || references(v, id)),
        Value::Array(items) => items.iter().any(|v| references(v, id)),
        _ => false,
    }
}
pub(super) fn guard_delete(
    db: &Connection,
    workspace: i64,
    file: i64,
    doc: &Value,
    id: &str,
) -> Result<()> {
    if references(doc, id) {
        return Err(LINKED);
    }
    // Include closed notebooks as well. Never expose their titles/content.
    let mut stmt=db.prepare("SELECT coalesce(edited,data) FROM resources r WHERE workspace=?1
        AND id<>?2 AND (path GLOB 'storage/av/*.json' OR
          (path GLOB '*/storage/av/*.json' AND EXISTS(SELECT 1 FROM main.books b
           WHERE b.workspace=r.workspace AND instr(r.path,b.source_path||'/storage/av/')=1)))
        AND (instr(coalesce(edited,data),cast(?3 AS blob))>0 OR instr(coalesce(edited,data),x'5c75')>0)")?;
    let mut rows = stmt.query(params![workspace, file, id])?;
    while let Some(row) = rows.next()? {
        let raw = std::str::from_utf8(row.get_ref(0)?.as_blob().map_err(|_| BAD)?)
            .map_err(|_| BAD)?
            .trim_start_matches('\u{feff}');
        crate::unique_json::check(raw)?;
        let av: Value = serde_json::from_str(raw).map_err(|_| BAD)?;
        if references(&av, id) {
            return Err(LINKED);
        }
    }
    Ok(())
}

fn normalize(views: &[Value], raw: &str) -> String {
    let ids: HashSet<_> = raw.split(',').map(str::trim).collect();
    let visible: Vec<_> = views
        .iter()
        .map(|v| text(&v["id"]))
        .filter(|v| raw.trim().is_empty() || ids.contains(v))
        .collect();
    if visible.is_empty() {
        text(&views[0]["id"]).to_string()
    } else {
        visible.join(",")
    }
}

fn addresses<'a>(root: &'a mut Value, key: &str) -> Result<Vec<&'a mut Value>> {
    let mut stack = vec![(root, false)];
    let mut found = vec![];
    let mut ids = HashMap::new();
    while let Some((node, protected)) = stack.pop() {
        let protected = protected
            || node.get("TableCellRich").is_some()
            || node["Properties"]["custom-sy-table-rich"] == "1";
        let id = text(&node["ID"]);
        if !id.is_empty() {
            *ids.entry(id.to_string()).or_insert(0usize) += 1;
        }
        if node["Type"] == "NodeAttributeView" && node["AttributeViewID"] == key {
            block_view::validate_node(node, id, protected)?;
            if !node["Properties"].is_null()
                && !fields::canonical(&node["Properties"], &["id", VIEW, VISIBLE])
                || !fields::canonical(
                    node,
                    &["ID", "Properties", "AttributeViewID", "AttributeViewType"],
                )
            {
                return Err(BAD);
            }
            found.push(node);
        } else if let Some(Value::Array(children)) = node.get_mut("Children") {
            stack.extend(children.iter_mut().map(|child| (child, protected)));
        }
    }
    if found.iter().any(|n| ids.get(text(&n["ID"])) != Some(&1)) {
        return Err(BAD);
    }
    Ok(found)
}

struct Mirrors<'a> {
    store: &'a Store,
    file: i64,
    doc: &'a Value,
    request: &'a ViewChange,
    stamp: String,
    apply: bool,
}

impl Mirrors<'_> {
    fn patch(&self, node: &mut Value, owner: bool) -> Result<bool> {
        let views = array(&self.doc["views"]);
        let raw = text(&node["Properties"][VISIBLE]);
        let current = text(&node["Properties"][VIEW]);
        let mut changed = false;
        match &self.request.action {
            ViewAction::Duplicate { .. } if self.request.context.is_some() => {
                let before = &views[..views.len() - 1];
                if owner {
                    let new = &views[views.len() - 1];
                    node["Properties"][VISIBLE] =
                        json!(format!("{},{}", normalize(before, raw), text(&new["id"])));
                    node["Properties"][VIEW] = new["id"].clone();
                    node["AttributeViewType"] = new["type"].clone();
                    changed = true;
                } else if raw.is_empty() {
                    node["Properties"][VISIBLE] = json!(normalize(before, ""));
                    changed = true;
                }
            }
            ViewAction::Delete => {
                let visible = normalize(views, raw);
                let replace = current == self.request.view;
                if !raw.is_empty() && raw != visible {
                    node["Properties"][VISIBLE] = json!(visible);
                    changed = true;
                }
                if replace {
                    let first = visible.split(',').next().ok_or(BAD)?;
                    let fallback = views.iter().find(|v| v["id"] == first).ok_or(BAD)?;
                    node["Properties"][VIEW] = json!(first);
                    node["AttributeViewType"] = fallback["type"].clone();
                    changed = true;
                }
            }
            _ => (),
        }
        if changed {
            blocks::touch(node, &self.stamp)?;
        }
        Ok(changed)
    }

    fn visit(&self, workspace: i64, plan: &mut ViewPlan, hash: &mut Sha256) -> Result<Vec<String>> {
        let mut pending = Vec::new();
        let mut budget = 64usize * 1024 * 1024;
        let key = text(&self.doc["id"]);
        let mut q = self.store.0.prepare(
            "SELECT n.id,n.revision,n.title,n.structure,
            n.trash OR coalesce(f.trashed,0) OR coalesce(f.closed,0)
            FROM main.notes n JOIN main.books b ON b.id=n.book LEFT JOIN book_flags f ON f.book=b.id
            WHERE b.workspace=?1 AND n.structure IS NOT NULL
            AND (instr(n.structure,?2)>0 OR instr(n.structure,'\\u')>0)
            AND EXISTS(SELECT 1 FROM resources r WHERE r.id=?3 AND
                (r.path=?4 OR r.path=b.source_path||'/'||?4))
            ORDER BY n.id",
        )?;
        let mut rows = q.query(params![
            workspace,
            key,
            self.file,
            format!("storage/av/{key}.json")
        ])?;
        while let Some(row) = rows.next()? {
            let raw: String = row.get(3)?;
            crate::unique_json::check(&raw)?;
            let mut root: Value =
                serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| BAD)?;
            let ids = addresses(&mut root, key)?;
            if ids.is_empty() {
                continue;
            }
            let note: i64 = row.get(0)?;
            let revision: i64 = row.get(1)?;
            let inactive: bool = row.get(4)?;
            hash.update(note.to_le_bytes());
            hash.update(revision.to_le_bytes());
            hash.update([inactive as u8]);
            hash.update(Sha256::digest(raw.as_bytes()));
            let mut count = 0;
            for node in ids {
                plan.mirrors += 1;
                let block = text(&node["ID"]);
                let owner = self
                    .request
                    .context
                    .as_ref()
                    .is_some_and(|c| c.note == note && c.block == block);
                if owner
                    && (inactive
                        || self
                            .request
                            .context
                            .as_ref()
                            .is_none_or(|c| c.revision != revision))
                {
                    return Err(Error::Conflict);
                }
                if self.patch(node, owner)? {
                    if inactive {
                        return Err(INACTIVE);
                    }
                    count += 1;
                }
                if owner {
                    let mapped = block_view::resolve(self.file, self.doc, node, None)?;
                    if matches!(self.request.action, ViewAction::Delete) {
                        plan.next = mapped.view.clone();
                        plan.next_layout = mapped.layout.clone();
                    }
                    plan.mapping = Some(mapped);
                }
            }
            if count > 0 {
                blocks::touch(&mut root, &self.stamp)?;
                let changed = root.to_string();
                budget = budget
                    .checked_sub(changed.len())
                    .ok_or(Error::Invalid("受影响文档总大小超出 64 MiB"))?;
                crate::siyuan::parse(&changed)?;
                plan.impacts.push(ViewImpact {
                    note,
                    title: row.get(2)?,
                    blocks: count,
                    revision,
                });
                if self.apply {
                    pending.push(changed);
                }
            }
        }
        if self.request.context.is_some() && plan.mapping.is_none() {
            return Err(Error::Conflict);
        }
        Ok(pending)
    }
}

impl Store {
    pub fn preview_view_change(
        &self,
        id: i64,
        revision: i64,
        request: ViewChange,
    ) -> Result<ViewPlan> {
        self.change_view(id, revision, request, None)
    }
    pub fn apply_view_change(
        &self,
        id: i64,
        revision: i64,
        request: ViewChange,
        token: [u8; 32],
    ) -> Result<ViewPlan> {
        self.change_view(id, revision, request, Some(token))
    }
    fn change_view(
        &self,
        id: i64,
        revision: i64,
        request: ViewChange,
        token: Option<[u8; 32]>,
    ) -> Result<ViewPlan> {
        let apply = token.is_some();
        let tx = Transaction::new_unchecked(
            &self.0,
            if apply {
                TransactionBehavior::Immediate
            } else {
                TransactionBehavior::Deferred
            },
        )?;
        let (workspace, mut doc) = self.field_source(id, revision)?;
        fields::check(&doc)?;
        if !array(&doc["views"]).iter().all(|v| {
            block_view::openable(v)
                && block_view::safe_key(text(&v["id"]))
                && fields::canonical(v, &["id", "name", "type"])
        }) {
            return Err(BAD);
        }
        let mut hash = Sha256::new();
        hash.update(
            serde_json::to_vec(&(workspace, id, revision, &request, &doc)).map_err(|_| BAD)?,
        );
        let index = writable_view_index(&doc, &request.view)?;
        let source = &doc["views"][index];
        let mut plan = ViewPlan {
            name: text(&source["name"]).into(),
            layout: text(&source["type"]).into(),
            rows: array(&doc["keyValues"])
                .iter()
                .find(|f| f["key"]["type"] == "block")
                .map_or(0, |f| array(&f["values"]).len()),
            remaining: 0,
            mirrors: 0,
            impacts: vec![],
            token: [0; 32],
            mapping: None,
            next: request.view.clone(),
            next_layout: text(&source["type"]).into(),
        };
        let stamp = blocks::stamp(&tx)?;
        match &request.action {
            ViewAction::Duplicate { name } => {
                let copy = duplicate(&tx, &doc, index, name)?;
                plan.next = text(&copy["id"]).into();
                doc["views"].as_array_mut().ok_or(BAD)?.push(copy);
            }
            ViewAction::Rename { name } => {
                let name = checked_name(name)?;
                if plan.name == name {
                    return Err(Error::Invalid("请输入不同的视图名称"));
                }
                doc["views"][index]["name"] = json!(name);
            }
            ViewAction::Move { after } => {
                let views = doc["views"].as_array_mut().ok_or(BAD)?;
                let moving = views.remove(index);
                let at = match after {
                    Some(id) => views.iter().position(|v| v["id"] == *id).ok_or(BAD)? + 1,
                    None => 0,
                };
                if at == index {
                    return Err(Error::Invalid("视图位置没有变化"));
                }
                views.insert(at, moving);
            }
            ViewAction::Delete => {
                let views = doc["views"].as_array_mut().ok_or(BAD)?;
                if views.len() < 2 {
                    return Err(Error::Invalid("至少保留一个视图"));
                }
                views.remove(index);
                let next = &views[index.saturating_sub(1)];
                plan.next = text(&next["id"]).into();
                plan.next_layout = text(&next["type"]).into();
                guard_delete(&tx, workspace, id, &doc, &request.view)?;
            }
        }
        plan.remaining = array(&doc["views"]).len();
        let pending = Mirrors {
            store: self,
            file: id,
            doc: &doc,
            request: &request,
            stamp,
            apply,
        }
        .visit(workspace, &mut plan, &mut hash)?;
        plan.token = hash.finalize().into();
        if let Some(expected) = token {
            if plan.token != expected {
                return Err(Error::Conflict);
            }
            for (impact, raw) in plan.impacts.iter().zip(pending) {
                let prior = self.get(impact.note)?;
                self.write_revision(
                    impact.note,
                    impact.revision,
                    Draft {
                        title: prior.title,
                        body: prior.body,
                    },
                    Some(raw),
                )?;
            }
            self.write_table(id, revision, &doc)?;
            tx.commit()?;
        }
        Ok(plan)
    }
}
