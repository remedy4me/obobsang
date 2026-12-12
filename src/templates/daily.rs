//! Shared planning for read-only API hints and daily creation.
use crate::{Error, Result};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};
const DEFAULT: &str = r#"/daily note/{{now | date "2006/01"}}/{{now | date "2006-01-02"}}"#;
const UNSUPPORTED: Error = Error::Invalid("不支持此日记路径模板");
const TARGET: Error = Error::Invalid("暂不支持此日记目标，仅支持当前笔记本根目录下的版本 2 目标");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Target {
    version: u32,
    notebook: String,
    anchor: Anchor,
    up: u32,
    parents: Vec<String>,
    title: String,
    on_missing_parent: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Anchor {
    kind: String,
    #[serde(default)]
    id: String,
}

pub(crate) struct Plan {
    pub parts: Vec<String>,
    pub require_parents: bool,
    pub template: Value,
}
pub(crate) fn plan(db: &Connection, book: i64, folder: &str, clock: i64) -> Result<Plan> {
    let render = |text: &str| {
        if text.len() > 65536 || text.contains('\0') {
            return Err(UNSUPPORTED);
        }
        super::render::expand(db, text, clock, super::Fields::default(), true)
    };
    // A native local notebook has no imported configuration. An imported
    // notebook whose configuration is unavailable must not silently fall
    // back to the default path, which could point at an unrelated document.
    let (local, bytes): (bool, Option<Vec<u8>>) = db.query_row(
        "SELECT b.workspace IS NULL,coalesce(r.edited,r.data)
         FROM books b LEFT JOIN resources r ON r.workspace=b.workspace
          AND r.path=b.source_path||'/.siyuan/conf.json' WHERE b.id=?",
        [book],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let config = match bytes {
        None if local => json!({}),
        None => return Err(Error::Invalid("notebook configuration is missing")),
        Some(raw) => serde_json::from_slice(&raw).map_err(|_| Error::Invalid("笔记本配置无效"))?,
    };
    if !config.is_object()
        || !matches!(config["encrypted"], Value::Null | Value::Bool(false))
        || !config["boxCrypt"].is_null()
    {
        return Err(Error::Invalid("笔记本配置无效或已加密"));
    }
    let mut parts = Vec::new();
    let mut require_parents = false;
    if !config["dailyNoteTarget"].is_null() {
        let target = Target::deserialize(&config["dailyNoteTarget"]).map_err(|_| TARGET)?;
        if target.version != 2
            || target.notebook != folder
            || target.anchor.kind != "notebookRoot"
            || !target.anchor.id.is_empty()
            || target.up != 0
            || target.parents.len() > 128
            || !matches!(target.on_missing_parent.as_str(), "create" | "error")
        {
            return Err(TARGET);
        }
        require_parents = target.on_missing_parent == "error";
        for parent in target.parents {
            let segment = render(&parent)?;
            if segment.is_empty() {
                return Err(Error::Invalid("document ancestor title must not be empty"));
            }
            parts.push(segment);
        }
        parts.push(render(&target.title)?);
    } else {
        let pattern = match config.get("dailyNoteSavePath") {
            None => DEFAULT,
            Some(Value::String(s)) => s,
            _ => return Err(UNSUPPORTED),
        };
        if matches!(pattern, "" | "/") {
            return Err(Error::Invalid(
                "Please specify the daily note save path in the Notebook Settings",
            ));
        }
        let rendered = render(pattern.trim())?;
        let path = rendered.strip_suffix(".sy").unwrap_or(&rendered).trim();
        let mut segments = path.split('/').filter(|s| !s.is_empty());
        let title = if path.ends_with('/') {
            ""
        } else {
            segments.next_back().unwrap_or_default().trim()
        };
        for segment in segments {
            match segment.trim() {
                "." | "" => (),
                ".." => {
                    parts.pop();
                }
                parent => parts.push(parent.to_owned()),
            }
        }
        parts.push(title.to_owned());
    }
    for title in &parts {
        if title.trim() != title
            || title.chars().count() > 512
            || title.chars().any(char::is_control)
            || matches!(title.as_str(), "." | "..")
        {
            return Err(Error::Invalid("invalid document title"));
        }
    }
    if parts.len() > 7 {
        return Err(Error::Invalid(
            "The current settings do not allow the creation of sub-documents under a document 7 levels deep",
        ));
    }
    Ok(Plan {
        parts,
        require_parents,
        template: config["dailyNoteTemplatePath"].clone(),
    })
}
