//! Global pins belong to the imported workspace. Resolve a moved ID there
//! first and consult its saved notebook only for unavailable placeholders.
use super::{Book, Cache, Entry, MAX, TOO_LARGE, paths, stamp, valid};
use crate::{Error, Result, workspace::PINS};
use chrono::Local;
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Deserialize)]
struct Pins {
    #[serde(default)]
    version: i64,
    docs: Option<Vec<Pin>>,
}
#[derive(Deserialize)]
struct Pin {
    #[serde(default)]
    id: String,
    #[serde(default)]
    notebook: String,
}

fn invalid(msg: String) -> Error {
    Error::Api {
        code: -1,
        msg,
        data: Value::Null,
    }
}

pub(in crate::api) fn pinned(db: &Connection) -> Result<Value> {
    let mut read = db.prepare_cached(
        "SELECT workspace,coalesce(edited,data) FROM resources WHERE path=? ORDER BY workspace",
    )?;
    let mut rows = read.query([PINS])?;
    let mut out = Vec::new();
    let mut cache = Cache::default();
    let mut bytes = 0;
    let now = Local::now().timestamp();
    while let Some(row) = rows.next()? {
        let workspace: i64 = row.get(0)?;
        let raw = row
            .get_ref(1)?
            .as_blob()
            .map_err(|_| Error::Invalid("置顶文档配置无效"))?;
        if raw.len() > 16 * 1024 * 1024 {
            return Err(TOO_LARGE);
        }
        let pins: Pins =
            serde_json::from_slice(raw).map_err(|_| Error::Invalid("置顶文档配置无效"))?;
        let docs = pins.docs.filter(|_| pins.version == 1).ok_or_else(|| {
            invalid(format!(
                "unsupported pinned documents version [{}]",
                pins.version
            ))
        })?;
        if docs.len() > 100_000 {
            return Err(TOO_LARGE);
        }
        let mut seen = HashSet::new();
        for pin in docs {
            if !valid(&pin.id) || !valid(&pin.notebook) || !seen.insert(pin.id.clone()) {
                return Err(invalid(format!("invalid pinned document [{}]", pin.id)));
            }
            if let Some(doc) = pin.resolve(db, workspace, &mut cache, now)? {
                bytes += doc.to_string().len();
                if bytes > MAX {
                    return Err(TOO_LARGE);
                }
                out.push(doc);
            }
        }
    }
    Ok(Value::Array(out))
}

impl Pin {
    fn resolve(
        self,
        db: &Connection,
        workspace: i64,
        cache: &mut Cache,
        now: i64,
    ) -> Result<Option<Value>> {
        let mut select=db.prepare_cached("SELECT n.id,b.source_path,octet_length(n.structure),
            json_extract(ltrim(n.structure,char(65279)),'$.Properties.updated'),
            json_extract(ltrim(n.structure,char(65279)),'$.Properties.custom-hidden') IS 'true'
            FROM source_blocks s JOIN main.notes n ON n.id=s.note JOIN available_books b ON b.id=n.book
            WHERE s.block=? AND n.trash=0 AND b.workspace=? AND
            coalesce(n.source_id,json_extract(ltrim(n.structure,char(65279)),'$.ID'))=s.block LIMIT 2")?;
        let mut rows = select.query((&self.id, workspace))?;
        let row = rows.next()?;
        let owner: String = match row {
            Some(r) => r.get(1)?,
            None => self.notebook,
        };
        let book: Option<(i64, String, bool, bool)> = db
            .prepare_cached(
                "SELECT b.id,b.name,
            coalesce(json_extract(CAST(coalesce(r.edited,r.data) AS TEXT),'$.closed'),0),
            coalesce(json_extract(CAST(coalesce(r.edited,r.data) AS TEXT),'$.encrypted'),0)
            FROM available_books b LEFT JOIN resources r ON r.workspace=b.workspace
            AND r.path=b.source_path||'/.siyuan/conf.json' WHERE b.workspace=? AND b.source_path=?",
            )?
            .query_row((workspace, &owner), |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .optional()?;
        let Some((book_id, name, closed, false)) = book else {
            return Ok(None);
        };
        if closed {
            return Ok(Some(
                json!({"id":self.id,"notebook":owner,"name":self.id,"path":"","icon":"",
            "hSize":"","hCtime":"","hMtime":"","name1":"","alias":"","memo":"","bookmark":"",
            "subFileCount":0,"unavailable":true,"childrenSortMode":null}),
            ));
        }
        let Some(row) = row else {
            return Ok(None);
        };
        let root = owner == self.id;
        if !root && row.get::<_, bool>(4)? {
            return Ok(None);
        }
        let book = Book {
            row: book_id,
            id: owner,
            name,
        };
        let created = stamp(&self.id[..14]).ok_or_else(paths::unavailable)?;
        let modified = row
            .get::<_, Option<String>>(3)?
            .as_deref()
            .and_then(stamp)
            .unwrap_or(created);
        let children = if root {
            Some(db.prepare_cached("SELECT count(*) FROM notes WHERE book=? AND parent IS NULL AND trash=0
                AND id<>? AND json_extract(ltrim(structure,char(65279)),'$.Properties.custom-hidden') IS NOT 'true'")?
                .query_row((book.row,row.get::<_,i64>(0)?),|r|r.get(0))?)
        } else {
            None
        };
        let entry = Entry {
            row: row.get(0)?,
            id: self.id,
            size: row.get(2)?,
            created,
            modified,
            children,
            refs: None,
            position: 0,
            key: vec![],
        };
        if rows.next()?.is_some() {
            return Err(paths::unavailable());
        }
        let chain = cache.chain(db, &book, entry.row)?;
        let title = chain.last().ok_or_else(paths::unavailable)?.file_title()?;
        let mut doc = entry.summary(db, &book, now)?;
        doc["name"] = if title["titleEmpty"] == true {
            json!("Untitled")
        } else {
            title["name"].clone()
        };
        doc["icon"] = title["icon"].clone();
        doc["notebook"] = json!(book.id);
        doc["path"] = json!(paths::physical(&chain));
        doc["unavailable"] = json!(false);
        Ok(Some(doc))
    }
}
