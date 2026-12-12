//! Read-only daily-note resolution. No document creation, stamping, or template IO.
use super::{bad_type, paths, required_string};
use crate::templates::daily::{Plan, plan};
use crate::{Error, Result, templates::date::Calendar};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

fn failure(msg: String) -> Error {
    Error::Api {
        code: -1,
        msg,
        data: Value::Null,
    }
}
// The original parses the date before looking up the notebook. Keep its
// distinctions between syntax errors, impossible dates and the year zero.
pub(super) fn day(db: &Connection, raw: &Value) -> Result<(i64, String)> {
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
        return Ok((now, day));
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
    Ok((clock, s.replace('-', "")))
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
    let (clock, date) = day(db, &body["date"])?;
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
    let plan = plan(db, book.row, &book.id, clock)?;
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
