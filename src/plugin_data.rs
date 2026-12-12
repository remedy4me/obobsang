//! A plugin never supplies a database key or a version token. The parent
//! retains both while the isolated worker sees only a copy of its own files.
use crate::{Error, Result, Store};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

// Keep serialized JSON strings, not Value, so reloading a number or a JS
// object with integer-like member names never round-trips through a Rust map.
pub(crate) type Files = BTreeMap<String, String>;
pub(crate) const STALE: Error = Error::Invalid("插件或其数据已更改，请刷新列表后重试");
const INVALID: Error = Error::Invalid("插件数据无效或超出限制，未保存");
const MAX_FILES: usize = 128;
const MAX_TOTAL: usize = 256 * 1024;

#[derive(Debug, Serialize)]
pub struct Storage {
    pub token: String,
    pub keys: usize,
    pub bytes: usize,
}

pub(crate) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS plugin_storage(
           name TEXT PRIMARY KEY NOT NULL REFERENCES plugins(name) ON DELETE CASCADE,
           token TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
           files TEXT NOT NULL DEFAULT '{}' CHECK(length(CAST(files AS BLOB)) <= 600000),
           keys INTEGER NOT NULL DEFAULT 0 CHECK(keys BETWEEN 0 AND 128),
           bytes INTEGER NOT NULL DEFAULT 0 CHECK(bytes BETWEEN 0 AND 262144)
         );
         CREATE TRIGGER IF NOT EXISTS create_plugin_storage AFTER INSERT ON plugins
         BEGIN INSERT INTO plugin_storage(name) VALUES(NEW.name); END;
         CREATE TRIGGER IF NOT EXISTS invalidate_plugin_storage AFTER UPDATE OF enabled ON plugins
         WHEN OLD.enabled <> NEW.enabled
         BEGIN UPDATE plugin_storage SET token=lower(hex(randomblob(16))) WHERE name=NEW.name; END;
         INSERT INTO plugin_storage(name) SELECT name FROM plugins p
            WHERE NOT EXISTS(SELECT 1 FROM plugin_storage s WHERE p.name=s.name);",
    )?;
    Ok(())
}

fn valid_json(value: &Value, depth: usize) -> bool {
    match value {
        Value::Object(map) => depth < 32 && map.values().all(|v| valid_json(v, depth + 1)),
        Value::Array(list) => depth < 32 && list.iter().all(|v| valid_json(v, depth + 1)),
        _ => true,
    }
}

// The JS host checks these limits for useful SDK errors. Treat the worker's
// final response as untrusted and independently enforce every limit here.
pub(crate) fn validate(files: &Files) -> Result<usize> {
    if files.len() > MAX_FILES {
        return Err(INVALID);
    }
    let mut bytes = 0;
    for (path, raw) in files {
        if path.len() > 240
            || path.contains(['\\', ':'])
            || path.chars().any(char::is_control)
            || path.split('/').any(|part| {
                matches!(
                    part,
                    "" | "." | ".." | "__proto__" | "prototype" | "constructor"
                )
            })
            || raw.len() > 65536
        {
            return Err(INVALID);
        }
        bytes += path.len() + raw.len();
        if bytes > MAX_TOTAL || !valid_json(&serde_json::from_str(raw).map_err(|_| INVALID)?, 0) {
            return Err(INVALID);
        }
    }
    Ok(bytes)
}

pub(crate) fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Storage> {
    Ok(Storage {
        token: row.get("token")?,
        keys: row.get("keys")?,
        bytes: row.get("bytes")?,
    })
}

impl Store {
    pub(crate) fn storage(&self, name: &str) -> Result<Storage> {
        self.0
            .query_row(
                "SELECT token,keys,bytes FROM plugin_storage WHERE name=?",
                [name],
                read,
            )
            .optional()?
            .ok_or(STALE)
    }

    // Each operation is a single atomic SQLite statement. Never span an
    // invocation with a database transaction, including across windows.
    pub fn clear_plugin_data(&self, name: &str, token: &str) -> Result<()> {
        if self.0.execute(
            "UPDATE plugin_storage SET files='{}',keys=0,bytes=0,token=lower(hex(randomblob(16)))
             WHERE name=? AND token=?",
            [name, token],
        )? != 1
        {
            return Err(STALE);
        }
        Ok(())
    }

    pub(crate) fn save_plugin_data(
        &self,
        name: &str,
        token: &str,
        files: &Files,
    ) -> Result<Storage> {
        let bytes = validate(files)?;
        let data = serde_json::to_string(files).map_err(|_| INVALID)?;
        let next = uuid::Uuid::new_v4().simple().to_string();
        if self.0.execute(
            "UPDATE plugin_storage SET files=?1,keys=?2,bytes=?3,token=?4
             WHERE name=?5 AND token=?6 AND EXISTS(SELECT 1 FROM plugins WHERE name=?5 AND enabled=1)",
            params![data, files.len(), bytes, next, name, token],
        )? != 1 {
            return Err(STALE);
        }
        Ok(Storage {
            token: next,
            keys: files.len(),
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_invalid_worker_payloads_before_writes() {
        for (path, raw) in [
            ("", "0"),
            ("a//b", "0"),
            ("a/../b", "1"),
            ("./a", "0"),
            ("a\\b", "0"),
            ("a:drive", "0"),
            ("a\0b", "0"),
            ("x/prototype", "0"),
            ("a", "not JSON"),
            ("a", "[NaN]"),
            ("a", &" ".repeat(65537)),
            (&"中".repeat(81), "0"),
            ("a", &format!("{}{}", "[".repeat(33), "]".repeat(33))),
        ] {
            assert!(
                validate(&Files::from([(path.to_owned(), raw.to_owned())])).is_err(),
                "{path}"
            );
        }
        assert!(validate(&(0..129).map(|i| (i.to_string(), "0".into())).collect()).is_err());
        assert!(
            validate(
                &(0..4)
                    .map(|i| (i.to_string(), format!("\"{}\"", "x".repeat(65534))))
                    .collect()
            )
            .is_err()
        );
    }
}
