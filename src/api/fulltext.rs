//! Reader-only block search. The original document/OCR search remains
//! available and requires no block index. This index lives only in the Store.
mod backlinks;
mod graph;
pub(super) mod index;
mod output;
mod ref_search;
mod sessions;
mod syntax;
pub use sessions::Sessions;
use sessions::Signal;

use super::{bad_type, optional_bool, string_array, type_error, valid};
use crate::{Error, Result, Store};
use index::Index;
use regex::{Regex, RegexBuilder};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashSet};

#[derive(Default)]
pub(crate) struct Cache(RefCell<Option<Index>>);

impl Store {
    /// Local navigation additionally needs SQLite row ids and plain drafts.
    pub fn full_search(&self, request: &Value) -> Result<Value> {
        let tx = self.0.unchecked_transaction()?;
        self.2.query(
            &tx,
            request,
            Some(request["book"].as_i64().unwrap_or(0)),
            &Signal::default(),
        )
    }
    pub fn clear_full_search(&self) {
        self.2.0.borrow_mut().take();
    }
}
impl Cache {
    pub(super) fn query(
        &self,
        source: &Connection,
        body: &Value,
        desktop: Option<i64>,
        signal: &Signal,
    ) -> Result<Value> {
        if desktop.is_some() && body.get("inline").is_some() {
            return self.inline_targets(source, body, signal);
        }
        let query = Query::parse(body, desktop)?;
        if matches!(query.mode, Mode::Empty) {
            return Ok(query.page(vec![], 0, 0));
        }
        self.with_index(source, signal, |db| query.execute(db, signal))
    }
    fn with_index(
        &self,
        source: &Connection,
        signal: &Signal,
        run: impl FnOnce(&Connection) -> Result<Value>,
    ) -> Result<Value> {
        let mut cache = self.0.borrow_mut();
        if cache.is_none() {
            *cache = Some(Index::new()?);
        }
        let index = cache.as_mut().unwrap();
        signal.bind(&index.db)?;
        if let Err(err) = index.refresh(source, signal) {
            // No journal is needed for a rebuildable index. Never use a
            // partial rebuild after ENOSPC, invalid data or cancellation.
            cache.take();
            return Err(err);
        }
        let result = signal.check().and_then(|_| run(&index.db));
        if result.is_err() {
            cache.take();
        } else {
            index.db.execute_batch("PRAGMA shrink_memory;")?;
        }
        result
    }
}

const TYPES: &[(&str, &str, bool)] = &[
    ("document", "NodeDocument", true),
    ("heading", "NodeHeading", true),
    ("paragraph", "NodeParagraph", true),
    ("codeBlock", "NodeCodeBlock", true),
    ("mathBlock", "NodeMathBlock", true),
    ("table", "NodeTable", true),
    ("htmlBlock", "NodeHTMLBlock", true),
    ("customBlock", "NodeCustomBlock", true),
    ("mindmap", "NodeMindmap", true),
    ("mindmapItem", "NodeMindmapItem", false),
    ("list", "NodeList", false),
    ("listItem", "NodeListItem", false),
    ("blockquote", "NodeBlockquote", false),
    ("superBlock", "NodeSuperBlock", false),
    ("embedBlock", "NodeBlockQueryEmbed", false),
    ("audioBlock", "NodeAudio", false),
    ("videoBlock", "NodeVideo", false),
    ("iframeBlock", "NodeIFrame", false),
    ("widgetBlock", "NodeWidget", false),
    ("callout", "NodeCallout", false),
    ("tabs", "NodeTabs", false),
    ("tabItem", "NodeTabItem", false),
];

// SQL fragments contain only constants from the table above. No user
// strings, expressions, filenames or method-specific SQL enter a statement.
fn types(body: &Value) -> Result<(String, bool)> {
    let map = &body["types"];
    if !map.is_null() {
        for (k, v) in map
            .as_object()
            .ok_or_else(|| bad_type("types", map, "map[string]json.RawMessage"))?
        {
            if !v.is_boolean() {
                let detail = if v.is_null() {
                    "value must not be null".into()
                } else {
                    type_error(v, "bool")
                };
                return Err(Error::Api {
                    code: -1,
                    msg: format!("Field [types] has an invalid type: entry [{k}]: {detail}"),
                    data: Value::Null,
                });
            }
        }
    }
    let mut result = vec![];
    let mut documents = false;
    for &(name, ty, default) in TYPES {
        if !(map[name] == true || map.is_null() && default) {
            continue;
        }
        documents |= name == "document";
        let allowed: &[&str] = match name {
            "heading" => &["h1", "h2", "h3", "h4", "h5", "h6"],
            "list" | "listItem" => &["o", "u", "t"],
            _ => &[],
        };
        let selected = allowed
            .iter()
            .filter(|&&sub| body["subTypes"][name][sub] == true)
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>();
        if selected.is_empty() {
            result.push(format!("b.kind='{ty}'"));
        } else {
            result.push(format!(
                "(b.kind='{ty}' AND b.sub IN ({}))",
                selected.join(",")
            ));
        }
    }
    if result.is_empty() {
        result.push("0".into());
    }
    Ok((format!("({})", result.join(" OR ")), documents))
}

enum Mode {
    Empty,
    Exact,
    Fts(String),
    Regex(Regex),
    Terms(Vec<String>),
}
struct Query {
    mode: Mode,
    raw: String,
    filter: String,
    paths: Vec<String>,
    boxes: Vec<String>,
    desktop: Option<i64>,
    hpath: bool,
    group: bool,
    order: i64,
    snippet: usize,
    size: usize,
    offset: usize,
    tag: String,
}

impl Query {
    fn parse(body: &Value, desktop: Option<i64>) -> Result<Self> {
        if !body.is_object() {
            return Err(Error::Invalid("请求必须为 JSON 对象"));
        }
        let number = |field: &str, default: i64| -> Result<i64> {
            match &body[field] {
                Value::Null => Ok(default),
                v => Ok(v.as_f64().ok_or_else(|| bad_type(field, v, "float64"))? as i64),
            }
        };
        let method = number("method", 0)?;
        match method {
            0 | 1 | 3 => (),
            2 => {
                return Err(Error::Invalid(
                    "SQL search requires administrator privileges",
                ));
            }
            _ => return Err(Error::Invalid("仅支持关键词、查询语法和正则表达式")),
        }
        let raw = match &body["query"] {
            Value::Null => String::new(),
            v => v
                .as_str()
                .ok_or_else(|| bad_type("query", v, "string"))?
                .replace('\u{200b}', ""),
        };
        if raw.len() > 4096 || raw.contains('\0') {
            return Err(Error::Invalid("搜索词过长或含无效字符"));
        }
        let (mut filter, documents) = types(body)?;
        let hpath = body["searchHPath"].as_bool().unwrap_or(true);
        optional_bool(body, "mergeDatabaseMirrors")?;
        let size = match number("pageSize", 32)? {
            n if n < 1 => 32,
            n if n <= 512 => n as usize,
            _ => return Err(Error::Invalid("每页最多 512 条")),
        };
        let page = number("page", 1)?.max(1) as usize;
        let offset = (page - 1)
            .checked_mul(size)
            .filter(|&o| o <= i64::MAX as usize)
            .ok_or(Error::Invalid("页码过大"))?;
        let mut boxes = vec![];
        let mut paths = vec![];
        for scope in string_array(body, "paths", false)? {
            let scope = scope.trim();
            let folder = scope.split('/').next().unwrap_or("");
            let path = &scope[folder.len()..];
            if !valid(folder)
                || !matches!(path, "" | "/")
                    && !path[1..]
                        .strip_suffix(".sy")
                        .unwrap_or(&path[1..])
                        .split('/')
                        .all(valid)
            {
                return Err(Error::Invalid("无效的搜索范围"));
            }
            boxes.push(folder.to_owned());
            if !path.is_empty() {
                paths.push(path.to_owned());
            }
        }
        if desktop.is_none() {
            filter.push_str(" AND d.local=0");
        }
        let tag = if desktop.is_some() {
            body["tag"]
                .as_str()
                .unwrap_or("")
                .trim()
                .trim_matches('#')
                .to_owned()
        } else {
            String::new()
        };
        let mode = if raw.is_empty() {
            Mode::Empty
        } else if method != 3 && valid(&raw) {
            Mode::Exact
        } else if method == 3 {
            match RegexBuilder::new(&raw)
                .size_limit(2 * 1024 * 1024)
                .dfa_size_limit(1024 * 1024)
                .nest_limit(48)
                .build()
            {
                Ok(re) => Mode::Regex(re),
                Err(_) if desktop.is_none() => Mode::Empty,
                Err(_) => return Err(Error::Invalid("正则表达式无效或过于复杂")),
            }
        } else if method == 1 {
            match syntax::expression(&raw)? {
                Some(s) => Mode::Fts(s),
                None if desktop.is_none() => Mode::Empty,
                None => return Err(Error::Invalid("查询语法无效")),
            }
        } else if raw.trim().contains(' ') {
            let mut seen = HashSet::new();
            let words = raw
                .split(' ')
                .filter(|s| !s.is_empty() && seen.insert(*s))
                .map(str::to_owned)
                .collect::<Vec<_>>();
            if words.len() > 32 {
                return Err(Error::Invalid("每次最多 32 个关键词"));
            }
            Mode::Terms(words)
        } else {
            Mode::Fts(syntax::phrase(&raw))
        };
        Ok(Self {
            mode,
            raw,
            filter,
            boxes,
            paths,
            desktop,
            tag,
            size,
            offset,
            order: number("orderBy", 0)?,
            snippet: 512,
            hpath: method == 0 && documents && hpath,
            group: number("groupBy", 0)? == 1,
        })
    }

    fn page(&self, blocks: Vec<Value>, count: usize, roots: usize) -> Value {
        let mut value = json!({"matchedBlockCount":count,"matchedRootCount":roots,"pageCount":count.div_ceil(self.size),"docMode":matches!(self.mode,Mode::Terms(_))});
        value["blocks"] = Value::Array(blocks);
        value
    }
    fn execute(&self, db: &Connection, signal: &Signal) -> Result<Value> {
        db.execute_batch("DELETE FROM hits;DELETE FROM stage;")?;
        let mut filter = self.filter.clone();
        if self.desktop.is_some_and(|b| b != 0) || !self.paths.is_empty() || !self.boxes.is_empty()
        {
            db.execute(
                "INSERT INTO stage SELECT note FROM docs d
                WHERE (?1=0 OR book=?1) AND (?2='[]' OR box IN (SELECT value FROM json_each(?2)))
                AND (?3='[]' OR EXISTS(SELECT 1 FROM json_each(?3) WHERE instr(d.path,value)=1))",
                params![
                    self.desktop.unwrap_or_default(),
                    json!(self.boxes).to_string(),
                    json!(self.paths).to_string()
                ],
            )?;
            filter.push_str(" AND b.note IN (SELECT note FROM stage)");
        }
        if !self.tag.is_empty() {
            db.execute_batch("CREATE TABLE IF NOT EXISTS tag_filter(tag);DELETE FROM tag_filter;")?;
            db.execute("INSERT INTO tag_filter VALUES(?)", [&self.tag])?;
            filter.push_str(" AND EXISTS(SELECT 1 FROM tag_filter t WHERE instr(lower(b.tag),'#'||lower(t.tag)||'#')>0 OR instr(lower(b.tag),'#'||lower(t.tag)||'/')>0)");
        }
        match &self.mode {
            Mode::Empty => unreachable!(),
            Mode::Exact => {
                db.execute(&format!("INSERT INTO hits SELECT b.rowid,0,0 FROM blocks b JOIN docs d ON d.note=b.note WHERE b.id=? AND {filter}"),[&self.raw])?;
            }
            Mode::Fts(expression) => {
                let rank = if matches!(self.order, 6 | 7) {
                    "ft.rank"
                } else {
                    "0"
                };
                let result=db.execute(&format!("INSERT INTO hits SELECT ft.rowid,0,{rank} FROM ft
                    JOIN blocks b ON b.rowid=ft.rowid JOIN docs d ON d.note=b.note WHERE ft MATCH ? AND {filter}"),[expression]);
                if let Err(e) = result {
                    if matches!(e,rusqlite::Error::SqliteFailure(ref c,_) if c.code==rusqlite::ErrorCode::Unknown)
                    {
                        if self.desktop.is_some() {
                            return Err(Error::Invalid("查询语法无效"));
                        }
                        return Ok(self.page(vec![], 0, 0));
                    }
                    return Err(e.into());
                }
                if self.hpath && !self.raw.trim().is_empty() {
                    db.execute(&format!("INSERT OR IGNORE INTO hits SELECT b.rowid,1,0 FROM docs d
                        JOIN blocks b ON b.note=d.note AND b.ordinal=0 WHERE instr(lower(d.hpath),lower(?))>0 AND {filter}"),[self.raw.trim()])?;
                }
            }
            Mode::Regex(re) => {
                let mut read = db.prepare(&format!(
                    "SELECT b.rowid,b.content,b.name,b.alias,b.tag FROM blocks b
                    JOIN docs d ON d.note=b.note WHERE {filter}"
                ))?;
                let mut rows = read.query([])?;
                let mut write = db.prepare_cached("INSERT INTO hits VALUES(?,0,0)")?;
                while let Some(r) = rows.next()? {
                    signal.check()?;
                    for i in 1..=4 {
                        let text = r
                            .get_ref(i)?
                            .as_str()
                            .map_err(|_| Error::Invalid("搜索内容无效"))?;
                        if re.is_match(text) {
                            write.execute([r.get::<_, i64>(0)?])?;
                            break;
                        }
                    }
                }
            }
            Mode::Terms(terms) => return self.documents(db, terms, &filter, signal),
        }
        let (count, roots): (usize, usize) = db.query_row(
            "SELECT count(*),count(DISTINCT b.note) FROM hits h JOIN blocks b ON b.rowid=h.block",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let order = self.ordering(false);
        let mut page = db.prepare(&format!(
            "SELECT h.block,h.source FROM hits h JOIN blocks b ON b.rowid=h.block
            JOIN docs d ON d.note=b.note WHERE ?1 IS NOT NULL ORDER BY {order} LIMIT ?2 OFFSET ?3"
        ))?;
        let ids = page
            .query_map(params![self.raw, self.size, self.offset], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(self.page(self.render(db, ids)?, count, roots))
    }
    fn ordering(&self, multi: bool) -> String {
        let regular = matches!(self.mode, Mode::Regex(_));
        let paths = self.hpath && !multi && !matches!(self.mode, Mode::Exact);
        let mut parts = vec![];
        if multi && !matches!(self.order, 1..=4) {
            parts.push("h.source");
            parts.push(if self.order == 6 {
                "h.score"
            } else {
                "h.score DESC"
            });
        }
        let path_level = "CASE WHEN h.source=1 THEN length(d.hpath)-length(replace(d.hpath,'/','')) END, CASE WHEN h.source=1 THEN d.hpath END";
        match self.order {
            1..=4 => {
                parts.push(
                    [
                        "",
                        "b.created",
                        "b.created DESC",
                        "b.updated",
                        "b.updated DESC",
                    ][self.order as usize],
                );
                if paths || multi {
                    parts.push("h.source");
                }
                if multi {
                    parts.push("h.score DESC");
                }
            }
            5 if paths => parts.push("b.sort,h.source"),
            6 | 7 if regular => parts.push(if self.order == 6 {
                "b.sort DESC,b.updated DESC"
            } else {
                "b.sort,b.updated DESC"
            }),
            6 | 7 if !multi => {
                parts.push("h.source");
                if self.order == 7 {
                    parts.push("CASE WHEN b.content=?1 COLLATE NOCASE AND b.kind='NodeDocument' THEN 10 WHEN b.content=?1 COLLATE NOCASE AND b.kind='NodeHeading' THEN 20 ELSE 65535 END,h.score");
                } else {
                    parts.push("h.score DESC");
                }
                if paths {
                    parts.push(path_level);
                }
            }
            _ => {
                if paths {
                    parts.push("h.source");
                }
                parts.push("CASE WHEN b.name=?1 COLLATE NOCASE THEN 10
                    WHEN instr(','||lower(b.alias)||',',','||lower(?1)||',')>0 THEN 20
                    WHEN b.content=?1 COLLATE NOCASE AND b.kind='NodeDocument' THEN 30
                    WHEN instr(lower(b.content),lower(?1))>0 AND b.kind='NodeDocument' THEN 40
                    WHEN instr(lower(b.name),lower(?1))>0 THEN 50 WHEN instr(lower(b.alias),lower(?1))>0 THEN 60
                    WHEN b.content=?1 COLLATE NOCASE AND b.kind='NodeHeading' THEN 70
                    WHEN instr(lower(b.content),lower(?1))>0 AND b.kind='NodeHeading' THEN 80 ELSE 65535 END");
                if paths {
                    parts.push(path_level);
                }
                if multi {
                    parts.push(if self.order == 6 {
                        "h.strong"
                    } else {
                        "h.strong DESC"
                    });
                }
                parts.push("b.sort,b.updated DESC");
            }
        }
        parts.push(if paths || multi { "b.id" } else { "b.rowid" });
        parts.join(",")
    }
}

impl Query {
    // A space-separated keyword query pages *documents*. A document can
    // match through different blocks; emit its root plus individual blocks
    // containing every term. The masks avoid concatenating entire documents.
    fn documents(
        &self,
        db: &Connection,
        terms: &[String],
        filter: &str,
        signal: &Signal,
    ) -> Result<Value> {
        db.execute_batch("CREATE TABLE IF NOT EXISTS terms(block INTEGER PRIMARY KEY,mask INTEGER,path_mask INTEGER);
            CREATE TABLE IF NOT EXISTS matching(note INTEGER PRIMARY KEY,source INTEGER,score INTEGER,created TEXT,updated TEXT);
            DELETE FROM terms;DELETE FROM matching;")?;
        let all = (1i64 << terms.len()) - 1;
        for (i, term) in terms.iter().enumerate() {
            signal.check()?;
            let bit = 1i64 << i;
            db.execute(&format!("INSERT INTO terms SELECT ft.rowid,?1,0 FROM ft JOIN blocks b ON b.rowid=ft.rowid
                JOIN docs d ON d.note=b.note WHERE ft MATCH ?2 AND {filter}
                ON CONFLICT(block) DO UPDATE SET mask=mask|?1"),params![bit,syntax::phrase(term)])?;
            if self.hpath {
                db.execute(&format!("INSERT INTO terms SELECT b.rowid,0,?1 FROM docs d
                    JOIN blocks b ON b.note=d.note AND b.ordinal=0 WHERE instr(lower(d.hpath),lower(?2))>0 AND {filter}
                    ON CONFLICT(block) DO UPDATE SET path_mask=path_mask|?1"),params![bit,term])?;
            }
        }
        let mut scan=db.prepare("SELECT b.note,b.ordinal,t.mask,t.path_mask FROM terms t JOIN blocks b ON b.rowid=t.block ORDER BY b.note")?;
        let mut rows = scan.query([])?;
        let mut write = db.prepare(&format!(
            "INSERT INTO matching SELECT ?1,?2,?3,max(b.created),max(b.updated)
            FROM blocks b JOIN docs d ON d.note=b.note WHERE b.note=?1 AND {filter}"
        ))?;
        let mut note = None;
        let (mut mask, mut path_mask, mut score) = (0i64, 0i64, 0u32);
        loop {
            let row = rows.next()?;
            let next = row.map(|r| r.get::<_, i64>(0)).transpose()?;
            if note != next {
                if let Some(n) = note
                    && (mask | path_mask) == all
                {
                    write.execute((n, mask != all, score))?;
                }
                note = next;
                (mask, path_mask, score) = (0, 0, 0);
            }
            let Some(r) = row else {
                break;
            };
            let found: i64 = r.get(2)?;
            if r.get::<_, i64>(1)? == 0 {
                score = found.count_ones();
            }
            mask |= found;
            path_mask |= r.get::<_, i64>(3)?;
        }
        let order = match self.order {
            1 => "m.created,m.source,m.score DESC",
            2 => "m.created DESC,m.source,m.score DESC",
            3 => "m.updated,m.source,m.score DESC",
            4 => "m.updated DESC,m.source,m.score DESC",
            6 => "m.source,m.score,m.updated DESC",
            _ => "m.source,m.score DESC,m.updated DESC",
        };
        let mut stmt=db.prepare(&format!("WITH page AS MATERIALIZED(
            SELECT m.* FROM matching m JOIN docs d ON d.note=m.note ORDER BY {order},d.root LIMIT ?2 OFFSET ?3),
            h AS (SELECT b.rowid AS block,m.source,m.score,coalesce(t.mask,0)=?4 AS strong FROM page m
            JOIN blocks b ON b.note=m.note JOIN docs d ON d.note=b.note LEFT JOIN terms t ON t.block=b.rowid
            WHERE {filter} AND (b.ordinal=0 OR t.mask=?4))
            SELECT h.block,h.source FROM h JOIN blocks b ON b.rowid=h.block WHERE ?1 IS NOT NULL ORDER BY {} LIMIT 4097",self.ordering(true)))?;
        let ids = stmt
            .query_map(params![self.raw, self.size, self.offset, all], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if ids.len() > 4096 {
            return Err(Error::Invalid("匹配块过多，请缩小查询范围"));
        }
        let count = if ids.is_empty() {
            0
        } else {
            db.query_row("SELECT count(*) FROM matching", [], |r| r.get(0))?
        };
        Ok(self.page(self.render(db, ids)?, count, count))
    }
}
