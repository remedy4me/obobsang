//! Desktop layout and per-workspace local storage. Never accept a filename or
//! a SQL statement from the renderer. One batch commits as a single change.
use obobsang::{Error, Result};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde_json::{Map, Value};
use std::path::Path;

const BAD: Error = Error::Invalid("界面状态无效或已超出容量");
const MAX: usize = 8 * 1024 * 1024;
const ITEMS: usize = 4096;
pub struct Prefs(Connection);

fn check(text: &str) -> Result<&str> {
    if text.is_empty()
        || text.len() > 512
        || text.chars().any(char::is_control)
        || matches!(text, "__proto__" | "constructor" | "prototype")
    {
        Err(BAD)
    } else {
        Ok(text)
    }
}
fn key(input: &Value) -> Result<&str> {
    check(input.as_str().ok_or(BAD)?.trim())
}
fn safe(value: &Value, depth: usize) -> Result<()> {
    if depth > 60 {
        return Err(BAD);
    }
    match value {
        Value::Object(entries) => {
            for (k, v) in entries {
                if matches!(k.as_str(), "__proto__" | "constructor" | "prototype") {
                    return Err(BAD);
                }
                safe(v, depth + 1)?;
            }
        }
        Value::Array(list) => {
            for v in list {
                safe(v, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}
fn decode(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > MAX {
        return Err(BAD);
    }
    let value = serde_json::from_slice(bytes).map_err(|_| BAD)?;
    safe(&value, 0)?;
    Ok(value)
}
fn read(conn: &Connection, kind: &str, k: &str) -> Result<Option<Value>> {
    let bytes: Option<Vec<u8>> = conn
        .query_row(
            "SELECT value FROM prefs WHERE section=? AND key=?",
            [kind, k],
            |r| r.get(0),
        )
        .optional()?;
    bytes.as_deref().map(decode).transpose()
}
fn put(conn: &Connection, kind: &str, k: &str, v: &Value) -> Result<()> {
    safe(v, 0)?;
    let data = serde_json::to_vec(v).map_err(|_| BAD)?;
    if data.len() > MAX {
        return Err(BAD);
    }
    conn.execute("INSERT INTO prefs VALUES (?,?,?) ON CONFLICT(section,key) DO UPDATE SET value=excluded.value",
      params![kind,k,data])?;
    Ok(())
}

impl Prefs {
    pub fn new(dir: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(
            dir.join("renderer-storage.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.execute_batch(
            "PRAGMA trusted_schema=OFF;
            CREATE TABLE IF NOT EXISTS prefs(
                section TEXT NOT NULL, key TEXT NOT NULL,
                value BLOB NOT NULL, PRIMARY KEY(section,key)
            ) WITHOUT ROWID;",
        )?;
        Ok(Self(db))
    }
    pub fn config(&self, mut envelope: Value) -> Result<Value> {
        if envelope["code"] == 0
            && let Some(layout) = read(&self.0, "ui", "layout")?
        {
            envelope["data"]["conf"]["uiLayout"] = layout;
        }
        Ok(envelope)
    }
    pub fn handle(&mut self, path: &str, body: &Value) -> Option<Result<Value>> {
        let action = match path {
            "/api/system/setUILayout" => "layout",
            "/api/storage/getLocalStorage" => "all",
            "/api/storage/getLocalStorageVal" => "get",
            "/api/storage/getLocalStorageVals" => "batch_get",
            "/api/storage/setLocalStorageVal" => "put",
            "/api/storage/setLocalStorageVals" => "batch_put",
            "/api/storage/removeLocalStorageVal" => "remove",
            "/api/storage/removeLocalStorageVals" => "batch_remove",
            _ => return None,
        };
        Some(self.request(action, body))
    }
    fn request(&mut self, action: &str, body: &Value) -> Result<Value> {
        let reading = matches!(action, "all" | "get" | "batch_get");
        let tx = self.0.transaction_with_behavior(if reading {
            TransactionBehavior::Deferred
        } else {
            TransactionBehavior::Immediate
        })?;
        let mut out = Map::new();
        match action {
            "all" => {
                let mut stmt = tx.prepare_cached(
                    "SELECT key,value FROM prefs WHERE section='local' ORDER BY key",
                )?;
                let mut rows = stmt.query([])?;
                let mut budget = MAX;
                while let Some(row) = rows.next()? {
                    let k: String = row.get(0)?;
                    check(&k)?;
                    let buf: Vec<u8> = row.get(1)?;
                    budget = budget.checked_sub(buf.len()).ok_or(BAD)?;
                    if out.len() >= ITEMS {
                        return Err(BAD);
                    }
                    out.insert(k, decode(&buf)?);
                }
            }
            "get" => return Ok(read(&tx, "local", key(&body["key"])?)?.unwrap_or_default()),
            "layout" => {
                let layout = &body["layout"];
                let obj = layout.as_object().ok_or(BAD)?;
                if obj.is_empty() {
                    tx.execute("DELETE FROM prefs WHERE section='ui' AND key='layout'", [])?;
                } else {
                    if !layout["layout"].is_object()
                        || !layout["left"]["data"].is_array()
                        || !layout["right"]["data"].is_array()
                        || !layout["bottom"]["data"].is_array()
                    {
                        return Err(BAD);
                    }
                    put(&tx, "ui", "layout", layout)?;
                }
            }
            "put" => put(&tx, "local", key(&body["key"])?, &body["val"])?,
            "remove" => {
                tx.execute(
                    "DELETE FROM prefs WHERE section='local' AND key=?",
                    [key(&body["key"])?],
                )?;
            }
            "batch_put" => {
                let items = body["keyVals"]
                    .as_object()
                    .filter(|x| !x.is_empty() && x.len() <= ITEMS)
                    .ok_or(BAD)?;
                for (k, v) in items {
                    put(&tx, "local", check(k)?, v)?;
                }
            }
            "batch_get" | "batch_remove" => {
                let items = body["keys"]
                    .as_array()
                    .filter(|x| !x.is_empty() && x.len() <= ITEMS)
                    .ok_or(BAD)?;
                for item in items {
                    let k = key(item)?;
                    if reading {
                        if !out.contains_key(k) {
                            out.insert(k.to_owned(), read(&tx, "local", k)?.unwrap_or_default());
                        }
                    } else {
                        tx.execute("DELETE FROM prefs WHERE section='local' AND key=?", [k])?;
                    }
                }
            }
            _ => return Err(BAD),
        }
        if !reading {
            let (count, size): (usize, usize) = tx.query_row(
                "SELECT count(*),coalesce(sum(length(value)),0) FROM prefs",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if count > ITEMS || size > MAX {
                return Err(BAD);
            }
        }
        tx.commit()?;
        Ok(if reading {
            Value::Object(out)
        } else {
            Value::Null
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn persist_layout_and_values_independently() {
        let temp = tempfile::tempdir().unwrap();
        let layout = json!({"left":{"data":[]},"right":{"data":[]},"bottom":{"data":[]},"layout":{"instance":"Layout"}});
        let mut prefs = Prefs::new(temp.path()).unwrap();
        prefs.request("layout", &json!({"layout":layout})).unwrap();
        prefs
            .request(
                "batch_put",
                &json!({"keyVals":{"layout":"local","search":["中文",123]}}),
            )
            .unwrap();
        drop(prefs);
        let mut prefs = Prefs::new(temp.path()).unwrap();
        let conf = json!({"code":0,"data":{"conf":{"uiLayout":null}}});
        assert_eq!(
            prefs.config(conf.clone()).unwrap()["data"]["conf"]["uiLayout"],
            layout
        );
        assert_eq!(
            prefs.request("get", &json!({"key":"layout"})).unwrap(),
            "local"
        );
        assert_eq!(
            prefs
                .request("batch_get", &json!({"keys":["search","none"]}))
                .unwrap(),
            json!({"search":["中文",123],"none":null})
        );
        assert!(
            prefs
                .request("layout", &json!({"layout":{"invalid":true}}))
                .is_err()
        );
        prefs.request("layout", &json!({"layout":{}})).unwrap();
        assert_eq!(prefs.config(conf.clone()).unwrap(), conf);
    }

    #[test]
    fn invalid_batch_is_atomic() {
        let temp = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::new(temp.path()).unwrap();
        assert!(
            prefs
                .request(
                    "batch_put",
                    &json!({"keyVals":{"a":true,"bad":[{"__proto__":{"x":2}}]}})
                )
                .is_err()
        );
        assert!(
            prefs
                .request("put", &json!({"key":"constructor","val":1}))
                .is_err()
        );
        assert_eq!(prefs.request("all", &json!({})).unwrap(), json!({}));
    }
}
