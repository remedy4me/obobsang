//! Book and workspace links remain in scope. Give private files an
//! independent unique path and copy their bytes only if the AST uses them.
use crate::{Error, Result, blocks};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2_10::{Digest, Sha256};
use std::collections::HashMap;

const UNSAFE: Error = Error::Invalid("文档专属附件路径不明确或引用格式暂不支持，未复制");
pub(super) struct File {
    id: i64,
    pub bytes: i64,
    old: String,
    new: String,
    used: bool,
}
pub(super) fn files(
    db: &Connection,
    id: i64,
    workspace: Option<i64>,
    path: Option<&str>,
    token: &mut Sha256,
) -> Result<Vec<File>> {
    let prefix = path
        .and_then(|v| v.strip_suffix(".sy"))
        .map(|s| format!("{s}/"));
    let mut query = db.prepare_cached(
        "WITH files(id,path,bytes,rev) AS (
        SELECT -id,path,length(data),0 FROM attachments WHERE note=?1
        UNION ALL SELECT id,substr(path,length(?3)+1),length(data),revision FROM current_resources
        WHERE workspace=?2 AND path>=?3||'assets/' AND path<?3||'assets0')
        SELECT f.*,length(p.payload) FROM files f LEFT JOIN pdf_annotations p ON p.asset=f.id ORDER BY path,id LIMIT 4097",
    )?;
    let mut rows = query.query(params![id, workspace, prefix])?;
    let mut out = Vec::<File>::new();
    let mut bytes = 0;
    while let Some(row) = rows.next()? {
        let (id, old, size, rev, len): (i64, String, i64, i64, i64) = (
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get::<_, Option<i64>>(4)?.unwrap_or_default(),
        );
        bytes += size + len;
        if !old.starts_with("assets/")
            || old.contains(['#', '?', '%', '"', '\\'])
            || out.last().is_some_and(|f| f.old == old)
        {
            return Err(UNSAFE);
        }
        if size > 32 * 1024 * 1024 || bytes > 128 * 1024 * 1024 || out.len() >= 4096 {
            return Err(Error::Invalid(
                "单件专属附件上限 32 MiB，合计上限 4096 项、128 MiB",
            ));
        }
        token.update(format!("f{id}/{old:?}/{size}/{rev}/{len}"));
        if len > 0 {
            let data: Vec<u8> = db.query_row(
                "SELECT payload FROM pdf_annotations WHERE asset=?",
                [id],
                |r| r.get(0),
            )?;
            token.update(Sha256::digest(data));
        }
        let ext = old
            .rsplit_once('.')
            .map(|(_, e)| e)
            .filter(|e| {
                !e.is_empty() && e.len() <= 16 && e.bytes().all(|b| b.is_ascii_alphanumeric())
            })
            .unwrap_or("bin");
        let new = format!(
            "assets/file-{}.{ext}",
            blocks::new_id(db, &blocks::stamp(db)?)?
        );
        out.push(File {
            id,
            old,
            new,
            bytes: size + len,
            used: false,
        });
    }
    Ok(out)
}
fn link(url: &str, index: &HashMap<String, usize>, files: &mut [File]) -> Option<String> {
    let (path, tail) = url.split_at(url.find(['#', '?']).unwrap_or(url.len()));
    if crate::assets::unescape(&crate::siyuan::decode_entities(tail))
        .split(['?', '&'])
        .any(|field| field.starts_with("box="))
    {
        return None;
    }
    let (path, annotation) = if crate::pdf::valid_reference(url) {
        path.split_at(path.rfind('/')?)
    } else {
        (path, "")
    };
    let key = crate::assets::unescape(&crate::siyuan::decode_entities(path));
    let file = &mut files[*index.get(&key)?];
    file.used = true;
    Some(format!("{}{annotation}{tail}", file.new))
}
fn node(n: &mut Value, index: &HashMap<String, usize>, files: &mut [File]) {
    if n.get("TableCellRich").is_some() {
        return;
    }
    match n["Type"].as_str() {
        Some("NodeLinkDest" | "NodeFileAnnotationRefID" | "NodeTextMark") => {
            let keys: &[&str] = if n["Type"] == "NodeTextMark" {
                &["TextMarkAHref", "TextMarkFileAnnotationRefID"]
            } else {
                &["Data"]
            };
            for &key in keys {
                if let Some(new) = n[key].as_str().and_then(|url| link(url, index, files)) {
                    n[key] = json!(new)
                }
            }
        }
        Some("NodeAudio" | "NodeVideo") => {
            if let Some(data) = n["Data"].as_str()
                && let Some((prefix, tail)) = data.split_once(" src=\"")
                && let Some((url, end)) = tail.split_once('"')
                && let Some(new) = link(url, index, files)
            {
                n["Data"] = json!(format!("{prefix} src=\"{new}\"{end}"));
            }
        }
        _ => {}
    }
    if let Some(children) = n.get_mut("Children").and_then(Value::as_array_mut) {
        for child in children {
            node(child, index, files)
        }
    }
}
pub(super) fn replace(doc: &mut Value, files: &mut [File]) -> Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    let index = files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.old.clone(), i))
        .collect();
    node(doc, &index, files);
    if let Some(mut rich) = crate::rich_title::read(doc)? {
        let before = rich.nodes.clone();
        for n in &mut rich.nodes {
            node(n, &index, files)
        }
        if before != rich.nodes {
            doc["DocumentTitle"]["content"] = json!(Value::Array(rich.nodes).to_string())
        }
    }
    let raw = crate::assets::unescape(&crate::siyuan::decode_entities(&doc.to_string()));
    // Reject unsupported embeds, custom attributes and encoded table sources
    // rather than silently resolving a different book-level file.
    for (start, _) in raw.match_indices("assets/") {
        let tail = &raw[start..];
        let i = files.partition_point(|f| f.old.as_str() <= tail);
        if i > 0 && tail.starts_with(&files[i - 1].old) {
            return Err(UNSAFE);
        }
    }
    Ok(())
}
pub(super) fn copy(db: &Connection, files: &[File], dest: i64) -> Result<()> {
    for file in files.iter().filter(|f| f.used) {
        if file.old.ends_with(".sya")
            || db.query_row(
                "SELECT EXISTS(SELECT 1 FROM main.notes n JOIN main.books b ON b.id=n.book
                    JOIN resources r ON b.workspace=r.workspace
                    WHERE n.id=?2 AND r.path IN (?1,b.source_path||'/'||?1,?1||'.sya',b.source_path||'/'||?1||'.sya'))",
                params![file.new,dest],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(UNSAFE);
        }
        if db.execute(
            "INSERT INTO attachments(note,path,data)
            SELECT ?1,?2,data FROM attachments WHERE id=-?3 UNION ALL
            SELECT ?1,?2,data FROM current_resources WHERE id=?3",
            params![dest, file.new, file.id],
        )? != 1
        {
            return Err(UNSAFE);
        }
        let asset = -db.last_insert_rowid();
        db.execute(
            "INSERT INTO pdf_annotations(asset,payload)
             SELECT ?1,payload FROM pdf_annotations WHERE asset=?2",
            params![asset, file.id],
        )?;
        if file.id > 0 && file.old.to_ascii_lowercase().ends_with(".pdf") {
            db.execute(
                "INSERT OR IGNORE INTO pdf_annotations(asset,payload)
                 SELECT ?1,a.data FROM current_resources f JOIN current_resources a
                 ON f.workspace=a.workspace AND a.path=f.path||'.sya' WHERE f.id=?2",
                params![asset, file.id],
            )?;
        }
    }
    Ok(())
}
