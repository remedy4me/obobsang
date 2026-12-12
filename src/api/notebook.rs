//! Reader projections of notebook settings and current document statistics.
use super::{INVALID_ID, escape, required_string, valid};
use crate::{Error, Result};
use rusqlite::Connection;
use serde::{Deserialize, de::IgnoredAny};
use serde_json::{Value, json};

const INVALID_CONF: Error = Error::Invalid("笔记本配置无效");

// Parse only the fields used below. In particular a future configuration
// field must never become visible simply because the kernel added it.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Settings {
    sort: Option<i64>,
    sort_mode: Option<i64>,
    icon: Option<String>,
    closed: Option<bool>,
    encrypted: Option<bool>,
    box_crypt: Option<IgnoredAny>,
}

fn missing(id: &str) -> Error {
    Error::Api {
        code: -1,
        msg: format!("notebook [{id}] not found"),
        data: Value::Null,
    }
}

pub(super) fn query(db: &Connection, path: &str, body: &Value) -> Result<Value> {
    let info = match path {
        "/api/notebook/getNotebookInfo" => true,
        "/api/notebook/getNotebookConf" => false,
        _ => return Err(Error::Invalid("暂不支持此接口")),
    };
    let id = required_string(body, "notebook")?;
    let id = if info { id.trim() } else { id };
    if info && id.is_empty() {
        return Err(Error::Invalid("Field [notebook] must not be empty"));
    }
    if !valid(id) {
        return Err(INVALID_ID);
    }

    let mut stmt = db.prepare_cached(
        "SELECT b.id,b.name,b.workspace IS NOT NULL,coalesce(r.edited,r.data),b.sort,b.closed
         FROM available_books b LEFT JOIN resources r ON r.workspace=b.workspace
             AND r.path=b.source_path||'/.siyuan/conf.json'
         WHERE b.source_path=? LIMIT 2",
    )?;
    let mut rows = stmt.query([id])?;
    let row = rows.next()?.ok_or_else(|| missing(id))?;
    let book: i64 = row.get(0)?;
    let name: String = row.get(1)?;
    let imported: bool = row.get(2)?;
    let settings = if imported {
        let bytes = row.get_ref(3)?.as_blob().map_err(|_| INVALID_CONF)?;
        // Serde accepts positional arrays for a struct. Only named object
        // properties are public, so never interpret an array as settings.
        if !bytes.trim_ascii_start().starts_with(b"{") {
            return Err(INVALID_CONF);
        }
        serde_json::from_slice::<Settings>(bytes).map_err(|_| INVALID_CONF)?
    } else {
        Settings {
            sort: Some(row.get(4)?),
            closed: Some(row.get(5)?),
            ..Settings::default()
        }
    };
    if rows.next()?.is_some() {
        return Err(Error::Invalid("存在重复笔记本 ID"));
    }
    let closed = settings.closed.unwrap_or_default();
    if settings.encrypted == Some(true) || settings.box_crypt.is_some() || (info && closed) {
        return Err(missing(id));
    }
    if info {
        return statistics(db, book, id, &name);
    }
    // Match HideBoxConfSecret for non-admin readers. Structured targets
    // and admin-only documentCapabilities are omitted by the Go contract.
    Ok(json!({"box":id,"name":name,"conf":{
        "name":name,"sort":settings.sort.unwrap_or_default(),"sortMode":settings.sort_mode.unwrap_or(15),
        "icon":settings.icon.unwrap_or_default(),"closed":closed,"encrypted":false,"boxCrypt":null,
        "refCreateSaveBox":"","refCreateSavePath":"","docCreateSaveBox":"","docCreateSavePath":"",
        "docCreateTemplatePath":"","dailyNoteSavePath":"","dailyNoteTemplatePath":""
    }}))
}

// SI units, rounded upward to two decimal places (humanize.BytesCustomCeil).
pub(super) fn human_size(size: u64) -> String {
    let mut scale = 1_u64;
    for unit in ["B", "kB", "MB", "GB", "TB", "PB", "EB"] {
        if size / scale < 1000 {
            let value = (size as f64 / scale as f64 * 100.0).ceil() / 100.0;
            return format!("{value} {unit}");
        }
        scale *= 1000;
    }
    unreachable!()
}

// The local API has no kernel language setting. Use the kernel's English
// relative-time labels alongside the exact local date and Unix timestamp.
pub(super) fn human_time(text: String, stamp: i64, now: i64) -> String {
    let elapsed = stamp.abs_diff(now);
    if elapsed == 0 {
        return format!("{text}, now");
    }
    let suffix = if stamp > now { "from now" } else { "ago" };
    let day = 86_400;
    let (amount, unit) = match elapsed {
        1..60 => (elapsed, "second"),
        60..3600 => (elapsed / 60, "minute"),
        3600..86400 => (elapsed / 3600, "hour"),
        _ if elapsed < 7 * day => (elapsed / day, "day"),
        _ if elapsed < 30 * day => (elapsed / (7 * day), "week"),
        _ if elapsed < 360 * day => (elapsed / (30 * day), "month"),
        _ if elapsed < 690 * day => (1, "year"),
        _ if elapsed < 720 * day => (2, "year"),
        _ if elapsed < 37 * 360 * day => (elapsed / (360 * day), "year"),
        _ => return format!("{text}, a long while {suffix}"),
    };
    let plural = if amount == 1 { "" } else { "s" };
    format!("{text}, {amount} {unit}{plural} {suffix}")
}

fn statistics(db: &Connection, book: i64, id: &str, name: &str) -> Result<Value> {
    let created = format!(
        "{}-{}-{} {}:{}:{}",
        &id[..4],
        &id[4..6],
        &id[6..8],
        &id[8..10],
        &id[10..12],
        &id[12..14]
    );
    // The database retains the native tree bytes, not the source file's
    // filesystem timestamps. Count plain drafts without assigning new IDs.
    // A notebook-as-document contributes bytes, but isn't an extra document.
    let (count, size, modified): (i64, u64, Option<i64>) = db.query_row(
        "SELECT count(*) FILTER (WHERE source_id IS NOT ?2
                AND id NOT IN (SELECT sb.note FROM source_blocks sb JOIN notes doc ON doc.id=sb.note
                    WHERE sb.block=?2 AND json_extract(ltrim(doc.structure,char(65279)),'$.ID')=?2)),
                coalesce(sum(octet_length(coalesce(structure,body))),0),max(updated)
         FROM notes WHERE book=?1 AND trash=0",
        (book, id),
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let (ctime, mtime, ctext, mtext, now): (i64, i64, String, String, i64) = db.query_row(
        "WITH stamps AS (SELECT coalesce(unixepoch(?1,'utc'),0) AS c),
         times AS (SELECT c,max(c,coalesce(?2,c)) AS m FROM stamps)
         SELECT c,m,datetime(c,'unixepoch','localtime'),datetime(m,'unixepoch','localtime'),unixepoch()
         FROM times",
        (created, modified),
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    Ok(json!({"boxInfo":{
        "id":id,"name":escape(name),"docCount":count,"size":size,"hSize":human_size(size),
        "ctime":ctime,"mtime":mtime,"hCtime":human_time(ctext,ctime,now),"hMtime":human_time(mtext,mtime,now)
    }}))
}
