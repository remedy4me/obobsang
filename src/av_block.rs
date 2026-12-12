//! SiYuan stores a layout choice on each node, even when multiple blocks use
//! the same AV. Editing it must not change the database or its other mirrors.
use super::{array, gallery_layout, table_layout, text};
use crate::{Draft, Error, Result, Store, blocks};
use rusqlite::params;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;

pub(super) const VIEW: &str = "custom-sy-av-view";
pub(super) const VISIBLE: &str = "custom-sy-av-visible-views";
const INVALID: Error = Error::Invalid("数据库块、视图或资源缺失或不唯一");

#[derive(Debug, Serialize)]
pub struct DatabaseView {
    pub file: i64,
    pub view: String,
    pub gallery: bool,
    pub layout: String,
    pub visible: Option<Vec<String>>,
    pub explicit: bool,
}

pub(super) fn safe_key(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(super) fn validate_node(node: &Value, block: &str, protected: bool) -> Result<()> {
    if !safe_key(block) || (!node["Properties"].is_null() && !node["Properties"].is_object()) {
        return Err(INVALID);
    }
    if protected
        || node["Type"] != "NodeAttributeView"
        || node["Properties"].get("id").is_some_and(|val| val != block)
        || node["Properties"].get(VIEW).is_some_and(|v| !v.is_string())
        || node["Properties"]
            .get(VISIBLE)
            .is_some_and(|v| !v.is_string())
        || !node["Children"].is_null() && !node["Children"].as_array().is_some_and(Vec::is_empty)
    {
        return Err(INVALID);
    }
    Ok(())
}

fn target<'a>(root: &'a mut Value, block: &str) -> Result<&'a mut Value> {
    if !safe_key(block) {
        return Err(INVALID);
    }
    let mut found = None;
    let mut stack = vec![(root, false)];
    while let Some((node, protected)) = stack.pop() {
        let protected = protected
            || node.get("TableCellRich").is_some()
            || node["Properties"]["custom-sy-table-rich"] == "1";
        if node["ID"] == block {
            if found.is_some() {
                return Err(INVALID);
            }
            validate_node(node, block, protected)?;
            found = Some(node);
            continue;
        }
        if let Some(Value::Array(children)) = node.get_mut("Children") {
            stack.extend(children.iter_mut().map(|child| (child, protected)));
        }
    }
    found.ok_or(INVALID)
}

pub(super) fn openable(view: &Value) -> bool {
    gallery_layout(view)
        || table_layout(view)
        || super::board_layout(view) && view["group"]["field"].is_string()
        || super::calendar_layout(view) && view["calendar"]["settings"].is_object()
}

pub(super) fn resolve(
    file: i64,
    doc: &Value,
    node: &Value,
    requested: Option<&str>,
) -> Result<DatabaseView> {
    let layouts = array(&doc["views"]);
    let mut ids = HashSet::new();
    for view in layouts {
        let key = text(&view["id"]);
        if !key.is_empty() && (!safe_key(key) || !ids.insert(key)) {
            return Err(INVALID);
        }
    }
    let first = layouts
        .iter()
        .find(|v| !text(&v["id"]).is_empty())
        .ok_or(INVALID)?;
    let current = text(&node["Properties"][VIEW]);
    let desired = requested.unwrap_or(current);
    let view = layouts
        .iter()
        .find(|v| !desired.is_empty() && v["id"] == desired);
    let view = if requested.is_some() {
        view.ok_or(INVALID)?
    } else {
        view.unwrap_or(first)
    };
    let gallery = gallery_layout(view);
    if !openable(view) {
        return Err(Error::Invalid(
            "此数据库块的视图布局暂不支持，请从资源列表打开其他视图",
        ));
    }
    let filter = text(&node["Properties"][VISIBLE]).trim();
    let visible = if filter.is_empty() {
        None
    } else {
        let allowed: HashSet<_> = filter
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let mut names: Vec<_> = layouts
            .iter()
            .map(|v| text(&v["id"]))
            .filter(|id| allowed.contains(id))
            .map(str::to_owned)
            .collect();
        if names.is_empty() {
            names.push(text(&first["id"]).into());
        }
        Some(names)
    };
    let key = text(&view["id"]);
    Ok(DatabaseView {
        file,
        view: key.into(),
        gallery,
        layout: text(&view["type"]).into(),
        visible,
        explicit: current == key && node["AttributeViewType"] == view["type"],
    })
}

impl Store {
    pub(super) fn block_file(&self, id: i64, key: &str) -> Result<i64> {
        if !safe_key(key) {
            return Err(INVALID);
        }
        // Scope lookups to this notebook and the common workspace storage.
        // Reject ambiguity instead of silently opening a sibling's database.
        let mut q = self.0.prepare(
            "SELECT r.id FROM notes n JOIN books b ON b.id=n.book
            JOIN resources r ON r.workspace=b.workspace
            WHERE n.id=?1 AND (r.path=?2 OR r.path=b.source_path||'/'||?2) LIMIT 2",
        )?;
        let mut files = q.query(params![id, format!("storage/av/{key}.json")])?;
        let file = files.next()?.ok_or(INVALID)?.get(0)?;
        if files.next()?.is_some() {
            return Err(INVALID);
        }
        Ok(file)
    }
    fn block_database(&self, id: i64, node: &Value) -> Result<(i64, i64, Value)> {
        let key = text(&node["AttributeViewID"]);
        let file = self.block_file(id, key)?;
        let (_, revision, doc) = self.av(file)?;
        if doc["id"] != key {
            return Err(INVALID);
        }
        Ok((file, revision, doc))
    }
    pub fn database_view(&self, id: i64, revision: i64, block: &str) -> Result<DatabaseView> {
        let _tx = self.0.unchecked_transaction()?;
        let mut doc = self.document(id, revision)?;
        let node = target(&mut doc, block)?;
        let (file, _, av) = self.block_database(id, node)?;
        resolve(file, &av, node, None)
    }

    pub fn set_database_view(
        &self,
        id: i64,
        revision: i64,
        block: &str,
        file: i64,
        file_revision: i64,
        view: &str,
    ) -> Result<i64> {
        let tx = self.0.unchecked_transaction()?;
        let mut root = self.document(id, revision)?;
        let node = target(&mut root, block)?;
        let (matched, current, av) = self.block_database(id, node)?;
        if matched != file || current != file_revision {
            return Err(Error::Conflict);
        }
        let choice = resolve(file, &av, node, Some(view))?;
        let note = self.get(id)?;
        if note.trash {
            return Err(Error::Conflict);
        }
        if choice.explicit {
            return Ok(revision);
        }
        let now = blocks::stamp(&self.0)?;
        blocks::touch(node, &now)?;
        node["AttributeViewType"] = json!(choice.layout);
        node["Properties"][VIEW] = json!(choice.view);
        blocks::touch(&mut root, &now)?;
        let next = self.write_revision(
            id,
            revision,
            Draft {
                title: note.title,
                body: note.body,
            },
            Some(root.to_string()),
        )?;
        tx.commit()?;
        Ok(next)
    }
}
