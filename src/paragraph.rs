//! Move complete inline nodes between adjacent top-level blocks. The first
//! block keeps its identity; only its children and timestamp may change.
use crate::{Error, Result, blocks, format};
use rusqlite::Connection;
use serde_json::{Value, json};

fn invalid() -> Error {
    Error::Invalid("仅支持在顶层段落或普通标题的文字中拆分，或向上合并相邻普通段落")
}

fn children(block: &Value) -> Result<&[Value]> {
    match &block["Children"] {
        Value::Null => Ok(&[]),
        Value::Array(nodes) => Ok(nodes),
        _ => Err(invalid()),
    }
}

// Match source_blocks: it indexes ID keys even inside extension objects.
fn occurrences(value: &Value, id: &str) -> usize {
    match value {
        Value::Object(map) => {
            usize::from(value["ID"] == id) + map.values().map(|v| occurrences(v, id)).sum::<usize>()
        }
        Value::Array(items) => items.iter().map(|v| occurrences(v, id)).sum(),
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
                "NodeTableCell" | "NodeTableRow" | "NodeTableHead" | "NodeTaskListItemMarker"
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

fn validate(root: &Value, index: usize, allow_heading: bool) -> Result<&Value> {
    let blocks = children(root)?;
    let block = blocks.get(index).ok_or_else(invalid)?;
    let heading = block["Type"] == "NodeHeading";
    if root["Type"] != "NodeDocument"
        || !(block["Type"] == "NodeParagraph"
            || (allow_heading && heading && matches!(block["HeadingLevel"].as_u64(), Some(1..=6))))
    {
        return Err(invalid());
    }
    let id = block["ID"]
        .as_str()
        .filter(|s| !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || c.is_control()))
        .ok_or_else(invalid)?;
    let props = &block["Properties"];
    if (!props.is_null() && !props.is_object())
        || props.get("id").is_some_and(|v| v != id)
        || props.get("updated").is_some_and(|v| !v.is_string())
        || occurrences(root, id) != 1
    {
        return Err(Error::Invalid("段落 ID 重复或属性无效"));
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
    inline(nodes, heading)?;
    Ok(block)
}

pub(crate) fn split(
    db: &Connection,
    root: &mut Value,
    path: &[usize],
    offset: usize,
    now: &str,
) -> Result<()> {
    let &index = path.first().ok_or_else(invalid)?;
    let block = validate(root, index, true)?;
    let nodes = children(block)?;
    let (left, right) = match path {
        [_] if nodes.is_empty() && offset == 0 => (Vec::new(), Vec::new()),
        [_, leaf] => format::split_leaf(nodes, *leaf, offset)?,
        _ => return Err(invalid()),
    };

    let id = blocks::new_id(db, now)?;
    // The in-memory tree can include earlier edits in this batch that SQL
    // triggers have not seen yet. Also reserve IDs in trashed documents.
    let mut existing = db.prepare_cached(
        "SELECT 1 FROM source_blocks WHERE block=?1
         UNION ALL SELECT 1 FROM notes WHERE source_id=?1 LIMIT 1",
    )?;
    if occurrences(root, &id) != 0 || existing.exists([&id])? {
        return Err(Error::Invalid("新段落 ID 冲突，请重试"));
    }
    let mut next = json!({"Type":"NodeParagraph","ID":id,"Properties":{"id":id,"updated":now}});
    next["Children"] = Value::Array(right);
    let blocks = root["Children"].as_array_mut().ok_or_else(invalid)?;
    blocks::touch(&mut blocks[index], now)?;
    blocks[index]["Children"] = Value::Array(left);
    blocks.insert(index + 1, next);
    Ok(())
}

pub(crate) fn join(root: &mut Value, index: usize, now: &str) -> Result<()> {
    let previous = index.checked_sub(1).ok_or_else(invalid)?;
    validate(root, previous, false)?;
    let block = validate(root, index, false)?;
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
    let blocks = root["Children"].as_array_mut().ok_or_else(invalid)?;
    blocks::touch(&mut blocks[previous], now)?;
    let mut removed = blocks.remove(index);
    if let Some(nodes) = removed["Children"].as_array_mut() {
        let target = &mut blocks[previous]["Children"];
        if target.is_null() {
            *target = Value::Array(Vec::new())
        }
        target.as_array_mut().ok_or_else(invalid)?.append(nodes);
    }
    Ok(())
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
        split(&db.0, &mut root, &[0, 1], 0, NOW).unwrap();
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
            assert!(join(&mut root, 1, NOW).is_err());
            assert_eq!(root, before);
        }
    }
}
