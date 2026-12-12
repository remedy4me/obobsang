//! Read-only traversal matching Lute's block classification and SiYuan's
//! distinction between document order, root-child indexes and list siblings.
use super::{INVALID_ID, NOT_FOUND, exists, load, valid};
use crate::{Error, Result};
use rusqlite::Connection;
use serde_json::{Value, json};

pub(super) fn id(n: &Value) -> &str {
    n["ID"].as_str().unwrap_or_default()
}
pub(super) fn children(n: &Value) -> &[Value] {
    n["Children"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

// Lute ast.Node.IsBlock: table rows, inline nodes and fence markers are not
// blocks even if a file happens to provide IDs for them.
pub(super) fn is_block(n: &Value) -> bool {
    matches!(
        n["Type"].as_str().unwrap_or_default(),
        "NodeDocument"
            | "NodeParagraph"
            | "NodeHeading"
            | "NodeThematicBreak"
            | "NodeBlockquote"
            | "NodeList"
            | "NodeListItem"
            | "NodeHTMLBlock"
            | "NodeCodeBlock"
            | "NodeTable"
            | "NodeMathBlock"
            | "NodeFootnotesDefBlock"
            | "NodeFootnotesDef"
            | "NodeToC"
            | "NodeYamlFrontMatter"
            | "NodeBlockQueryEmbed"
            | "NodeKramdownBlockIAL"
            | "NodeSuperBlock"
            | "NodeGitConflict"
            | "NodeAudio"
            | "NodeVideo"
            | "NodeIFrame"
            | "NodeWidget"
            | "NodeAttributeView"
            | "NodeCustomBlock"
            | "NodeCallout"
            | "NodeTabs"
            | "NodeTabItem"
            | "NodeMindmap"
            | "NodeMindmapItem"
    )
}

fn named_block(n: &Value) -> bool {
    !id(n).is_empty() && is_block(n)
}

fn walk(node: &Value, visit: &mut impl FnMut(&Value)) {
    visit(node);
    for child in children(node) {
        walk(child, visit);
    }
}

fn orders(root: &Value) -> Value {
    let mut result = vec![];
    for node in children(root) {
        walk(node, &mut |n| {
            if named_block(n) && n["Type"] != "NodeKramdownBlockIAL" {
                result.push(json!(id(n)));
            }
        });
    }
    Value::Array(result)
}

fn require_known(db: &Connection, key: &str) -> Result<()> {
    if valid(key) && !exists(db, key)? {
        return Err(NOT_FOUND);
    }
    Ok(())
}

fn indexes(db: &Connection, body: &Value) -> Result<Value> {
    let values = body
        .get("ids")
        .ok_or(Error::Invalid("Field [ids] is required"))?
        .as_array()
        .ok_or(Error::Invalid("Field [ids] should be of type [Array]"))?;
    if values.len() > 500 {
        return Err(Error::Invalid("请求的块数量过多"));
    }
    let mut out = serde_json::Map::new();
    for value in values {
        let key = value
            .as_str()
            .ok_or(Error::Invalid("Field [ids] must contain strings"))?;
        if !out.contains_key(key) {
            require_known(db, key)?;
            out.insert(key.to_owned(), json!(0));
        }
    }
    if let Some(key) = body["id"].as_str() {
        require_known(db, key)?;
    }
    // The model loads only the first ID's document. Other documents' IDs
    // and the root of this document retain their zero value.
    let Some(first) = values.first().and_then(Value::as_str).filter(|v| valid(v)) else {
        return Ok(json!({}));
    };
    let doc = load(db, first)?.ok_or(NOT_FOUND)?;
    let mut index = 0;
    for top in children(&doc.root) {
        if named_block(top) {
            index += 1;
        }
        walk(top, &mut |n| {
            if let Some(slot) = out.get_mut(id(n))
                && is_block(n)
            {
                *slot = json!(index);
            }
        });
    }
    Ok(Value::Object(out))
}

#[derive(Clone, Copy)]
pub(super) struct Position<'a> {
    pub(super) siblings: &'a [Value],
    pub(super) at: usize,
}

impl<'a> Position<'a> {
    pub(super) fn node(self) -> &'a Value {
        &self.siblings[self.at]
    }
    fn adjacent(self, offset: isize) -> Option<&'a str> {
        self.at
            .checked_add_signed(offset)
            .and_then(|i| self.siblings.get(i))
            .map(id)
    }
}

// Only the route from root to target is retained. No parent map or mutable
// tree is needed for sibling lookups.
pub(super) fn locate<'a>(nodes: &'a [Value], key: &str, path: &mut Vec<Position<'a>>) -> bool {
    for (at, node) in nodes.iter().enumerate() {
        path.push(Position {
            siblings: nodes,
            at,
        });
        if id(node) == key || locate(children(node), key, path) {
            return true;
        }
        path.pop();
    }
    false
}

pub(super) fn heading_range(current: Position<'_>) -> &[Value] {
    if current.node()["Type"] != "NodeHeading" {
        return &[];
    }
    let mut rest = &current.siblings[current.at + 1..];
    if rest
        .first()
        .is_some_and(|n| n["Type"] == "NodeKramdownBlockIAL")
    {
        rest = &rest[1..];
    }
    let level = |n: &Value| n["HeadingLevel"].as_u64().unwrap_or_default();
    let end = rest
        .iter()
        .position(|node| {
            node["Type"] == "NodeSuperBlockCloseMarker"
                || (node["Type"] == "NodeHeading" && level(node) <= level(current.node()))
        })
        .unwrap_or(rest.len());
    &rest[..end]
}

fn heading_children(current: Position<'_>) -> Value {
    let result: Vec<_> = heading_range(current)
        .iter()
        .filter(|node| is_block(node))
        .map(|node| json!(id(node)))
        .collect();
    // A nil Go []string serializes as null, unlike the initialized orders list.
    if result.is_empty() {
        Value::Null
    } else {
        Value::Array(result)
    }
}

fn empty_siblings() -> Value {
    json!({"parent":"","previous":"","next":""})
}

fn siblings(current: Position<'_>, ancestors: &[Position<'_>]) -> Value {
    if !is_block(current.node()) {
        return empty_siblings();
    }
    let mut blocks = ancestors
        .iter()
        .rev()
        .copied()
        .filter(|p| named_block(p.node()));
    let Some(parent) = blocks.next() else {
        return empty_siblings();
    };
    let in_list = ancestors.iter().any(|p| p.node()["Type"] == "NodeList");
    // Ordinary blocks prefer their parent's neighbors on each side. For
    // list content, navigate across list items rather than their paragraphs.
    let (owner, primary, fallback) = if !in_list {
        (parent, parent, Some(current))
    } else if current.node()["Type"] == "NodeListItem" {
        let Some(grandparent) = blocks.next() else {
            return empty_siblings();
        };
        (grandparent, current, None)
    } else if ancestors
        .last()
        .is_some_and(|p| p.node()["Type"] == "NodeList")
    {
        (parent, current, None)
    } else {
        let mut items = std::iter::once(parent)
            .chain(blocks)
            .filter(|p| p.node()["Type"] == "NodeListItem");
        let Some(inner) = items.next() else {
            return empty_siblings();
        };
        let outer = items.next();
        (outer.unwrap_or(inner), inner, outer)
    };
    let side = |delta| {
        primary
            .adjacent(delta)
            .or_else(|| fallback.and_then(|p| p.adjacent(delta)))
            .unwrap_or_default()
    };
    json!({"parent":id(owner.node()),"previous":side(-1),"next":side(1)})
}

pub(super) fn query(db: &Connection, path: &str, body: &Value) -> Result<Value> {
    if path == "/api/block/getBlocksIndexes" {
        return indexes(db, body);
    }
    let key = body
        .get("id")
        .ok_or(Error::Invalid("Field [id] is required"))?
        .as_str()
        .ok_or(Error::Invalid("Field [id] should be of type [String]"))?;
    if path == "/api/block/getDocBlocksOrders" {
        let key = key.trim();
        if !valid(key) {
            return Err(INVALID_ID);
        }
        let doc = load(db, key)?.ok_or(Error::Invalid("tree not found"))?;
        if id(&doc.root) != key {
            return Err(Error::Invalid("block is not a document"));
        }
        return Ok(orders(&doc.root));
    }
    if path == "/api/block/getBlockSiblingID"
        && let Some(ids) = body["ids"].as_array()
    {
        if ids.len() > 500 {
            return Err(Error::Invalid("请求的块数量过多"));
        }
        for extra in ids.iter().filter_map(Value::as_str) {
            require_known(db, extra)?;
        }
    }
    let doc = if valid(key) { load(db, key)? } else { None };
    let Some(doc) = doc else {
        return match path {
            "/api/block/getBlockIndex" => Ok(json!(0)),
            "/api/block/getHeadingChildrenIDs" => Ok(Value::Null),
            _ if !valid(key) => Ok(empty_siblings()),
            _ => Err(NOT_FOUND),
        };
    };
    doc.find(key)?;
    let mut route = vec![];
    locate(std::slice::from_ref(&doc.root), key, &mut route);
    let (current, ancestors) = route.split_last().ok_or(NOT_FOUND)?;
    match path {
        "/api/block/getBlockIndex" => {
            // For a document ID no direct child matches: the single-index
            // model returns the final count, unlike the batched model.
            let items = children(&doc.root);
            let end = route
                .get(1)
                .filter(|p| named_block(p.node()))
                .map_or(items.len(), |p| p.at + 1);
            Ok(json!(
                items[..end].iter().filter(|n| named_block(n)).count()
            ))
        }
        "/api/block/getBlockSiblingID" => Ok(siblings(*current, ancestors)),
        "/api/block/getHeadingChildrenIDs" => Ok(heading_children(*current)),
        _ => Err(Error::Invalid("暂不支持此接口")),
    }
}
