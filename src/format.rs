use crate::{Error, Result, blocks::touch};
use serde_json::{Value, json};

fn invalid() -> Error {
    Error::Invalid("请选择同一文本片段内的文字，引用和标签等特殊内容不能拆分")
}

// WebView selectionStart and selectionEnd count UTF-16 code units.
fn boundary(text: &str, offset: usize) -> Result<usize> {
    let mut units = 0;
    for (byte, c) in text.char_indices() {
        if units == offset {
            return Ok(byte);
        }
        units += c.len_utf16();
        if units > offset {
            return Err(invalid());
        }
    }
    if units == offset {
        Ok(text.len())
    } else {
        Err(invalid())
    }
}

fn supported(mark: &str) -> bool {
    matches!(mark, "strong" | "em" | "s" | "mark" | "code" | "u")
}

pub(crate) fn format(
    root: &mut Value,
    path: &[usize],
    start: usize,
    end: usize,
    style: &str,
    now: &str,
) -> Result<()> {
    if path.is_empty() || path.len() > 64 || start >= end || (!supported(style) && style != "clear")
    {
        return Err(invalid());
    }
    let (&last, parents) = path.split_last().ok_or_else(invalid)?;
    let mut parent = root;
    for &i in parents {
        parent = parent
            .get_mut("Children")
            .and_then(|a| a.get_mut(i))
            .ok_or_else(invalid)?;
        touch(parent, now)?;
    }
    if !matches!(
        parent["Type"].as_str(),
        Some("NodeParagraph" | "NodeHeading" | "NodeTableCell")
    ) {
        return Err(invalid());
    }
    let nodes = parent["Children"].as_array_mut().ok_or_else(invalid)?;
    let node = nodes.get(last).ok_or_else(invalid)?;
    if node.get("ID").is_some() || node.get("Children").is_some() {
        return Err(invalid());
    }
    let mut marks = vec![];
    let text = match node["Type"].as_str() {
        Some("NodeText") => node["Data"].as_str(),
        Some("NodeTextMark") => {
            for kind in node["TextMarkType"]
                .as_str()
                .ok_or_else(invalid)?
                .split_whitespace()
            {
                if !supported(kind) {
                    return Err(invalid());
                }
                marks.push(kind)
            }
            node["TextMarkTextContent"].as_str()
        }
        _ => None,
    }
    .ok_or_else(invalid)?;
    let from = boundary(text, start)?;
    let to = boundary(text, end)?;
    let prior = marks.join(" ");
    if style == "clear" {
        marks.clear()
    } else if marks.contains(&style) {
        marks.retain(|s| *s != style)
    } else {
        marks.push(style)
    }
    let current = marks.join(" ");
    let mut replacements = Vec::new();
    for (part, kind) in [
        (&text[..from], &prior),
        (&text[from..to], &current),
        (&text[to..], &prior),
    ] {
        if part.is_empty() {
            continue;
        }
        let mut fragment = node.clone();
        let fields = fragment.as_object_mut().ok_or_else(invalid)?;
        if kind.is_empty() {
            fields.remove("TextMarkType");
            fields.remove("TextMarkTextContent");
            fragment["Type"] = json!("NodeText");
            fragment["Data"] = json!(part);
        } else {
            fields.remove("Data");
            fragment["Type"] = json!("NodeTextMark");
            fragment["TextMarkType"] = json!(kind);
            fragment["TextMarkTextContent"] = json!(part);
        }
        replacements.push(fragment);
    }
    nodes.splice(last..=last, replacements);
    Ok(())
}
