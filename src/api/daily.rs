//! Read-only daily-note resolution. No document creation, stamping, or template IO.
use super::{bad_type, paths, required_string};
use crate::{Error, Result, templates::date::Calendar};
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{Value, json};

const DEFAULT: &str = r#"/daily note/{{now | date "2006/01"}}/{{now | date "2006-01-02"}}"#;
const UNSUPPORTED: Error =
    Error::Invalid("暂不支持此日记命名模板，仅支持静态文本和 now | date 日期格式");
const TARGET: Error = Error::Invalid("暂不支持此日记目标，仅支持当前笔记本根目录下的版本 2 目标");

fn failure(msg: String) -> Error {
    Error::Api {
        code: -1,
        msg,
        data: Value::Null,
    }
}
// The original parses the date before looking up the notebook. Keep its
// distinctions between syntax errors, impossible dates and the year zero.
fn day(db: &Connection, raw: &Value) -> Result<(Calendar, String)> {
    let s = if raw.is_null() {
        ""
    } else {
        raw.as_str()
            .ok_or_else(|| bad_type("date", raw, "string"))?
    };
    if s.is_empty() {
        let now = db.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
        let cal = Calendar::at(db, now)?;
        let day = cal.format("20060102")?;
        return Ok((cal, day));
    }
    let mut tail = s;
    for part in ["2006", "-", "01", "-", "02"] {
        let token = tail
            .get(..part.len())
            .filter(|v| {
                if part == "-" {
                    *v == "-"
                } else {
                    v.bytes().all(|b| b.is_ascii_digit())
                }
            })
            .ok_or_else(|| {
                failure(format!(
                    r#"parsing time {s:?} as "2006-01-02": cannot parse {tail:?} as {part:?}"#
                ))
            })?;
        if part == "01" && !("01"..="12").contains(&token) {
            return Err(failure(format!("parsing time {s:?}: month out of range")));
        }
        tail = &tail[part.len()..];
    }
    if !tail.is_empty() {
        return Err(failure(format!("parsing time {s:?}: extra text: {tail:?}")));
    }
    let stamp: Option<i64> = db.query_row(
        "SELECT CASE WHEN date(?1,'+0 days')=?1 THEN unixepoch(?1,'utc') END",
        [s],
        |r| r.get(0),
    )?;
    let stamp = stamp.ok_or_else(|| failure(format!("parsing time {s:?}: day out of range")))?;
    if s.starts_with("0000-") {
        return Err(failure(format!("invalid daily note date [{s}]")));
    }
    // Go treats the UTC instant 0001-01-01T00:00:00 as an unset planning
    // clock. The attribute lookup still uses the caller's original date.
    let clock = if stamp == -62135596800 {
        db.query_row("SELECT unixepoch()", [], |r| r.get(0))?
    } else {
        stamp
    };
    Ok((Calendar::at(db, clock)?, s.replace('-', "")))
}

fn render(mut text: &str, cal: &Calendar) -> Result<String> {
    if text.len() > 65536 {
        return Err(UNSUPPORTED);
    }
    let mut result = String::new();
    while let Some((literal, tail)) = text.split_once("{{") {
        result.push_str(literal);
        let (expr, rest) = tail.split_once("}}").ok_or(UNSUPPORTED)?;
        let (name, pipe) = expr.split_once('|').ok_or(UNSUPPORTED)?;
        let (func, arg) = pipe
            .trim()
            .split_once(char::is_whitespace)
            .ok_or(UNSUPPORTED)?;
        if name.trim() != "now" || func != "date" {
            return Err(UNSUPPORTED);
        }
        let layout: String = serde_json::from_str(arg.trim()).map_err(|_| UNSUPPORTED)?;
        result.push_str(&cal.format(&layout)?);
        text = rest;
    }
    result.push_str(text);
    Ok(result)
}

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

struct Plan {
    parts: Vec<String>,
    require_parents: bool,
}
fn plan(db: &Connection, book: &paths::Book, cal: &Calendar) -> Result<Plan> {
    // A native local notebook has no imported configuration. An imported
    // notebook whose configuration is unavailable must not silently fall
    // back to the default path, which could point at an unrelated document.
    let (local, bytes): (bool, Option<Vec<u8>>) = db.query_row(
        "SELECT b.workspace IS NULL,coalesce(r.edited,r.data)
         FROM books b LEFT JOIN resources r ON r.workspace=b.workspace
          AND r.path=b.source_path||'/.siyuan/conf.json' WHERE b.id=?",
        [book.row],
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
            || target.notebook != book.id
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
            let segment = render(&parent, cal)?;
            if segment.is_empty() {
                return Err(Error::Invalid("document ancestor title must not be empty"));
            }
            parts.push(segment);
        }
        parts.push(render(&target.title, cal)?);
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
        let rendered = render(pattern.trim(), cal)?;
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
    })
}

fn by_path(db: &Connection, book: i64, plan: &Plan) -> Result<Option<i64>> {
    let mut stmt = db.prepare_cached(
        "SELECT id FROM notes WHERE book=?1 AND parent IS ?2 AND trash=0 AND title=?3 LIMIT 2",
    )?;
    let mut parent: Option<i64> = None;
    for (i, title) in plan.parts.iter().enumerate() {
        if title.is_empty() {
            return Ok(None);
        }
        let mut rows = stmt.query((book, parent, title))?;
        let Some(row) = rows.next()? else {
            if plan.require_parents && i + 1 < plan.parts.len() {
                return Err(failure(format!(
                    "document ancestor [{title}] does not exist"
                )));
            }
            return Ok(None);
        };
        parent = Some(row.get(0)?);
        // The native preview gives no ID on an ambiguous path, even if
        // only one of the duplicate parents contains a matching child.
        if rows.next()?.is_some() {
            return Ok(None);
        }
    }
    Ok(parent)
}

pub(super) fn info(db: &Connection, body: &Value) -> Result<Value> {
    let notebook = required_string(body, "notebook")?;
    let (cal, date) = day(db, &body["date"])?;
    let book = match paths::notebook(db, notebook) {
        Err(Error::Invalid("invalid ID argument" | "notebook not found" | "notebook closed")) => {
            return Err(Error::Api {
                code: 1,
                msg: "notebook not found".to_owned(),
                data: Value::Null,
            });
        }
        other => other?,
    };
    let plan = plan(db, &book, &cal)?;
    let candidate = by_path(db, book.row, &plan)?;
    // A date attribute on the root overrides a path match. Prefer the
    // planned document among date hits, then the smallest native ID.
    let dated: Option<i64> = db
        .query_row(
            "SELECT id FROM notes WHERE book=?1 AND trash=0
         AND json_extract(ltrim(structure,char(65279)),?2)=?3
         ORDER BY id IS ?4 DESC, json_extract(ltrim(structure,char(65279)),'$.ID') LIMIT 1",
            (
                book.row,
                format!("$.Properties.custom-dailynote-{date}"),
                date,
                candidate,
            ),
            |r| r.get(0),
        )
        .optional()?;
    if let Some(row) = dated.or(candidate) {
        let chain = paths::Cache::default().chain(db, &book, row)?;
        let doc = paths::document(&book, &chain)?;
        return Ok(
            json!({"id":doc["id"],"hPath":doc["displayPath"],"title":doc["title"]["text"],"existed":true}),
        );
    }
    Ok(
        json!({"id":"","hPath":format!("/{}",plan.parts.join("/")),"title":plan.parts.last(),"existed":false}),
    )
}
