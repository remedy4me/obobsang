use super::{NOT_FOUND, exists, load, required_string, string_array, valid};
use crate::{Error, Result, block_dom, blocks, md_import, siyuan};
use rusqlite::Connection;
use serde_json::{Value, json};

fn render(db: &Connection, id: &str) -> Result<String> {
    if !valid(id) {
        return Ok(String::new());
    }
    let doc = load(db, id)?.ok_or(NOT_FOUND)?;
    block_dom::render_target(&doc.root, doc.find(id)?)
}

const SHORTCUT: Error = Error::Invalid("暂不支持此 BlockDOM 输入转换");

// Typed Markdown shortcuts apply only to a single plain paragraph. Never
// reparse an existing styled span, inline formula, code or nested block.
fn shortcut(db: &Connection, node: &mut Value) -> Result<()> {
    if node["Type"] != "NodeParagraph"
        || node["Children"].as_array().map(Vec::len) != Some(1)
        || node["Children"][0]["Type"] != "NodeText"
    {
        return Ok(());
    }
    let text = node["Children"][0]["Data"].as_str().ok_or(SHORTCUT)?;
    if text.contains("\n\n") || text.contains("{{") || text.contains("{:") || text.contains("![") {
        return Err(SHORTCUT);
    }
    if text.contains('\n') || text.len() > 8192 || text.trim() != text {
        return Ok(());
    }
    if let Some(inner) = text.strip_prefix("((").and_then(|x| x.strip_suffix("))")) {
        let (id, label, subtype) = if let Some((id, rest)) = inner.split_once(' ') {
            let quote = rest
                .chars()
                .next()
                .filter(|q| matches!(q, '\'' | '"'))
                .ok_or(SHORTCUT)?;
            let label = rest
                .strip_prefix(quote)
                .and_then(|v| v.strip_suffix(quote))
                .filter(|v| !v.contains(quote))
                .ok_or(SHORTCUT)?;
            (id, label, if quote == '"' { "s" } else { "d" })
        } else {
            (inner, inner, "d")
        };
        if !valid(id) {
            return Err(SHORTCUT);
        }
        node["Children"][0] = json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":id,"TextMarkBlockRefSubtype":subtype,"TextMarkTextContent":siyuan::encode_mark(label)});
    } else if let Some(tag) = text
        .strip_prefix('#')
        .and_then(|s| s.strip_suffix('#'))
        .filter(|s| !s.is_empty() && !s.contains('#') && s.trim() == *s)
    {
        node["Children"][0] = json!({"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":siyuan::encode_mark(tag)});
    } else if text.starts_with(['#', '>', '-', '+'])
        || text.contains(['*', '~', '`', '[', '$', '_'])
        || text
            .split_once(". ")
            .is_some_and(|(n, _)| n.parse::<u32>().is_ok())
    {
        let mut draft = json!({"ID":node["ID"]});
        md_import::set_markdown(db, &mut draft, &blocks::stamp(db)?, text)?;
        let parts = draft["Children"].as_array_mut().ok_or(SHORTCUT)?;
        if parts.len() != 1 {
            return Err(SHORTCUT);
        }
        let mut converted = parts.pop().ok_or(SHORTCUT)?;
        converted["ID"] = node["ID"].clone();
        converted["Properties"] = node["Properties"].clone();
        *node = converted;
    }
    Ok(())
}

// No arbitrary HTML import. Lute terminates code with LF.
fn spin(db: &Connection, input: &str) -> Result<Value> {
    if input.len() > 1024 * 1024 {
        return Err(Error::Api {
            code: 413,
            msg: "dom input exceeds the maximum permitted size".into(),
            data: Value::Null,
        });
    }
    let mut blocks = block_dom::parse(input)?;
    if let [node] = blocks.as_mut_slice() {
        shortcut(db, node)?;
    }
    let mut stack = blocks.iter_mut().collect::<Vec<_>>();
    while let Some(n) = stack.pop() {
        if n["Type"] == "NodeCodeBlockCode" {
            let code = n["Data"].as_str().unwrap_or("");
            if !code.is_empty() && !code.ends_with('\n') {
                n["Data"] = json!(format!("{code}\n"))
            }
        }
        if let Some(nodes) = n.get_mut("Children").and_then(Value::as_array_mut) {
            stack.extend(nodes)
        }
    }
    Ok(json!({"dom":block_dom::render_many(&blocks)?}))
}

pub(super) fn query(db: &Connection, path: &str, body: &Value) -> Result<Value> {
    if path == "/api/lute/spinBlockDOM" {
        return spin(db, required_string(body, "dom")?);
    }
    if path.starts_with("/api/block/getBlockDOMs") {
        let ids = string_array(body, "ids", true)?;
        if let Some(extra) = body["id"].as_str()
            && valid(extra)
            && !exists(db, extra)?
        {
            return Err(NOT_FOUND);
        }
        if ids.len() > 50 {
            return Err(Error::Invalid("BlockDOM 每批最多查询 50 项"));
        }
        let mut total = 0;
        let mut result = serde_json::Map::new();
        for id in ids {
            if valid(id) && !result.contains_key(id) {
                let dom = render(db, id)?;
                total += dom.len();
                if total > 32 * 1024 * 1024 {
                    return Err(Error::Invalid("BlockDOM 查询结果过大"));
                }
                result.insert(id.to_string(), Value::String(dom));
            }
        }
        return Ok(Value::Object(result));
    }
    let id = required_string(body, "id")?;
    if let Ok(ids) = string_array(body, "ids", false) {
        for extra in ids {
            if valid(extra) && !exists(db, extra)? {
                return Err(NOT_FOUND);
            }
        }
    }
    Ok(json!({"id":id,"dom":render(db,id)?}))
}
