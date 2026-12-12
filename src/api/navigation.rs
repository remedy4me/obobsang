//! Block adjacency follows the AST. Breadcrumbs additionally introduce the
//! hierarchy implied by preceding headings in each container.
use super::{
    Document, INVALID_ID, NOT_FOUND, bad_type,
    children::{container, filtered_content, kind, subtype},
    escape, load,
    order::{Position, children, id, is_block, locate},
    required_string, string_array, valid,
};
use crate::{Error, Result, siyuan};
use rusqlite::Connection;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

const INFO: &str = "/api/block/getBlockTreeInfos";
const RELEVANT: &str = "/api/block/getBlockRelevantIDs";
const CHILDREN: &str = "/api/block/getBlockBreadcrumbChildren";

pub(super) fn query(db: &Connection, path: &str, body: &Value) -> Result<Value> {
    let keys = string_array(body, "ids", path == INFO)?;
    let key = if path == INFO && body["id"].is_null() {
        ""
    } else {
        required_string(body, "id")?
    };
    if !body["notebook"].is_null() {
        required_string(body, "notebook")?;
    }
    let excluded = if matches!(path, INFO | RELEVANT) {
        vec![]
    } else {
        string_array(body, "excludeTypes", false)?
    };
    if path == INFO {
        if valid(key) && !super::exists(db, key)? {
            return Err(NOT_FOUND);
        }
        return infos(db, &keys);
    }
    for extra in keys {
        if valid(extra) && !super::exists(db, extra)? {
            return Err(NOT_FOUND);
        }
    }
    if !valid(key) {
        return match path {
            CHILDREN => Err(INVALID_ID),
            RELEVANT => Err(Error::Api {
                code: -1,
                msg: "tree not found".into(),
                data: json!({"closeTimeout":7000}),
            }),
            _ => Ok(json!([])),
        };
    }
    let doc = load(db, key)?.ok_or(NOT_FOUND)?;
    let mut route = vec![];
    if !locate(std::slice::from_ref(&doc.root), key, &mut route) {
        return Err(NOT_FOUND);
    }
    let (current, ancestors) = route.split_last().ok_or(NOT_FOUND)?;
    match path {
        RELEVANT => {
            // The relevant-IDs endpoint skips one paired block IAL, unlike
            // tree infos which seek the closest named block in each direction.
            let adjacent = |step: isize| {
                let get = |delta| {
                    current
                        .at
                        .checked_add_signed(delta)
                        .and_then(|i| current.siblings.get(i))
                };
                let neighbor = get(step);
                let node = if neighbor.is_some_and(|n| kind(n) == "NodeKramdownBlockIAL") {
                    get(step * 2)
                } else {
                    neighbor
                };
                node.map(id).unwrap_or_default()
            };
            Ok(
                json!({"parentID":ancestors.last().map(|p|id(p.node())).unwrap_or_default(),
            "previousID":adjacent(-1),"nextID":adjacent(1)}),
            )
        }
        CHILDREN => page(*current, body, &excluded),
        _ => breadcrumb(db, &doc, &route, &excluded),
    }
}

fn infos(db: &Connection, keys: &[&str]) -> Result<Value> {
    let mut lookup=db.prepare_cached("SELECT s.note FROM source_blocks s JOIN notes n ON n.id=s.note WHERE s.block=? AND n.trash=0 LIMIT 2")?;
    let mut groups = HashMap::<i64, HashSet<&str>>::new();
    for &key in keys.iter().filter(|k| valid(k)) {
        let mut rows = lookup.query([key])?;
        let note = rows.next()?.ok_or(NOT_FOUND)?.get(0)?;
        if rows.next()?.is_some() {
            return Err(Error::Invalid("存在重复块 ID"));
        }
        groups.entry(note).or_default().insert(key);
    }
    let mut result = Map::new();
    for keys in groups.values() {
        let doc = load(db, keys.iter().next().ok_or(NOT_FOUND)?)?.ok_or(NOT_FOUND)?;
        collect(
            std::slice::from_ref(&doc.root),
            &Value::Null,
            keys,
            &mut result,
        );
    }
    Ok(Value::Object(result))
}

fn collect(nodes: &[Value], parent: &Value, keys: &HashSet<&str>, out: &mut Map<String, Value>) {
    let named = |n: &&Value| !id(n).is_empty() && is_block(n);
    let mut prev = &Value::Null;
    for (i, n) in nodes.iter().enumerate() {
        if keys.contains(id(n)) {
            let next = nodes[i + 1..].iter().find(named).unwrap_or(&Value::Null);
            let mut entry = json!({"id":id(n),"type":kind(n),"parentID":id(parent),"parentType":kind(parent),
                "previousID":id(prev),"previousType":kind(prev),"nextID":id(next),"nextType":kind(next)});
            if kind(n) == "NodeHeading" {
                entry["headingChildren"] = json!(
                    nodes[i + 1..]
                        .iter()
                        .find(|x| is_block(x) && kind(x) != "NodeKramdownBlockIAL"
                            || kind(x) == "NodeSuperBlockCloseMarker")
                        .is_some_and(|x| kind(x) != "NodeSuperBlockCloseMarker"
                            && (kind(x) != "NodeHeading" || level(x) > level(n)))
                );
            }
            out.insert(id(n).to_owned(), entry);
        }
        let owner = if named(&n) {
            prev = n;
            n
        } else {
            parent
        };
        if !children(n).is_empty() {
            collect(children(n), owner, keys, out);
        }
    }
}

fn level(n: &Value) -> u64 {
    n["HeadingLevel"].as_u64().unwrap_or_default()
}

// A heading owns its following siblings up to the next heading at the same
// or shallower level. Yield only the first level; pagination precedes naming.
fn direct(pos: Position<'_>) -> impl Iterator<Item = Position<'_>> {
    let node = pos.node();
    let (siblings, start, base) = if kind(node) == "NodeHeading" {
        (pos.siblings, pos.at + 1, Some(level(node)))
    } else if container(node) {
        (children(node), 0, None)
    } else {
        (&[][..], 0, None)
    };
    let mut last = None;
    (start..siblings.len())
        .map(move |at| Position { siblings, at })
        .filter(|p| is_block(p.node()) && kind(p.node()) != "NodeKramdownBlockIAL")
        .take_while(move |p| {
            base.is_none_or(|v| kind(p.node()) != "NodeHeading" || level(p.node()) > v)
        })
        .filter(move |p| {
            let n = p.node();
            if kind(n) != "NodeHeading" {
                return last.is_none();
            }
            let l = level(n);
            if last.is_some_and(|v| v < l) {
                return false;
            }
            last = Some(l);
            true
        })
}

fn page(pos: Position<'_>, body: &Value, excluded: &[&str]) -> Result<Value> {
    let number = |field: &str| -> Result<usize> {
        let v = &body[field];
        if v.is_null() {
            return Ok(0);
        }
        Ok(v.as_f64().ok_or_else(|| bad_type(field, v, "float64"))? as usize)
    };
    let offset = number("offset")?;
    let limit = match number("limit")? {
        0 => 64,
        n => n.min(256),
    };
    let mut descendants = direct(pos).skip(offset);
    let mut items = vec![];
    for child in descendants.by_ref().take(limit) {
        let mut entry = item(child.node(), label(child.node(), excluded, true)?);
        if direct(child).next().is_some() {
            entry["hasChildren"] = json!(true);
        }
        items.push(entry);
    }
    Ok(json!({"items":items,"hasMore":descendants.next().is_some()}))
}

fn item(n: &Value, name: String) -> Value {
    json!({"id":id(n),"name":name,"type":kind(n),"subType":subtype(n),"children":null})
}

fn skip_parent(n: &Value) -> bool {
    matches!(
        kind(n),
        "NodeList" | "NodeMindmap" | "NodeSuperBlock" | "NodeBlockquote" | "NodeCallout"
    )
}

pub(super) fn label(n: &Value, excluded: &[&str], prefer_name: bool) -> Result<String> {
    if kind(n) == "NodeAttributeView" {
        return Err(Error::Invalid("暂不支持数据库块面包屑"));
    }
    if prefer_name && let Some(name) = n["Properties"]["name"].as_str().filter(|s| !s.is_empty()) {
        return Ok(escape(&siyuan::decode_entities(name)));
    }
    let mut leaf = n;
    if skip_parent(n) || matches!(kind(n), "NodeListItem" | "NodeMindmapItem") {
        while container(leaf) {
            let Some(child) = children(leaf).iter().find(|v| is_block(v)) else {
                break;
            };
            leaf = child;
        }
    }
    let mut text = String::new();
    filtered_content(leaf, &mut text, excluded, false);
    let clean = siyuan::decode_entities(text.trim()).replace(['\n', '\u{200b}'], "");
    Ok(escape(&clean.chars().take(1024).collect::<String>()))
}

pub(super) fn breadcrumb(
    db: &Connection,
    doc: &Document,
    route: &[Position<'_>],
    excluded: &[&str],
) -> Result<Value> {
    let mut path = vec![];
    for (i, pos) in route.iter().enumerate() {
        let n = pos.node();
        let mut limit = if kind(n) == "NodeHeading" {
            level(n)
        } else {
            16
        };
        let parent = if i > 0 { kind(route[i - 1].node()) } else { "" };
        if parent != "NodeListItem" {
            let mut headings = vec![];
            for prev in pos.siblings[..pos.at].iter().rev() {
                let h = if kind(prev) == "NodeSuperBlock" {
                    children(prev)
                        .iter()
                        .rev()
                        .find(|v| kind(v) == "NodeHeading")
                        .unwrap_or(prev)
                } else {
                    prev
                };
                if kind(h) == "NodeHeading" && level(h) < limit {
                    limit = level(h);
                    headings.push(item(h, label(h, excluded, false)?));
                }
            }
            path.extend(headings.into_iter().rev());
        }
        let current = i + 1 == route.len();
        if (!current && skip_parent(n))
            || (kind(n) == "NodeParagraph"
                && parent == "NodeListItem"
                && pos.at + 1 == pos.siblings.len()
                && (pos.at == 0 || kind(&pos.siblings[pos.at - 1]) == "NodeTaskListItemMarker"))
        {
            continue;
        }
        let name = if current {
            String::new()
        } else if kind(n) == "NodeDocument" {
            let mut prefix = doc.book_name.clone();
            if id(n) != doc.book {
                prefix.push_str(&doc.path(db, true)?);
            }
            escape(&prefix)
        } else {
            label(n, excluded, true)?
        };
        path.push(item(n, name));
    }
    Ok(Value::Array(path))
}
