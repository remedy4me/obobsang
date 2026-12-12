//! Edit Lute's inline marks and display math blocks without rewriting other nodes.
use crate::{Error, Result, blocks};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MathEdit {
    Create {
        index: usize,
        source: String,
    },
    Append {
        index: usize,
        source: String,
    },
    Replace {
        path: Vec<usize>,
        source: String,
    },
    Convert {
        path: Vec<usize>,
        start: usize,
        end: usize,
    },
}

const INVALID: Error = Error::Invalid("公式结构或位置无效，无法安全修改");
const MATH: &str = "TextMarkInlineMathContent";

pub(crate) fn formula(source: &str, inline: bool) -> Result<String> {
    if source.len() > 32 * 1024
        || source.trim().is_empty()
        || source
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t'))
    {
        return Err(Error::Invalid("公式不能为空、含无效控制字符或超过 32 KiB"));
    }
    if !inline {
        return Ok(source.replace("\r\n", "\n").replace('\r', "\n"));
    }
    if source.contains(['\r', '\n']) {
        return Err(Error::Invalid("行内公式不能换行"));
    }
    // Lute parse/transform.go uses EscapeHTML for inline math only.
    Ok(crate::siyuan::encode_mark(source))
}

fn inline_mark(source: &str) -> Result<Value> {
    Ok(json!({"Type":"NodeTextMark","TextMarkType":"inline-math",
              "TextMarkInlineMathContent":formula(source,true)?}))
}

fn writable(node: &Value) -> Result<()> {
    let fields = node.as_object().ok_or(INVALID)?;
    if fields
        .keys()
        .any(|k| k.eq_ignore_ascii_case("TableCellRich"))
        || !node["Properties"].is_null()
            && node["Properties"].as_object().is_none_or(|p| {
                p.keys()
                    .any(|k| k.eq_ignore_ascii_case("custom-sy-table-rich"))
            })
    {
        return Err(INVALID);
    }
    Ok(())
}

fn leaf(node: &Value) -> Result<()> {
    writable(node)?;
    if !node["Children"].is_null() && !node["Children"].as_array().is_some_and(Vec::is_empty) {
        return Err(INVALID);
    }
    Ok(())
}

fn is_inline_parent(node: &Value) -> bool {
    matches!(
        node["Type"].as_str(),
        Some("NodeParagraph" | "NodeHeading" | "NodeTableCell")
    )
}

fn replace(parent: &mut Value, index: usize, source: &str, now: &str) -> Result<()> {
    let nodes = parent["Children"].as_array().ok_or(INVALID)?;
    let target = nodes.get(index).ok_or(INVALID)?;
    leaf(target)?;
    let (key, value) = match target["Type"].as_str() {
        Some("NodeTextMark") if is_inline_parent(parent) => {
            let mut seen = std::collections::HashSet::new();
            for kind in target["TextMarkType"]
                .as_str()
                .ok_or(INVALID)?
                .split_whitespace()
            {
                if !seen.insert(kind)
                    || !matches!(
                        kind,
                        "inline-math"
                            | "strong"
                            | "em"
                            | "mark"
                            | "u"
                            | "s"
                            | "sup"
                            | "sub"
                            | "text"
                    )
                {
                    return Err(INVALID);
                }
            }
            if !seen.contains("inline-math") || !target[MATH].is_string() {
                return Err(INVALID);
            }
            (MATH, formula(source, true)?)
        }
        Some("NodeMathBlockContent") if parent["Type"] == "NodeMathBlock" => {
            if index != 1
                || nodes.len() != 3
                || nodes[0]["Type"] != "NodeMathBlockOpenMarker"
                || nodes[2]["Type"] != "NodeMathBlockCloseMarker"
                || !target["Data"].is_string()
            {
                return Err(INVALID);
            }
            leaf(&nodes[0])?;
            leaf(&nodes[2])?;
            ("Data", formula(source, false)?)
        }
        _ => return Err(INVALID),
    };
    let node = &mut parent["Children"][index];
    node[key] = Value::String(value);
    blocks::touch(node, now)
}

fn convert(parent: &mut Value, index: usize, start: usize, end: usize) -> Result<()> {
    if !is_inline_parent(parent) || start >= end {
        return Err(INVALID);
    }
    let nodes = parent
        .get_mut("Children")
        .and_then(Value::as_array_mut)
        .ok_or(INVALID)?;
    let node = nodes.get(index).ok_or(INVALID)?;
    leaf(node)?;
    // A trailing span IAL belongs to the whole styled run and must not
    // accidentally move to the final fragment of a split.
    if nodes
        .get(index + 1)
        .is_some_and(|n| n["Type"] == "NodeKramdownSpanIAL")
        || node["Type"] != "NodeText"
        || node.get("ID").is_some()
        || node["Properties"].get("id").is_some()
        || node
            .as_object()
            .ok_or(INVALID)?
            .keys()
            .any(|k| k.starts_with("TextMark"))
    {
        return Err(INVALID);
    }
    let text = node["Data"].as_str().ok_or(INVALID)?;
    let from = crate::format::boundary(text, start, false)?;
    let to = crate::format::boundary(text, end, false)?;
    let mut mark = node.clone();
    let fields = mark.as_object_mut().ok_or(INVALID)?;
    fields.remove("Data");
    fields.insert("Type".into(), json!("NodeTextMark"));
    fields.insert("TextMarkType".into(), json!("inline-math"));
    fields.insert(MATH.into(), Value::String(formula(&text[from..to], true)?));
    let fragment = |s: &str| {
        let mut piece = node.clone();
        piece["Data"] = json!(s);
        piece
    };
    let mut replacements = Vec::with_capacity(3);
    if from > 0 {
        replacements.push(fragment(&text[..from]));
    }
    replacements.push(mark);
    if to < text.len() {
        replacements.push(fragment(&text[to..]));
    }
    nodes.splice(index..=index, replacements);
    Ok(())
}

fn at_path(
    parent: &mut Value,
    path: &[usize],
    now: &str,
    edit: impl FnOnce(&mut Value, usize) -> Result<()>,
) -> Result<()> {
    writable(parent)?;
    let (&index, rest) = path.split_first().ok_or(INVALID)?;
    if path.len() > 64 {
        return Err(INVALID);
    }
    if rest.is_empty() {
        edit(parent, index)?;
    } else {
        let child = parent
            .get_mut("Children")
            .and_then(|v| v.get_mut(index))
            .ok_or(INVALID)?;
        at_path(child, rest, now, edit)?;
    }
    blocks::touch(parent, now)
}

pub fn apply(db: &Connection, root: &mut Value, edit: MathEdit, now: &str) -> Result<()> {
    if root["Type"] != "NodeDocument" {
        return Err(INVALID);
    }
    match edit {
        MathEdit::Create { index, source } => {
            let nodes = root
                .get_mut("Children")
                .and_then(Value::as_array_mut)
                .ok_or(INVALID)?;
            if index > nodes.len() {
                return Err(INVALID);
            }
            let source = formula(&source, false)?;
            let id = blocks::new_id(db, now)?;
            // Only the enclosing block keeps an ID after Lute reserializes it.
            nodes.insert(
                index,
                json!({
                    "Type":"NodeMathBlock", "ID":id, "Properties":{"id":id,"updated":now},
                    "Children":[
                        {"Type":"NodeMathBlockOpenMarker"},
                        {"Type":"NodeMathBlockContent","Data":source},
                        {"Type":"NodeMathBlockCloseMarker"}
                    ]
                }),
            );
            Ok(())
        }
        MathEdit::Append { index, source } => {
            let block = root
                .get_mut("Children")
                .and_then(|v| v.get_mut(index))
                .ok_or(INVALID)?;
            writable(block)?;
            if !matches!(
                block["Type"].as_str(),
                Some("NodeParagraph" | "NodeHeading")
            ) {
                return Err(INVALID);
            }
            let mark = inline_mark(&source)?;
            if block["Children"].is_null() {
                block["Children"] = json!([]);
            }
            block["Children"].as_array_mut().ok_or(INVALID)?.push(mark);
            blocks::touch(block, now)
        }
        MathEdit::Replace { path, source } => at_path(root, &path, now, |parent, index| {
            replace(parent, index, &source, now)
        }),
        MathEdit::Convert { path, start, end } => at_path(root, &path, now, |parent, index| {
            convert(parent, index, start, end)
        }),
    }
}
