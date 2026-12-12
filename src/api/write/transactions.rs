//! Protyle's renderer-only transaction bridge. Never registered in ROUTES.
//! A whole editor dispatch, including multiple queued transactions, is one
//! optimistic SQLite revision of one already open document.
use super::{
    BAD, DUPLICATE, NOT_FOUND, blocks, docs, keys, native, owner, raw_document, required_string,
};
use crate::{
    Error, Result, Store,
    api::order::{children, id, locate},
    block_dom,
    blocks::{self as edit, stamp, touch},
    rich_table, siyuan,
};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde_json::{Value, json};
use std::collections::HashSet;

use block_dom::read::renderer_image;
mod history;
mod movement;
mod table;
mod title;
mod tree;
const UNSUPPORTED: Error = Error::Invalid("不支持此编辑操作，请保留块属性和文档结构");
const MAX_OPERATIONS: usize = 256;
const MAX_BYTES: usize = 4 << 20;

fn optional<'a>(op: &'a Value, key: &str) -> Result<&'a str> {
    match op.get(key) {
        None | Some(Value::Null) => Ok(""),
        Some(Value::String(s)) if s.is_empty() => Ok(""),
        Some(Value::String(s)) => native(s),
        _ => Err(BAD),
    }
}

struct Operation<'a> {
    key: &'a str,
    action: &'a str,
    parent: &'a str,
    prev: &'a str,
    next: &'a str,
    node: Option<Value>,
    tail: Vec<Value>,
    response: Value,
}

impl<'a> Operation<'a> {
    fn parse(op: &'a Value) -> Result<Self> {
        let key = native(required_string(op, "id")?)?;
        let action = required_string(op, "action")?;
        let prev = optional(op, "previousID")?;
        let next = optional(op, "nextID")?;
        let parent = optional(op, "parentID")?;
        let mut response = blocks::transaction(
            action == "update",
            String::new(),
            key,
            parent,
            prev,
            next,
        )[0]["doOperations"][0]
            .take();
        // Also accept the Go kernel's exact zero-value fields when replayed.
        for (k, v) in op.as_object().ok_or(BAD)? {
            if !matches!(k.as_str(), "action" | "data" | "rootID" | "context")
                && response.get(k) != Some(v)
            {
                return Err(UNSUPPORTED);
            }
        }
        response["rootID"] = json!(optional(op, "rootID")?);
        response["action"] = json!(action);
        if !op["context"].is_null() {
            let ctx = op["context"].as_object().ok_or(BAD)?;
            for (k, v) in ctx {
                let v = v.as_str().ok_or(BAD)?;
                if !match k.as_str() {
                    "undoFocusId" | "undoFocusEndId" | "moveGroupID" => native(v).is_ok(),
                    "ignoreProcess" | "undoFocusCollapseToEnd" => matches!(v, "true" | "false"),
                    "undoFocusStartAtEnd" | "undoFocusIgnoreZWSP" => matches!(v, "true" | "false"),
                    "undoFocusIndex" | "undoFocusStart" | "undoFocusEnd" | "undoFocusEndIndex" => {
                        v.parse::<u32>().is_ok()
                    }
                    _ => false,
                } {
                    return Err(UNSUPPORTED);
                }
            }
            response["context"] = op["context"].clone();
        }
        let mut tail = vec![];
        let node = match action {
            "update" | "insert" => {
                let data = required_string(op, "data")?;
                let parsed = match block_dom::read::renderer_block(data) {
                    Ok(node) => node,
                    Err(_) if action == "insert" => {
                        let mut roots = block_dom::read::renderer_edit::forest(data)?.into_iter();
                        let first = roots.next().ok_or(BAD)?;
                        for n in roots {
                            docs::check_links(&n)?;
                            tail.push(n);
                        }
                        first
                    }
                    Err(e) => return Err(e),
                };
                if id(&parsed) != key {
                    return Err(BAD);
                }
                docs::check_links(&parsed)?;
                response["data"] = json!(data);
                Some(parsed)
            }
            "setAttrs" if op["data"].is_string() => {
                movement::fold_value(&op["data"])?;
                response["data"] = op["data"].clone();
                None
            }
            "delete" | "move" | "foldHeading" | "unfoldHeading" if op["data"].is_null() => {
                response["data"] = Value::Null;
                None
            }
            _ => return Err(UNSUPPORTED),
        };
        Ok(Self {
            key,
            action,
            prev,
            next,
            parent,
            node,
            tail,
            response,
        })
    }
    fn anchor(&self) -> Result<&str> {
        if self.action != "insert" {
            return Ok(self.key);
        }
        [self.prev, self.next, self.parent]
            .into_iter()
            .find(|id| !id.is_empty())
            .ok_or(BAD)
    }
}

fn protected(n: &Value) -> bool {
    n["Properties"]["custom-hidden"] == "true"
        || n["Generated"] == true
        || n["AutoGenerated"] == true
        || n.get("TableCellRich").is_some()
}

// Older SiYuan versions duplicated the info string and fence bytes on
// the outer node. Only synchronize mirrors whose prior values are known.
fn code_mirrors(old: &mut Value, incoming: &Value) -> Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let info = &incoming["Children"][1]["CodeBlockInfo"];
    if old.get("CodeBlockInfo").is_some() && old["Children"][1]["CodeBlockInfo"] != *info {
        if old["CodeBlockInfo"] != old["Children"][1]["CodeBlockInfo"] {
            return Err(UNSUPPORTED);
        }
        old["CodeBlockInfo"] = info.clone()
    }
    for (index, prop) in [(0, "CodeBlockOpenFence"), (3, "CodeBlockCloseFence")] {
        let previous = old["Children"][index]["Data"].as_str().unwrap_or_default();
        let fence = incoming["Children"][index]["Data"].as_str().ok_or(BAD)?;
        if previous.starts_with('~') || fence.len() <= previous.len() {
            continue;
        }
        if old.get(prop).is_some() {
            if old[prop] != STANDARD.encode(previous) {
                return Err(UNSUPPORTED);
            }
            old[prop] = json!(STANDARD.encode(fence))
        }
        if old.get("CodeBlockFenceLen").is_some() {
            if !old["CodeBlockFenceLen"].is_u64() {
                return Err(UNSUPPORTED);
            }
            old["CodeBlockFenceLen"] = json!(fence.len())
        }
    }
    Ok(())
}

fn update(old: &mut Value, mut incoming: Value, now: &str) -> Result<bool> {
    if protected(old) || old["Type"] != incoming["Type"] {
        return Err(UNSUPPORTED);
    }
    let before = block_dom::read::renderer_block(&renderer_image::render(old)?)?;
    // Compare the payload without a renderer timestamp. Only actual edits
    // update it. All other block properties must agree with the projection.
    let properties = incoming["Properties"].as_object_mut().ok_or(BAD)?;
    properties.remove("updated");
    if let Some(t) = before["Properties"].get("updated") {
        properties.insert("updated".into(), t.clone());
    }
    if before == incoming {
        return Ok(false);
    }
    if old["Type"] == "NodeTable" {
        table::update(old, &before, &incoming, now)?;
        return Ok(true);
    }
    if matches!(
        old["Type"].as_str(),
        Some("NodeCodeBlock" | "NodeMathBlock")
    ) {
        if children(old).iter().any(protected) {
            return Err(UNSUPPORTED);
        }
        if old["Type"] == "NodeCodeBlock" {
            code_mirrors(old, &incoming)?;
        }
        block_dom::write::overlay(old, &before, &incoming, now)?;
        return Ok(true);
    }
    // A style is editable only when both the mark and its paired IAL
    // survive the projection exactly. Unknown mark metadata is read-only.
    for (i, c) in children(old).iter().enumerate() {
        if c.get("Properties").is_some()
            && (children(&before).get(i) != Some(c)
                || children(old).get(i + 1).is_none_or(|n| {
                    n["Type"] != "NodeKramdownSpanIAL" || children(&before).get(i + 1) != Some(n)
                }))
        {
            return Err(UNSUPPORTED);
        }
    }
    block_dom::write::overlay(old, &before, &incoming, now)?;
    Ok(true)
}

fn deletable(node: &Value) -> Result<()> {
    if !protected(node)
        && matches!(
            node["Type"].as_str(),
            Some("NodeCodeBlock" | "NodeMathBlock" | "NodeTable" | "NodeThematicBreak")
        )
    {
        // Only canonical renderer-created structures can be discarded. Hidden
        // child metadata on imported blocks must survive even a conversion.
        keys(
            &node["Properties"],
            if node["Type"] == "NodeTable" {
                &["id", "updated", "colgroup"]
            } else {
                &["id", "updated"]
            },
        )?;
        let projected = block_dom::read::renderer_block(&renderer_image::render(node)?)?;
        return if node == &projected {
            Ok(())
        } else {
            Err(UNSUPPORTED)
        };
    }
    if protected(node)
        || !matches!(node["Type"].as_str(), Some("NodeParagraph" | "NodeHeading"))
        || node.as_object().ok_or(BAD)?.keys().any(|k| {
            !matches!(
                k.as_str(),
                "ID" | "Type" | "Children" | "Properties" | "HeadingLevel"
            )
        })
        || node["Properties"]
            .as_object()
            .is_some_and(|v| v.keys().any(|k| !matches!(k.as_str(), "id" | "updated")))
        || children(node).iter().any(|c| c.get("Properties").is_some())
    {
        return Err(UNSUPPORTED);
    }
    renderer_image::render(node)?;
    Ok(())
}

// Path resolution uses the current working tree so that a subsequent update
// can address a paragraph just inserted earlier in the same request.
fn parent_path(db: &Connection, root: &Value, row: i64, op: &Operation<'_>) -> Result<Vec<usize>> {
    let anchor = op.anchor()?;
    if anchor == id(root) && op.action == "insert" && op.prev.is_empty() && op.next.is_empty() {
        return Ok(vec![]);
    }
    if children(root).iter().any(|n| id(n) == anchor)
        && !(op.action == "insert" && op.prev.is_empty() && op.next.is_empty())
    {
        return Ok(vec![]);
    }
    let mut chain = Vec::new();
    if !locate(children(root), anchor, &mut chain) {
        return Err(NOT_FOUND);
    }
    if op.action != "insert" || !op.prev.is_empty() || !op.next.is_empty() {
        chain.pop();
    }
    for (i, p) in chain.iter().enumerate() {
        let n = p.node();
        let item = n["Type"] == "NodeListItem";
        let inside_list = i > 0 && chain[i - 1].node()["Type"] == "NodeList";
        if protected(n)
            || !matches!(
                n["Type"].as_str(),
                Some("NodeList" | "NodeListItem" | "NodeBlockquote")
            )
            || item != inside_list
            || !tree::unique(db, row, id(n))?
            || p.siblings
                .get(p.at + 1)
                .is_some_and(|n| n["Type"] == "NodeKramdownBlockIAL")
        {
            return Err(UNSUPPORTED);
        }
    }
    Ok(chain.into_iter().map(|p| p.at).collect())
}

fn apply(
    db: &Connection,
    root: &mut Value,
    row: i64,
    mut op: Operation<'_>,
    known: &mut HashSet<String>,
) -> Result<(Value, bool)> {
    for node in op.node.iter().chain(&op.tail) {
        crate::renderer_media::check_images(db, row, node)?;
    }
    match op.action {
        "move" => return movement::relocate(db, root, op),
        "setAttrs" | "foldHeading" | "unfoldHeading" => return movement::fold(db, root, op),
        _ => (),
    }
    let indices = parent_path(db, root, row, &op)?;
    let mut parent = &mut *root;
    for &index in &indices {
        parent = &mut parent["Children"][index];
    }
    let doc = id(parent);
    let mut inserted = vec![];
    if op.action == "insert" {
        op.response["parentID"] = json!(doc);
        inserted.push(op.node.take().ok_or(BAD)?);
        inserted.append(&mut op.tail);
        let node = &inserted[0];
        if inserted.iter().any(|n| !movement::compatible(parent, n)) {
            return Err(UNSUPPORTED);
        }
        op.response["data"] = if inserted.len() > 1 {
            json!(block_dom::render_many(&inserted)?)
        } else if node["Type"] == "NodeList" && children(node).is_empty() {
            json!(block_dom::read::renderer_edit::empty_list(node)?)
        } else {
            json!(renderer_image::render(node)?)
        };
    }
    if !op.parent.is_empty() && op.parent != doc {
        return Err(UNSUPPORTED);
    }
    // SiYuan preserves the block timestamp carried by outerHTML; fresh
    // paragraph IDs provide the timestamp when the attribute is absent.
    let stamp = op
        .node
        .as_ref()
        .and_then(|n| n["Properties"]["updated"].as_str())
        .unwrap_or(&op.key[..14])
        .to_owned();
    let list = parent["Children"].as_array_mut().ok_or(UNSUPPORTED)?;
    let start = usize::from(list.first().is_some_and(|n| {
        matches!(
            n["Type"].as_str(),
            Some("NodeBlockquoteMarker" | "NodeTaskListItemMarker")
        )
    }));
    let position = |key: &str| list.iter().position(|n| id(n) == key).ok_or(NOT_FOUND);
    let changed = if op.action == "insert" {
        for node in &mut inserted {
            let mut stack = vec![&*node];
            while let Some(part) = stack.pop() {
                if protected(part) {
                    return Err(UNSUPPORTED);
                }
                if !id(part).is_empty() && !known.insert(id(part).to_owned()) {
                    return Err(DUPLICATE);
                }
                stack.extend(children(part));
            }
            let date = tree::timestamp(node)?;
            block_dom::write::fresh(db, std::slice::from_mut(node), &date)?;
        }
        let at = if !op.prev.is_empty() {
            position(op.prev)? + 1
        } else if !op.next.is_empty() {
            position(op.next)?
        } else if !op.parent.is_empty() {
            start
        } else {
            return Err(BAD);
        };
        if at < start
            || !op.next.is_empty() && list.get(at).map(id) != Some(op.next)
            || list
                .get(at)
                .is_some_and(|n| n["Type"] == "NodeKramdownBlockIAL")
        {
            return Err(UNSUPPORTED);
        }
        list.splice(at..at, inserted);
        true
    } else {
        let at = position(op.key)?;
        if list
            .get(at + 1)
            .is_some_and(|n| n["Type"] == "NodeKramdownBlockIAL")
            || !op.prev.is_empty() && at.checked_sub(1).map(|i| id(&list[i])) != Some(op.prev)
            || !op.next.is_empty() && list.get(at + 1).map(id) != Some(op.next)
        {
            return Err(UNSUPPORTED);
        }
        if op.action == "delete" {
            if !indices.is_empty() && list.len() <= start + 1 {
                return Err(UNSUPPORTED);
            }
            if tree::container(&list[at]) {
                tree::delete(db, row, &mut list[at])?;
            } else {
                deletable(&list[at])?
            }
            list.remove(at);
            true
        } else {
            let incoming = op.node.take().ok_or(BAD)?;
            if tree::container(&list[at])
                || tree::container(&incoming)
                || list[at]["Type"] != incoming["Type"]
            {
                tree::replace(db, row, &mut list[at], incoming, known)?
            } else {
                update(&mut list[at], incoming, &stamp)?
            }
        }
    };
    if changed && !indices.is_empty() {
        let mut node = root;
        for index in indices {
            node = &mut node["Children"][index];
            touch(node, &stamp)?;
        }
    }
    Ok((op.response, changed))
}

// An unfold request can expand into much more markup than its input.
// Bound all generated reply fragments across a whole dispatch or replay.
fn charge(remaining: &mut usize, response: &Value) -> Result<()> {
    for k in ["retData", "blockIDs"] {
        let bytes = match &response[k] {
            Value::String(s) => s.len(),
            Value::Array(items) => items.len() * 25,
            _ => 0,
        };
        *remaining = remaining
            .checked_sub(bytes)
            .ok_or(Error::Invalid("展开或拖动的内容过大"))?;
    }
    Ok(())
}

impl Store {
    pub fn renderer_transactions(&self, body: &Value, expected_revision: i64) -> Result<Value> {
        Ok(self.renderer_batch(None, body, expected_revision)?.0)
    }

    /// The document ID and revision must come from the trusted open-editor
    /// binding, not from operation.data or any renderer-supplied key.
    pub fn renderer_transactions_for(
        &self,
        document_id: i64,
        body: &Value,
        expected_revision: i64,
    ) -> Result<(Value, i64)> {
        self.renderer_batch(Some(document_id), body, expected_revision)
    }

    fn renderer_batch(
        &self,
        bound: Option<i64>,
        body: &Value,
        expected: i64,
    ) -> Result<(Value, i64)> {
        keys(body, &["reqId", "app", "session", "transactions"])?;
        if serde_json::to_vec(body).map_err(|_| BAD)?.len() > MAX_BYTES {
            return Err(BAD);
        }
        for k in ["app", "session"] {
            if !body[k].is_null() && body[k].as_str().is_none_or(|s| s.len() > 256) {
                return Err(BAD);
            }
        }
        let ts = body["reqId"].as_u64().filter(|n| *n < 1 << 53).ok_or(BAD)?;
        let items = body["transactions"]
            .as_array()
            .filter(|v| !v.is_empty() && v.len() <= 64)
            .ok_or(BAD)?;
        if items[0]["doOperations"][0]["action"] == "setDocTitle" {
            return title::execute(self, bound, items, expected, ts);
        }
        let mut batch = Vec::new();
        let mut budget = MAX_OPERATIONS;
        for item in items {
            keys(item, &["doOperations", "undoOperations", "timestamp"])?;
            fn parse<'a>(a: &'a Value, budget: &mut usize) -> Result<Vec<Operation<'a>>> {
                let ops = a.as_array().ok_or(BAD)?;
                *budget = budget.checked_sub(ops.len()).ok_or(BAD)?;
                ops.iter().map(Operation::parse).collect()
            }
            let ops = parse(&item["doOperations"], &mut budget)?;
            if ops.is_empty() {
                return Err(BAD);
            }
            let undo = if item["undoOperations"].is_null() {
                None
            } else {
                Some(parse(&item["undoOperations"], &mut budget)?)
            };
            batch.push((ops, undo));
        }
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let row = owner(&tx, batch[0].0[0].anchor()?)?;
        if bound.is_some_and(|v| v != row) {
            return Err(Error::Conflict);
        }
        let note = self.get(row)?;
        if note.revision != expected || note.trash || note.notebook_document || !note.structured {
            return Err(Error::Conflict);
        }
        let mut root = raw_document(&tx, row)?;
        if protected(&root) || owner(&tx, id(&root))? != row {
            return Err(UNSUPPORTED);
        }
        let mut stack = vec![&root];
        let mut known = HashSet::new();
        while let Some(n) = stack.pop() {
            if !id(n).is_empty() && !known.insert(id(n).to_owned()) {
                return Err(DUPLICATE);
            }
            stack.extend(children(n));
        }
        let original = siyuan::has_rich_table(&root).then(|| root.clone());
        let now = stamp(&tx)?;
        let mut result = Vec::new();
        let mut changed = false;
        let mut checked = HashSet::new();
        let mut remaining = MAX_BYTES * 2;
        for (ops, undo) in batch {
            let mut new = HashSet::new();
            for op in &ops {
                for node in op.node.iter().chain(&op.tail) {
                    let mut scan = vec![node];
                    while let Some(block) = scan.pop() {
                        if !id(block).is_empty() && (op.action == "insert" || id(block) != op.key) {
                            new.insert(id(block).to_owned());
                        }
                        scan.extend(children(block));
                    }
                }
            }
            for op in ops.iter().chain(undo.iter().flatten()) {
                let other = op.response["rootID"].as_str().ok_or(BAD)?;
                if !other.is_empty() && other != id(&root) {
                    return Err(UNSUPPORTED);
                }
                for key in [op.key, op.prev, op.parent, op.next] {
                    if !key.is_empty() && !known.contains(key) && !new.contains(key) {
                        return Err(NOT_FOUND);
                    }
                    if known.contains(key) && checked.insert(key) && !tree::unique(&tx, row, key)? {
                        return Err(DUPLICATE);
                    }
                }
            }
            let mut done = Vec::new();
            for op in ops {
                if op.action == "insert" {
                    checked.insert(op.key);
                }
                let (response, edited) = apply(&tx, &mut root, row, op, &mut known)?;
                charge(&mut remaining, &response)?;
                changed |= edited;
                done.push(response);
            }
            let mut undo =
                undo.map(|ops| ops.into_iter().map(|op| op.response).collect::<Vec<_>>());
            if let Some(ops) = undo.as_mut() {
                movement::group_ids(&done, ops)
            }
            if done
                .iter()
                .any(|v| v["action"] == "move" || v["action"] == "insert")
            {
                tree::validate(&root)?
            }
            result.push(json!({"timestamp":ts,"doOperations":done,"undoOperations":undo}));
        }
        let mut revision = expected;
        if changed {
            if children(&root).is_empty() {
                return Err(UNSUPPORTED);
            }
            touch(&mut root, &now)?;
            if let Some(old) = original {
                rich_table::check_edit(&old, &root)?
            }
            let raw = root.to_string();
            let removed = edit::removed_ids(&tx, row, &raw)?;
            let (_, draft) = siyuan::parse(&raw)?;
            if draft.title != note.title {
                return Err(UNSUPPORTED);
            }
            revision = self.write_revision(row, expected, draft, Some(raw))?;
            edit::check_unlinked(&tx, row, &removed)?;
            history::record(&tx, row, expected, revision, &result)?;
        }
        tx.commit()?;
        Ok((json!({"code":0,"msg":"","data":result}), revision))
    }
}
