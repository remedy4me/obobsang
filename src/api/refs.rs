//! Resolve note-to-note edges once, then find the precise source of each
//! reference in the same SQLite snapshot. No generated links or writes.
use super::{
    INVALID_ID, load,
    order::{children, id, is_block},
    valid,
};
use crate::{Error, Result, Store, attributes, rich_title, siyuan};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Serialize)]
pub struct Reference {
    pub source: i64,
    pub source_block: String,
    pub source_title: String,
    pub target: Option<i64>,
    pub target_block: String,
    pub target_title: String,
    pub text: String,
    pub context: String,
    pub incoming: bool,
    pub in_title: bool,
    #[serde(skip)]
    parent: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct ReferencePage {
    pub items: Vec<Reference>,
    pub truncated: bool,
}

// Bound both transferred data and the number of distinct documents parsed.
// The desktop reports clipping. The compatibility endpoint requires completeness.
const MAX_READ: usize = 64 * 1024 * 1024;
const MAX_EDGES: usize = 8192;
const TOO_MANY: Error = Error::Invalid("引用结果过大，请缩小查询范围");

struct Destination {
    id: Option<i64>,
    title: String,
}

fn clip(s: &str, limit: usize) -> String {
    let mut chars = s.chars();
    let mut text: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        text.push('…');
    }
    text
}

struct Collector<'a> {
    source: i64,
    title: &'a str,
    targets: &'a HashMap<String, Destination>,
    incoming: bool,
    api: bool,
    page: &'a mut ReferencePage,
    summaries: HashMap<String, String>,
}

impl Collector<'_> {
    fn visit(
        &mut self,
        node: &Value,
        block: &Value,
        parent: Option<&str>,
        in_title: bool,
    ) -> Result<()> {
        if self.page.truncated {
            return Ok(());
        }
        if let Some(target) = node["TextMarkBlockRefID"].as_str()
            && let Some(dest) = self.targets.get(target)
        {
            if self.page.items.len() >= if self.api { MAX_EDGES } else { 500 } {
                self.page.truncated = true;
                return Ok(());
            }
            if id(block).len() > 128 || target.len() > 128 {
                return Err(Error::Invalid("引用块 ID 过长"));
            }
            let (context, label) = if self.api {
                (String::new(), String::new())
            } else {
                // A single paragraph may contain hundreds of references.
                // Build its summary only once in this document.
                let context = self
                    .summaries
                    .entry(id(block).to_owned())
                    .or_insert_with(|| {
                        if block["Type"] == "NodeDocument" {
                            clip(self.title, 180)
                        } else {
                            let mut text = String::new();
                            rich_title::summarize(block, &mut text);
                            clip(text.trim(), 180)
                        }
                    })
                    .clone();
                (context, clip(&siyuan::mark_text(node), 96))
            };
            self.page.items.push(Reference {
                source: self.source,
                source_block: id(block).to_owned(),
                source_title: if self.api {
                    String::new()
                } else {
                    clip(self.title, 160)
                },
                target: dest.id,
                target_block: target.to_owned(),
                target_title: dest.title.clone(),
                text: label,
                context,
                incoming: self.incoming,
                in_title,
                parent: parent.map(str::to_owned),
            });
        }
        let mut previous = None;
        for child in children(node) {
            if self.page.truncated {
                break;
            }
            if !in_title && is_block(child) && !id(child).is_empty() {
                let group = if self.api && child["Type"] == "NodeParagraph" {
                    parent_for(node, previous, child)
                } else {
                    None
                };
                self.visit(child, child, group, false)?;
                previous = Some(child);
            } else {
                self.visit(child, block, parent, in_title)?;
            }
        }
        Ok(())
    }
}

// The original backlink API groups the first pure-reference paragraph
// under its heading/document, and list/quote paragraphs under their owner.
fn parent_for<'a>(
    container: &'a Value,
    previous: Option<&'a Value>,
    paragraph: &Value,
) -> Option<&'a str> {
    let mut marks = children(paragraph).iter().filter(|n| {
        !(n["Type"] == "NodeText" && n["Data"].as_str().unwrap_or_default().trim().is_empty())
    });
    let pure = marks
        .next()
        .is_some_and(|n| n["TextMarkBlockRefID"].is_string())
        && marks.next().is_none();
    let parent = match container["Type"].as_str()? {
        "NodeBlockquote" | "NodeSuperBlock" | "NodeCallout" => container,
        "NodeListItem" if previous.is_none() || pure => container,
        _ if pure && previous.is_some_and(|p| p["Type"] == "NodeHeading") => previous?,
        "NodeDocument" if pure && previous.is_none() => container,
        _ => return None,
    };
    (!id(parent).is_empty() && id(parent).len() <= 128).then(|| id(parent))
}

pub(super) fn references(
    db: &Connection,
    note: i64,
    api: bool,
    only: Option<&str>,
) -> Result<ReferencePage> {
    let mut page = ReferencePage::default();
    let mut sources = BTreeMap::<i64, HashMap<String, Destination>>::new();
    let mut stmt = db.prepare_cached(concat!(
        include_str!("../adjacent.sql"),
        ", resolved AS (
           SELECT src,dst,target FROM ranked WHERE priority=1
             AND (dst=?1 OR (?2=0 AND src=?1)) AND (?3 IS NULL OR target=?3)
         )
         SELECT src,dst,target,CASE WHEN ?2=0 THEN n.title END FROM resolved r
         JOIN notes n ON n.id=r.dst
         UNION ALL
         SELECT note,NULL,target,NULL FROM source_refs s WHERE ?2=0 AND note=?1
           AND NOT EXISTS (SELECT 1 FROM resolved r WHERE r.src=s.note AND r.target=s.target)
         LIMIT ?4"
    ))?;
    let mut rows = stmt.query((note, api, only, (MAX_EDGES + 1) as i64))?;
    let mut remaining = MAX_EDGES;
    while let Some(row) = rows.next()? {
        if remaining == 0 {
            if api {
                return Err(TOO_MANY);
            }
            page.truncated = true;
            break;
        }
        let key: String = row.get(2)?;
        if key.len() > 128 {
            return Err(Error::Invalid("引用块 ID 过长"));
        }
        let dest = Destination {
            id: row.get(1)?,
            title: clip(&row.get::<_, Option<String>>(3)?.unwrap_or_default(), 160),
        };
        sources.entry(row.get(0)?).or_default().insert(key, dest);
        remaining -= 1;
    }
    // Preserve the truncation flag, but still visit the first batch.
    let omitted = std::mem::take(&mut page.truncated);
    let mut bytes = MAX_READ;
    let mut read=db.prepare_cached("SELECT title,CASE WHEN length(CAST(structure AS BLOB))<=?2 THEN structure END FROM notes WHERE id=?1 AND trash=0")?;
    for (source, targets) in sources {
        let (title, raw): (String, Option<String>) =
            read.query_row((source, bytes as i64), |r| Ok((r.get(0)?, r.get(1)?)))?;
        let Some(raw) = raw else {
            page.truncated = true;
            break;
        };
        bytes -= raw.len();
        let root: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
            .map_err(|_| Error::Invalid("引用来源结构无效"))?;
        let mut collector = Collector {
            source,
            title: &title,
            targets: &targets,
            incoming: source != note,
            api,
            page: &mut page,
            summaries: HashMap::new(),
        };
        if let Some(title) = rich_title::read(&root)? {
            for node in &title.nodes {
                collector.visit(node, &root, None, true)?;
            }
        }
        collector.visit(&root, &root, None, false)?;
        if page.truncated {
            break;
        }
    }

    page.truncated |= omitted;
    Ok(page)
}

impl Store {
    pub fn references(&self, id: i64, revision: i64) -> Result<ReferencePage> {
        let db = self.0.unchecked_transaction()?;
        if !db
            .prepare_cached("SELECT 1 FROM notes WHERE id=? AND revision=? AND trash=0")?
            .exists((id, revision))?
        {
            return Err(Error::Conflict);
        }
        references(&db, id, false, None)
    }
}

pub(super) fn ids(db: &Connection, body: &Value) -> Result<Value> {
    let empty = || json!({"refDefs":[],"originalRefBlockIDs":{}});
    let key = match &body["id"] {
        Value::Null => return Ok(empty()),
        Value::String(s) => s,
        _ => return Err(Error::Invalid("Field [id] should be of type [String]")),
    };
    let mut select=db.prepare_cached("SELECT s.note,json_extract(ltrim(n.structure,char(65279)),'$.ID') FROM source_blocks s JOIN notes n ON n.id=s.note WHERE s.block=? AND n.trash=0 LIMIT 2")?;
    let mut rows = select.query([key])?;
    let Some(row) = rows.next()? else {
        return Ok(empty());
    };
    let note = row.get(0)?;
    let root: String = row.get(1)?;
    if rows.next()?.is_some() {
        return Err(Error::Invalid("存在重复块 ID"));
    }
    let Backlinks { refs, originals } =
        backlinks(db, note, (key != &root).then_some(key.as_str()))?;
    let definitions = refs
        .into_iter()
        .map(|(block, targets)| json!({"refID":block,"defIDs":targets}))
        .collect::<Vec<_>>();
    Ok(json!({"refDefs":definitions,"originalRefBlockIDs":originals}))
}

pub(super) fn tree_count(db: &Connection, note: i64) -> Result<usize> {
    let page = references(db, note, true, None)?;
    if page.truncated {
        return Err(TOO_MANY);
    }
    Ok(page
        .items
        .into_iter()
        .map(|r| r.source_block)
        .collect::<BTreeSet<_>>()
        .len())
}

#[derive(Default)]
pub(super) struct Backlinks {
    pub refs: BTreeMap<String, BTreeSet<String>>,
    originals: BTreeMap<String, String>,
}

pub(super) fn backlinks(db: &Connection, note: i64, only: Option<&str>) -> Result<Backlinks> {
    let page = references(db, note, true, only)?;
    if page.truncated {
        return Err(TOO_MANY);
    }
    let titles = page
        .items
        .iter()
        .filter(|r| r.in_title)
        .map(|r| r.source_block.clone())
        .collect::<BTreeSet<_>>();
    let mut result = Backlinks::default();
    for entry in page.items {
        let mut source = entry.source_block;
        if let Some(parent) = entry.parent.filter(|p| !titles.contains(p)) {
            result.originals.entry(parent.clone()).or_insert(source);
            source = parent;
        }
        result
            .refs
            .entry(source)
            .or_default()
            .insert(entry.target_block);
    }
    Ok(result)
}

pub(super) fn text(db: &Connection, body: &Value) -> Result<Value> {
    let key = body
        .get("id")
        .ok_or(Error::Invalid("Field [id] is required"))?
        .as_str()
        .ok_or(Error::Invalid("Field [id] should be of type [String]"))?;
    if !valid(key) {
        return Err(INVALID_ID);
    }
    let Some(doc) = load(db, key)? else {
        return Ok(json!("block not found"));
    };
    node_text(&doc, key)
}

pub(super) fn node_text(doc: &super::Document, key: &str) -> Result<Value> {
    let mut node = doc.find(key)?;
    if let Some(name) = node["Properties"]["name"]
        .as_str()
        .filter(|s| !s.is_empty())
    {
        return Ok(json!(siyuan::encode_mark(attributes::decode(name).trim())));
    }
    while matches!(
        node["Type"].as_str(),
        Some(
            "NodeList"
                | "NodeListItem"
                | "NodeBlockquote"
                | "NodeCallout"
                | "NodeSuperBlock"
                | "NodeTab"
                | "NodeTabItem"
        )
    ) {
        let Some(first) = children(node).iter().find(|n| is_block(n)) else {
            break;
        };
        node = first;
    }
    let mut raw = String::new();
    match node["Type"].as_str().unwrap_or_default() {
        "NodeDocument" => raw.push_str(&doc.title),
        "NodeBlockQueryEmbed" => raw.push_str("Query Embed Block..."),
        "NodeIFrame" => raw.push_str("IFrame..."),
        "NodeThematicBreak" => raw.push_str("Thematic Break..."),
        "NodeVideo" => raw.push_str("Video..."),
        "NodeAudio" => raw.push_str("Audio..."),
        "NodeAttributeView" => raw.push_str("Database..."),
        "NodeCodeBlock" | "NodeMathBlock" => {
            for part in children(node) {
                if matches!(
                    part["Type"].as_str(),
                    Some("NodeCodeBlockCode" | "NodeMathBlockContent")
                ) {
                    raw.push_str(part["Data"].as_str().unwrap_or_default());
                }
            }
        }
        _ if children(node).iter().any(|c| c["Type"] == "NodeImage") => {
            for child in children(node) {
                if child["Type"] != "NodeImage" {
                    rich_title::summarize(child, &mut raw);
                    continue;
                }
                for part in children(child) {
                    let data = part["Data"].as_str().unwrap_or_default();
                    match part["Type"].as_str() {
                        Some("NodeLinkText") => {
                            raw.push_str(data);
                            raw.push(' ')
                        }
                        Some("NodeLinkDest")
                            if data.starts_with("https://") || data.starts_with("http://") =>
                        {
                            raw.push_str(data);
                            raw.push(' ')
                        }
                        Some("NodeLinkTitle") => raw.push_str(data),
                        _ => {}
                    }
                }
            }
        }
        _ => rich_title::summarize(node, &mut raw),
    }
    let escaped = siyuan::encode_mark(&raw.trim().replace('\n', ""));
    let mut chars = escaped.chars();
    let mut value: String = chars.by_ref().take(96).collect();
    if chars.next().is_some() {
        value.push_str("...");
    }
    if value.is_empty() {
        value = key.to_owned();
    } else if value.chars().all(|c| c == '\\') {
        value = value.replace('\\', "&#92;");
    }
    Ok(json!(value))
}
