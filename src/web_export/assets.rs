use super::{Image, STALE};
use crate::{Error, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;

// Only an explicit, document-relative AST image is eligible. Never follow a
// URL, query, absolute path, archive member or path from the IPC selection.
pub(super) fn path(raw: &str) -> Option<String> {
    if raw.len() > 1024 || !raw.starts_with("assets/") {
        return None;
    }
    let key = crate::assets::unescape(raw);
    if key.contains([':', '\\', '%', '#', '?', '"'])
        || key.chars().any(char::is_control)
        || key.split('/').count() != raw.split('/').count()
        || key
            .split('/')
            .any(|s| s.trim() != s || matches!(s, "" | "." | ".."))
    {
        return None;
    }
    match key.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" => Some(key),
        _ => None,
    }
}
pub(super) fn resolve(
    db: &Connection,
    note: i64,
    document: usize,
    path: &str,
) -> Result<Option<Image>> {
    // Check each candidate in precedence order, even in the presence of
    // same-named resources. Never fall through from a hidden private asset.
    let file = db.prepare_cached(
        "WITH scope AS (
        SELECT b.workspace ws, b.source_path folder, substr(n.source_path,1,length(n.source_path)-3) doc
        FROM notes n JOIN books b ON b.id=n.book WHERE n.id=?1 AND n.trash=0
    ), files AS (
        SELECT -a.id asset,length(a.data) bytes,0 priority,0 hidden
          FROM attachments a WHERE a.note=?1 AND a.path=?2
        UNION ALL SELECT r.id,length(r.data),
          CASE WHEN r.path=s.doc||'/'||?2 THEN 1 WHEN r.path=s.folder||'/'||?2 THEN 2 ELSE 3 END,
          coalesce(q.hidden,0)
          FROM scope s JOIN resources r ON r.workspace=s.ws
          LEFT JOIN asset_quarantine q ON q.asset=r.id
          WHERE r.path IN (?2,s.folder||'/'||?2,s.doc||'/'||?2)
    ) SELECT asset,bytes,priority,hidden FROM files ORDER BY priority LIMIT 1",
    )?
    .query_row(params![note, path], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, usize>(1)?,
            r.get::<_, usize>(2)?,
            r.get::<_, bool>(3)?,
        ))
    })
    .optional()?;
    let Some((asset, bytes, rank, false)) = file else {
        return Ok(None);
    };
    if !(1..=2_000_000).contains(&bytes) {
        return Ok(None);
    }
    Ok(Some(Image {
        path: path.to_owned(),
        asset,
        bytes,
        document,
        count: 0,
        scope: ["本地附件", "文档", "笔记本", "工作空间"][rank],
    }))
}
pub(super) fn approved(
    db: &Connection,
    images: &[Image],
    selection: &[usize],
) -> Result<HashMap<usize, String>> {
    if selection.len() > images.len() {
        return Err(STALE);
    }
    let mut files = HashMap::new();
    let mut total = 0;
    let mut q = db.prepare(
        "SELECT data FROM accessible_resources WHERE id=?1 AND length(data)<=2000000
        UNION ALL SELECT data FROM attachments WHERE id=-?1 AND length(data)<=2000000",
    )?;
    for &index in selection {
        let item = images.get(index).ok_or(STALE)?;
        if files.contains_key(&index) {
            return Err(STALE);
        }
        total += item.bytes * item.count;
        if total > 24 << 20 {
            return Err(Error::Invalid("所选图片按出现次数计超过 24 MiB"));
        }
        let bytes: Vec<u8> = q
            .query_row([item.asset], |r| r.get(0))
            .optional()?
            .ok_or(STALE)?;
        let invalid = || Error::Invalid("已选图片内容无效或不支持，请取消选择后重试");
        let data = crate::ocr_engine::image(&bytes).map_err(|_| invalid())?;
        let png = data.starts_with(b"\x89PNG");
        if item.path.to_ascii_lowercase().ends_with(".png") != png {
            return Err(invalid());
        }
        let mime = if png { "png" } else { "jpeg" };
        files.insert(
            index,
            format!("data:image/{mime};base64,{}", STANDARD.encode(data)),
        );
    }
    Ok(files)
}
