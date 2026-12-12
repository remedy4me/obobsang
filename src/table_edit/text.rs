//! Edit a text leaf in place. A Spec 4+ source is authoritative: accept only
//! exact, reversible matches for a small grammar. Never regenerate the cell
//! from its projection (which drops list markers, code languages, etc.).
use super::{INVALID, RANGE, children, grid::UNSAFE, metadata};
use crate::{Error, Result, rich_table, siyuan};
use serde_json::{Value, json};
use std::ops::Range;

const SOURCE: Error =
    Error::Invalid("富源格式或投影不匹配。仅可替换普通文字、粗体或斜体，不能引入标记和首尾空格");

fn literal(s: &str) -> bool {
    !s.is_empty()
        && !s.chars().any(|c| {
            c.is_control() || c.is_ascii_punctuation() && !matches!(c, ',' | '!' | '?' | ';')
        })
        && s.trim() == s
        && !s.contains(['\u{200b}', '\u{feff}'])
}

fn ranges(cell: &Value) -> Result<Vec<(usize, Range<usize>)>> {
    let source = rich_table::source(cell).ok_or(SOURCE)?;
    let nodes = children(cell)?;
    let mut i = 0;
    let mut found = vec![];
    let mut rest = source;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('\n') {
            rest = after;
            continue;
        }
        if i != 0 {
            if nodes.get(i).ok_or(SOURCE)?["Type"] != "NodeBr" {
                return Err(SOURCE);
            }
            i += 1;
        }
        let (mut line, next) = rest.split_once('\n').unwrap_or((rest, ""));
        let line_end = source.len() - rest.len() + line.len();
        rest = next;
        if line.starts_with("```") || line == "$$" {
            let (fence, kind, key) = if line == "$$" {
                ("$$", "inline-math", "TextMarkInlineMathContent")
            } else {
                ("```", "code", "TextMarkTextContent")
            };
            let (body, end) = rest.split_once(&format!("\n{fence}")).ok_or(SOURCE)?;
            let node = nodes.get(i).ok_or(SOURCE)?;
            if node["Type"] != "NodeTextMark"
                || node["TextMarkType"] != kind
                || siyuan::decode_entities(node[key].as_str().ok_or(SOURCE)?) != body
            {
                return Err(SOURCE);
            }
            rest = if end.is_empty() {
                end
            } else {
                end.strip_prefix('\n').ok_or(SOURCE)?
            };
            i += 1;
            continue;
        }
        if let Some(body) = line.strip_prefix("- ") {
            let prefix = nodes.get(i).ok_or(SOURCE)?;
            if prefix["Type"] != "NodeText" || prefix["Data"] != "- " {
                return Err(SOURCE);
            }
            i += 1;
            line = body;
        } else if let Some(body) = line.strip_prefix("> ") {
            line = body
        }
        if line.is_empty() {
            return Err(SOURCE);
        }
        while !line.is_empty() {
            let node = nodes.get(i).ok_or(SOURCE)?;
            let (value, delim) = if node["Type"] == "NodeText" {
                (node["Data"].as_str().ok_or(SOURCE)?.to_string(), "")
            } else if node["Type"] == "NodeTextMark" {
                let delim = match node["TextMarkType"].as_str() {
                    Some("strong") => "**",
                    Some("em") => "*",
                    _ => return Err(SOURCE),
                };
                (
                    siyuan::decode_entities(node["TextMarkTextContent"].as_str().ok_or(SOURCE)?),
                    delim,
                )
            } else {
                return Err(SOURCE);
            };
            if !literal(value.trim_matches(' ')) || (!delim.is_empty() && value.trim() != value) {
                return Err(SOURCE);
            }
            line = line.strip_prefix(delim).ok_or(SOURCE)?;
            let start = line_end - line.len();
            line = line
                .strip_prefix(&value)
                .and_then(|s| s.strip_prefix(delim))
                .ok_or(SOURCE)?;
            found.push((i, start..start + value.len()));
            i += 1;
        }
    }
    if i != nodes.len() {
        return Err(SOURCE);
    }
    Ok(found)
}

pub(super) fn replace(cell: &mut Value, fragment: Option<usize>, text: String) -> Result<()> {
    if text.contains(['\0', '\r', '\n']) || text.len() > 1024 * 1024 {
        return Err(Error::Invalid("单元格只支持单行文本，最多 1 MiB"));
    }
    let nodes = children(cell)?;
    let rich = cell.get("TableCellRich").is_some();
    let offset = metadata::marker(cell)?;
    if fragment.is_none() {
        if rich || nodes.len() > offset + 1 {
            return Err(UNSAFE);
        }
        if nodes.len() == offset {
            if !text.is_empty() {
                let node = json!({"Type":"NodeText","Data":text});
                if offset == 0 {
                    cell["Children"] = json!([node]);
                } else {
                    cell["Children"].as_array_mut().ok_or(INVALID)?.push(node);
                }
            }
            return Ok(());
        }
        if nodes[offset]["Type"] != "NodeText" {
            return Err(UNSAFE);
        }
    }
    let index = fragment.unwrap_or(offset);
    let node = nodes.get(index).ok_or(RANGE)?;
    let mark = node["Type"] == "NodeTextMark";
    if mark {
        let types = node["TextMarkType"].as_str().ok_or(INVALID)?;
        if types.trim().is_empty()
            || !types.split_whitespace().all(|t| {
                matches!(
                    t,
                    "text" | "strong" | "em" | "s" | "u" | "mark" | "code" | "sup" | "sub" | "kbd"
                )
            })
        {
            return Err(UNSAFE);
        }
    } else if node["Type"] != "NodeText" {
        return Err(UNSAFE);
    }
    let key = if mark { "TextMarkTextContent" } else { "Data" };
    if !children(node)?.is_empty()
        || node
            .get(key)
            .is_some_and(|t| t.as_str().is_none_or(|s| s.contains(['\n', '\r', '\0'])))
    {
        return Err(UNSAFE);
    }
    if rich {
        let mut source = rich_table::source(cell).ok_or(SOURCE)?.to_string();
        let at = ranges(cell)?
            .into_iter()
            .find(|(i, _)| *i == index)
            .ok_or(SOURCE)?
            .1;
        let original = &source[at.clone()];
        let edges = |s: &str| (s.len() - s.trim_start().len(), s.len() - s.trim_end().len());
        if !literal(text.trim_matches(' ')) || edges(&text) != edges(original) {
            return Err(SOURCE);
        }
        source.replace_range(at, &text);
        cell["TableCellRich"]["content"] = json!(source)
    }
    cell["Children"][index][key] = json!(if mark {
        siyuan::encode_mark(&text)
    } else {
        text
    });
    Ok(())
}

// Only added to a throwaway copy for the editor. A stale or unsupported
// projection exposes no inputs. Never trust this list on the write path.
pub(crate) fn source_fields(cell: &Value) -> Vec<usize> {
    ranges(cell)
        .unwrap_or_default()
        .into_iter()
        .map(|(i, _)| i)
        .collect()
}
