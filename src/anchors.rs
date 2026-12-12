//! Resolve dynamic block references for the reader, without touching source,
//! revision history or the saved text of the referring note.
use crate::{Error, Result, Store, attributes};
use rusqlite::params;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

const MAX_ITEMS: usize = 256;
const MAX_LABEL: usize = 512;
const MAX_JSON: usize = 64 * 1024;
const MAX_TARGETS: usize = 512;
const MAX_LOOKUPS: usize = 2048;
const MAX_READ: usize = 64 * 1024 * 1024;

#[derive(Debug, Default, Serialize)]
pub struct Anchors {
    pub items: Vec<Anchor>,
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct Anchor {
    pub title: bool,
    pub path: Vec<usize>,
    pub target: String,
    pub text: String,
}

fn reference(node: &Value) -> Option<&str> {
    if node["Type"] == "NodeTextMark" && node["TextMarkBlockRefSubtype"] == "d" {
        node["TextMarkBlockRefID"]
            .as_str()
            .filter(|s| !s.is_empty())
    } else {
        None
    }
}

fn children(node: &Value) -> &[Value] {
    node["Children"].as_array().map_or(&[], Vec::as_slice)
}

struct Request {
    title: bool,
    source: String,
    path: Vec<usize>,
    target: String,
}

fn collect(
    node: &Value,
    parent: &str,
    path: &mut Vec<usize>,
    out: &mut Vec<Request>,
    truncated: &mut bool,
    title: bool,
) {
    let source = node["ID"].as_str().unwrap_or(parent);
    if let Some(target) = reference(node) {
        if out.len() == MAX_ITEMS || target.len() > 128 || source.len() > 128 {
            *truncated = true;
            return;
        }
        out.push(Request {
            title,
            source: source.into(),
            path: path.clone(),
            target: target.into(),
        });
    }
    for (i, child) in children(node).iter().enumerate() {
        if out.len() == MAX_ITEMS && *truncated {
            break;
        }
        path.push(i);
        collect(child, source, path, out, truncated, title);
        path.pop();
    }
}

enum Part {
    Text(String),
    Link {
        target: String,
        index: Option<usize>,
    },
}

#[derive(Default)]
struct Projection {
    parts: Vec<Part>,
    chars: usize,
    links: usize,
}

impl Projection {
    fn text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        if !matches!(self.parts.last(), Some(Part::Text(_))) {
            self.parts.push(Part::Text(String::new()));
        }
        if let Some(Part::Text(data)) = self.parts.last_mut() {
            for c in s
                .chars()
                .filter(|c| !matches!(c, '\r' | '\n'))
                .take(MAX_LABEL + 1 - self.chars)
            {
                self.chars += 1;
                data.push(c);
            }
        }
    }

    fn inline(&mut self, node: &Value, truncated: &mut bool) {
        if self.chars > MAX_LABEL || self.links >= 64 {
            *truncated = true;
            return;
        }
        if let Some(target) = reference(node) {
            if target.len() > 128 {
                *truncated = true;
                return;
            }
            self.parts.push(Part::Link {
                target: target.into(),
                index: None,
            });
            self.links += 1;
            return;
        }
        match node["Type"].as_str().unwrap_or_default() {
            "NodeTextMark" => self.text(
                node["TextMarkTextContent"]
                    .as_str()
                    .or_else(|| node["TextMarkInlineMathContent"].as_str())
                    .unwrap_or(""),
            ),
            "NodeText"
            | "NodeLinkText"
            | "NodeCodeSpanContent"
            | "NodeCodeBlockCode"
            | "NodeMathBlockContent"
            | "NodeHTMLBlock" => self.text(node["Data"].as_str().unwrap_or("")),
            "NodeBlockQueryEmbed" => self.text("Query Embed Block..."),
            "NodeIFrame" => self.text("IFrame..."),
            "NodeThematicBreak" => self.text("Thematic Break..."),
            "NodeVideo" => self.text("Video..."),
            "NodeAudio" => self.text("Audio..."),
            "NodeAttributeView" => self.text("Database..."),
            _ => {
                for child in children(node) {
                    self.inline(child, truncated)
                }
            }
        }
    }

    fn block(&mut self, mut node: &Value, title: &str, truncated: &mut bool) {
        if let Some(name) = node["Properties"]["name"]
            .as_str()
            .filter(|v| !v.trim().is_empty())
        {
            self.text(&attributes::decode(name));
        } else if node["Type"] == "NodeDocument" {
            self.text(title);
        } else {
            // A container uses the first leaf's visible text, not that leaf's
            // own custom name.
            while matches!(
                node["Type"].as_str(),
                Some(
                    "NodeList"
                        | "NodeListItem"
                        | "NodeBlockquote"
                        | "NodeSuperBlock"
                        | "NodeCallout"
                        | "NodeTab"
                        | "NodeTabItem"
                )
            ) {
                let Some(first) = children(node).iter().find(|v| v["ID"].is_string()) else {
                    break;
                };
                node = first;
            }
            self.inline(node, truncated);
        }
    }

    fn render<'a>(
        &self,
        id: &str,
        mut resolve: impl FnMut(Option<usize>) -> Option<&'a str>,
        truncated: &mut bool,
    ) -> String {
        let mut text = String::new();
        let mut count = 0;
        for part in &self.parts {
            let value = match part {
                Part::Text(text) => text.as_str(),
                Part::Link { index, target } => resolve(*index).unwrap_or(target),
            };
            for c in value.chars() {
                if count == MAX_LABEL {
                    text.push_str("...");
                    *truncated = true;
                    return text;
                }
                text.push(c);
                count += 1;
            }
        }
        if text.trim().is_empty() {
            id.to_owned()
        } else {
            text.trim().to_owned()
        }
    }
}

#[derive(Default)]
struct Resolver {
    owners: HashMap<(i64, String), Option<usize>>,
    blocks: HashMap<(i64, String), usize>,
    pending: BTreeMap<i64, BTreeMap<String, usize>>,
    nodes: Vec<(String, Projection)>,
    truncated: bool,
}

impl Resolver {
    fn request(&mut self, db: &Store, from: i64, target: &str) -> Result<Option<usize>> {
        let key = (from, target.to_owned());
        if let Some(index) = self.owners.get(&key) {
            return Ok(*index);
        }
        if self.owners.len() >= MAX_LOOKUPS {
            self.truncated = true;
            return Ok(None);
        }
        let index = if let Some(owner) = db.resolve_block(from, target)? {
            let block = (owner, target.to_owned());
            if let Some(index) = self.blocks.get(&block) {
                Some(*index)
            } else if self.nodes.len() >= MAX_TARGETS {
                self.truncated = true;
                None
            } else {
                let index = self.nodes.len();
                self.blocks.insert(block, index);
                self.nodes.push((target.into(), Projection::default()));
                self.pending
                    .entry(owner)
                    .or_default()
                    .insert(target.into(), index);
                Some(index)
            }
        } else {
            None
        };
        self.owners.insert(key, index);
        Ok(index)
    }

    fn project(&mut self, node: &Value, title: &str, wanted: &mut BTreeMap<String, usize>) {
        if let Some(id) = node["ID"].as_str()
            && let Some(i) = wanted.remove(id)
        {
            self.nodes[i].1.block(node, title, &mut self.truncated);
        }
        for child in children(node) {
            if wanted.is_empty() {
                break;
            }
            self.project(child, title, wanted);
        }
    }

    fn load(&mut self, db: &Store) -> Result<()> {
        let mut remaining = MAX_READ;
        // Batch each breadth-first layer by note. Only keep compact anchor
        // projections after processing a document, not entire parsed trees.
        while !self.pending.is_empty() {
            for (owner, mut wanted) in std::mem::take(&mut self.pending) {
                let (title,raw):(String,Option<String>)=db.0.query_row(
                    "SELECT title, CASE WHEN length(CAST(structure AS BLOB))<=? THEN structure END FROM notes WHERE id=?",
                    params![remaining,owner],|r|Ok((r.get(0)?,r.get(1)?)))?;
                let Some(raw) = raw else {
                    self.truncated = true;
                    continue;
                };
                remaining -= raw.len();
                let indices: Vec<_> = wanted.values().copied().collect();
                let doc = parse(&raw)?;
                self.project(&doc, &title, &mut wanted);
                drop(doc);
                for i in indices {
                    let mut projection = std::mem::take(&mut self.nodes[i].1);
                    for part in &mut projection.parts {
                        if let Part::Link { target, index } = part {
                            *index = self.request(db, owner, target)?;
                        }
                    }
                    self.nodes[i].1 = projection;
                }
            }
        }
        Ok(())
    }

    fn render(mut self, requests: Vec<Request>, origin: i64) -> Result<Anchors> {
        // For a cycle, SiYuan substitutes only the target's own text on
        // internal edges. External references see the fully expanded label.
        let n = self.nodes.len();
        let mut reach = vec![vec![false; n]; n];
        let mut order = Vec::new();
        for (i, seen) in reach.iter_mut().enumerate() {
            let mut stack = vec![i];
            let mut count = 0;
            while let Some(k) = stack.pop() {
                if seen[k] {
                    continue;
                }
                seen[k] = true;
                count += 1;
                for part in &self.nodes[k].1.parts {
                    if let Part::Link { index: Some(j), .. } = part
                        && !seen[*j]
                    {
                        stack.push(*j);
                    }
                }
            }
            order.push((count, i));
        }
        // Between distinct components the dependency always reaches fewer
        // nodes than its caller, so this is a dependency-first order.
        order.sort_unstable();
        let local: Vec<_> = self
            .nodes
            .iter()
            .map(|(id, p)| p.render(id, |_| Some(""), &mut self.truncated))
            .collect();
        let mut values = vec![String::new(); n];
        for (_, i) in order {
            let (id, p) = &self.nodes[i];
            values[i] = p.render(
                id,
                |j| {
                    j.map(|j| {
                        if reach[j][i] {
                            local[j].as_str()
                        } else {
                            values[j].as_str()
                        }
                    })
                },
                &mut self.truncated,
            );
        }
        let mut items = vec![];
        let mut size = 64;
        for Request {
            title,
            source,
            path,
            target,
        } in requests
        {
            let index = self
                .owners
                .get(&(origin, target.clone()))
                .copied()
                .flatten();
            let text = match index {
                Some(i)
                    if self
                        .blocks
                        .get(&(origin, source))
                        .is_some_and(|&s| reach[i][s] && reach[s][i]) =>
                {
                    local[i].clone()
                }
                Some(i) => values[i].clone(),
                None => target.clone(),
            };
            let item = Anchor {
                title,
                path,
                target,
                text,
            };
            size += serde_json::to_vec(&item)
                .map_err(|_| Error::Invalid("锚文本编码失败"))?
                .len()
                + 1;
            if size > MAX_JSON {
                self.truncated = true;
                break;
            }
            items.push(item);
        }
        Ok(Anchors {
            items,
            truncated: self.truncated,
        })
    }
}

fn parse(raw: &str) -> Result<Value> {
    serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|_| Error::Invalid("文档结构无效"))
}

impl Store {
    pub fn dynamic_anchors(&self, id: i64, revision: i64) -> Result<Anchors> {
        let tx = self.0.unchecked_transaction()?;
        let (current,raw):(i64,Option<String>)=tx.query_row(
            "SELECT revision, CASE WHEN trash=0 AND EXISTS (SELECT 1 FROM source_refs WHERE note=?1) THEN structure END
             FROM notes WHERE id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?)))?;
        if current != revision {
            return Err(Error::Conflict);
        }
        let Some(raw) = raw else {
            return Ok(Anchors::default());
        };
        let mut requests = vec![];
        let mut resolver = Resolver::default();
        let root = parse(&raw)?;
        drop(raw);
        if root.get("DocumentTitle").is_some()
            && let Some(heading) = crate::rich_title::read(&root)?
        {
            for (i, node) in heading.nodes.iter().enumerate() {
                collect(
                    node,
                    root["ID"].as_str().unwrap_or_default(),
                    &mut vec![i],
                    &mut requests,
                    &mut resolver.truncated,
                    true,
                );
            }
        }
        collect(
            &root,
            "",
            &mut vec![],
            &mut requests,
            &mut resolver.truncated,
            false,
        );
        drop(root);
        for request in &requests {
            resolver.request(self, id, &request.target)?;
        }
        resolver.load(self)?;
        resolver.render(requests, id)
    }
}
