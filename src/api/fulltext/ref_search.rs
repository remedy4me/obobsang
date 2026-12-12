//! Search suggestions for inserting block references. The response is
//! always read-only. A newDoc hint never causes a document to be created.
use super::{Cache, Mode, Query, Signal, syntax};
use crate::{
    Error, Result,
    api::{bad_type, escape, optional_bool, required, required_string, valid},
    siyuan,
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

struct Request<'a> {
    id: &'a str,
    root: &'a str,
    keyword: &'a str,
    database: bool,
    exact: bool,
    echo: &'a Value,
}
impl<'a> Request<'a> {
    fn parse(v: &'a Value) -> Result<Self> {
        optional_bool(v, "isSquareBrackets")?;
        let database = optional_bool(v, "isDatabase")?;
        let exact = optional_bool(v, "exactDocTitle")?;
        let root = required_string(v, "rootID")?;
        let id = required_string(v, "id")?;
        let keyword = required_string(v, "k")?;
        if !required(v, "beforeLen")?.is_number() {
            return Err(bad_type("beforeLen", &v["beforeLen"], "float64"));
        }
        if keyword.len() > 4096 || keyword.contains('\0') {
            return Err(Error::Invalid("搜索词过长或含无效字符"));
        }
        Ok(Self {
            id,
            root,
            keyword,
            database,
            exact,
            echo: &v["reqId"],
        })
    }
    fn find(&self, db: &Connection, q: &mut Query) -> Result<Vec<(i64, bool)>> {
        let kw = self.keyword.replace('\u{200b}', "");
        if self.exact {
            let title = kw.trim();
            if title.is_empty() {
                return Ok(vec![]);
            }
            let mut stmt = db.prepare_cached(
                "SELECT b.rowid,d.title FROM docs d JOIN blocks b ON b.note=d.note AND b.ordinal=0
                WHERE d.local=0 AND d.root NOT IN (?,?) ORDER BY d.root",
            )?;
            let mut rows = stmt.query((self.id, self.root))?;
            let mut candidate = None;
            let lower = title.to_lowercase();
            while let Some(row) = rows.next()? {
                let text: String = row.get(1)?;
                if text == title {
                    return Ok(vec![(row.get(0)?, false)]);
                }
                if candidate.is_none() && text.to_lowercase() == lower {
                    candidate = Some((row.get(0)?, false));
                }
            }
            return Ok(candidate.into_iter().collect());
        }
        if kw.is_empty() {
            let mut read=db.prepare_cached(&format!("SELECT b.rowid FROM anchors a JOIN docs src ON src.note=a.note
                JOIN blocks b ON b.id=a.target JOIN docs d ON d.note=b.note AND src.workspace IS d.workspace
                WHERE d.local=0 AND src.local=0 AND {} GROUP BY b.rowid ORDER BY max(a.source) DESC LIMIT 32",q.filter))?;
            return Ok(read
                .query_map([], |r| Ok((r.get(0)?, false)))?
                .collect::<rusqlite::Result<_>>()?);
        }
        if let Some(id) = kw
            .char_indices()
            .filter_map(|(i, _)| kw.get(i..i + 22))
            .find(|s| valid(s))
        {
            let mut stmt = db.prepare_cached(
                "SELECT b.rowid FROM blocks b JOIN docs d USING(note)
                WHERE d.local=0 AND b.id=? AND b.id NOT IN (?,?) LIMIT 32",
            )?;
            return Ok(stmt
                .query_map((id, self.id, self.root), |row| Ok((row.get(0)?, false)))?
                .collect::<rusqlite::Result<_>>()?);
        }
        let expression = if kw.trim().contains(' ') {
            let parts = kw
                .split_whitespace()
                .map(syntax::phrase)
                .collect::<Vec<_>>();
            if parts.len() > 64 {
                return Err(Error::Invalid("关键词过多"));
            }
            parts.join(" ")
        } else {
            syntax::phrase(&kw)
        };
        q.mode = Mode::Fts(expression.clone());
        q.snippet = 64;
        // Order by public columns only. Original per-device recent use
        // times are not portable across workspace copies.
        let mut stmt=db.prepare_cached(&format!("SELECT b.rowid,b.id FROM ft JOIN blocks b ON b.rowid=ft.rowid JOIN docs d ON d.note=b.note
            WHERE ft MATCH ?1 AND {} ORDER BY CASE
             WHEN b.name=?2 THEN 10 WHEN b.alias=?2 THEN 20
             WHEN b.content=?2 AND b.kind='NodeDocument' THEN 40
             WHEN instr(lower(b.content),lower(?2)) AND b.kind='NodeDocument' THEN 41
             WHEN instr(lower(b.name),lower(?2)) THEN 50 WHEN instr(lower(b.alias),lower(?2)) THEN 60
             WHEN b.content=?2 AND b.kind='NodeHeading' THEN 70
             WHEN instr(lower(b.content),lower(?2)) AND b.kind='NodeHeading' THEN 71
             WHEN instr(lower(b.content),lower(?2)) THEN 100 ELSE 65535 END,
             b.sort,length(b.content),b.rowid LIMIT 64",q.filter))?;
        let mut rows = stmt.query(params![expression, kw])?;
        let mut ids = vec![];
        while let Some(row) = rows.next()? {
            let id: String = row.get(1)?;
            if id != self.id && id != self.root {
                ids.push((row.get(0)?, false))
            }
        }
        Ok(ids)
    }
    fn execute(&self, db: &Connection) -> Result<Value> {
        let mut q = Query::parse(&json!({}), None)?;
        let ids = self.find(db, &mut q)?;
        let new_doc = if self.exact {
            ids.is_empty()
        } else if self.keyword.is_empty() {
            false
        } else {
            self.database || !self.keyword.trim().is_empty() && db.query_row(
                "SELECT EXISTS(SELECT 1 FROM blocks b JOIN docs d USING(note) WHERE b.id=? AND d.local=0
                   AND NOT EXISTS(SELECT 1 FROM docs child WHERE child.parent=d.note AND child.title=?))",
                (self.id,self.keyword.trim()),|r|r.get(0))?
        };
        let mut blocks = q.render(db, ids.clone())?;
        let mut read=db.prepare_cached("SELECT d.book_name,b.name,b.content,b.fcontent,b.kind FROM blocks b JOIN docs d USING(note) WHERE b.rowid=?")?;
        for (item, (key, _)) in blocks.iter_mut().zip(ids) {
            let (book, name, content, first, kind): (String, String, String, String, String) = read
                .query_row([key], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?;
            let raw = if !name.is_empty() {
                name
            } else if !first.is_empty() && kind != "NodeDocument" {
                first
            } else {
                content
            };
            let escaped = siyuan::encode_mark(&raw.trim().replace('\n', ""));
            let mut chars = escaped.chars();
            let mut label = chars.by_ref().take(96).collect::<String>();
            if chars.next().is_some() {
                label.push_str("...")
            }
            if label.is_empty() {
                label = item["id"].as_str().unwrap_or_default().into()
            }
            item["refText"] = json!(label);
            item["hPath"] = json!(format!(
                "{}{}",
                escape(&book),
                item["hPath"].as_str().unwrap_or_default()
            ));
        }
        Ok(json!({"reqId":self.echo,"blocks":blocks,"newDoc":new_doc,"k":escape(self.keyword)}))
    }
}
impl Cache {
    pub(in crate::api) fn ref_search(&self, source: &Connection, v: &Value) -> Result<Value> {
        let echo = json!({"reqId":v["reqId"]});
        if v["id"].is_null() {
            return Ok(echo);
        }
        let q = Request::parse(v).map_err(|e| match e {
            Error::Api { code, msg, .. } => Error::Api {
                code,
                msg,
                data: echo,
            },
            other => other,
        })?;
        self.with_index(source, &Signal::default(), |db| q.execute(db))
    }
}

// Desktop suggestions use the same ranking and private, cancellable index.
// Return only plain data and restrict candidates before applying the limit.
impl Cache {
    pub(super) fn inline_targets(
        &self,
        source: &Connection,
        v: &Value,
        signal: &Signal,
    ) -> Result<Value> {
        let from = v["note"]
            .as_i64()
            .ok_or(Error::Invalid("请先打开一篇笔记"))?;
        let id = v["source"].as_str().unwrap_or("");
        let keyword = required_string(v, "query")?.trim();
        if keyword.len() > 1024 || keyword.contains(char::is_control) {
            return Err(Error::Invalid("请输入不超过 1024 字节的搜索词"));
        }
        let workspace: Option<i64> = source.query_row(
            "SELECT b.workspace FROM notes n JOIN books b ON b.id=n.book
            WHERE n.id=? AND n.trash=0 AND n.structure IS NOT NULL",
            [from],
            |r| r.get(0),
        )?;
        let picker = Picker {
            from,
            workspace,
            id,
            keyword,
            kind: required_string(v, "inline")?,
        };
        self.with_index(source, signal, |db| picker.query(db, signal))
    }
}
struct Picker<'a> {
    from: i64,
    workspace: Option<i64>,
    id: &'a str,
    keyword: &'a str,
    kind: &'a str,
}
impl Picker<'_> {
    fn query(self, db: &Connection, signal: &Signal) -> Result<Value> {
        let Picker {
            from,
            workspace,
            id,
            keyword,
            kind,
        } = self;
        if kind == "tag" {
            let mut stmt=db.prepare_cached("SELECT l.label,count(*) FROM labels l JOIN docs d USING(note)
                    WHERE d.workspace IS ?1 AND instr(lower(l.label),lower(?2))>0 AND length(l.label)<=1024
                    GROUP BY l.label ORDER BY l.label=?2 DESC,count(*) DESC,l.label LIMIT 40")?;
            let mut items = Vec::new();
            let mut rows = stmt.query(params![workspace, keyword])?;
            while let Some(row) = rows.next()? {
                let label: String = row.get(0)?;
                let label = label.trim_end_matches('\u{200d}');
                if crate::tags::valid(label) {
                    items.push(json!({"text":label,"count":row.get::<_,i64>(1)?}));
                }
            }
            return Ok(json!({"items":items}));
        }
        if kind != "reference" {
            return Err(Error::Invalid("无效的行内对象类型"));
        }
        let exact = keyword
            .char_indices()
            .filter_map(|(i, _)| keyword.get(i..i + 22))
            .find(|s| valid(s));
        let keys = if let Some(target) = exact {
            db.prepare_cached(
                "SELECT b.rowid FROM blocks b JOIN docs d USING(note)
                    WHERE d.workspace IS ? AND b.id=? LIMIT 2",
            )?
            .query_map(params![workspace, target], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
        } else if keyword.is_empty() {
            db.prepare_cached("SELECT b.rowid FROM blocks b JOIN docs d USING(note)
                    WHERE d.workspace IS ? AND d.note<>? AND b.ordinal=0 AND length(b.id)=22 ORDER BY d.note DESC LIMIT 40")?
                    .query_map(params![workspace,from],|r|r.get::<_,i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            let mut query = Query::parse(&json!({}), Some(0))?;
            // Both interpolated values are SQLite integers or NULL.
            let scope = workspace
                .map(|v| v.to_string())
                .unwrap_or_else(|| "NULL".into());
            query.filter.push_str(&format!(" AND d.workspace IS {scope} AND length(b.id)=22 AND (d.note!={from} OR b.ordinal<>0)"));
            let request = Request {
                id,
                keyword,
                root: "",
                database: false,
                exact: false,
                echo: &Value::Null,
            };
            request
                .find(db, &mut query)?
                .into_iter()
                .map(|(key, _)| key)
                .collect()
        };
        let mut read=db.prepare_cached("SELECT b.id,b.kind,substr(d.book_name,1,128),substr(d.hpath,1,200),
                substr(coalesce(nullif(b.name,''),case when b.kind!='NodeDocument' then nullif(b.fcontent,'') end,
                    b.content),1,192),substr(d.title,1,160)
                FROM blocks b JOIN docs d USING(note)
                WHERE b.rowid=? AND d.workspace IS ? AND (d.note<>? OR b.ordinal<>0) AND NOT EXISTS(
                  SELECT 1 FROM blocks other JOIN docs owner ON other.note=owner.note
                  WHERE other.id=b.id AND other.rowid<>b.rowid AND owner.workspace IS d.workspace)")?;
        let mut items = Vec::new();
        for key in keys {
            signal.check()?;
            let mut rows = read.query(params![key, workspace, from])?;
            let Some(row) = rows.next()? else { continue };
            let target: String = row.get(0)?;
            if !valid(&target) || target == id {
                continue;
            }
            let raw: String = row.get(4)?;
            let mut text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            if let Some((at, _)) = text.char_indices().nth(96) {
                text.truncate(at);
                text.push_str("...");
            }
            if text.is_empty() || text.contains(char::is_control) {
                text = target.clone();
            }
            items.push(
                json!({"id":target,"kind":row.get::<_,String>(1)?,"book":row.get::<_,String>(2)?,
                    "path":row.get::<_,String>(3)?,"text":text,"title":row.get::<_,String>(5)?}),
            );
            if items.len() == 32 {
                break;
            }
        }
        Ok(json!({"items":items}))
    }
}
