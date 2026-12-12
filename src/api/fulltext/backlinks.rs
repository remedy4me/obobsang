//! Backlinks and mentions share the disposable search index. References are
//! identified by their source block, never by a title or an external URL.
use super::{Cache, Signal, syntax};
use crate::{
    Error, Result,
    api::{bad_type, docs::revision, required, required_string, tags::natural_values, valid},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{SystemTime, UNIX_EPOCH},
};

mod contexts;

const LARGE: Error = Error::Invalid("反链结果过多，请缩小筛选范围");
const LIMIT: usize = 16384;
const PAGE: usize = 50;

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
struct Filter {
    daily_note: String,
    #[serde(rename = "excludedNotebookIDs")]
    excluded_notebook_ids: Vec<String>,
    exclude_self: bool,
    #[serde(rename = "excludedRefDefIDs")]
    excluded_ref_def_ids: Vec<String>,
}
impl Filter {
    fn parse(v: &Value) -> Result<Option<Self>> {
        if !v["database"].is_null() {
            return Err(Error::Invalid("暂不支持按数据库列筛选反链"));
        }
        let ids = |key: &str| {
            v[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|id| !id.is_empty() && (key == "excludedNotebookIDs" || valid(id)))
                .map(str::to_owned)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
        };
        let daily_note = v["dailyNote"]
            .as_str()
            .filter(|s| matches!(*s, "only" | "exclude"))
            .unwrap_or("all");
        let filter = Self {
            daily_note: daily_note.into(),
            excluded_notebook_ids: ids("excludedNotebookIDs"),
            exclude_self: v["excludeSelf"] == true,
            excluded_ref_def_ids: ids("excludedRefDefIDs"),
        };
        Ok((daily_note != "all"
            || filter.exclude_self
            || !filter.excluded_notebook_ids.is_empty()
            || !filter.excluded_ref_def_ids.is_empty())
        .then_some(filter))
    }
    fn matches(&self, hit: &Hit, target: i64) -> bool {
        !(self.exclude_self && hit.doc.note == target
            || self.excluded_notebook_ids.contains(&hit.doc.box_id)
            || self.daily_note == "only" && !hit.daily
            || self.daily_note == "exclude" && hit.daily)
    }
}

struct Request<'a> {
    id: &'a str,
    keyword: &'a str,
    mk: &'a str,
    sort: i64,
    mention_sort: i64,
    children: bool,
    filter: Option<Filter>,
    mentions: bool,
    links: bool,
    global: bool,
    desktop: Option<i64>,
}
fn legacy(key: &str, ty: &str) -> Error {
    Error::Api {
        code: -1,
        msg: format!("Field [{key}] should be of type [{ty}]"),
        data: Value::Null,
    }
}
impl<'a> Request<'a> {
    fn parse(v: &'a Value, global: bool) -> Result<Self> {
        let string = |key: &str| {
            required(v, key)?
                .as_str()
                .ok_or_else(|| legacy(key, "String"))
        };
        let sort = |key: &str| {
            if v[key].is_null() {
                Ok(3)
            } else {
                string(key).map(|s| s.parse().unwrap_or(0))
            }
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
        let (id, keyword, mk, sort, mention_sort, children, links) = if global {
            let id = required_string(v, "id")?;
            for key in ["notebook", "keyword", "snapshot", "anchorID"] {
                if v.get(key).is_some() {
                    required_string(v, key)?;
                }
            }
            if v.get("offset").is_some() && !required(v, "offset")?.is_i64() {
                return Err(bad_type("offset", &v["offset"], "int"));
            }
            let sort = required(v, "sort")?
                .as_i64()
                .ok_or_else(|| bad_type("sort", &v["sort"], "int"))?;
            let children = required(v, "containChildren")?
                .as_bool()
                .ok_or_else(|| bad_type("containChildren", &v["containChildren"], "bool"))?;
            if !valid(id) || !matches!(sort, 1 | 2) {
                return Err(Error::Api {
                    code: 1,
                    msg: "invalid backlink query".into(),
                    data: Value::Null,
                });
            }
            (
                id,
                v["keyword"].as_str().unwrap_or(""),
                "",
                sort,
                3,
                children,
                true,
            )
        } else {
            let id = string("id")?;
            let k = string("k")?;
            let mk = string("mk")?;
            let links = flag("includeBacklinks")?;
            (
                id,
                k,
                mk,
                sort("sort")?,
                sort("mSort")?,
                flag("containChildren")?,
                links,
            )
        };
        if keyword.len() + mk.len() > 4096 {
            return Err(LARGE);
        }
        Ok(Self {
            id,
            keyword,
            mk,
            sort,
            mention_sort,
            children,
            links,
            filter: Filter::parse(&v["sourceFilter"])?,
            mentions: !global && v["includeMentions"] != false,
            global,
            desktop: None,
        })
    }
}

#[derive(Clone)]
struct Doc {
    note: i64,
    id: String,
    box_id: String,
    name: String,
    hpath: String,
    book: String,
    updated: String,
}
struct Hit {
    doc: Doc,
    id: String,
    ordinal: i64,
    anchor: String,
    content: String,
    daily: bool,
}

impl Hit {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            doc: Doc {
                note: row.get(0)?,
                id: row.get(1)?,
                box_id: row.get(2)?,
                name: row.get(3)?,
                hpath: row.get(4)?,
                book: row.get(5)?,
                updated: row.get(6)?,
            },
            id: row.get(7)?,
            ordinal: row.get(8)?,
            content: row.get(9)?,
            daily: row.get(10)?,
            anchor: row.get(11)?,
        })
    }
    fn size(&self) -> usize {
        self.content.len()
            + self.doc.hpath.len()
            + self.doc.name.len()
            + self.anchor.len()
            + self.doc.book.len()
            + 256
    }
}
const SELECT: &str =
    "d.note,d.root,d.box,d.title,d.hpath,d.book_name,root.updated,b.id,b.ordinal,b.content,
    EXISTS(SELECT 1 FROM json_each(root.ial) WHERE key GLOB 'custom-dailynote-*')";
const JOIN: &str =
    "JOIN docs d ON d.note=b.note JOIN blocks root ON root.note=b.note AND root.ordinal=0";
struct Matches {
    origin: String,
    links: Vec<Hit>,
    mentions: Vec<Hit>,
}
impl Matches {
    fn collect(db: &Connection, q: &Request<'_>, signal: &Signal) -> Result<Self> {
        let mut result = Self {
            origin: String::new(),
            links: vec![],
            mentions: vec![],
        };
        let mut find=db.prepare_cached("SELECT d.note,d.workspace,d.box,b.kind,d.title FROM blocks b JOIN docs d ON b.note=d.note
            WHERE b.id=?1 AND ((?2 IS NULL AND d.local=0) OR d.note=?2) LIMIT 2")?;
        let mut rows = find.query((q.id, q.desktop))?;
        let Some(row) = rows.next()? else {
            return Ok(result);
        };
        let note: i64 = row.get(0)?;
        let workspace: Option<i64> = row.get(1)?;
        result.origin = row.get(2)?;
        let document = row.get_ref(3)?.as_str().ok() == Some("NodeDocument");
        let mut names = BTreeSet::new();
        if document {
            names.insert(row.get::<_, String>(4)?);
        }
        if rows.next()?.is_some() {
            return Err(Error::Invalid("多个工作空间存在相同块 ID"));
        }
        if !q.links && !q.mentions {
            return Ok(result);
        }
        let mut keywords = q
            .keyword
            .split_whitespace()
            .map(str::to_lowercase)
            .peekable();
        let filtering = keywords.peek().is_some();
        let mut bytes = 0;
        let mut excluded = BTreeSet::new();
        let mut read=db.prepare_cached(&format!("WITH RECURSIVE targets(id) AS (
            SELECT ?1 UNION SELECT c.id FROM blocks c JOIN targets t ON c.owner=t.id WHERE ?2 AND c.note=?3
          ) SELECT {SELECT},a.anchor,b.name,b.alias,b.tag,
          EXISTS(SELECT 1 FROM anchors x WHERE x.note=b.note AND x.source=b.id AND x.target IN (SELECT value FROM json_each(?6)))
          FROM targets t JOIN anchors a ON a.target=t.id JOIN blocks b ON b.id=a.source AND b.note=a.note {JOIN}
          WHERE d.workspace IS ?4 AND (?5 OR d.local=0) ORDER BY a.rowid LIMIT 65537"))?;
        let def_filter = q.filter.as_ref().map(|f| &f.excluded_ref_def_ids);
        let mut rows = read.query(params![
            q.id,
            q.children,
            note,
            workspace,
            q.desktop.is_some(),
            json!(def_filter).to_string()
        ])?;
        let mut scanned = 0;
        while let Some(row) = rows.next()? {
            signal.check()?;
            scanned += 1;
            if scanned > 65536 {
                return Err(LARGE);
            }
            let mut hit = Hit::read(row)?;
            let key = (hit.doc.note, hit.id.clone());
            if filtering {
                let fields = [
                    hit.content.to_lowercase(),
                    hit.doc.name.to_lowercase(),
                    row.get::<_, String>(12)?.to_lowercase(),
                    row.get::<_, String>(13)?.to_lowercase(),
                    row.get::<_, String>(14)?.to_lowercase(),
                ];
                if !keywords
                    .clone()
                    .any(|k| fields.iter().any(|s| s.contains(&k)))
                {
                    excluded.insert(key);
                    continue;
                }
            }
            hit.anchor = hit.anchor.trim().to_owned();
            if q.mentions && names.len() < 512 && !hit.anchor.is_empty() {
                names.insert(hit.anchor.clone());
            }
            if !excluded.insert(key)
                || !q.links
                || row.get::<_, bool>(15)?
                || q.filter.as_ref().is_some_and(|f| !f.matches(&hit, note))
            {
                continue;
            }
            bytes += hit.size();
            if bytes > 16 * 1024 * 1024 || result.links.len() == LIMIT {
                return Err(LARGE);
            }
            result.links.push(hit);
        }
        if q.mentions {
            let mut read = db.prepare_cached(
                "SELECT name FROM blocks WHERE note=? AND (? OR id=?) AND name<>'' LIMIT 512",
            )?;
            for name in read.query_map((note, document, q.id), |r| r.get::<_, String>(0))? {
                names.insert(name?);
            }
            result.mentions = mentions(db, q, note, workspace, names, excluded, signal)?;
        }
        Ok(result)
    }
}
fn mentions(
    db: &Connection,
    q: &Request<'_>,
    note: i64,
    workspace: Option<i64>,
    names: BTreeSet<String>,
    excluded: BTreeSet<(i64, String)>,
    signal: &Signal,
) -> Result<Vec<Hit>> {
    let terms: Vec<_> = names
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .take(512)
        .collect();
    if terms.is_empty() {
        return Ok(vec![]);
    }
    if terms.iter().map(String::len).sum::<usize>() > 65536 {
        return Err(LARGE);
    }
    let mut expression = format!(
        "content:({})",
        terms
            .iter()
            .map(|s| syntax::phrase(s))
            .collect::<Vec<_>>()
            .join(" OR ")
    );
    let query = q.mk.trim().to_lowercase();
    if !query.is_empty() {
        expression.push_str(&format!(" AND content:{}", syntax::phrase(&query)));
    }
    let words = terms.iter().map(|s| s.to_lowercase()).collect::<Vec<_>>();
    let mut stmt=db.prepare_cached(&format!("SELECT {SELECT},'',b.plain FROM ft JOIN blocks b ON b.rowid=ft.rowid {JOIN}
        WHERE ft MATCH ? AND d.note<>? AND d.workspace IS ? AND (? OR d.local=0) AND b.kind IN ('NodeDocument','NodeHeading','NodeParagraph','NodeTable')
        ORDER BY b.id DESC LIMIT 65537"))?;
    let mut rows = stmt.query((expression, note, workspace, q.desktop.is_some()))?;
    let mut result = vec![];
    let mut bytes = 0;
    while let Some(row) = rows.next()? {
        signal.check()?;
        let mut hit = Hit::read(row)?;
        if excluded.contains(&(hit.doc.note, hit.id.clone())) {
            continue;
        }
        let text = row
            .get::<_, Option<String>>(12)?
            .unwrap_or_else(|| hit.content.clone())
            .to_lowercase();
        let Some(slot) = words.iter().position(|w| text.contains(w)) else {
            continue;
        };
        if !text.contains(&query) {
            continue;
        }
        hit.anchor = terms[slot].clone();
        bytes += hit.size();
        if bytes > 16 * 1024 * 1024 {
            return Err(LARGE);
        }
        result.push(hit);
        if result.len() == 64 {
            break;
        }
    }
    Ok(result)
}

// Match Go field order and escaping as well as the hash. In particular,
// updated/created timestamps are returned but are not part of a path hash.
#[allow(non_snake_case)]
#[derive(Serialize)]
struct PathHash<'a> {
    ID: &'a str,
    Box: &'a str,
    Name: &'a str,
    Number: &'a str,
    HPath: &'a str,
    Type: &'a str,
    NodeType: &'a str,
    SubType: &'a str,
    Depth: i32,
    Count: usize,
    Folded: bool,
}
#[allow(non_snake_case)]
#[derive(Serialize)]
struct ListHash<'a> {
    ID: &'a str,
    Keyword: &'a str,
    MentionKeyword: &'a str,
    Sort: i64,
    MentionSort: i64,
    ContainChildren: bool,
    Notebook: &'a str,
    SourceFilter: &'a Option<Filter>,
    Backlinks: Vec<String>,
    LinkRefsCount: usize,
    Backmentions: Vec<String>,
    MentionsCount: usize,
    Box: &'a str,
}
fn paths(hits: &[Hit], order: i64) -> Result<(Vec<Value>, Vec<String>)> {
    let mut counts = BTreeMap::new();
    for hit in hits {
        counts.entry(hit.doc.note).or_insert((&hit.doc, 0usize)).1 += 1;
    }
    let mut docs = counts.into_values().collect::<Vec<_>>();
    docs.sort_by(|(a, _), (b, _)| {
        match order {
            0 | 4 => natural_values(&a.name, &b.name),
            1 | 5 => natural_values(&b.name, &a.name),
            2 => a.updated.cmp(&b.updated),
            3 => b.updated.cmp(&a.updated),
            9 => a.id.cmp(&b.id),
            _ => b.id.cmp(&a.id),
        }
        .then_with(|| b.id.cmp(&a.id))
    });
    let mut items = vec![];
    let mut versions = vec![];
    for (doc, count) in docs {
        let hpath = format!("{}{}", doc.book, doc.hpath);
        let hash = PathHash {
            ID: &doc.id,
            Box: &doc.box_id,
            Name: &doc.name,
            Number: "",
            HPath: &hpath,
            Type: "backlink",
            NodeType: "NodeDocument",
            SubType: "",
            Depth: 0,
            Count: count,
            Folded: false,
        };
        let version = format!("bi{}", revision(&hash)?);
        items.push(json!({"id":doc.id,"box":doc.box_id,"name":doc.name,"hPath":hpath,"type":"backlink","nodeType":"NodeDocument",
        "subType":"","depth":0,"count":count,"folded":false,"updated":doc.updated,"created":doc.id.get(..14).unwrap_or_default(),"revision":version}));
        versions.push(version);
    }
    Ok((items, versions))
}

impl Matches {
    fn list(&self, q: &Request<'_>, v: &Value) -> Result<Value> {
        let (backlinks, links) = paths(&self.links, q.sort)?;
        let (backmentions, mentions) = paths(&self.mentions, q.mention_sort)?;
        let hash = ListHash {
            ID: q.id,
            Keyword: q.keyword,
            MentionKeyword: q.mk,
            Sort: q.sort,
            MentionSort: q.mention_sort,
            ContainChildren: q.children,
            Notebook: "",
            SourceFilter: &q.filter,
            Backlinks: links,
            LinkRefsCount: self.links.len(),
            Backmentions: mentions,
            MentionsCount: self.mentions.len(),
            Box: &self.origin,
        };
        let rev = format!("bl{}", revision(&hash)?);
        if v["knownRevision"] == rev {
            return Ok(
                json!({"unchanged":true,"revision":rev,"backlinks":null,"linkRefsCount":0,"backmentions":null,"mentionsCount":0,"k":"","mk":"","box":""}),
            );
        }
        Ok(
            json!({"unchanged":false,"revision":rev,"backlinks":backlinks,"linkRefsCount":self.links.len(),"backmentions":backmentions,
            "mentionsCount":self.mentions.len(),"k":q.keyword,"mk":q.mk,"box":self.origin}),
        )
    }

    fn global(&mut self, q: &Request<'_>, v: &Value) -> Result<Value> {
        self.links.sort_by(|a, b| {
            let order = natural_values(&a.anchor, &b.anchor)
                .then_with(|| natural_values(a.content.trim(), b.content.trim()));
            a.anchor
                .is_empty()
                .cmp(&b.anchor.is_empty())
                .then(if q.sort == 2 { order.reverse() } else { order })
                .then_with(|| a.doc.id.cmp(&b.doc.id))
                .then(a.ordinal.cmp(&b.ordinal))
                .then_with(|| a.id.cmp(&b.id))
        });
        // Stateless token for the CLI and loopback API. Changes to visible
        // identities/order invalidate the page instead of returning stale data.
        let token = v["snapshot"].as_str().unwrap_or_default();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let time = token
            .get(..12)
            .and_then(|s| u64::from_str_radix(s, 16).ok())
            .unwrap_or(now);
        let order = self
            .links
            .iter()
            .map(|h| (&h.id, &h.doc.id, &h.doc.box_id, &h.anchor))
            .collect::<Vec<_>>();
        let hash = revision(&(time, q.id, q.keyword, q.sort, q.children, &q.filter, order))?;
        let snapshot = format!("{time:012x}{}", &hash[2..38]);
        if !token.is_empty() && (now < time || now - time > 300 || token != snapshot) {
            return Ok(json!({"snapshot":"","expired":true,"offset":0,"total":0,"items":[]}));
        }
        let total = self.links.len();
        let offset = self
            .links
            .iter()
            .position(|hit| v["anchorID"] == hit.id)
            .unwrap_or_else(|| v["offset"].as_u64().unwrap_or(0) as usize)
            .min(total.saturating_sub(1))
            / PAGE
            * PAGE;
        let items = self
            .links
            .iter()
            .skip(offset)
            .take(PAGE)
            .map(|hit| {
                json!({"id":hit.id,"rootID":hit.doc.id,
            "box":hit.doc.box_id,"hPath":hit.doc.hpath,"anchor":hit.anchor})
            })
            .collect::<Vec<_>>();
        Ok(json!({"snapshot":snapshot,"expired":false,"offset":offset,"total":total,"items":items}))
    }
}

impl Cache {
    pub(in crate::api) fn backlinks(
        &self,
        source: &Connection,
        path: &str,
        v: &Value,
    ) -> Result<Value> {
        if path.ends_with("getBacklinkDatabases") {
            let id = required_string(v, "id")?;
            if !valid(id) {
                return Err(Error::Invalid("invalid block ID"));
            }
            let mut input = v.clone();
            input["sort"] = json!(1);
            if v.get("containChildren").is_none() {
                input["containChildren"] = json!(true);
            }
            let selected = v["sourceFilter"]["database"]["avID"]
                .as_str()
                .filter(|s| valid(s));
            if let Some(filter) = input["sourceFilter"].as_object_mut() {
                filter.remove("database");
            }
            let q = Request::parse(&input, true)?;
            let signal = Signal::default();
            return self.with_index(source, &signal, |db| {
                let hits = Matches::collect(db, &q, &signal)?;
                if hits.origin.is_empty()
                    || v["notebook"]
                        .as_str()
                        .is_some_and(|b| !b.is_empty() && b != hits.origin)
                {
                    return Ok(json!([]));
                }
                let mut owners = BTreeMap::<String, BTreeSet<String>>::new();
                let mut read = db.prepare_cached(
                    "SELECT b.id,json_extract(b.ial,'$.custom-avs') FROM blocks source
                     JOIN blocks b ON b.note=source.note AND (b.id=source.id OR b.id=source.owner)
                     WHERE source.note=? AND source.id=? AND instr(b.ial,'custom-avs')>0",
                )?;
                for hit in hits.links {
                    let mut rows = read.query((hit.doc.note, &hit.id))?;
                    while let Some(row) = rows.next()? {
                        let Some(avs) = row.get::<_, Option<String>>(1)? else {
                            continue;
                        };
                        for key in avs.split(',').filter(|s| valid(s)) {
                            if owners.len() >= 500 {
                                return Err(LARGE);
                            }
                            owners.entry(key.into()).or_default().insert(row.get(0)?);
                        }
                    }
                }
                crate::api::av::backlink_databases(source, &hits.origin, owners, selected)
            });
        }
        let global = path.ends_with("getGlobalBacklinks");
        if !global && v["id"].is_null() {
            return Ok(Value::Null);
        }
        let q = Request::parse(v, global)?;
        if !global && v["refDefCandidates"] == true {
            // Original reader role explicitly suppresses candidate definitions.
            return Ok(json!({"refDefs":[]}));
        }
        let signal = Signal::default();
        self.with_index(source, &signal, |db| {
            let mut result = Matches::collect(db, &q, &signal)?;
            if q.global {
                result.global(&q, v)
            } else {
                result.list(&q, v)
            }
        })
    }

    pub(super) fn navigation(
        &self,
        source: &Connection,
        v: &Value,
        signal: &Signal,
    ) -> Result<Value> {
        let note = v["note"].as_i64().ok_or(Error::Invalid("需要文档"))?;
        let keyword = v["keyword"].as_str().unwrap_or("");
        if keyword.len() > 1024 {
            return Err(LARGE);
        }
        self.with_index(source,signal,|db|{
            let root:String=db.query_row("SELECT root FROM docs WHERE note=?",[note],|r|r.get(0)).optional()?.ok_or(Error::Invalid("文档已移除或关闭"))?;
            let mentions=v["mentions"]==true;
            let q=Request{id:&root,keyword:if mentions{""}else{keyword},mk:keyword,sort:3,mention_sort:3,children:v["children"]!=false,
                filter:None,mentions,links:!mentions,global:false,desktop:Some(note)};
            let m=Matches::collect(db,&q,signal)?;
            let mut hits=if mentions{m.mentions}else{m.links};
            hits.sort_by(|a,b|b.doc.updated.cmp(&a.doc.updated).then_with(||a.doc.id.cmp(&b.doc.id)).then(a.ordinal.cmp(&b.ordinal)));
            let total=hits.len();
            let offset=(v["offset"].as_u64().unwrap_or_default() as usize).min(total.saturating_sub(1))/PAGE*PAGE;
            let items=hits.iter().skip(offset).take(PAGE).map(|hit|{
                let text=hit.content.chars().take(400).collect::<String>();
                json!({"note":hit.doc.note,"block":hit.id,"path":format!("{}{}",hit.doc.book,hit.doc.hpath),"text":text,"anchor":hit.anchor})
            }).collect::<Vec<_>>();
            Ok(json!({"items":items,"total":total,"offset":offset,"limit":PAGE}))
        })
    }
}
