//! Local renderer appearance data. No API accepts paths or executes source.
//! Only typed theme colours and disabled snippets can reach the renderer.
mod db;
mod inline;
mod snippets;

use crate::{Error, Result};
use rusqlite::{Connection, TransactionBehavior};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const STYLES: &str = "/api/storage/getInlineStyles";
const SET_STYLES: &str = "/api/storage/setInlineStyles";
const PALETTE: &str = "/api/storage/setWorkspaceAVPalette";
const SNIPPETS: &str = "/api/snippet/getSnippet";
const SET_SNIPPETS: &str = "/api/snippet/setSnippet";
const REMOVE: &str = "/api/snippet/removeSnippet";
const SETTINGS: &str = "/api/setting/setSnippet";
const BAD: Error = Error::Invalid("invalid or unsupported renderer style data");
const DISABLED: Error = Error::Invalid("snippet execution is disabled in the offline renderer");
const LIMIT: Error = Error::Invalid("renderer appearance data exceeds the size limit");
const STYLE_LIMIT: usize = 1024 * 1024;
const SNIPPET_LIMIT: usize = 4 * 1024 * 1024;

fn fail(msg: impl Into<String>) -> Error {
    // Some renderer error popups interpret markup. Inline-style diagnostics
    // include user-supplied values. Never reflect their markup in a popup.
    let msg = msg.into();
    if msg.len() > 512
        || msg.contains(['<', '>', '&', '"', '\''])
        || msg.chars().any(char::is_control)
    {
        return BAD;
    }
    Error::Api {
        code: -1,
        msg,
        data: Value::Null,
    }
}

fn fields(value: &Value, names: &[&str]) -> Result<()> {
    if !value
        .as_object()
        .is_some_and(|v| v.keys().all(|key| names.contains(&key.as_str())))
    {
        return Err(BAD);
    }
    Ok(())
}

fn new_id() -> String {
    format!(
        "{}-{}",
        chrono::Local::now().format("%Y%m%d%H%M%S"),
        &uuid::Uuid::new_v4().simple().to_string()[..7]
    )
}

fn encode_native(t: &impl serde::Serialize) -> Result<String> {
    // Go encoding/json marshals HTML metacharacters and line separators.
    Ok(serde_json::to_string(t)
        .map_err(|_| BAD)?
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029"))
}

#[derive(Clone)]
pub struct RendererStyles {
    profile: PathBuf,
    db: Arc<Mutex<Connection>>,
}

impl RendererStyles {
    /// Open an isolated profile store, never a native workspace database.
    pub fn new(profile: &Path) -> Result<Self> {
        let profile = db::folder(profile)?;
        let db = db::open(&profile)?;
        Ok(Self {
            profile,
            db: Arc::new(Mutex::new(db)),
        })
    }

    /// Explicit, all-or-nothing initialization from a selected native data/
    /// directory. No source paths are persisted, no directory is auto-probed
    /// on startup, and no previously saved section can be replaced.
    pub fn import_data(&self, data: &Path) -> Result<()> {
        let data = db::folder(data)?;
        let styles = db::source(&data, "storage/inline-styles.json", STYLE_LIMIT)?
            .map(|v| inline::load(&v))
            .transpose()?;
        let snippets = db::source(&data, "snippets/conf.json", SNIPPET_LIMIT)?
            .map(|v| snippets::import(&v))
            .transpose()?;
        if styles.is_none() && snippets.is_none() {
            return Err(Error::Invalid("未找到原生内联样式或代码片段配置"));
        }
        let mut conn = self.db.lock().map_err(|_| BAD)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(value) = styles {
            db::initial(&tx, "styles", &value)?;
            // We never trawl the original directory for unimported AVs.
            // Keep its custom colour slots protected, even if notes.sqlite
            // currently contains no matching imported database.
            db::initial(&tx, "protected", &json!(inline::indexes(&value)))?;
        }
        if let Some(value) = snippets {
            db::initial(&tx, "snippets", &value)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Return the native code/msg/data envelope, or None for unrelated APIs.
    pub fn handle(&self, path: &str, args: &Value) -> Option<Result<Value>> {
        if !matches!(
            path,
            STYLES | SET_STYLES | PALETTE | SNIPPETS | SET_SNIPPETS | REMOVE | SETTINGS
        ) {
            return None;
        }
        Some(match self.run(path, args) {
            Ok(data) => Ok(json!({"code":0,"msg":"","data":data})),
            Err(Error::Api { code, msg, data }) => Ok(json!({"code":code,"msg":msg,"data":data})),
            Err(Error::Invalid(msg)) => Ok(json!({"code":-1,"msg":msg,"data":null})),
            Err(err) => Err(err),
        })
    }

    fn run(&self, path: &str, args: &Value) -> Result<Value> {
        if !args.is_object() {
            return Err(BAD);
        }
        if path == SETTINGS {
            fields(args, &["enabledJS", "enabledCSS"])?;
            if ["enabledJS", "enabledCSS"]
                .iter()
                .any(|k| args.get(*k).is_some_and(|v| v != false))
            {
                return Err(DISABLED);
            }
            return Ok(json!({"enabledJS":false,"enabledCSS":false}));
        }
        let mut conn = self.db.lock().map_err(|_| BAD)?;
        let tx = conn.transaction_with_behavior(if matches!(path, STYLES | SNIPPETS) {
            TransactionBehavior::Deferred
        } else {
            TransactionBehavior::Immediate
        })?;
        let data = if matches!(path, STYLES | SET_STYLES | PALETTE) {
            let current =
                db::read(&tx, "styles")?.map_or_else(inline::empty, |v| inline::load(&v))?;
            if path == STYLES {
                current
            } else {
                let next = inline::save(path, args, &current)?;
                let removed = inline::indexes(&current)
                    .difference(&inline::indexes(&next))
                    .copied()
                    .collect::<Vec<_>>();
                if !removed.is_empty() {
                    db::check_usage(&tx, &self.profile, &removed)?;
                }
                db::write(&tx, "styles", &next)?;
                next
            }
        } else {
            let value = db::read(&tx, "snippets")?.unwrap_or_else(|| json!([]));
            let (response, update) = snippets::run(path, args, value)?;
            if let Some(items) = update {
                db::write(&tx, "snippets", &items)?;
            }
            response
        };
        tx.commit()?;
        Ok(data)
    }
}
