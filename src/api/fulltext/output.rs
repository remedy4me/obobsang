use super::{Mode, Query};
use crate::{Error, Result, api::escape};
use regex::Regex;
use rusqlite::{Connection, Row};
use serde_json::{Value, json};
use std::collections::HashMap;

fn marks(text: &str, regex: &Regex) -> String {
    let mut out = String::new();
    let mut pos = 0;
    for found in regex.find_iter(text).filter(|m| !m.is_empty()).take(4096) {
        out.push_str(&escape(&text[pos..found.start()]));
        out.push_str("<mark>");
        out.push_str(&escape(found.as_str()));
        out.push_str("</mark>");
        pos = found.end();
    }
    out.push_str(&escape(&text[pos..]));
    out
}

// The transformed FTS text has one token per original scalar, in order.
// Read only SQLite's match boundaries; the result always uses escaped source
// characters, preserving original case and excluding arbitrary markup.
fn highlight(text: &str, marked: &str, limit: usize) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    let count = text.chars().count();
    let start = if count > limit {
        marked
            .split(' ')
            .position(|s| s.starts_with('<'))
            .unwrap_or(0)
            .saturating_sub(limit / 2)
            .min(count - limit)
    } else {
        0
    };
    if start > 0 {
        out.push_str("...");
    }
    let mut active = false;
    let mut from = 0;
    let mut end = 0;
    for ((i, c), word) in text
        .char_indices()
        .zip(marked.split(' '))
        .skip(start)
        .take(limit)
    {
        if i == 0 || end == 0 {
            from = i;
        }
        if word.starts_with('<') && !active {
            out.push_str(&escape(&text[from..i]));
            out.push_str("<mark>");
            active = true;
            from = i;
        }
        end = i + c.len_utf8();
        if word.ends_with('>') && active {
            out.push_str(&escape(&text[from..end]));
            out.push_str("</mark>");
            active = false;
            from = end;
        }
    }
    out.push_str(&escape(&text[from..end]));
    if active {
        out.push_str("</mark>");
    }
    if end < text.len() {
        out.push_str("...");
    }
    out.replace("</mark><mark>", "")
}
fn trim_title(hpath: &str, title: &str) -> String {
    let mut in_tag = false;
    let mut positions = vec![];
    for (i, c) in hpath.char_indices() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            '/' if !in_tag => positions.push(i),
            _ => (),
        }
    }
    let Some(pos) = positions.iter().rev().nth(title.matches('/').count()) else {
        return hpath.into();
    };
    let mut result = hpath[..=*pos].to_owned();
    if result.matches("<mark>").count() > result.matches("</mark>").count() {
        result.push_str("</mark>");
    }
    result
}
fn literal(s: &str) -> Result<Regex> {
    Regex::new(&format!("(?i){}", regex::escape(s))).map_err(|_| Error::Invalid("搜索词过长"))
}
fn terms_regex<'a>(words: impl Iterator<Item = &'a String>) -> Option<Regex> {
    let patterns = words.map(|s| regex::escape(s)).collect::<Vec<_>>();
    if patterns.is_empty() {
        return None;
    }
    Regex::new(&format!("(?i){}", patterns.join("|"))).ok()
}

const BLOCK:&str="SELECT b.id,b.owner,b.kind,b.sub,b.sort,b.created,b.updated,b.name,b.alias,b.tag,b.content,b.fcontent,b.ial,
    d.root,d.box,d.path,d.hpath,d.note,d.book_name,d.local,b.ordinal,
    (SELECT count(*) FROM incoming i JOIN docs src ON src.note=i.note WHERE i.target=b.id AND i.is_ref AND src.workspace IS d.workspace)
    FROM blocks b JOIN docs d ON d.note=b.note WHERE b.rowid=?";
const MARKERS:&str="SELECT highlight(ft,0,'<','>'),highlight(ft,1,'<','>'),highlight(ft,2,'<','>'),highlight(ft,3,'<','>')
    FROM ft WHERE ft MATCH ? AND rowid=?";

impl Query {
    pub(super) fn render(&self, db: &Connection, ids: Vec<(i64, bool)>) -> Result<Vec<Value>> {
        let mut read = db.prepare_cached(BLOCK)?;
        let mut result = Vec::new();
        let mut groups = HashMap::<i64, usize>::new();
        let mut bytes = 0;
        for (key, path_only) in ids {
            let mut rows = read.query([key])?;
            let row = rows.next()?.ok_or(Error::Invalid("搜索条目失效"))?;
            let hit = self.block(db, row, key, path_only, false)?;
            bytes += hit.to_string().len();
            if bytes > 16 * 1024 * 1024 {
                return Err(Error::Invalid("搜索结果过大，请缩小搜索范围"));
            }
            if !self.group {
                result.push(hit);
                continue;
            }
            let note = row.get(17)?;
            let group = if let Some(&i) = groups.get(&note) {
                i
            } else {
                let i = result.len();
                let root: i64 = db
                    .prepare_cached("SELECT rowid FROM blocks WHERE note=? AND ordinal=0")?
                    .query_row([note], |r| r.get(0))?;
                let mut stmt = db.prepare_cached(BLOCK)?;
                let mut roots = stmt.query([root])?;
                let mut doc = self.block(
                    db,
                    roots.next()?.ok_or(Error::Invalid("文档失效"))?,
                    root,
                    false,
                    true,
                )?;
                doc["children"] = json!([]);
                result.push(doc);
                groups.insert(note, i);
                i
            };
            result[group]["children"].as_array_mut().unwrap().push(hit);
        }
        if self.group {
            for root in &mut result {
                let children = root["children"].as_array_mut().unwrap();
                match self.order {
                    1..=4 => by_time(children, self.order),
                    _ => children.sort_by_key(|v| v["sort"].as_i64()),
                }
            }
            match self.order {
                1..=4 => by_time(&mut result, self.order),
                5 => by_time(&mut result, 4),
                _ => (),
            }
        }
        Ok(result)
    }

    fn block(
        &self,
        db: &Connection,
        row: &Row<'_>,
        key: i64,
        path_only: bool,
        root: bool,
    ) -> Result<Value> {
        let text = |i: usize| -> Result<&str> {
            row.get_ref(i)?
                .as_str()
                .map_err(|_| Error::Invalid("无效的搜索字段"))
        };
        let raw = [text(10)?, text(7)?, text(8)?, text(9)?];

        let mut hpath = escape(text(16)?);
        let fields = if root {
            raw.map(escape)
        } else {
            match &self.mode {
                Mode::Fts(expression) if !path_only => {
                    let marked: [String; 4] = db
                        .prepare_cached(MARKERS)?
                        .query_row((expression, key), |r| {
                            Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])
                        })?;
                    std::array::from_fn(|i| {
                        highlight(raw[i], &marked[i], if i == 3 { 64 } else { self.snippet })
                    })
                }
                Mode::Fts(_) => {
                    hpath = marks(text(16)?, &literal(self.raw.trim())?);
                    if !hpath.starts_with('/') {
                        hpath.insert(0, '/');
                    }
                    raw.map(escape)
                }
                Mode::Regex(re) => raw.map(|v| marks(v, re)),
                Mode::Terms(words) => {
                    let all = raw.concat().to_lowercase();
                    let (matches, other): (Vec<_>, Vec<_>) = words
                        .iter()
                        .partition(|s| !path_only || all.contains(&s.to_lowercase()));
                    if let Some(re) = terms_regex(other.into_iter()) {
                        hpath = marks(text(16)?, &re);
                    }
                    if let Some(re) = terms_regex(matches.into_iter()) {
                        raw.map(|v| marks(v, &re))
                    } else {
                        raw.map(escape)
                    }
                }
                _ => raw.map(escape),
            }
        };
        let [mut content, name, alias, tag] = fields;
        if !self.group && text(2)? == "NodeDocument" {
            hpath = trim_title(&hpath, raw[0]);
        }
        if let Some((i, _)) = content.char_indices().nth(5120) {
            content.truncate(i);
            content.push_str("...");
        }
        let sort: i64 = row.get(if self.group && self.order == 5 && !root {
            20
        } else {
            4
        })?;
        let refs: i64 = if root { 0 } else { row.get(21)? };
        let ial: Value =
            serde_json::from_str(text(12)?).map_err(|_| Error::Invalid("无效的块属性"))?;
        let mut hit = json!({"id":text(0)?,"parentID":text(1)?,"rootID":text(13)?,"box":text(14)?,"path":text(15)?,"hPath":hpath,
            "name":name,"alias":alias,"memo":"","tag":tag,"content":content,"fcontent":escape(text(11)?),"markdown":"",
            "folded":false,"type":text(2)?,"subType":text(3)?,"refText":"","refs":null,"defID":"","defPath":"",
            "ial":ial,"children":null,"depth":0,"count":0,"refCount":refs,"sort":sort,"created":text(5)?,"updated":text(6)?,
            "riffCardID":"","riffCard":null});
        if self.desktop.is_some() {
            hit["note"] = json!(row.get::<_, i64>(17)?);
            hit["bookName"] = json!(text(18)?);
            hit["local"] = json!(row.get::<_, bool>(19)? && text(13)?.starts_with("local-"));
        }
        Ok(hit)
    }
}
fn by_time(items: &mut [Value], order: i64) {
    let field = if order < 3 { "created" } else { "updated" };
    items.sort_by(|a, b| {
        let cmp = a[field].as_str().cmp(&b[field].as_str());
        if order % 2 == 0 { cmp.reverse() } else { cmp }
    });
}

impl super::Cache {
    pub(in crate::api) fn labels(&self, source: &Connection, k: &str) -> Result<Value> {
        if k.len() > 4096 || k.contains('\0') {
            return Err(Error::Invalid("标签搜索词过长或含无效字符"));
        }
        let words: Vec<_> = k.split_whitespace().map(str::to_owned).collect();
        let re = terms_regex(words.iter());
        self.with_index(source,&Default::default(),|db| {
            let mut stmt=db.prepare_cached("SELECT DISTINCT label FROM labels JOIN docs USING(note) WHERE local=0 AND label<>'' AND NOT EXISTS(SELECT 1 FROM json_each(?) WHERE instr(lower(label),lower(value))=0) ORDER BY label LIMIT 64")?;
            let mut labels=Vec::new();
            let mut rows=stmt.query([json!(words).to_string()])?;
            while let Some(row)=rows.next()?{
                let label:String=row.get(0)?;
                labels.push(match &re {Some(re)=>marks(&label,re),None=>escape(&label)});
            }
            labels.sort();
            Ok(json!({"tags":labels,"k":k}))
        })
    }
    pub(in crate::api) fn invalid_refs(&self, source: &Connection, body: &Value) -> Result<Value> {
        let q = Query::parse(
            &json!({"page":body["page"],"pageSize":body["pageSize"]}),
            None,
        )?;
        self.with_index(source,&Default::default(),|db|{
            db.execute_batch("DELETE FROM hits;
                INSERT OR IGNORE INTO hits SELECT b.rowid,0,0 FROM incoming i
                JOIN docs d ON d.note=i.note JOIN blocks b ON b.id=i.source AND b.note=i.note
                WHERE d.local=0 AND NOT EXISTS(
                    SELECT 1 FROM blocks target JOIN docs other ON other.note=target.note
                    WHERE target.id=i.target AND other.workspace IS d.workspace AND other.local=0
                );")?;
            let (count,roots):(usize,usize)=db.query_row("SELECT count(*),count(DISTINCT b.note) FROM hits h JOIN blocks b ON h.block=b.rowid",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
            let ids=db.prepare_cached("SELECT h.block FROM hits h JOIN blocks b ON h.block=b.rowid ORDER BY b.id LIMIT ? OFFSET ?")?
                .query_map([q.size,q.offset],|r|Ok((r.get(0)?,false)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            let mut data=q.page(q.render(db,ids)?,count,roots);
            data.as_object_mut().unwrap().remove("docMode");
            Ok(data)
        })
    }
}
