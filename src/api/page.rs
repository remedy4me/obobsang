//! Native editor pages. The cursor's AST index includes inline nodes, while
//! the document's blockCount and requested index count top-level blocks.
use super::{
    INVALID_ID, bad_type, docs, heading_numbers, load, optional_bool,
    order::{Position, children, heading_range, id, is_block, locate},
    refs, required, valid,
};
use crate::{
    Error, Result,
    block_dom::{Folds, render_page},
};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::HashMap;

const LIMIT: Error = Error::Invalid("文档分页参数或内容超出限制");
const UNSUPPORTED: Error = Error::Invalid("暂不支持此文档加载方式");
const DYNAMIC: usize = 192;

fn missing() -> Error {
    Error::Api {
        code: 1,
        msg: "tree not found".into(),
        data: Value::Null,
    }
}
fn number(v: &Value, key: &str, default: usize, max: usize) -> Result<usize> {
    if v[key].is_null() {
        return Ok(default);
    }
    if !v[key].is_number() {
        return Err(bad_type(key, &v[key], "float64"));
    }
    v[key]
        .as_u64()
        .filter(|n| *n <= max as u64)
        .map(|n| n as usize)
        .ok_or(LIMIT)
}

#[derive(Default, Clone, Copy)]
struct Width {
    nodes: usize,
    blocks: usize,
    scroll: usize,
}

fn width(node: &Value) -> Width {
    let mut w = Width {
        nodes: 1,
        ..Width::default()
    };
    let count = is_block(node)
        && !matches!(
            node["Type"].as_str(),
            Some("NodeList" | "NodeMindmap" | "NodeBlockquote" | "NodeSuperBlock" | "NodeCallout")
        );
    let folded = count && node["Properties"]["fold"] == "1";
    w.blocks = usize::from(count);
    for child in children(node) {
        let c = width(child);
        w.nodes += c.nodes;
        if !folded {
            w.blocks += c.blocks
        }
        w.scroll += c.scroll;
    }
    w.scroll += w.blocks;
    w
}

fn heading(n: &Value) -> u64 {
    if n["Type"] == "NodeHeading" {
        n["HeadingLevel"].as_u64().unwrap_or(7)
    } else {
        7
    }
}
fn parent_heading(pos: Position<'_>) -> Option<&str> {
    pos.siblings[..pos.at]
        .iter()
        .rev()
        .find(|n| heading(n) < heading(pos.node()))
        .map(id)
}

pub(super) fn hidden(nodes: &[Value]) -> Vec<Option<&str>> {
    let mut folds = Folds::default();
    nodes.iter().map(|n| folds.advance(n)).collect()
}

struct Cursor<'a> {
    pos: Position<'a>,
    parent: &'a str,
    parent2: &'a str,
    index: usize,
}

fn cursor<'a>(
    root: &'a Value,
    key: &str,
    mode: usize,
    input: usize,
    widths: &[Width],
) -> Result<Cursor<'a>> {
    let nodes = children(root);
    let mut index = input;
    let mut pos = Position {
        siblings: nodes,
        at: 0,
    };
    let mut parent = id(root);
    let mut heading_pos = None;
    let mut located = false;
    if key == id(root) {
        if mode == 4 {
            pos.at = nodes.len() - 1;
            located = true;
            index += 1 + widths.iter().map(|w| w.nodes).sum::<usize>();
        }
        if index > 0 && index <= nodes.len() {
            pos.at = index - 1;
            if let Some(fold) = hidden(nodes)[pos.at] {
                pos.at = nodes
                    .iter()
                    .position(|n| id(n) == fold)
                    .ok_or(UNSUPPORTED)?;
            }
            located = true;
        }
    } else {
        let mut path = vec![];
        if !locate(nodes, key, &mut path) {
            return Err(missing());
        }
        if index == 0 && mode != 0 {
            index = 1;
            for step in &path {
                index += 1 + step.siblings[..step.at]
                    .iter()
                    .map(|n| width(n).nodes)
                    .sum::<usize>();
            }
            pos = path[0];
            located = true;
        } else {
            pos = *path.last().ok_or(UNSUPPORTED)?;
            if path.len() > 1 {
                let up = path[path.len() - 2];
                parent = id(up.node());
                if pos.node()["Type"] == "NodeListItem" {
                    // treenode.HeadingParent starts at the list, not the
                    // item. With no heading it returns the list's parent.
                    let container = if path.len() > 2 {
                        path[path.len() - 3].node()
                    } else {
                        root
                    };
                    heading_pos = Some((up, id(container)))
                }
            }
        }
    }
    if !located && index > 1 {
        let mut offset = index - 1;
        for (at, w) in widths.iter().enumerate() {
            if offset <= w.nodes {
                pos = Position {
                    siblings: nodes,
                    at,
                };
                parent = id(root);
                heading_pos = None;
                break;
            }
            offset -= w.nodes;
        }
    }
    let (at, fallback) = heading_pos.unwrap_or((pos, parent));
    let parent2 = parent_heading(at).unwrap_or(fallback);
    Ok(Cursor {
        pos,
        parent,
        parent2,
        index,
    })
}

fn window<'a>(
    pos: Position<'a>,
    doc: bool,
    mode: usize,
    input: usize,
    size: usize,
) -> (Vec<&'a Value>, bool) {
    let nodes = pos.siblings;
    let covered = hidden(nodes);
    let visible = |i: &usize| covered[*i].is_none();
    let mut out = vec![];
    let mut count = 0;
    // The native threshold is tested *after* appending a block, and the
    // first block costs one even for lists with multiple descendants.
    let weight = |n: &Value, count: usize| if count == 0 { 1 } else { width(n).blocks };
    if matches!(mode, 1 | 3 | 4) {
        let bound = if mode == 3 && input > 0 { 1 } else { size };
        let end = pos.at + usize::from(mode != 1);
        for i in (0..end).rev().filter(visible) {
            out.push(&nodes[i]);
            count += weight(&nodes[i], count);
            if count > bound {
                break;
            }
        }
        out.reverse();
        if mode != 3 {
            return (out, mode == 4 || pos.at == 0);
        }
    }
    let next = pos.at + 1;
    let mut eof = next == nodes.len();
    if mode == 2 && pos.node()["Type"] == "NodeHeading" && pos.node()["Properties"]["fold"] == "1" {
        eof = !((next..nodes.len()).any(|i| heading(&nodes[i]) <= heading(pos.node())));
    }
    if mode == 0 {
        if !doc || covered[pos.at].is_none() {
            out.push(pos.node())
        }
        if !doc && heading(pos.node()) == 7 {
            return (out, false);
        }
    }
    let bound = if mode == 3 {
        size - count.min(size / 2 + size % 2)
    } else {
        size
    };
    count = 0;
    for i in (next..nodes.len()).filter(visible) {
        // Zoom into a nested heading: the superblock's closing marker
        // belongs to the outer layout and cannot form a standalone block.
        if mode == 0
            && !doc
            && (heading(&nodes[i]) <= heading(pos.node())
                || nodes[i]["Type"] == "NodeSuperBlockCloseMarker")
        {
            break;
        }
        out.push(&nodes[i]);
        count += if mode == 0 && !doc {
            1
        } else {
            weight(&nodes[i], count)
        };
        if count > bound {
            break;
        }
    }
    (out, mode == 2 && eof)
}

fn range<'a>(nodes: &'a [Value], start: &str, end: &str) -> Option<(Vec<&'a Value>, bool, usize)> {
    let at = nodes.iter().position(|n| id(n) == start)?;
    let covered = hidden(nodes);
    let mut out = vec![];
    let mut eof = false;
    for i in at..nodes.len() {
        if covered[i].is_some() {
            continue;
        }
        out.push(&nodes[i]);
        if i != at && id(&nodes[i]) == end {
            eof = i + 1 == nodes.len();
            break;
        }
        if out.len() == DYNAMIC {
            break;
        }
    }
    let index = 2 + nodes[..at].iter().map(|n| width(n).nodes).sum::<usize>();
    Some((out, eof, index))
}

pub(in crate::api) fn expand_heading(node: &Value) -> bool {
    children(node).iter().all(|n| {
        n["TextMarkType"] == "block-ref"
            || n["Type"] == "NodeHeadingC8hMarker"
            || n["Type"] == "NodeText" && n["Data"].as_str().is_some_and(|s| s.trim().is_empty())
    })
}

// Keep keyword extraction local to the current document. No SQL, regular
// expression or script text from the request is passed to an interpreter.
fn search(root: &Value, query: &str) -> Result<(Value, Option<regex::Regex>)> {
    if query.is_empty() {
        return Ok((Value::Null, None));
    }
    if query.len() > 1024 || query.chars().any(|c| !c.is_alphanumeric()) {
        return Err(UNSUPPORTED);
    }
    let pattern = regex::RegexBuilder::new(&regex::escape(query))
        .case_insensitive(true)
        .build()
        .map_err(|_| LIMIT)?;
    let mut stack = vec![root];
    let mut keywords = vec![];
    while let Some(node) = stack.pop() {
        if node["Type"] == "NodeText"
            && let Some(text) = node["Data"].as_str()
            && let Some(m) = pattern.find(text)
        {
            if !keywords.contains(&m.as_str()) {
                keywords.push(m.as_str())
            }
            if keywords.len() > 128 {
                return Err(LIMIT);
            }
        }
        stack.extend(children(node).iter().rev());
    }
    if keywords.is_empty() {
        Ok((Value::Null, None))
    } else {
        Ok((json!(keywords), Some(pattern)))
    }
}

pub(super) fn query(db: &Connection, v: &Value) -> Result<Value> {
    let key = required(v, "id")?
        .as_str()
        .ok_or(Error::Invalid("Field [id] should be of type [String]"))?
        .trim();
    if !valid(key) {
        return Err(INVALID_ID);
    }
    let mode = number(v, "mode", 0, 4)?;
    let input = number(v, "index", 0, 1_000_000)?;
    let mut size = number(v, "size", 102400, 102400)?;
    let info = optional_bool(v, "includeDocInfo")?;
    let backlink = optional_bool(v, "isBacklink")?;
    let query = if v["query"].is_null() {
        ""
    } else {
        v["query"]
            .as_str()
            .ok_or_else(|| bad_type("query", &v["query"], "string"))?
    };
    if (backlink
        && (mode != 0
            || !v["originalRefBlockIDs"].is_null() && v["originalRefBlockIDs"] != json!({})))
        || (!query.is_empty()
            && (number(v, "queryMethod", 0, 0)? != 0
                || !v["queryTypes"].is_null()
                || !v["querySubTypes"].is_null()))
    {
        return Err(UNSUPPORTED);
    }
    optional_bool(v, "highlight")?;
    let doc = load(db, key)?.ok_or_else(missing)?;
    if !v["notebook"].is_null() && v["notebook"] != "" && v["notebook"] != doc.book {
        return Err(missing());
    }
    let root = id(&doc.root);
    let nodes = children(&doc.root);
    if nodes.len() > 100000 || v["reqId"].to_string().len() > 65536 {
        return Err(LIMIT);
    }
    let widths = nodes.iter().map(width).collect::<Vec<_>>();
    let scroll = 1 + widths.iter().map(|w| w.scroll).sum::<usize>() > DYNAMIC;
    let is_doc = key == root;
    let mut result = json!({
        "id":key,"mode":mode,"rootID":root,"parentID":root,"parent2ID":root,
        "type":"NodeDocument","content":"","blockCount":nodes.len(),"eof":true,
        "scroll":scroll,"box":doc.book,"path":doc.path(db,false)?,"isSyncing":false,
        "isBacklinkExpand":false,"keywords":null,"headingNumbers":null,
        "publishAccessRequired":false,"reqId":v["reqId"]
    });
    if info {
        result["docInfo"] = docs::info(db, root, &doc, true, true)?
    }
    if nodes.is_empty() {
        return Ok(result);
    }
    let mut c = cursor(&doc.root, key, mode, input, &widths)?;
    let selected = match (&v["startID"], &v["endID"]) {
        (Value::Null, Value::Null) => None,
        (Value::String(a), Value::String(b)) => {
            size = DYNAMIC;
            if scroll { range(nodes, a, b) } else { None }
        }
        _ => return Err(UNSUPPORTED),
    };
    let (page, eof) = if backlink {
        let node = c.pos.node();
        if !matches!(node["Type"].as_str(), Some("NodeParagraph" | "NodeHeading")) {
            return Err(UNSUPPORTED);
        }
        result["isBacklinkExpand"] = json!(node["Type"] != "NodeHeading" || expand_heading(node));
        let mut group = vec![node];
        group.extend(heading_range(c.pos));
        (group, false)
    } else if let Some((page, eof, offset)) = selected {
        c.index += offset;
        (page, eof)
    } else {
        window(c.pos, is_doc, mode, input, size)
    };
    let counts = ref_counts(db, root)?;
    let (keywords, pattern) = search(&doc.root, query)?;
    result["keywords"] = keywords;
    let mark = pattern.as_ref().filter(|_| v["highlight"] != false);
    result["content"] = json!(render_page(
        &page,
        c.index,
        &counts,
        mark,
        (!is_doc).then_some(key)
    )?);
    result["eof"] = json!(eof);
    result["parentID"] = json!(c.parent);
    result["parent2ID"] = json!(c.parent2);
    if !is_doc {
        result["type"] = c.pos.node()["Type"].clone()
    }
    if !backlink && matches!(mode, 0 | 3) {
        result["headingNumbers"] = heading_numbers(&doc.root)?
    }
    Ok(result)
}

pub(super) fn ref_counts(db: &Connection, root: &str) -> Result<HashMap<String, usize>> {
    let mut stmt=db.prepare_cached("SELECT n.id FROM source_blocks s JOIN notes n ON n.id=s.note WHERE s.block=? AND n.trash=0 LIMIT 2")?;
    let mut rows = stmt.query([root])?;
    let note = rows.next()?.ok_or_else(missing)?.get(0)?;
    if rows.next()?.is_some() {
        return Err(Error::Invalid("文档 ID 不唯一"));
    }
    let mut counts = HashMap::new();
    for targets in refs::backlinks(db, note, None)?.refs.into_values() {
        for target in targets {
            *counts.entry(target).or_default() += 1;
        }
    }
    Ok(counts)
}
