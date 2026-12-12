//! Render only source blocks selected by the same workspace-scoped index as
//! getBacklink2 and getGlobalBacklinks. Client IDs alone grant no visibility.
use super::{
    Cache, Filter, Hit, LARGE, Matches, Request, Signal, legacy, natural_values, required,
    required_string, revision,
};
use crate::{
    Error, Result,
    api::{
        Document, load, navigation,
        order::{Position, children, heading_range, id, locate},
        page, string_array,
    },
    block_dom::{Folds, render_page},
};
use regex::Regex;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

const UNSUPPORTED: Error = Error::Invalid("暂不支持该反链上下文");

// Field order, omission and capitalization all participate in SiYuan's
// Go JSON SHA-256 digests. Keep internal hash records separate from the wire.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Crumb {
    id: String,
    name: String,
    #[serde(rename = "type")]
    kind: String,
    sub_type: String,
    children: Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "referenceBlockID", skip_serializing_if = "String::is_empty")]
    reference: String,
    id: String,
    dom: String,
    block_paths: Vec<Crumb>,
    expand: bool,
    revision: String,
}
#[allow(non_snake_case)]
#[derive(Serialize)]
struct ItemHash<'a> {
    Type: &'a str,
    ReferenceBlockID: &'a str,
    AttributeViewTargets: Option<()>,
    ID: &'a str,
    DOM: &'a str,
    BlockPaths: &'a [Crumb],
    Expand: bool,
}
#[allow(non_snake_case)]
#[derive(Serialize)]
struct ContextHash<'a> {
    DefID: &'a str,
    RefTreeID: &'a str,
    Keyword: &'a str,
    Notebook: &'a str,
    ContainChildren: bool,
    Highlight: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    BlockSort: Option<i64>,
    Items: &'a [Item],
    Keywords: &'a [String],
}

fn failed(message: &str) -> Error {
    Error::Api {
        code: 1,
        msg: message.into(),
        data: Value::Null,
    }
}

fn item(
    source: &Connection,
    doc: &Document,
    hit: &Hit,
    global: bool,
    counts: &std::collections::HashMap<String, usize>,
    pattern: Option<&Regex>,
) -> Result<Item> {
    let mut route = vec![];
    if !locate(std::slice::from_ref(&doc.root), &hit.id, &mut route) {
        return Err(UNSUPPORTED);
    }
    let original = *route.last().ok_or(UNSUPPORTED)?;
    let parent = original.node()["Type"] == "NodeParagraph"
        && page::expand_heading(original.node())
        && children(original.node())
            .iter()
            .any(|n| n["TextMarkBlockRefID"].is_string());
    // The first pure reference in a document or heading propagates its
    // context. Detailed global results retain the requested source ID.
    let mut propagated = false;
    if parent && route.len() == 2 {
        if original.at == 0 {
            route.pop();
            propagated = true;
        } else if original.siblings[original.at - 1]["Type"] == "NodeHeading" {
            route[1] = Position {
                siblings: original.siblings,
                at: original.at - 1,
            };
            propagated = true;
        }
    }
    let pos = *route.last().ok_or(UNSUPPORTED)?;
    let node = pos.node();
    let kind = node["Type"].as_str().ok_or(UNSUPPORTED)?;
    if !(matches!(kind, "NodeParagraph" | "NodeHeading") || propagated && kind == "NodeDocument") {
        return Err(UNSUPPORTED);
    }
    let entry_id = if global { &hit.id } else { id(node) };
    let mut crumbs: Vec<Crumb> =
        serde_json::from_value(navigation::breadcrumb(source, doc, &route, &[])?)
            .map_err(|_| UNSUPPORTED)?;
    if !global && (crumbs.len() <= 2 || kind == "NodeHeading" && route.len() == 2) {
        crumbs.clear()
    }
    let mut selected = vec![];
    let expand = kind != "NodeHeading" || propagated || page::expand_heading(node);
    let mut folds = Folds::default();
    let group = if kind == "NodeDocument" {
        children(node)
    } else {
        selected.push(node);
        folds.advance(node);
        heading_range(pos)
    };
    for child in group {
        if folds.advance(child).is_none() {
            selected.push(child)
        }
    }
    let reference = if expand
        && (propagated || kind == "NodeHeading")
        && selected
            .iter()
            .any(|n| id(n) != hit.id && n["Type"] != "NodeHeading" && !children(n).is_empty())
    {
        hit.id.clone()
    } else {
        String::new()
    };
    let dom = render_page(&selected, 1, counts, pattern, None)?;
    let version = revision(&ItemHash {
        Type: kind,
        ReferenceBlockID: &reference,
        AttributeViewTargets: None,
        ID: entry_id,
        DOM: &dom,
        BlockPaths: &crumbs,
        Expand: expand,
    })?;
    Ok(Item {
        kind: kind.into(),
        reference,
        id: entry_id.into(),
        dom,
        block_paths: crumbs,
        expand,
        revision: format!("bci{version}"),
    })
}

// Backlink discovery is reader-scoped. Redact from this temporary tree
// before rendering either the breadcrumb or the DOM (and hashing them).
fn clear_memos(node: &mut Value) {
    if let Some(attrs) = node.get_mut("Properties").and_then(Value::as_object_mut) {
        attrs.remove("memo");
    }
    if let Some(nodes) = node.get_mut("Children").and_then(Value::as_array_mut) {
        for child in nodes {
            clear_memos(child)
        }
    }
}

fn render(
    source: &Connection,
    hits: Vec<&Hit>,
    global: bool,
    keywords: &[String],
) -> Result<Vec<Item>> {
    if hits.len() > 500
        || keywords.len() > 512
        || keywords.iter().map(String::len).sum::<usize>() > 65536
    {
        return Err(LARGE);
    }
    let pattern = if keywords.is_empty() {
        None
    } else {
        let literal = keywords
            .iter()
            .map(|k| regex::escape(k))
            .collect::<Vec<_>>()
            .join("|");
        Some(
            regex::RegexBuilder::new(&literal)
                .case_insensitive(true)
                .build()
                .map_err(|_| LARGE)?,
        )
    };
    let mut groups = BTreeMap::new();
    for (i, hit) in hits.into_iter().enumerate() {
        groups
            .entry(&hit.doc.id)
            .or_insert_with(Vec::new)
            .push((i, hit));
    }
    let mut result = vec![];
    let mut bytes = 0;
    for (root, group) in groups {
        let mut doc = load(source, root)?.ok_or(UNSUPPORTED)?;
        clear_memos(&mut doc.root);
        if id(&doc.root) != root {
            return Err(UNSUPPORTED);
        }
        let counts = page::ref_counts(source, root)?;
        for (index, hit) in group {
            if hit.doc.box_id != doc.book {
                return Err(UNSUPPORTED);
            }
            let context = item(source, &doc, hit, global, &counts, pattern.as_ref())?;
            bytes += context.dom.len()
                + context
                    .block_paths
                    .iter()
                    .map(|c| c.name.len() + 128)
                    .sum::<usize>();
            if bytes > 8 << 20 {
                return Err(LARGE);
            }
            result.push((index, context));
        }
    }
    result.sort_unstable_by_key(|(index, _)| *index);
    if !global && let Some(pos) = result.iter().position(|(_, v)| v.kind == "NodeDocument") {
        return Ok(vec![result.remove(pos).1]);
    }
    let mut emitted = HashSet::new();
    Ok(result
        .into_iter()
        .map(|(_, v)| v)
        .filter(|v| emitted.insert(v.id.clone()))
        .collect())
}

fn global(source: &Connection, v: &Value, q: &Request<'_>, mut result: Matches) -> Result<Value> {
    if v["notebook"]
        .as_str()
        .is_some_and(|name| !name.is_empty() && name != result.origin)
    {
        return Err(failed("backlink access denied"));
    }
    let token = required_string(v, "snapshot")?;
    let ids = string_array(v, "ids", true)?;
    if ids.len() > 20 {
        return Err(Error::Invalid("too many backlink contexts"));
    }
    if token.is_empty() || result.global(q, v)?["expired"] == true {
        return Ok(json!({"expired":true,"items":[]}));
    }
    let mut hits = vec![];
    let mut seen = HashSet::new();
    for key in ids {
        if seen.insert(key) {
            let hit = result
                .links
                .iter()
                .find(|h| h.id == key)
                .ok_or_else(|| failed("block is outside backlink snapshot"))?;
            hits.push(hit)
        }
    }
    Ok(json!({"expired":false,"items":render(source,hits,true,&[])?}))
}

impl Cache {
    pub(in crate::api) fn contexts(
        &self,
        source: &Connection,
        path: &str,
        v: &Value,
    ) -> Result<Value> {
        let signal = Signal::default();
        if path.ends_with("getGlobalBacklinkContexts") {
            let q = Request::parse(v, true)?;
            required_string(v, "snapshot")?;
            if string_array(v, "ids", true)?.len() > 20 {
                return Err(Error::Invalid("too many backlink contexts"));
            }
            return self.with_index(source, &signal, |db| {
                let result = Matches::collect(db, &q, &signal)?;
                global(source, v, &q, result)
            });
        }
        let mention = path.ends_with("getBackmentionDoc");
        let string = |key: &str| {
            required(v, key)?
                .as_str()
                .ok_or_else(|| legacy(key, "String"))
        };
        let flag = |key: &str| {
            if v.get(key).is_some() {
                required(v, key)?
                    .as_bool()
                    .ok_or_else(|| legacy(key, "Bool"))
            } else {
                Ok(true)
            }
        };
        let def = string("defID")?;
        let root = string("refTreeID")?;
        let keyword = string("keyword")?;
        let notebook = if v.get("notebook").is_some() {
            string("notebook")?
        } else {
            ""
        };
        let children = flag("containChildren")?;
        let highlight = flag("highlight")?;
        let sort = if mention || v.get("blockSort").is_none() {
            0
        } else {
            v["blockSort"]
                .as_i64()
                .ok_or(Error::Invalid("invalid blockSort: expected integer"))?
        };
        if keyword.len() > 4096 || root.len() + def.len() > 4096 {
            return Err(LARGE);
        }
        let q = Request {
            id: def,
            keyword: if mention { "" } else { keyword },
            mk: if mention { keyword } else { "" },
            sort,
            mention_sort: 0,
            children,
            filter: if mention {
                None
            } else {
                Filter::parse(&v["sourceFilter"])?
            },
            mentions: mention,
            links: !mention,
            global: false,
            desktop: None,
        };
        self.with_index(source, &signal, |db| {
            let result = Matches::collect(db, &q, &signal)?;
            if !notebook.is_empty() && notebook != result.origin {
                return Err(failed("backlink access denied"));
            }
            let mut words: Vec<_> = keyword.split_whitespace().map(str::to_string).collect();
            if mention {
                words.extend(result.mentions.iter().map(|h| h.anchor.clone()))
            }
            words.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
            words.dedup();
            let all = if mention {
                result.mentions
            } else {
                result.links
            };
            let mut hits = all
                .iter()
                .filter(|hit| hit.doc.id == root)
                .collect::<Vec<_>>();
            hits.sort_by_key(|h| h.ordinal);
            if matches!(sort, 1 | 2) {
                hits.sort_by(|a, b| {
                    let order = natural_values(&a.anchor, &b.anchor);
                    if sort == 1 { order } else { order.reverse() }
                })
            }
            let items = render(source, hits, false, if highlight { &words } else { &[] })?;
            let state = ContextHash {
                DefID: def,
                RefTreeID: root,
                Keyword: keyword,
                Notebook: "",
                ContainChildren: children,
                Highlight: highlight,
                BlockSort: (!mention).then_some(sort),
                Items: &items,
                Keywords: &words,
            };
            let rev = format!("bc{}", revision(&state)?);
            let unchanged = v["knownRevision"] == rev;
            let mut output = json!({
                "revision":rev,"unchanged":unchanged,
                "backlinks":null,"backmentions":null,"keywords":null
            });
            if !unchanged {
                output[if mention { "backmentions" } else { "backlinks" }] = json!(items);
                output["keywords"] = json!(words);
            }
            Ok(output)
        })
    }
}
