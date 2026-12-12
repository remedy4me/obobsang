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
    views: HashMap<String, Av>,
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
            views: HashMap::new(),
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
        self.0.entry(session.to_owned()).or_insert(snapshot);
        Ok(page)
    }

    pub fn verify_open(&self, store: &Store, session: &str, root: &str) -> Result<()> {
        let view = self.0.get(session).filter(|e| e.root == root).ok_or(BAD)?;
        let note = store.get(view.note)?;
        if note.trash || note.revision != view.revision {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    /// Identity for the private desktop recovery journal. Never derive this
    /// from an operation's id or a renderer-supplied disk location.
    pub fn recovery_owner(&self, store: &Store, request: &Value) -> Result<(i64, &str)> {
        let editor = self.0.get(key(&request["session"])?).ok_or(BAD)?;
        store.renderer_recovery_title(editor.note, &editor.root)?;
        Ok((editor.note, &editor.root))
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
        if let Some(id) = av_in(body)? {
            return editor.apply_av(store, id, body);
        }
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
    /// A journal entry is visible only while its original document is
    /// visible. The notes view also excludes closed and hidden notebooks.
    pub fn renderer_recovery_title(&self, note: i64, root: &str) -> Result<String> {
        if !super::valid(root) {
            return Err(BAD);
        }
        let mut query = self.0.prepare_cached(
            "SELECT n.id,n.title FROM notes n JOIN source_blocks b ON b.note=n.id
             WHERE b.block=? AND n.trash=0 LIMIT 2",
        )?;
        let mut rows = query.query([root])?;
        let row = rows.next()?.ok_or(BAD)?;
        if row.get::<_, i64>(0)? != note {
            return Err(BAD);
        }
        let title = row.get(1)?;
        if rows.next()?.is_some() {
            return Err(BAD);
        }
        Ok(title)
    }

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

/// View choices are per editor and carrier. A read-only preview or a search
/// result never grants another tab permission to update the database.
#[derive(Debug, Clone)]
struct Av {
    revision: i64,
    carriers: HashMap<String, String>,
}

fn av_in(request: &Value) -> Result<Option<&str>> {
    let Some(txns) = request["transactions"].as_array() else {
        return Ok(None);
    };
    let mut av = None;
    for op in txns
        .iter()
        .filter_map(|t| t["doOperations"].as_array())
        .flatten()
    {
        let action = op["action"].as_str().unwrap_or_default();
        if !action.contains("AttrView") {
            continue;
        }
        let id = op[if action == "setAttrViewName" {
            "id"
        } else {
            "avID"
        }]
        .as_str()
        .filter(|s| super::valid(s))
        .ok_or(BAD)?;
        if av.is_some_and(|other| other != id) {
            return Err(BAD);
        }
        av = Some(id);
    }
    Ok(av)
}

impl Editors {
    /// Row previews follow the selected view of this editor and carrier.
    /// A preview does not open a view or move its revision.
    pub fn view_preview(&self, store: &Store, path: &str, body: &Value) -> Result<Value> {
        if !matches!(
            path,
            "/api/av/getAttributeViewRowSort" | "/api/av/getAttributeViewAddingBlockDefaultValues"
        ) {
            return Err(BAD);
        }
        let mut query = body.clone();
        let args = query.as_object_mut().ok_or(BAD)?;
        let session = args.remove("obobsangSession");
        let selected = session
            .as_ref()
            .and_then(Value::as_str)
            .and_then(|s| self.0.get(s))
            .and_then(|e| e.views.get(body["avID"].as_str()?))
            .and_then(|av| av.carriers.get(body["blockID"].as_str()?));
        if body["viewID"].as_str().unwrap_or_default().is_empty()
            && let Some(view) = selected.filter(|id| !id.is_empty())
        {
            query["viewID"] = view.clone().into();
        }
        Ok(store.api(path, &query))
    }

    /// Convert the renderer's separate grouping request to the same atomic
    /// transaction flow used by cell edits. No stored version comes from JS.
    pub fn group_request(&self, body: &Value) -> Result<(Value, Value)> {
        use serde_json::json;
        let session = key(&body["obobsangSession"])?;
        let av = body["avID"].as_str().ok_or(BAD)?;
        let carrier = body["blockID"].as_str().ok_or(BAD)?;
        let view = self
            .0
            .get(session)
            .and_then(|e| e.views.get(av))
            .and_then(|v| v.carriers.get(carrier))
            .ok_or(BAD)?;
        let data = body.get("group").ok_or(BAD)?;
        if !body["ignoreRows"].is_null() && !body["ignoreRows"].is_boolean() {
            return Err(BAD);
        }
        let write = json!({"reqId":1,"session":session,"transactions":[{"doOperations":[{
            "action":"setAttrViewGroup","avID":av,"blockID":carrier,"viewID":view,"data":data}]}]});
        let render = json!({"id":av,"blockID":carrier,"obobsangSession":session,"viewID":view,
            "ignoreRows":body["ignoreRows"].as_bool().unwrap_or(false)});
        Ok((write, render))
    }

    pub fn render_view(&mut self, store: &Store, body: &Value) -> Result<Value> {
        let Some(editor) = body["obobsangSession"]
            .as_str()
            .and_then(|id| self.0.get_mut(id))
        else {
            return Ok(store.renderer_av_render(body)?.0);
        };
        let block = body["blockID"].as_str().unwrap_or_default();
        let id = body["id"].as_str().filter(|s| super::valid(s)).ok_or(BAD)?;
        if !super::valid(block)||!store.0.prepare_cached(
            "SELECT 1 FROM source_blocks s JOIN notes n ON n.id=s.note WHERE s.block=? AND n.id=? AND n.revision=? AND n.trash=0")?
            .exists(rusqlite::params![block,editor.note,editor.revision])? {
            return Ok(store.renderer_av_render(body)?.0)
        }
        let mut query = body.clone();
        if body["viewID"].as_str().unwrap_or_default().is_empty()
            && let Some(selected) = editor.views.get(id).and_then(|av| av.carriers.get(block))
            && !selected.is_empty()
        {
            query["viewID"] = selected.clone().into();
        }
        let (envelope, version) = store.renderer_av_render(&query)?;
        if editor.views.len() >= 512 && !editor.views.contains_key(id) {
            return Err(BAD);
        }
        let state = editor.views.entry(id.to_owned()).or_insert_with(|| Av {
            revision: version,
            carriers: HashMap::new(),
        });
        if state.revision != version {
            return Err(Error::Conflict);
        }
        state.carriers.entry(block.to_owned()).or_default();
        Ok(envelope)
    }
}
impl Snapshot {
    fn apply_av(&mut self, store: &Store, id: &str, body: &Value) -> Result<Value> {
        let av = self.views.get_mut(id).ok_or(BAD)?;
        let mut next = av.clone();
        let mut request = body.clone();
        for txn in request["transactions"].as_array_mut().ok_or(BAD)? {
            for op in txn["doOperations"].as_array_mut().ok_or(BAD)? {
                let action = op["action"].as_str().ok_or(BAD)?;
                if action == "doUpdateUpdated" {
                    if !av.carriers.contains_key(op["id"].as_str().ok_or(BAD)?) {
                        return Err(BAD);
                    }
                    continue;
                }
                if !action.contains("AttrView") {
                    return Err(BAD);
                }
                let carrier = op["blockID"].as_str().unwrap_or_default();
                if !carrier.is_empty() {
                    let selected = next.carriers.get_mut(carrier).ok_or(BAD)?;
                    if action == "setAttrViewBlockView" {
                        *selected = op["id"]
                            .as_str()
                            .filter(|s| super::valid(s))
                            .ok_or(BAD)?
                            .to_owned();
                    } else if op["viewID"].as_str().unwrap_or_default().is_empty()
                        && !selected.is_empty()
                    {
                        op["viewID"] = selected.clone().into();
                    }
                }
            }
        }
        // Always validate the document carrying this AV in addition to its
        // resource revision. An external move or edit invalidates the view.
        let owner = store.get(self.note)?;
        if owner.trash || owner.revision != self.revision {
            return Err(Error::Conflict);
        }
        let (result, version) = store.renderer_av_transactions_for(id, &request, av.revision)?;
        next.revision = version;
        *av = next;
        Ok(result)
    }
}
