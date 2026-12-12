//! Read-only graph projection. Public graph requests use a per-request
//! configuration and never change the editor's defaults. The desktop graph
//! has a separate much smaller path which does not build a search index.
use super::{Cache, Signal};
use crate::{
    Error, Result,
    api::{type_error, valid},
};
use rusqlite::{Connection, Row, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const TYPES: &[(&str, &str)] = &[
    ("heading", "NodeHeading"),
    ("paragraph", "NodeParagraph"),
    ("math", "NodeMathBlock"),
    ("code", "NodeCodeBlock"),
    ("table", "NodeTable"),
    ("list", "NodeList"),
    ("listItem", "NodeListItem"),
    ("blockquote", "NodeBlockquote"),
    ("super", "NodeSuperBlock"),
    ("callout", "NodeCallout"),
];
const MAX: usize = 16384;
const LARGE: Error = Error::Invalid("关系图过大，请缩小查询范围");
const DUPLICATE: Error = Error::Invalid("多个文档存在相同块 ID");

struct Query<'a> {
    id: Option<&'a str>,
    conf: Value,
    echo: &'a Value,
    words: Vec<String>,
    types: Vec<&'static str>,
}
fn fail(body: &Value, msg: impl Into<String>) -> Error {
    Error::Api {
        code: -1,
        msg: msg.into(),
        data: json!({"reqId":body["reqId"]}),
    }
}
fn configuration(v: &Value, local: bool) -> Result<Value> {
    let source = &v["conf"];
    if source.is_null() {
        return Err(fail(v, "Field [conf] is required"));
    }
    if !source.is_object() {
        return Err(fail(v, "Field [conf] should be of type [Object]"));
    }
    let mut conf = json!({"dailyNote":false,"type":{"tag":false},"d3":{"nodeSize":15,"linkWidth":8,"lineOpacity":0.36,"centerStrength":0.01,"collideRadius":600,"collideStrength":0.08,"linkDistance":400,"arrow":true}});
    if !local {
        conf["minRefs"] = json!(0);
    }
    for &(k, _) in TYPES {
        conf["type"][k] = json!(false)
    }
    let root = if local { "LocalGraph" } else { "GlobalGraph" };
    for (section, prefix) in [("", root), ("type", "TypeFilter.type"), ("d3", "D3.d3")] {
        let (incoming, current) = if section.is_empty() {
            (source, &mut conf)
        } else {
            (&source[section], &mut conf[section])
        };
        if !section.is_empty() && !incoming.is_null() && !incoming.is_object() {
            let ty = if section == "type" {
                "TypeFilter"
            } else {
                "D3"
            };
            return Err(fail(
                v,
                type_error(incoming, &format!("conf.{ty}"))
                    .replace("Go value", &format!("Go struct field {root}.{section}")),
            ));
        }
        for (key, default) in current.as_object_mut().unwrap() {
            let input = &incoming[key];
            if default.is_object() || input.is_null() {
                continue;
            }
            let expected = if default.is_boolean() {
                "bool"
            } else if key == "minRefs" || key == "linkDistance" {
                "int"
            } else {
                "float64"
            };
            let valid = match expected {
                "bool" => input.is_boolean(),
                "int" => input.is_i64(),
                _ => input.is_number(),
            };
            if !valid {
                return Err(fail(
                    v,
                    type_error(input, expected)
                        .replace("Go value", &format!("Go struct field {prefix}.{key}")),
                ));
            }
            *default = input.clone();
        }
    }
    Ok(conf)
}

impl<'a> Query<'a> {
    fn parse(v: &'a Value, local: bool) -> Result<Self> {
        let k = match &v["k"] {
            Value::Null => "",
            Value::String(s) => s,
            _ => return Err(fail(v, "Field [k] should be of type [String]")),
        };
        if k.len() > 2048 {
            return Err(LARGE);
        }
        let id = if local {
            let id = v["id"]
                .as_str()
                .ok_or_else(|| fail(v, "Field [id] should be of type [String]"))?
                .trim();
            if id.is_empty() {
                return Err(fail(v, "Field [id] must not be empty"));
            }
            Some(id)
        } else {
            None
        };
        let conf = configuration(v, local)?;
        let mut types = vec!["NodeDocument"];
        for &(key, kind) in TYPES {
            if conf["type"][key] == true {
                types.push(kind)
            }
        }
        let words = k
            .split_whitespace()
            .map(str::to_lowercase)
            .collect::<Vec<_>>();
        if words.len() > 64 {
            return Err(LARGE);
        }
        Ok(Self {
            id,
            conf,
            echo: &v["reqId"],
            words,
            types,
        })
    }
    fn include(&self, row: &Row<'_>) -> rusqlite::Result<bool> {
        if self.words.is_empty() {
            return Ok(true);
        }
        if self.words.len() == 1 && valid(&self.words[0]) {
            return Ok(row.get::<_, String>(0)? == self.words[0]);
        }
        let content = row.get::<_, String>(6)?.to_lowercase();
        let name = row.get::<_, String>(5)?.to_lowercase();
        let alias = row.get::<_, String>(7)?.to_lowercase();
        Ok(self
            .words
            .iter()
            .all(|w| content.contains(w) || name.contains(w) || alias.contains(w)))
    }
    fn size(&self) -> f64 {
        self.conf["d3"]["nodeSize"].as_f64().unwrap_or(15.)
    }
}

fn graph_number<S: serde::Serializer>(
    v: &f64,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    if v.fract() == 0. && v.abs() < 9e15 {
        serializer.serialize_i64(*v as i64)
    } else {
        serializer.serialize_f64(*v)
    }
}

#[derive(Serialize)]
struct Node {
    id: String,
    #[serde(rename = "box")]
    notebook: String,
    path: String,
    #[serde(serialize_with = "graph_number")]
    size: f64,
    #[serde(skip_serializing_if = "String::is_empty")]
    title: String,
    label: String,
    #[serde(rename = "type")]
    kind: String,
    refs: usize,
    defs: usize,
    #[serde(skip)]
    parent: String,
    #[serde(skip)]
    root: String,
}
const FIELDS: &str = "b.id,d.box,d.path,b.kind,b.owner,b.name,b.content,b.alias,b.tag,d.root";
impl Node {
    fn read(row: &Row<'_>, size: f64) -> rusqlite::Result<Self> {
        let name: String = row.get(5)?;
        let label = if name.is_empty() {
            let raw: String = row.get(6)?;
            let mut it = raw.chars();
            let mut label = it.by_ref().take(48).collect::<String>();
            if it.next().is_some() {
                label.push_str("...")
            }
            label
        } else {
            name
        };
        let kind: String = row.get(3)?;
        let (label, title) = if matches!(kind.as_str(), "NodeDocument" | "NodeHeading") {
            (label, String::new())
        } else {
            (String::new(), label)
        };
        Ok(Self {
            id: row.get(0)?,
            notebook: row.get(1)?,
            path: row.get(2)?,
            kind,
            parent: row.get(4)?,
            root: row.get(9)?,
            size,
            title,
            label,
            refs: 0,
            defs: 0,
        })
    }
}
#[derive(Default)]
struct Graph {
    notebook: String,
    nodes: Vec<Node>,
    seen: HashMap<String, usize>,
    edges: Vec<(usize, usize, bool)>,
    bytes: usize,
}
impl Graph {
    fn add(&mut self, node: Node) -> Result<()> {
        if let Some(i) = self.seen.get(&node.id) {
            if self.nodes[*i].path != node.path || self.nodes[*i].notebook != node.notebook {
                return Err(DUPLICATE);
            }
            return Ok(());
        }
        self.bytes += node.id.len() + node.title.len() + node.label.len() + node.path.len() + 200;
        if self.nodes.len() >= MAX || self.bytes > 12 * 1024 * 1024 {
            return Err(LARGE);
        }
        self.seen.insert(node.id.clone(), self.nodes.len());
        self.nodes.push(node);
        Ok(())
    }
    fn edge(&mut self, from: &str, to: &str, is_ref: bool) -> Result<()> {
        let (Some(&a), Some(&b)) = (self.seen.get(from), self.seen.get(to)) else {
            return Ok(());
        };
        if a != b {
            if self.edges.len() >= 65536 {
                return Err(LARGE);
            }
            self.nodes[a].refs += 1;
            if is_ref {
                self.nodes[b].defs += 1
            }
            self.edges.push((a, b, is_ref));
        }
        Ok(())
    }
    fn output(mut self, q: Query<'_>, missing: bool) -> Result<Value> {
        let min = q.conf["minRefs"].as_u64().unwrap_or(0) as usize;
        let keep = |n: &Node| n.refs >= min || n.defs >= min;
        let mut links = vec![];
        for (a, b, is_ref) in self.edges {
            let (src, dst) = (&self.nodes[a], &self.nodes[b]);
            if keep(src) && keep(dst) {
                let arrow = if is_ref && q.conf["d3"]["arrow"] == true {
                    json!({"to":{"enabled":true}})
                } else {
                    Value::Null
                };
                links.push(json!({"from":src.id,"to":dst.id,"ref":is_ref,"arrows":arrow}));
            }
        }
        self.nodes.retain(keep);
        for node in &mut self.nodes {
            if node.defs > 0 {
                node.size = (1. + (node.defs as f64).log2()) * q.size();
            }
            if !node.size.is_finite() {
                return Err(LARGE);
            }
        }
        let mut result = json!({"reqId":q.echo,"box":self.notebook,"nodes":self.nodes,"links":links,"conf":q.conf});
        if self.nodes.is_empty() && !missing {
            result["nodes"] = Value::Null
        }
        if let Some(id) = q.id {
            result["id"] = json!(id)
        }
        Ok(result)
    }
}

impl Graph {
    fn build(db: &Connection, q: Query<'_>) -> Result<Value> {
        let mut graph = Graph::default();
        let (mut note, mut selected_doc) = (None, false);
        if let Some(id) = q.id {
            let mut read=db.prepare_cached("SELECT d.note,d.box,d.root FROM blocks b JOIN docs d USING(note) WHERE b.id=? AND d.local=0 LIMIT 2")?;
            let mut rows = read.query([id])?;
            let Some(row) = rows.next()? else {
                return graph.output(q, true);
            };
            note = Some(row.get::<_, i64>(0)?);
            graph.notebook = row.get(1)?;
            selected_doc = row.get::<_, String>(2)? == id;
            if rows.next()?.is_some() {
                return Err(DUPLICATE);
            }
        } else {
            graph.notebook = db.query_row(
                "SELECT coalesce((SELECT box FROM docs WHERE local=0 ORDER BY root LIMIT 1),'')",
                [],
                |r| r.get(0),
            )?;
        }
        let mut stmt=db.prepare_cached(&format!("WITH RECURSIVE sub(id) AS (
            SELECT ?1 UNION SELECT b.id FROM blocks b JOIN sub ON b.owner=sub.id WHERE b.note=?2 AND NOT ?3
        ) SELECT {FIELDS},EXISTS(SELECT 1 FROM json_each(b.ial) WHERE key GLOB 'custom-dailynote-*')
            FROM blocks b JOIN docs d USING(note) WHERE d.local=0 AND b.kind IN (SELECT value FROM json_each(?4))
            AND (?2 IS NULL OR d.note=?2 AND (?3 OR b.id IN (SELECT id FROM sub))) ORDER BY d.root,b.ordinal"))?;
        let mut rows = stmt.query(params![
            q.id,
            note,
            selected_doc,
            json!(q.types).to_string()
        ])?;
        let mut root = false;
        while let Some(row) = rows.next()? {
            if !q.include(row)? {
                continue;
            }
            if selected_doc && row.get::<_, String>(0)? == q.id.unwrap_or_default() {
                root = true
            }
            if q.conf["dailyNote"] != true && row.get::<_, bool>(10)? {
                continue;
            }
            graph.add(Node::read(row, q.size())?)?;
        }
        let mut document_edges = vec![];
        if q.id.is_none() || root {
            document_edges = graph.documents(db, &q, note)?;
        }
        for i in 0..graph.nodes.len() {
            let node = &graph.nodes[i];
            let (parent, id) = (node.parent.clone(), node.id.clone());
            graph.edge(&parent, &id, false)?;
        }
        for (from, to) in document_edges {
            graph.edge(&from, &to, true)?;
            // Lute includes the focal document twice in local document
            // expansion. The nodes are deduplicated after counting links.
            if root {
                graph.edge(&from, &to, true)?;
            }
        }
        if q.types.len() > 1 {
            graph.grow(db, &q)?;
        }
        if q.conf["type"]["tag"] == true {
            graph.tags(db, &q, note, root)?
        }
        graph.output(q, false)
    }

    fn documents(
        &mut self,
        db: &Connection,
        q: &Query<'_>,
        note: Option<i64>,
    ) -> Result<Vec<(String, String)>> {
        let mut stmt=db.prepare_cached("WITH targets(note) AS (
             SELECT ?1 UNION SELECT target.note FROM incoming i JOIN blocks target ON target.id=i.target
              JOIN docs d ON d.note=target.note JOIN docs src ON src.note=i.note AND src.workspace IS d.workspace
              WHERE i.note=?1 AND i.is_ref
           )
           SELECT DISTINCT src.root,d.root FROM docs d JOIN blocks target ON target.note=d.note
           JOIN incoming i ON i.target=target.id JOIN docs src ON src.note=i.note AND src.workspace IS d.workspace
           WHERE i.is_ref AND d.local=0 AND src.local=0 AND d.note<>src.note
             AND (?1 IS NULL OR d.note IN (SELECT note FROM targets))
           ORDER BY d.root,src.root LIMIT 65537")?;
        let mut rows = stmt.query([note])?;
        let mut edges = vec![];
        while let Some(row) = rows.next()? {
            let (from, to): (String, String) = (row.get(0)?, row.get(1)?);
            if note.is_some() {
                for key in [&to, &from] {
                    if self.seen.contains_key(key) {
                        continue;
                    }
                    let mut find=db.prepare_cached(&format!("SELECT {FIELDS} FROM blocks b JOIN docs d USING(note)
                        WHERE b.id=?1 AND d.local=0 AND (?2 OR NOT EXISTS(SELECT 1 FROM json_each(b.ial) WHERE key GLOB 'custom-dailynote-*')) LIMIT 2"))?;
                    let mut docs = find.query((key, q.conf["dailyNote"] == true))?;
                    if let Some(doc) = docs.next()? {
                        self.add(Node::read(doc, q.size())?)?;
                    }
                    if docs.next()?.is_some() {
                        return Err(DUPLICATE);
                    }
                }
            }
            if edges.len() == 65536 {
                return Err(LARGE);
            }
            edges.push((from, to));
        }
        Ok(edges)
    }

    fn grow(&mut self, db: &Connection, q: &Query<'_>) -> Result<()> {
        // Restrict graph traversal to the current frontier, with a bounded
        // expansion depth and no loading of unrelated reference text.
        let mut read=db.prepare_cached(&format!("WITH frontier(id) AS (SELECT value FROM json_each(?1)),
            adjacent(note,source,target) AS (
              SELECT i.note,i.source,i.target FROM incoming i WHERE i.is_ref AND i.target IN (SELECT id FROM frontier)
              UNION SELECT i.note,i.source,i.target FROM frontier f JOIN blocks src ON src.id=f.id
                JOIN incoming i ON i.note=src.note AND i.source=f.id WHERE i.is_ref
            ) SELECT {FIELDS},t.id,t.rowid FROM adjacent a
              JOIN blocks b ON b.id=a.source AND b.note=a.note JOIN docs d USING(note)
              JOIN blocks t ON t.id=a.target JOIN docs dest ON dest.note=t.note AND dest.workspace IS d.workspace
              WHERE d.local=0 AND dest.local=0 AND b.kind IN (SELECT value FROM json_each(?2))
              ORDER BY a.target,a.source LIMIT 65537"))?;
        let mut target = db.prepare_cached(&format!(
            "SELECT {FIELDS} FROM blocks b JOIN docs d USING(note) WHERE b.rowid=?"
        ))?;
        let mut edges = HashSet::new();
        let mut start = 0;
        for _ in 0..16 {
            if start == self.nodes.len() {
                break;
            }
            let frontier = self.nodes[start..]
                .iter()
                .map(|n| &n.id)
                .collect::<Vec<_>>();
            start = self.nodes.len();
            let mut rows = read.query((json!(frontier).to_string(), json!(q.types).to_string()))?;
            let mut checked = 0;
            while let Some(row) = rows.next()? {
                checked += 1;
                if checked > 65536 {
                    return Err(LARGE);
                }
                if !q.include(row)? {
                    continue;
                }
                let from: String = row.get(0)?;
                let to: String = row.get(10)?;
                if !edges.insert((from.clone(), to.clone())) {
                    continue;
                }
                if !self.seen.contains_key(&from) {
                    self.add(Node::read(row, q.size())?)?
                }
                if !self.seen.contains_key(&to) {
                    self.add(
                        target.query_row([row.get::<_, i64>(11)?], |r| Node::read(r, q.size()))?,
                    )?;
                }
                self.edge(&from, &to, true)?;
            }
        }
        Ok(())
    }

    fn tags(
        &mut self,
        db: &Connection,
        q: &Query<'_>,
        note: Option<i64>,
        root: bool,
    ) -> Result<()> {
        let mut read=db.prepare_cached("SELECT l.label,l.kind,CASE WHEN ?1 IS NULL THEN d.root ELSE l.source END
            FROM labels l JOIN docs d USING(note) WHERE d.local=0 AND (?1 IS NULL OR d.note=?1) ORDER BY d.root,l.rowid LIMIT 65537")?;
        let mut rows = read.query([note])?;
        let mut sources: HashMap<String, Vec<String>> = HashMap::new();
        let before = self.nodes.len();
        let mut n = 0;
        while let Some(row) = rows.next()? {
            n += 1;
            if n > 65536 {
                return Err(LARGE);
            }
            let label: String = row.get(0)?;
            self.add(Node {
                id: label.clone(),
                label: label.clone(),
                title: String::new(),
                root: String::new(),
                notebook: String::new(),
                path: String::new(),
                size: q.size(),
                kind: row.get(1)?,
                parent: String::new(),
                refs: 0,
                defs: 0,
            })?;
            sources.entry(row.get(2)?).or_default().push(label);
        }
        for i in 0..before {
            let node = &self.nodes[i];
            let id = if note.is_none() {
                node.root.clone()
            } else {
                node.id.clone()
            };
            if let Some(labels) = sources.get(&id) {
                for label in labels {
                    self.edge(label, &id, false)?;
                }
            }
        }
        if root
            && let Some(id) = q.id
            && let Some(labels) = sources.get(id)
        {
            for label in labels {
                self.edge(label, id, false)?;
            }
        }
        for i in before..self.nodes.len() {
            let id = self.nodes[i].id.clone();
            if let Some((parents, _)) = id.rsplit_once('/') {
                for parent in parents.split('/') {
                    if self.seen.get(parent).is_some_and(|index| *index >= before) {
                        self.edge(&id, parent, false)?
                    }
                }
            }
        }
        Ok(())
    }
}

impl Cache {
    pub(in crate::api) fn graph(
        &self,
        source: &Connection,
        path: &str,
        v: &Value,
    ) -> Result<Value> {
        let local = path.ends_with("getLocalGraph");
        if local && v["id"].is_null() {
            return Ok(json!({"reqId":v["reqId"]}));
        }
        let q = Query::parse(v, local)?;
        self.with_index(source, &Signal::default(), |db| Graph::build(db, q))
    }
}
