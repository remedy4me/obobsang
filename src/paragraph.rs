//! Move complete inline nodes between adjacent sibling blocks. The first
//! block keeps its identity; only its children and timestamp may change.
use crate::{Error, Result, blocks, format};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::HashSet;

fn invalid() -> Error {
    Error::Invalid("请在同一容器内选择相邻的段落或普通标题")
}

fn children(block: &Value) -> Result<&[Value]> {
    match &block["Children"] {
        Value::Null => Ok(&[]),
        Value::Array(nodes) => Ok(nodes),
        _ => Err(invalid()),
    }
}

// Match source_blocks: it indexes ID keys even inside extension objects.
pub(crate) fn occurrences(value: &Value, ids: &HashSet<&str>) -> usize {
    match value {
        Value::Object(map) => {
            usize::from(value["ID"].as_str().is_some_and(|id| ids.contains(id)))
                + map.values().map(|v| occurrences(v, ids)).sum::<usize>()
        }
        Value::Array(items) => items.iter().map(|v| occurrences(v, ids)).sum(),
        _ => 0,
    }
}

fn carries_id(value: &Value) -> bool {
    match value {
        Value::Object(map) => map
            .iter()
            .any(|(key, v)| (matches!(key.as_str(), "ID" | "id") && v != "") || carries_id(v)),
        Value::Array(items) => items.iter().any(carries_id),
        _ => false,
    }
}

fn inline(nodes: &[Value], heading: bool) -> Result<()> {
    for (index, node) in nodes.iter().enumerate() {
        let kind = node["Type"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)?;
        if blocks::is_block(node)
            || matches!(
                kind,
                "NodeTableCell"
                    | "NodeTableRow"
                    | "NodeTableHead"
                    | "NodeTaskListItemMarker"
                    | "NodeBlockquoteMarker"
                    | "NodeSuperBlockOpenMarker"
                    | "NodeSuperBlockLayoutMarker"
                    | "NodeSuperBlockCloseMarker"
            )
            || (kind == "NodeHeadingC8hMarker" && (!heading || index != 0))
            || (kind == "NodeKramdownSpanIAL"
                && (index == 0 || nodes[index - 1]["Type"] == "NodeKramdownSpanIAL"))
        {
            return Err(invalid());
        }
        inline(children(node)?, false)?;
    }
    Ok(())
}

pub(crate) fn identity(block: &Value) -> Result<&str> {
    let id = block["ID"]
        .as_str()
        .filter(|s| !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || c.is_control()))
        .ok_or_else(invalid)?;
    let props = &block["Properties"];
    if (!props.is_null() && !props.is_object())
        || props.get("id").is_some_and(|v| v != id)
        || props.get("updated").is_some_and(|v| !v.is_string())
        || props["fold"] == "1"
    {
        return Err(Error::Invalid("块属性无效或块已折叠"));
    }
    Ok(id)
}

// Children indices count structural markers. Do not unwrap lists, treat
// table projections as real blocks, or cross a list item boundary.
pub(crate) fn container(parent: &Value, node: &Value) -> Result<()> {
    let nodes = children(node)?;
    let kind = node["Type"].as_str().ok_or_else(invalid)?;
    if (parent["Type"] == "NodeList") != (kind == "NodeListItem") {
        return Err(invalid());
    }
    match kind {
        "NodeList" | "NodeListItem" => {
            if !node["ListData"].is_null() && !node["ListData"].is_object() {
                return Err(invalid());
            }
        }
        "NodeSuperBlock" => {
            if nodes.len() < 4
                || nodes[0]["Type"] != "NodeSuperBlockOpenMarker"
                || nodes[1]["Type"] != "NodeSuperBlockLayoutMarker"
                || !matches!(nodes[1]["Data"].as_str(), Some("row" | "col"))
                || nodes[nodes.len() - 1]["Type"] != "NodeSuperBlockCloseMarker"
            {
                return Err(invalid());
            }
        }
        "NodeBlockquote" | "NodeCallout" => (),
        _ => return Err(invalid()),
    }
    for (i, n) in nodes.iter().enumerate() {
        let valid = match n["Type"].as_str() {
            Some("NodeListItem") => kind == "NodeList",
            Some(_) if kind == "NodeList" => false,
            Some("NodeTaskListItemMarker") => kind == "NodeListItem" && i == 0,
            Some("NodeBlockquoteMarker") => kind == "NodeBlockquote" && i == 0,
            Some("NodeSuperBlockOpenMarker") => kind == "NodeSuperBlock" && i == 0,
            Some("NodeSuperBlockLayoutMarker") => kind == "NodeSuperBlock" && i == 1,
            Some("NodeSuperBlockCloseMarker") => kind == "NodeSuperBlock" && i + 1 == nodes.len(),
            _ => blocks::is_block(n) && n["Type"] != "NodeDocument",
        };
        if !valid {
            return Err(invalid());
        }
    }
    Ok(())
}

pub(crate) fn siblings<'a>(
    root: &'a Value,
    path: &[usize],
    first: usize,
    last: usize,
) -> Result<&'a [Value]> {
    if root["Type"] != "NodeDocument" || path.len() > 62 {
        return Err(invalid());
    }
    let mut ids = HashSet::new();
    let mut scope = root;
    for &i in path {
        let node = children(scope)?.get(i).ok_or_else(invalid)?;
        container(scope, node)?;
        if !ids.insert(identity(node)?) {
            return Err(invalid());
        }
        scope = node;
    }
    let blocks = children(scope)?;
    for (offset, block) in blocks
        .get(first..=last)
        .ok_or_else(invalid)?
        .iter()
        .enumerate()
    {
        validate(blocks, first + offset)?;
        if !ids.insert(identity(block)?) {
            return Err(invalid());
        }
    }
    if occurrences(root, &ids) != ids.len() {
        return Err(Error::Invalid("存在重复的块 ID"));
    }
    Ok(blocks)
}

pub(crate) fn touch_path<'a>(
    root: &'a mut Value,
    path: &[usize],
    now: &str,
) -> Result<&'a mut Value> {
    let mut scope = root;
    for &i in path {
        scope = scope
            .get_mut("Children")
            .and_then(|a| a.get_mut(i))
            .ok_or_else(invalid)?;
        blocks::touch(scope, now)?;
    }
    Ok(scope)
}

fn validate(blocks: &[Value], index: usize) -> Result<()> {
    let block = blocks.get(index).ok_or_else(invalid)?;
    let heading = block["Type"] == "NodeHeading";
    if !(block["Type"] == "NodeParagraph"
        || (heading && matches!(block["HeadingLevel"].as_u64(), Some(1..=6))))
    {
        return Err(invalid());
    }
    // A trailing standalone IAL would silently attach to another block.
    if blocks.get(index + 1).is_some_and(|v| {
        matches!(
            v["Type"].as_str(),
            Some("NodeKramdownBlockIAL" | "NodeKramdownSpanIAL")
        )
    }) || carries_id(&block["Children"])
    {
        return Err(Error::Invalid(
            "段落含独立属性标记或带 ID 的行内节点，无法安全修改",
        ));
    }
    let nodes = children(block)?;
    // A Data-only source is not equivalent to a blank paragraph.
    if nodes.is_empty() && block.get("Data").is_some_and(|data| data != "") {
        return Err(invalid());
    }
    inline(nodes, heading)
}

pub(crate) fn split(
    db: &Connection,
    root: &mut Value,
    path: &[usize],
    offset: usize,
    nested: bool,
    now: &str,
) -> Result<()> {
    if path.is_empty() || path.len() > 64 {
        return Err(invalid());
    }
    let mut node = &*root;
    for &i in path {
        node = children(node)?.get(i).ok_or_else(invalid)?;
    }
    let empty = matches!(node["Type"].as_str(), Some("NodeParagraph" | "NodeHeading"));
    let (block_path, leaf) = path.split_at(path.len() - usize::from(!empty));
    let (&index, parent) = block_path.split_last().ok_or_else(invalid)?;
    if parent.is_empty() == nested {
        return Err(invalid());
    }
    let siblings = siblings(root, parent, index, index)?;
    let block = &siblings[index];
    let nodes = children(block)?;
    let (left, right) = match leaf {
        [] if nodes.is_empty() && offset == 0 => (Vec::new(), Vec::new()),
        [leaf] => format::split_leaf(nodes, *leaf, offset)?,
        _ => return Err(invalid()),
    };

    let id = blocks::new_id(db, now)?;
    // The in-memory tree can include earlier edits in this batch that SQL
    // triggers have not seen yet. Also reserve IDs in trashed documents.
    let mut existing = db.prepare_cached(
        "SELECT 1 FROM source_blocks WHERE block=?1
         UNION ALL SELECT 1 FROM notes WHERE source_id=?1 LIMIT 1",
    )?;
    if occurrences(root, &HashSet::from([id.as_str()])) != 0 || existing.exists([&id])? {
        return Err(Error::Invalid("新段落 ID 冲突，请重试"));
    }
    let mut next = json!({"Type":"NodeParagraph","ID":id,"Properties":{"id":id,"updated":now}});
    next["Children"] = Value::Array(right);
    let blocks = touch_path(root, parent, now)?["Children"]
        .as_array_mut()
        .ok_or_else(invalid)?;
    blocks::touch(&mut blocks[index], now)?;
    let labels = if blocks[index]["Properties"]
        .get(crate::block_dom::dates::KEY)
        .is_some()
    {
        Some(crate::block_dom::dates::labels(&blocks[index])?)
    } else {
        None
    };
    blocks[index]["Children"] = Value::Array(left);
    if let Some(before) = labels {
        crate::block_dom::dates::split(&mut blocks[index], &mut next, before)?;
    }
    blocks.insert(index + 1, next);
    Ok(())
}

pub(crate) fn join(root: &mut Value, path: &[usize], now: &str) -> Result<String> {
    let (&index, parent) = path.split_last().ok_or_else(invalid)?;
    let previous = index.checked_sub(1).ok_or_else(invalid)?;
    let siblings = siblings(root, parent, previous, index)?;
    let block = &siblings[index];
    // A heading may absorb its split-off paragraph, but joining in the
    // other direction would discard the heading level and marker.
    if block["Type"] != "NodeParagraph"
        || (parent.is_empty() && siblings[previous]["Type"] != "NodeParagraph")
    {
        return Err(invalid());
    }
    let removed_id = identity(block)?.to_owned();
    // The second wrapper will disappear. Never merge properties with the
    // first wrapper: a name, bookmark, style or unknown key has its own scope.
    if block
        .as_object()
        .ok_or_else(invalid)?
        .keys()
        .any(|k| !matches!(k.as_str(), "Type" | "ID" | "Properties" | "Children"))
        || block["Properties"]
            .as_object()
            .is_some_and(|map| map.keys().any(|k| !matches!(k.as_str(), "id" | "updated")))
    {
        return Err(Error::Invalid(
            "后一段带有书签、属性或扩展字段，不能直接合并",
        ));
    }
    let blocks = touch_path(root, parent, now)?["Children"]
        .as_array_mut()
        .ok_or_else(invalid)?;
    blocks::touch(&mut blocks[previous], now)?;
    let mut removed = blocks.remove(index);
    if let Some(nodes) = removed["Children"].as_array_mut() {
        let target = &mut blocks[previous]["Children"];
        if target.is_null() {
            *target = Value::Array(Vec::new())
        }
        target.as_array_mut().ok_or_else(invalid)?.append(nodes);
    }
    Ok(removed_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW: &str = "20261212010101";

    #[test]
    fn split_keeps_legacy_heading_marker_and_old_properties_on_the_left() {
        let db = crate::Store::open(":memory:").unwrap();
        let marker = json!({"Type":"NodeHeadingC8hMarker","Data":"## "});
        let mut root = json!({"Type":"NodeDocument","ID":"doc","Children":[{
            "Type":"NodeHeading","ID":"h","HeadingLevel":2,"Properties":{"id":"h","ID":"legacy"},
            "Children":[marker,{"Type":"NodeText","Data":"概述"}]
        }]});
        split(&db.0, &mut root, &[0, 1], 0, false, NOW).unwrap();
        let blocks = &root["Children"];
        assert_eq!(blocks[0]["Properties"]["ID"], "legacy");
        assert_eq!(blocks[0]["Children"], json!([marker]));
        assert_eq!(
            blocks[1]["Children"],
            json!([{"Type":"NodeText","Data":"概述"}])
        );
        assert!(blocks[1]["Properties"].get("ID").is_none());
    }

    #[test]
    fn join_rejects_separate_ial_and_shadowed_id_without_mutating_tree() {
        let left = json!({"Type":"NodeParagraph","ID":"first","Children":null});
        let right = json!({"Type":"NodeParagraph","ID":"second"});
        for trailing in [
            json!({"Type":"NodeKramdownBlockIAL","Data":"{: bookmark=\"second\"}"}),
            json!({"Type":"NodeParagraph","ID":"third","Properties":{"ID":"second"}}),
            json!({"Type":"NodeList","Children":[{"Type":"NodeListItem","ID":"first"}]}),
        ] {
            let mut root =
                json!({"Type":"NodeDocument","ID":"doc","Children":[left,right,trailing]});
            let before = root.clone();
            assert!(join(&mut root, &[1], NOW).is_err());
            assert_eq!(root, before);
        }
    }
}
