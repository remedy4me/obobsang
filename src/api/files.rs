//! Logical paths in the imported snapshot only. No filesystem fallback.
use super::{bad_type, optional_bool, required_string, string_array, valid};
use crate::{Error, Result, assets, workspace::ASSET_RULES};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod links;
mod media;
mod search;

const SCOPE: Error = Error::Invalid("需要唯一且全部打开的完整工作空间");
const LIMIT: Error = Error::Invalid("资源查询超出安全上限");
const TIMES: Error = Error::Invalid("缺少当前资源的文件时间");
const PATH: Error = Error::Invalid("invalid asset path");
const NO_FILE: Error = Error::Api {
    code: 1,
    msg: String::new(),
    data: Value::Null,
};

fn scope(db: &Connection) -> Result<(i64, i64)> {
    let mut q = db.prepare(
        "SELECT workspace,min(id) FROM books WHERE workspace IS NOT NULL
         GROUP BY workspace LIMIT 2",
    )?;
    let mut rows = q.query([])?;
    let one = rows.next()?.ok_or(SCOPE)?;
    let ws: i64 = one.get(0)?;
    let book = one.get(1)?;
    if rows.next()?.is_some() || !db.table_exists(None, "workspace_origins")? {
        return Err(SCOPE);
    }
    let complete = db
        .prepare("SELECT 1 FROM workspace_origins WHERE workspace=? AND full_import")?
        .exists([ws])?;
    let partial = db
        .prepare(
            "SELECT 1 FROM main.books b JOIN book_flags f ON f.book=b.id
         WHERE b.workspace=? AND (f.closed OR f.trashed)",
        )?
        .exists([ws])?;
    if !complete || partial {
        return Err(SCOPE);
    }
    Ok((ws, book))
}
fn relative(s: &str) -> bool {
    s.len() <= 4096
        && !s.contains(['\\', ':', '?', '#'])
        && !s.chars().any(char::is_control)
        && s.split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.'))
}
fn local(s: &str) -> bool {
    s.starts_with("assets/") && relative(s) && relative(&assets::unescape(s))
}
fn base(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or_default()
}

pub(super) fn query(db: &Connection, path: &str, v: &Value) -> Result<Value> {
    let op = base(path);
    if matches!(
        op,
        "getDocAssets" | "getDocImageAssets" | "getDocPreviewImages" | "getDocSaveAsTemplateInfo"
    ) {
        return links::document(db, op, v);
    }
    let (ws, book) = scope(db)?;
    match op {
        "getAssetCleanupIgnore" => {
            use sha2::{Digest, Sha256};
            let text = ignore(db, ws)?;
            let revision = match text.as_ref() {
                None => "missing".to_owned(),
                Some(s) => Sha256::digest(s.as_bytes())
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect(),
            };
            Ok(json!({"content":text.unwrap_or_default(),"revision":revision}))
        }
        "getUnusedAssets" | "getMissingAssets" => report(db, ws, book, op, v),
        "searchAsset" => search::assets(db, ws, v),
        "searchTemplate" => search::templates(db, ws, v),
        "findAssetReferences" => links::references(db, ws, v),
        "statAsset" => stat(db, ws, required_string(v, "path")?),
        "getImageOCRText" => {
            let raw = if v["path"].is_null() {
                ""
            } else {
                required_string(v, "path")?
            };
            let p = raw.split('?').next().unwrap_or_default();
            if !p.is_empty() && (!local(p) || raw.contains("box=")) {
                return Err(PATH);
            }
            Ok(json!({"text":ocr(db,ws,p)?.unwrap_or_default(),"failed":false}))
        }
        "getFileAnnotation" => annotation(db, ws, required_string(v, "path")?),
        _ => unreachable!(),
    }
}
fn ocr(db: &Connection, ws: i64, p: &str) -> Result<Option<String>> {
    if !db.table_exists(None, "ocr_texts")? {
        return Ok(None);
    }
    db.prepare_cached(
        "SELECT CASE WHEN length(CAST(o.text AS BLOB))<=1048576 THEN text END
         FROM current_resources r JOIN ocr_texts o ON o.asset=r.id
         WHERE r.workspace=? AND r.path=?",
    )?
    .query_row((ws, p), |r| r.get::<_, Option<String>>(0))
    .optional()?
    .map(|s| s.ok_or(LIMIT))
    .transpose()
}
fn annotation_data(db: &Connection, ws: i64, p: &str) -> Result<Option<Vec<u8>>> {
    let asset: Option<i64> = db
        .query_row(
            "SELECT id FROM current_resources WHERE workspace=? AND path=?",
            (ws, p),
            |r| r.get(0),
        )
        .optional()?;
    let Some(id) = asset else {
        return Err(Error::Api {
            code: -1,
            msg: format!("Query asset failed [{p}]"),
            data: json!({"closeTimeout":5000}),
        });
    };
    let bytes = |r: &rusqlite::Row<'_>| r.get::<_, Option<Vec<u8>>>(0);
    if db.table_exists(None, "pdf_annotations")? {
        let query = "SELECT CASE WHEN length(payload)<=4194304 THEN payload END
                     FROM pdf_annotations WHERE asset=?";
        if let Some(b) = db.query_row(query, [id], bytes).optional()? {
            return Ok(Some(b.ok_or(LIMIT)?));
        }
    }
    let query = "SELECT CASE WHEN length(data)<=4194304 THEN data END
                 FROM current_resources WHERE workspace=? AND path=?||'.sya'";
    db.query_row(query, (ws, p), bytes)
        .optional()?
        .map(|b| b.ok_or(LIMIT))
        .transpose()
}
fn annotation(db: &Connection, ws: i64, raw: &str) -> Result<Value> {
    let p = raw.strip_suffix(".sya").ok_or(PATH)?;
    if !local(p) || !p.to_ascii_lowercase().ends_with(".pdf") {
        return Err(PATH);
    }
    let bytes = annotation_data(db, ws, p)?.ok_or(NO_FILE)?;
    Ok(json!({"data":std::str::from_utf8(&bytes).map_err(|_|Error::Invalid("批注编码无效"))?}))
}
fn times(db: &Connection, id: i64) -> Result<(i64, i64)> {
    db.prepare_cached(
        "SELECT created_ms,modified_ms FROM asset_times JOIN current_resources r
         ON r.id=asset WHERE asset=? AND r.edited IS NULL",
    )?
    .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
    .optional()?
    .ok_or(TIMES)
}
fn stat(db: &Connection, ws: i64, p: &str) -> Result<Value> {
    if !local(p) {
        return Err(NO_FILE);
    }
    let Some((id, size)) = db
        .query_row(
            "SELECT id,length(data) FROM current_resources WHERE workspace=? AND path=?",
            (ws, p),
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, u64>(1)?)),
        )
        .optional()?
    else {
        return Err(NO_FILE);
    };
    if !db.table_exists(None, "asset_times")? {
        return Err(TIMES);
    }
    let (created, updated) = times(db, id)?;
    let human = |t: i64| {
        chrono::DateTime::from_timestamp_millis(t)
            .map(|dt| {
                dt.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            })
            .ok_or(TIMES)
    };
    let h_size = if size < 1024 {
        format!("{size} B")
    } else {
        let (denom, unit) = if size >= 1048576 {
            (1048576, "MiB")
        } else {
            (1024, "KiB")
        };
        format!("{} {unit}", (size * 100).div_ceil(denom) as f64 / 100.)
    };
    Ok(
        json!({"size":size,"hSize":h_size,"created":created,"updated":updated,"hCreated":human(created)?,"hUpdated":human(updated)?}),
    )
}
fn ignore(db: &Connection, ws: i64) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT CAST(data AS TEXT) FROM current_resources WHERE workspace=? AND path=?",
            (ws, ASSET_RULES),
            |r| r.get(0),
        )
        .optional()?)
}

// A conservative subset of .siyuan/assets-cleanup-ignore. Never pass these
// patterns into the local deletion policy or return cleanup tokens.
fn rules(text: &str) -> Result<Vec<(regex::Regex, bool)>> {
    let mut out = Vec::new();
    for line in text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim_end)
    {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mask = line.strip_prefix('!').unwrap_or(line);
        if mask.is_empty()
            || mask.contains(['[', ']', '\\', '?', '\0'])
            || mask.contains("**")
            || ["<<<<<<<", "=======", ">>>>>>>"]
                .iter()
                .any(|s| mask.starts_with(s))
        {
            return Err(Error::Invalid("不支持此附件忽略规则"));
        }
        if mask.len() > 1024 || out.len() >= 128 {
            return Err(LIMIT);
        }
        let start = if mask.starts_with('/') {
            "^"
        } else {
            "(?:^|/)"
        };
        let pattern = regex::escape(mask.trim_start_matches('/').trim_end_matches('/'))
            .replace("\\*", "[^/]*");
        let re = regex::Regex::new(&format!("{start}{pattern}(?:/|$)")).map_err(|_| LIMIT)?;
        out.push((re, !line.starts_with('!')));
    }
    Ok(out)
}
fn report(db: &Connection, ws: i64, book: i64, op: &str, v: &Value) -> Result<Value> {
    if op == "getMissingAssets" {
        return links::missing(db, ws);
    }
    let keyword = if v["keyword"].is_null() {
        String::new()
    } else {
        required_string(v, "keyword")?.to_lowercase()
    };
    let all = optional_bool(v, "all")?;
    let patterns = rules(&ignore(db, ws)?.unwrap_or_default())?;
    let report = assets::inspect(db, book)?;
    if report.incomplete.is_some() {
        return Err(Error::Invalid("资源引用检查不完整"));
    }
    let has_times = db.table_exists(None, "asset_times")?;
    let mut items = Vec::new();
    let mut budget = 8usize << 20;
    for f in report.files {
        if f.id <= 0
            || f.status != "unused"
            || !local(&f.path)
            || !base(&f.path).to_lowercase().contains(&keyword)
        {
            continue;
        }
        if patterns
            .iter()
            .rev()
            .find(|(r, _)| r.is_match(&f.path))
            .is_some_and(|(_, ignore)| *ignore)
        {
            continue;
        }
        budget = budget.checked_sub(f.path.len() + 96).ok_or(LIMIT)?;
        if !has_times {
            return Err(TIMES);
        }
        let (_, modified) = times(db, f.id)?;
        items.push((modified, f.path))
    }
    items.sort_unstable_by(|a, b| b.cmp(a));
    if !all {
        items.truncate(512)
    }
    Ok(Value::Array(
        items
            .into_iter()
            .map(|(_, path)| json!({"item":path,"name":base(&path),"path":path}))
            .collect(),
    ))
}
