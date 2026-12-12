//! SiYuan block children and visibility, computed from one stored tree.
use super::{
    INVALID_ID, NOT_FOUND, load,
    order::{Position, children, heading_range, id, is_block, locate},
    valid,
};
use crate::{Error, Result, markdown, siyuan};
use rusqlite::Connection;
use serde_json::{Value, json};

const TAIL: &str = "/api/block/getTailChildBlocks";
const FOLD: &str = "/api/block/checkBlockFold";
const PARENT: &str = "/api/block/getUnfoldedParentID";

fn bad_type(field: &str, v: &Value, expected: &str) -> Error {
    let actual = match v {
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
        Value::Null => "null",
    };
    Error::Api {
        code: -1,
        msg: format!(
            "Field [{field}] has an invalid type: json: cannot unmarshal {actual} into Go value of type {expected}"
        ),
        data: Value::Null,
    }
}

pub(super) fn query(db: &Connection, path: &str, body: &Value) -> Result<Value> {
    let key = match body.get("id") {
        None => return Err(Error::Invalid("Field [id] is required")),
        Some(Value::Null) => return Err(Error::Invalid("Field [id] must not be null")),
        Some(Value::String(s)) => s,
        Some(v) => return Err(bad_type("id", v, "string")),
    };
    let limit = if path == TAIL && !body["n"].is_null() {
        body["n"]
            .as_f64()
            .ok_or_else(|| bad_type("n", &body["n"], "float64"))? as usize
    } else {
        0
    };
    // The contract checks additional valid block IDs for all but the
    // lightweight fold check. They do not affect which children are returned.
    if path != FOLD
        && let Some(ids) = body["ids"].as_array()
    {
        if ids.len() > 500 {
            return Err(Error::Invalid("请求的块数量过多"));
        }
        for extra in ids.iter().filter_map(Value::as_str) {
            if valid(extra) && !super::exists(db, extra)? {
                return Err(NOT_FOUND);
            }
        }
    }
    let doc = if valid(key) { load(db, key)? } else { None };
    let Some(doc) = doc else {
        return match path {
            FOLD => Ok(json!({"isFolded":false,"isRoot":false,"isHidden":false})),
            PARENT if !valid(key) => Ok(json!({"parentID":""})),
            _ if valid(key) => Err(NOT_FOUND),
            _ => Err(INVALID_ID),
        };
    };
    let node = doc.find(key)?;
    let mut route = Vec::new();
    if !locate(std::slice::from_ref(&doc.root), key, &mut route) {
        return Err(NOT_FOUND);
    }
    if matches!(path, FOLD | PARENT) {
        return Ok(fold_result(node, &route, path == PARENT));
    }
    let nodes = if node["Type"] == "NodeHeading" {
        heading_range(*route.last().ok_or(NOT_FOUND)?)
    } else if container(node) {
        children(node)
    } else {
        &[]
    };
    let blocks = nodes.iter().filter(|n| is_block(n));
    Ok(Value::Array(if path == TAIL {
        blocks
            .rev()
            .take(if limit == 0 || limit > isize::MAX as usize {
                7
            } else {
                limit
            })
            .map(child)
            .collect()
    } else {
        blocks.map(child).collect()
    }))
}

fn folded(n: &Value) -> bool {
    n["Properties"]["fold"] == "1" && n["Properties"]["heading-fold"] != "1"
}

fn fold_result(node: &Value, route: &[Position<'_>], parent_only: bool) -> Value {
    let mut parent_id = id(node);
    let mut is_folded = folded(node);
    let mut hidden = false;
    // Walk toward the root, including semantic headings at each physical
    // level. The outermost folded ancestor is the one visible to the user.
    for (depth, pair) in route.windows(2).rev().enumerate() {
        let parent = pair[0].node();
        let current = pair[1];
        let previous = &current.siblings[..current.at];
        let mut level = if current.node()["Type"] == "NodeHeading" {
            current.node()["HeadingLevel"].as_u64().unwrap_or_default()
        } else {
            16
        };
        for sibling in previous.iter().rev().filter(|n| n["Type"] == "NodeHeading") {
            let candidate = sibling["HeadingLevel"].as_u64().unwrap_or_default();
            if candidate < level {
                level = candidate;
                if folded(sibling) {
                    parent_id = id(sibling);
                    hidden = true;
                    is_folded = true;
                }
            }
        }
        if parent["Type"] != "NodeDocument" && folded(parent) {
            parent_id = id(parent);
            is_folded = true;
            // The first block itself stays visible, not its descendants.
            let retained = depth == 0
                && matches!(kind(parent), "NodeListItem" | "NodeBlockquote")
                && is_block(node)
                && node["Type"] != "NodeKramdownBlockIAL"
                && !previous
                    .iter()
                    .any(|n| is_block(n) && n["Type"] != "NodeKramdownBlockIAL");
            hidden |= !retained;
        }
    }
    if parent_only {
        json!({"parentID":if is_block(node) {parent_id} else {""}})
    } else {
        json!({"isFolded":is_folded,"isHidden":hidden,"isRoot":route.len()==1})
    }
}

fn kind(n: &Value) -> &str {
    n["Type"].as_str().unwrap_or_default()
}

fn container(n: &Value) -> bool {
    matches!(
        kind(n),
        "NodeDocument"
            | "NodeBlockquote"
            | "NodeList"
            | "NodeListItem"
            | "NodeFootnotesDefBlock"
            | "NodeFootnotesDef"
            | "NodeSuperBlock"
            | "NodeCallout"
            | "NodeTabs"
            | "NodeTabItem"
            | "NodeMindmap"
            | "NodeMindmapItem"
    )
}

fn child(n: &Value) -> Value {
    let ty = match kind(n) {
        "NodeHeading" => "h",
        "NodeList" => "l",
        "NodeListItem" => "i",
        "NodeCodeBlock" => "c",
        "NodeMathBlock" => "m",
        "NodeTable" => "t",
        "NodeBlockquote" => "b",
        "NodeSuperBlock" => "s",
        "NodeParagraph" => "p",
        "NodeHTMLBlock" => "html",
        "NodeBlockQueryEmbed" => "query_embed",
        "NodeAttributeView" => "av",
        "NodeKramdownBlockIAL" => "ial",
        "NodeIFrame" => "iframe",
        "NodeWidget" => "widget",
        "NodeThematicBreak" => "tb",
        "NodeVideo" => "video",
        "NodeAudio" => "audio",
        "NodeCustomBlock" => "custom",
        "NodeCallout" => "callout",
        "NodeTabs" => "tabs",
        "NodeTabItem" => "tab",
        "NodeMindmap" => "mindmap",
        "NodeMindmapItem" => "mindmap_item",
        "NodeDocument" => "d",
        _ => "",
    };
    let subtype = match ty {
        "l" | "i" | "mindmap" | "mindmap_item" => {
            match n["ListData"]["Typ"].as_i64().unwrap_or_default() {
                0 => "u",
                1 => "o",
                3 => "t",
                _ => "",
            }
            .to_owned()
        }
        "h" => n["HeadingLevel"]
            .as_u64()
            .filter(|v| (1..=6).contains(v))
            .map(|v| format!("h{v}"))
            .unwrap_or_default(),
        "callout" => n["CalloutType"].as_str().unwrap_or_default().to_owned(),
        _ => String::new(),
    };
    let mut content = String::new();
    static_content(n, &mut content);
    let mut result = json!({"id":id(n),"type":ty});
    for (field, text) in [
        ("subType", subtype),
        ("content", content),
        ("markdown", standard_md(n)),
    ] {
        if !text.is_empty() {
            result[field] = Value::String(text);
        }
    }
    result
}

fn mark_has(n: &Value, style: &str) -> bool {
    n["TextMarkType"]
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .any(|s| s == style)
}

// Static visible text, with the spaces used by SiYuan's block index. Do
// not load assets, execute embeds, expand databases or include inline memos.
fn static_content(n: &Value, out: &mut String) {
    let data = n["Data"].as_str().unwrap_or_default();
    match kind(n) {
        "NodeText"
        | "NodeCodeBlockCode"
        | "NodeMathBlockContent"
        | "NodeHTMLBlock"
        | "NodeCustomBlock"
        | "NodeBackslashContent"
        | "NodeLinkTitle" => out.push_str(data),
        "NodeLinkText" | "NodeLinkDest" => {
            out.push_str(data);
            out.push(' ');
        }
        "NodeTextMark" => {
            let tag = mark_has(n, "tag");
            if tag {
                out.push('#');
            }
            if mark_has(n, "inline-math") {
                out.push_str(n["TextMarkInlineMathContent"].as_str().unwrap_or_default());
            } else {
                out.push_str(&siyuan::mark_text(n));
            }
            if tag {
                out.push('#');
            }
            if mark_has(n, "a") {
                for key in ["TextMarkATitle", "TextMarkAHref"] {
                    if let Some(value) = n[key].as_str().filter(|s| !s.is_empty()) {
                        out.push(' ');
                        out.push_str(&siyuan::decode_entities(value));
                    }
                }
            }
        }
        "NodeTableCell" if !out.is_empty() && !out.ends_with(' ') => out.push(' '),
        _ if container(n) => {
            if !out.ends_with(' ') {
                out.push(' ');
            }
            if kind(n) == "NodeCallout" {
                for key in ["CalloutType", "CalloutIcon", "CalloutTitle"] {
                    if let Some(value) = n[key].as_str().filter(|s| !s.is_empty()) {
                        out.push_str(value);
                        out.push(' ');
                    }
                }
            }
        }
        _ => (),
    }
    for c in children(n) {
        static_content(c, out);
    }
}

// The block API returns standard Markdown (without Kramdown IAL). Its raw
// text, references and isolated list items differ from portable .md export.
fn standard_md(n: &Value) -> String {
    let join = |sep: &str| {
        children(n)
            .iter()
            .map(standard_md)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(sep)
    };
    match kind(n) {
        "NodeText" => n["Data"].as_str().unwrap_or_default().to_owned(),
        "NodeTextMark" if mark_has(n, "block-ref") => {
            let target = n["TextMarkBlockRefID"].as_str().unwrap_or_default();
            let quote = if n["TextMarkBlockRefSubtype"] == "d" {
                '\''
            } else {
                '"'
            };
            let label = n["TextMarkTextContent"].as_str().unwrap_or_default();
            if label.is_empty() {
                format!("(({target}))")
            } else {
                format!("(({target} {quote}{label}{quote}))")
            }
        }
        "NodeTextMark" if mark_has(n, "inline-math") => format!(
            "${}$",
            n["TextMarkInlineMathContent"].as_str().unwrap_or_default()
        ),
        "NodeParagraph" => join(""),
        "NodeHeading" => format!(
            "{} {}",
            "#".repeat(n["HeadingLevel"].as_u64().unwrap_or(1).clamp(1, 6) as usize),
            join("")
        ),
        "NodeBlockquote" => join("\n\n")
            .lines()
            .map(|line| {
                if line.is_empty() {
                    ">".to_owned()
                } else {
                    format!("> {line}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        "NodeList" => join("\n"),
        "NodeListItem" => {
            let marker = if n["ListData"]["Typ"] == 1 {
                format!("{}. ", n["ListData"]["Num"].as_u64().unwrap_or(1))
            } else {
                "- ".into()
            };
            let task = markdown::task_prefix(n, false, 'X');
            let body = join("\n").replace('\n', &format!("\n{}", " ".repeat(marker.len())));
            format!("{marker}{task}{body}")
        }
        _ => markdown::render(n),
    }
}
