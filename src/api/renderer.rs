//! Keep editor views tied to the exact SQLite snapshot they read. A preview,
//! search or background getDoc must never advance another editor's revision.
use crate::{Error, Result, Store};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug)]
struct Snapshot {
    note: i64,
    revision: i64,
    root: String,
}

#[derive(Default)]
pub struct Editors(HashMap<String, Snapshot>);

const BAD: Error = Error::Invalid("编辑会话无效，请重新打开文档");
fn key(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|key| {
            (1..=96).contains(&key.len())
                && key
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        })
        .ok_or(BAD)
}
impl Editors {
    pub fn open(&mut self, store: &Store, body: &Value) -> Result<Value> {
        let session = key(&body["obobsangSession"])?;
        if self.0.len() >= 1024 && !self.0.contains_key(session) {
            return Err(Error::Invalid("打开的编辑窗口过多"));
        }
        let tx = store.0.unchecked_transaction()?;
        let page = super::page::query(&tx, body)?;
        let root = page["rootID"].as_str().ok_or(BAD)?;
        let mut rows=tx.prepare_cached("SELECT n.id,n.revision FROM source_blocks s JOIN notes n ON n.id=s.note WHERE s.block=? AND n.trash=0 LIMIT 2")?;
        let mut result = rows.query([root])?;
        let row = result.next()?.ok_or(BAD)?;
        let snapshot = Snapshot {
            note: row.get(0)?,
            revision: row.get(1)?,
            root: root.into(),
        };
        if result.next()?.is_some() {
            return Err(BAD);
        }
        if let Some(previous) = self.0.get(session)
            && (previous.note != snapshot.note
                || previous.root != snapshot.root
                || previous.revision != snapshot.revision)
        {
            return Err(Error::Conflict);
        }
        self.0.insert(session.to_owned(), snapshot);
        Ok(page)
    }

    pub fn close(&mut self, session: &str) {
        self.0.remove(session);
    }

    pub fn history(&mut self, store: &Store, path: &str, body: &Value) -> Result<Value> {
        let root = body["rootID"]
            .as_str()
            .filter(|id| super::valid(id))
            .ok_or(BAD)?;
        if path == "/api/transactions/undoState" && body["session"].is_null() {
            // Read-only previews have no open editing session.
            let Some(view) = self
                .0
                .values()
                .filter(|e| e.root == root)
                .max_by_key(|e| e.revision)
            else {
                return Ok(
                    serde_json::json!({"code":0,"msg":"","data":{"canUndo":false,"canRedo":false,"peekMutatedRootIDs":null}}),
                );
            };
            return Ok(store
                .renderer_history_for(view.note, path, body, view.revision)?
                .0);
        }
        let editor = self
            .0
            .get_mut(key(&body["session"])?)
            .filter(|e| e.root == root)
            .ok_or(BAD)?;
        let (result, next) =
            store.renderer_history_for(editor.note, path, body, editor.revision)?;
        editor.revision = next;
        Ok(result)
    }

    pub fn apply(&mut self, store: &Store, body: &Value) -> Result<Value> {
        let session = key(&body["session"])?;
        let editor = self.0.get_mut(session).ok_or(BAD)?;
        let (result, next) = store.renderer_transactions_for(editor.note, body, editor.revision)?;
        editor.revision = next;
        Ok(result)
    }
}

fn legacy(n: &Value) -> bool {
    use super::order::children;
    if n["Type"] == "NodeList" && n["Properties"]["custom-sy-list-mindmap"] == "1" {
        return true;
    }
    if n["Type"] == "NodeCodeBlock" && n["Properties"]["custom-sy-mindmap-code"] != "1" {
        let marker = children(n)
            .iter()
            .find(|c| c["Type"] == "NodeCodeBlockFenceInfoMarker");
        if [
            n.get("CodeBlockInfo"),
            marker.and_then(|v| v.get("CodeBlockInfo")),
            marker.and_then(|v| v.get("Data")),
        ]
        .into_iter()
        .flatten()
        .any(|v| v == "bWluZG1hcA==" || v == "mindmap")
        {
            return true;
        }
    }
    children(n).iter().any(legacy)
}
impl Store {
    /// Never mutate a document as a side effect of opening it. Recognise old
    /// diagrams and ask for a separate conversion instead of losing content.
    pub fn renderer_check_mindmaps(&self, body: &Value) -> Result<Value> {
        let id = body["id"]
            .as_str()
            .filter(|s| super::valid(s))
            .ok_or(super::INVALID_ID)?;
        let doc = super::load(&self.0, id)?.ok_or(super::NOT_FOUND)?;
        if doc.root["ID"] != id || body["notebook"] != doc.book {
            return Err(super::NOT_FOUND);
        }
        if legacy(&doc.root) {
            return Err(Error::Invalid("此文档含旧版思维导图，暂未转换，已保留原文"));
        }
        Ok(serde_json::json!({"blocks":[],"converted":0}))
    }
}
