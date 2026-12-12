//! Limit unattended changes to native, ordinary text documents. Validate
//! *both* directions against the same agreed base, even if a merge would
//! normalize or silently prefer a fold-only or metadata-only change.
use super::{Aes256Gcm, Archive, Book, Error, Result, Shared, files};
use crate::siyuan;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub(super) const DENIED: Error = Error::Invalid(
    "范围、标题、结构、附件或其他不支持的数据出现变化，已停止。请使用「检查远端更新」手动核对",
);
pub(super) const CONFLICT: Error =
    Error::Invalid("两端变更冲突，请使用保留的基线在「检查远端更新」逐项选择");
pub(super) const MAX_SIZE: u64 = 128 << 20;
pub(super) const MAX_COUNT: usize = 4096;

fn keys(node: &Value, allowed: &[&str]) -> bool {
    node.as_object()
        .is_some_and(|m| m.keys().all(|k| allowed.contains(&k.as_str())))
}

fn attributes(node: &Value, root: bool) -> bool {
    let Some(props) = node.get("Properties") else {
        return !root;
    };
    let fields: &[&str] = if root {
        &["id", "title", "updated", "type"]
    } else {
        &["id", "updated"]
    };
    keys(props, fields)
        && props.as_object().unwrap().values().all(Value::is_string)
        && (!root || props["title"].is_string())
        && props.get("id").is_none_or(|id| id == &node["ID"])
        && props.get("type").is_none_or(|v| v == "doc")
        && props.get("updated").is_none_or(|v| {
            v.as_str()
                .is_some_and(|s| s.len() == 14 && s.bytes().all(|b| b.is_ascii_digit()))
        })
}

fn plain(root: &Value) -> bool {
    if root["Type"] != "NodeDocument"
        || !keys(root, &["Type", "ID", "Spec", "Properties", "Children"])
        || !attributes(root, true)
    {
        return false;
    }
    let Some(children) = root["Children"].as_array() else {
        return false;
    };
    let mut ids = HashSet::new();
    ids.insert(&root["ID"]);
    !children.is_empty()
        && children.len() <= 4096
        && children.iter().all(|p| {
            p["Type"] == "NodeParagraph"
                && p["ID"].as_str().is_some_and(crate::api::valid)
                && ids.insert(&p["ID"])
                && keys(p, &["Type", "ID", "Properties", "Children"])
                && attributes(p, false)
                && p.get("Children").is_none_or(|v| {
                    v.as_array().is_some_and(|items| {
                        items.iter().all(|text| {
                            text["Type"] == "NodeText"
                                && keys(text, &["Type", "Data"])
                                && text["Data"].is_string()
                        })
                    })
                })
        })
}

fn parse(bytes: &[u8]) -> Result<Value> {
    let raw = std::str::from_utf8(bytes).map_err(|_| DENIED)?;
    let (_, draft) = siyuan::parse(raw)?;
    let mut node: Value = serde_json::from_str(raw).map_err(|_| DENIED)?;
    if !plain(&node) {
        return Err(DENIED);
    }
    siyuan::write_title(&mut node, &draft.title)?;
    // Any rewrite of unreviewed information (including JSON formatting)
    // would become a surprise upload in the next cycle.
    if serde_json::to_vec(&node).map_err(|_| DENIED)? != bytes {
        return Err(DENIED);
    }
    node["Properties"]
        .as_object_mut()
        .ok_or(DENIED)?
        .remove("updated");
    Ok(node)
}

fn body_only(mut before: Value, mut after: Value) -> Result<()> {
    fn text(node: &mut Value) -> Result<Vec<String>> {
        let mut paragraphs = vec![];
        let children = node
            .as_object_mut()
            .ok_or(DENIED)?
            .remove("Children")
            .ok_or(DENIED)?;
        for paragraph in children.as_array().ok_or(DENIED)? {
            let mut body = String::new();
            if let Some(items) = paragraph["Children"].as_array() {
                for item in items {
                    body.push_str(item["Data"].as_str().ok_or(DENIED)?);
                }
            }
            paragraphs.push(body);
        }
        Ok(paragraphs)
    }
    let old = text(&mut before)?;
    let new = text(&mut after)?;
    if before != after || old == new {
        return Err(DENIED);
    }
    Ok(())
}

/// Check scope and the exact body delta. Do not check a new local ID against
/// SQLite here: a legitimate local addition already occupies that ID.
pub(super) fn allow(
    base: &Archive,
    delta: &files::Batch,
    books: &[Book],
    cipher: &Aes256Gcm,
    signal: &Shared,
) -> Result<()> {
    if !delta.effects.is_empty()
        || !delta.removed.is_empty()
        || delta.incoming.len() > 128
        || delta.incoming.iter().map(|i| i.raw.len()).sum::<usize>() > 8 << 20
    {
        return Err(DENIED);
    }
    let mut changed = HashMap::new();
    for item in &delta.incoming {
        let (folder, _) = item.path.split_once('/').ok_or(DENIED)?;
        if books.iter().any(|b| b.folder == item.id)
            || !books.iter().any(|b| !b.closed && b.folder == folder)
            || item.raw.len() > 1 << 20
            || item.from.is_some()
        {
            return Err(DENIED);
        }
        let tree = parse(item.raw.as_bytes())?;
        if !item.add {
            changed.insert(item.path.as_str(), tree);
        }
    }
    if !changed.is_empty() {
        files::inspect(base, cipher, signal, |entry| {
            if let Some(tree) = changed.remove(&entry.path[1..]) {
                let prev = files::decode(base, cipher, &entry)?;
                body_only(parse(&prev)?, tree)?;
            }
            Ok(())
        })?;
        if !changed.is_empty() {
            return Err(DENIED);
        }
    }
    Ok(())
}

pub(super) fn disjoint(local: &files::Batch, cloud: &files::Batch) -> Result<()> {
    let paths = local
        .incoming
        .iter()
        .map(|i| &i.path)
        .collect::<HashSet<_>>();
    if cloud.incoming.iter().any(|i| paths.contains(&i.path)) {
        return Err(CONFLICT);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn document() -> Value {
        let id = "20260101123000-doc0001";
        json!({"ID":id,"Type":"NodeDocument","Spec":"2","Properties":{"id":id,"type":"doc","title":"A"},
          "Children":[{"Type":"NodeParagraph","ID":"20260101123000-par0001","Children":[{"Type":"NodeText","Data":"original"}]}]})
    }
    fn read(v: &Value) -> Result<Value> {
        parse(&serde_json::to_vec(v).unwrap())
    }
    #[test]
    fn plain_body_only() {
        let v = document();
        let initial = read(&v).unwrap();
        let mut edit = v.clone();
        edit["Children"][0]["Children"][0]["Data"] = json!("new");
        edit["Properties"]["updated"] = json!("20260101123055");
        body_only(initial.clone(), read(&edit).unwrap()).unwrap();
        edit["Properties"]["title"] = json!("changed title");
        assert!(body_only(initial.clone(), read(&edit).unwrap()).is_err());
        let mut metadata = v.clone();
        metadata["Children"][0]["Properties"] = json!({"updated":"20260101123055"});
        assert!(body_only(initial, read(&metadata).unwrap()).is_err());
        assert!(parse(&serde_json::to_vec_pretty(&v).unwrap()).is_err());
    }
    #[test]
    fn hidden_extra_or_rich_data_is_not_authorized() {
        for (path, extra) in [
            ("/Children/0/Type", json!("NodeHTMLBlock")),
            ("/Children/0/Children/0/Type", json!("NodeTextMark")),
            ("/Properties", json!({"title":"A","custom-auth":"extra"})),
            ("/Properties/id", json!("20260101123000-doc0009")),
        ] {
            let mut raw = document();
            *raw.pointer_mut(path).unwrap() = extra;
            assert!(read(&raw).is_err());
        }
        let mut document = document();
        document["Children"][0]["Children"][0]["TextMarkAHref"] = json!("https://example.invalid");
        assert!(read(&document).is_err());
    }
}
