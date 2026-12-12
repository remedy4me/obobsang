//! Native block writes run entirely inside the dispatcher's IMMEDIATE
//! transaction. Never delegate to Store methods which start another one.
use super::{
    BAD, DUPLICATE, NOT_FOUND, Target, docs, expect_revision, keys, markdown, native, owner,
    raw_document, required_string, target,
};
use crate::{
    Error, Result, Store,
    api::order::{children, id, locate},
    block_dom::{
        self,
        write::{check_ids, fresh, overlay},
    },
    blocks::{is_block, stamp, touch},
    notebook, rich_table, siyuan,
};
use rusqlite::{Connection, Transaction};
use serde_json::{Value, json};
use std::collections::HashSet;

const POSITION: Error = Error::Invalid("目标位置无效、已变化或不支持此容器");
const REPLACE: Error = Error::Invalid("仅能更新单个受支持的块，请保留现有 ID、属性和子块结构");

struct Request<'a> {
    update: bool,
    append: bool,
    markdown: bool,
    lock: bool,
    data: &'a str,
    anchor: &'a str,
    parent: &'a str,
    previous: &'a str,
    next: &'a str,
}

fn optional<'a>(body: &'a Value, k: &str) -> Result<&'a str> {
    if body[k].is_null() {
        return Ok("");
    }
    let s = required_string(body, k)?.trim();
    if s.is_empty() { Ok("") } else { native(s) }
}

impl<'a> Request<'a> {
    fn parse(path: &str, b: &'a Value) -> Result<Self> {
        let update = path == "/api/block/updateBlock";
        let insert = path == "/api/block/insertBlock";
        let append = path == "/api/block/appendBlock";
        if update {
            keys(b, &["id", "data", "dataType", "lockType", "ifRevision"])?;
        } else if insert {
            keys(
                b,
                &[
                    "parentID",
                    "nextID",
                    "previousID",
                    "data",
                    "dataType",
                    "ifRevision",
                ],
            )?;
        } else {
            keys(b, &["parentID", "data", "dataType", "ifRevision"])?;
        }
        let data = required_string(b, "data")?;
        if data.contains('\0') {
            return Err(BAD);
        }
        let markdown = match required_string(b, "dataType")?.trim() {
            "markdown" => true,
            "dom" => false,
            _ => return Err(Error::Invalid("dataType must be markdown or dom")),
        };
        let lock = if b["lockType"].is_null() {
            false
        } else {
            b["lockType"].as_bool().ok_or(BAD)?
        };
        let previous = optional(b, "previousID")?;
        let next = optional(b, "nextID")?;
        let parent = optional(b, "parentID")?;
        let anchor = if update {
            native(required_string(b, "id")?.trim())?
        } else if insert {
            [previous, next, parent]
                .into_iter()
                .find(|s| !s.is_empty())
                .ok_or(Error::Invalid(
                    "at least one of parentID, previousID or nextID is required",
                ))?
        } else {
            native(required_string(b, "parentID")?.trim())?
        };
        Ok(Self {
            update,
            append,
            markdown,
            lock,
            data,
            anchor,
            parent,
            previous,
            next,
        })
    }
}

// The returned operation refers to the first new block, even when a single
// insertion contains a forest. The payload is the entire canonical BlockDOM.
pub(super) fn transaction(
    update: bool,
    dom: String,
    key: &str,
    parent: &str,
    previous: &str,
    next: &str,
) -> Value {
    json!([{"timestamp":0,"doOperations":[{
        "action":if update{"update"}else{"insert"},"data":dom,"id":key,
        "rootID":"","parentID":parent,"previousID":previous,"nextID":next,"retData":null,
        "blockIDs":null,"blockID":"","deckID":"","avID":"","srcIDs":null,"srcs":null,
        "isDetached":false,"name":"","type":"","format":"","keyID":"","rowID":"",
        "isTwoWay":false,"backRelationKeyID":"","removeDest":false,"layout":"",
        "groupID":"","targetGroupID":"","viewID":"","ignoreDefaultFill":false,"context":null
    }],"undoOperations":null}])
}

fn route(db: &Connection, doc: &Target, root: &Value, r: &Request<'_>) -> Result<Vec<usize>> {
    if notebook::document_book(db, doc.row)?.is_some()
        || root["Properties"]["custom-hidden"] == "true"
    {
        return Err(POSITION);
    }
    let mut seen = HashSet::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if !id(n).is_empty() && !seen.insert(id(n)) {
            return Err(DUPLICATE);
        }
        stack.extend(children(n))
    }
    let mut path = vec![];
    if !locate(std::slice::from_ref(root), r.anchor, &mut path) {
        return Err(NOT_FOUND);
    }
    // Do not descend through a malformed list or split the owner of a
    // separate block IAL. Every touched ancestor must be unambiguous.
    for pair in path.windows(2) {
        let parent = pair[0].node();
        let child = pair[1].node();
        if child["Type"] == "NodeDocument"
            || (parent["Type"] == "NodeList") != (child["Type"] == "NodeListItem")
        {
            return Err(POSITION);
        }
        if parent["Type"] == "NodeList" {
            let list_type = |n: &Value| n["ListData"].get("Typ").map_or(Some(0), Value::as_u64);
            let typ = list_type(parent);
            if !matches!(typ, Some(0 | 1 | 3))
                || typ != list_type(child)
                || (typ == Some(3))
                    != children(child)
                        .first()
                        .is_some_and(|m| m["Type"] == "NodeTaskListItemMarker")
            {
                return Err(POSITION);
            }
        }
    }
    for p in &path {
        let n = p.node();
        if !is_block(n)
            || owner(db, id(n))? != doc.row
            || n["Properties"]["custom-hidden"] == "true"
            || n["Generated"] == true
            || n["AutoGenerated"] == true
            || n["Type"] == "NodeKramdownBlockIAL"
            || p.siblings
                .get(p.at + 1)
                .is_some_and(|n| n["Type"] == "NodeKramdownBlockIAL")
        {
            return Err(POSITION);
        }
        if id(n) != r.anchor
            && !matches!(
                n["Type"].as_str(),
                Some("NodeDocument" | "NodeList" | "NodeListItem" | "NodeBlockquote")
            )
        {
            return Err(POSITION);
        }
    }
    if r.update || !r.previous.is_empty() || !r.next.is_empty() {
        let current = path.pop().ok_or(POSITION)?;
        let parent = path.last().ok_or(POSITION)?.node();
        if !r.parent.is_empty() && r.parent != id(parent) {
            return Err(POSITION);
        }
        if !r.previous.is_empty()
            && !r.next.is_empty()
            && (current.siblings.get(current.at + 1).map(id) != Some(r.next)
                || owner(db, r.next)? != doc.row)
        {
            return Err(POSITION);
        }
        path.push(current);
    }
    Ok(path.into_iter().skip(1).map(|p| p.at).collect())
}

fn descend<'a>(mut node: &'a mut Value, path: &[usize], now: &str) -> Result<&'a mut Value> {
    for &i in path {
        touch(node, now)?;
        node = node
            .get_mut("Children")
            .and_then(|c| c.get_mut(i))
            .ok_or(POSITION)?;
    }
    Ok(node)
}

fn insert(
    db: &Connection,
    root: &mut Value,
    path: &[usize],
    r: &Request<'_>,
    mut nodes: Vec<Value>,
    dom: String,
    now: &str,
) -> Result<Value> {
    if nodes.iter().any(|n| n["Type"] == "NodeListItem") {
        return Err(POSITION);
    }
    let (path, position) = if r.next.is_empty() && r.previous.is_empty() {
        (path, None)
    } else {
        let (i, ancestors) = path.split_last().ok_or(POSITION)?;
        (ancestors, Some(*i + usize::from(!r.previous.is_empty())))
    };
    let parent = descend(root, path, now)?;
    if !matches!(
        parent["Type"].as_str(),
        Some("NodeDocument" | "NodeBlockquote" | "NodeListItem")
    ) {
        return Err(POSITION);
    }
    let start = usize::from(children(parent).first().is_some_and(|n| {
        matches!(
            n["Type"].as_str(),
            Some("NodeTaskListItemMarker" | "NodeBlockquoteMarker")
        )
    }));
    let siblings = &children(parent)[start..];
    if siblings
        .iter()
        .any(|n| !is_block(n) || n["Type"] == "NodeKramdownBlockIAL" || n["Type"] == "NodeListItem")
    {
        return Err(POSITION);
    }
    let at = position.unwrap_or(if r.append {
        children(parent).len()
    } else {
        start
    });
    let previous = if r.append
        && let Some(last) = siblings.last()
    {
        owner(db, id(last))?;
        id(last)
    } else {
        r.previous
    };
    let result = transaction(false, dom, id(&nodes[0]), id(parent), previous, r.next);
    fresh(db, &mut nodes, now)?;
    touch(parent, now)?;
    let list = parent["Children"].as_array_mut().ok_or(POSITION)?;
    if at < start || at > list.len() {
        return Err(POSITION);
    }
    list.splice(at..at, nodes);
    Ok(result)
}

fn update(
    old: &mut Value,
    mut incoming: Value,
    r: &Request<'_>,
    now: &str,
) -> Result<(Value, bool)> {
    let mut canonical = block_dom::parse(&block_dom::render(old)?)?;
    let mut prior = canonical.pop().ok_or(REPLACE)?;
    if id(&incoming) != id(old) {
        return Err(REPLACE);
    }
    let different = old["Type"] != incoming["Type"];
    if different && r.lock {
        return Err(Error::Api {
            code: -1,
            msg: format!(
                "block [{}] type is locked: expected {}, got {}",
                r.anchor,
                old["Type"].as_str().ok_or(BAD)?,
                incoming["Type"].as_str().ok_or(BAD)?
            ),
            data: Value::Null,
        });
    }
    let response = transaction(true, block_dom::render(&incoming)?, r.anchor, "", "", "");
    if r.markdown {
        // Markdown has no safe way to address IDs below a container.
        if matches!(
            old["Type"].as_str(),
            Some("NodeBlockquote" | "NodeList" | "NodeListItem")
        ) || prior["Properties"].as_object().is_none_or(|p| {
            p.keys()
                .any(|k| !matches!(k.as_str(), "id" | "updated" | block_dom::dates::KEY))
        }) {
            return Err(REPLACE);
        }
        incoming["Properties"] = prior["Properties"].clone();
    }
    if different {
        if ![&prior, &incoming]
            .iter()
            .all(|n| matches!(n["Type"].as_str(), Some("NodeHeading" | "NodeParagraph")))
            || prior["Properties"] != incoming["Properties"]
            || children(old)
                .first()
                .is_some_and(|n| n["Type"] == "NodeHeadingC8hMarker")
        {
            return Err(REPLACE);
        }
        for node in [&mut *old, &mut prior] {
            node["Type"] = incoming["Type"].clone();
            if incoming["Type"] == "NodeParagraph" {
                node.as_object_mut().ok_or(BAD)?.remove("HeadingLevel");
            } else {
                node["HeadingLevel"] = incoming["HeadingLevel"].clone();
            }
        }
    }
    let changed = different || prior != incoming;
    overlay(old, &prior, &incoming, now)?;
    if changed {
        touch(old, now)?
    }
    Ok((response, changed))
}

pub(super) fn write(
    store: &Store,
    tx: &Transaction<'_>,
    path: &str,
    body: &Value,
) -> Result<Value> {
    let r = Request::parse(path, body)?;
    let doc = target(tx, r.anchor)?;
    expect_revision(body, doc.revision)?;
    let mut root = raw_document(tx, doc.row)?;
    let indices = route(tx, &doc, &root, &r)?;
    let before = siyuan::has_rich_table(&root).then(|| root.clone());
    let now = stamp(tx)?;
    let mut nodes = if r.markdown {
        let mut forest = markdown::parse(tx, &doc.root, &now, r.data)?;
        if r.update {
            let [n] = forest.as_mut_slice() else {
                return Err(REPLACE);
            };
            n["ID"] = json!(r.anchor);
            n["Properties"]["id"] = json!(r.anchor);
        }
        block_dom::parse(&block_dom::render_many(&forest)?)?
    } else {
        block_dom::parse(r.data)?
    };
    if nodes.is_empty() || nodes.len() > 500 {
        return Err(BAD);
    }
    for node in &nodes {
        docs::check_links(node)?
    }
    let result = if r.update {
        if nodes.len() != 1 {
            return Err(REPLACE);
        }
        let incoming = nodes.pop().ok_or(BAD)?;
        check_ids(tx, doc.row, &root, &incoming)?;
        let old = descend(&mut root, &indices, &now)?;
        let (result, changed) = update(old, incoming, &r, &now)?;
        if !changed {
            return Ok(result);
        }
        result
    } else {
        let dom = block_dom::render_many(&nodes)?;
        insert(tx, &mut root, &indices, &r, nodes, dom, &now)?
    };
    if let Some(before) = before {
        rich_table::check_edit(&before, &root)?
    }
    let raw = serde_json::to_string(&root).map_err(|_| BAD)?;
    if !crate::blocks::removed_ids(tx, doc.row, &raw)?.is_empty() {
        return Err(REPLACE);
    }
    let (_, draft) = siyuan::parse(&raw)?;
    if draft.title != doc.title {
        return Err(REPLACE);
    }
    store.write_revision(doc.row, doc.revision, draft, Some(raw))?;
    Ok(result)
}
