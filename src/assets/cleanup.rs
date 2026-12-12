//! Reversible workspace overlay. A resource row and its bytes are immutable,
//! including after a restore. Both actions change only the overlay generation.
use super::{AssetUsage, usage::inspect};
use crate::{Error, Result, Store, ocr_cache::Cache};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetSelection {
    pub id: i64,
    pub token: String,
}
const STALE: Error = Error::Invalid("资源状态、引用或笔记本已变化，请刷新后重新选择");

pub(crate) fn init(db: &Connection, reader: bool) -> Result<()> {
    // Positive IDs refer to immutable workspace resources. Negative IDs
    // identify per-document attachments, which already have snapshot isolation.
    if !db.table_exists(None, "asset_promotions")? {
        let schema = if reader { "temp" } else { "main" };
        db.execute_batch(&format!(
            "CREATE TABLE {schema}.asset_promotions(
            old INTEGER NOT NULL, target INTEGER NOT NULL, generated INTEGER NOT NULL,
            PRIMARY KEY(old,target),CHECK(old<>target))"
        ))?;
    }
    if !db.table_exists(None, "asset_quarantine")? {
        let schema = if reader { "temp" } else { "main" };
        db.execute_batch(&format!(
            "CREATE TABLE {schema}.asset_quarantine(
            asset INTEGER PRIMARY KEY REFERENCES resources(id),
            hidden INTEGER NOT NULL CHECK(hidden IN (0,1)),
            version INTEGER NOT NULL DEFAULT 1, changed INTEGER NOT NULL DEFAULT(unixepoch()))"
        ))?;
    }
    db.execute_batch(
        "CREATE TEMP VIEW current_resources AS
            SELECT r.* FROM main.resources r WHERE NOT EXISTS(
               SELECT 1 FROM asset_quarantine q WHERE q.asset=r.id AND q.hidden)",
    )?;
    Ok(())
}

pub(super) fn optional_assets(
    db: &Connection,
    ws: i64,
    include_index: bool,
) -> Result<BTreeSet<i64>> {
    let mut result = BTreeSet::new();
    for table in ["pdf_annotations", "ocr_texts", "ocr_links"] {
        if (include_index || table != "ocr_links") && db.table_exists(None, table)? {
            let mut q=db.prepare(&format!("SELECT DISTINCT r.id FROM {table} a JOIN resources r ON r.id=a.asset WHERE r.workspace=?"))?;
            for id in q.query_map([ws], |r| r.get::<_, i64>(0))? {
                result.insert(id?);
            }
        }
    }
    Ok(result)
}

fn protected(
    file: &AssetUsage,
    names: &BTreeMap<String, usize>,
    linked: &BTreeSet<i64>,
    ocr: Option<&Cache>,
) -> Option<&'static str> {
    let path = file.path.to_lowercase();
    let basename = path.strip_prefix("assets/")?;
    if basename.starts_with('.')
        || basename.trim() != basename
        || basename.chars().any(char::is_control)
        || basename.contains(['/', '\\', ':', '?', '#', '%', '&', '"', '\'', '<', '>'])
        || basename.contains(".rtfd")
        || !matches!(
            basename.rsplit_once('.').map(|(_, ext)| ext),
            Some(
                "pdf"
                    | "txt"
                    | "bin"
                    | "png"
                    | "jpg"
                    | "jpeg"
                    | "webp"
                    | "avif"
                    | "gif"
                    | "bmp"
                    | "mp3"
                    | "mp4"
                    | "wav"
                    | "webm"
                    | "ogg"
                    | "mov"
                    | "m4a"
                    | "zip"
                    | "docx"
                    | "xlsx"
                    | "pptx"
            )
        )
    {
        return Some("嵌套、保留或不支持的文件类型");
    }
    let prefix = format!("{path}.");
    if names.get(&path) != Some(&1)
        || names
            .range(prefix.clone()..)
            .next()
            .is_some_and(|(name, _)| name.starts_with(&prefix))
        || path
            .rsplit_once('.')
            .is_some_and(|(base, _)| names.contains_key(base))
    {
        return Some("存在同名、大小写别名或伴随文件");
    }
    if linked.contains(&file.id) || ocr.is_some_and(|cache| cache.contains(&file.path)) {
        return Some("存在 PDF 批注、图片文字或图片索引");
    }
    None
}

pub(super) fn classify(
    db: &Connection,
    book: i64,
    ws: i64,
    files: &mut Vec<AssetUsage>,
) -> Result<()> {
    let mut names = BTreeMap::<String, usize>::new();
    for file in files.iter() {
        if let Some((_, name)) = format!("/{}", file.path).split_once("/assets/") {
            *names
                .entry(format!("assets/{}", name.to_lowercase()))
                .or_default() += 1;
        }
    }
    let cache:Option<Option<Vec<u8>>>=db.query_row(
        "SELECT CASE WHEN length(data)<=33554432 THEN data END FROM resources WHERE workspace=? AND path='assets/ocr-texts.json'",
        [ws],|r|r.get(0)).optional()?;
    let cache = cache.map(|v| v.and_then(|raw| Cache::parse(&raw).ok()));
    let linked = optional_assets(db, ws, true)?;
    let mut hash = Sha256::new();
    hash.update(book.to_le_bytes());
    hash.update(ws.to_le_bytes());
    let mut q=db.prepare("SELECT f.book,f.version FROM book_flags f JOIN books b ON b.id=f.book WHERE b.workspace=? ORDER BY f.book")?;
    let mut rows = q.query([ws])?;
    while let Some(r) = rows.next()? {
        for i in 0..2 {
            hash.update(r.get::<_, i64>(i)?.to_le_bytes());
        }
    }
    let mut states = BTreeMap::new();
    let mut q = db.prepare(
        "SELECT r.id,r.path,length(r.data),r.revision,r.edited IS NOT NULL,
        coalesce(q.version,0),coalesce(q.hidden,0) FROM resources r
        LEFT JOIN asset_quarantine q ON q.asset=r.id
        WHERE r.workspace=? AND r.path GLOB 'assets/*' ORDER BY r.path",
    )?;
    let mut rows = q.query([ws])?;
    while let Some(r) = rows.next()? {
        let id = r.get(0)?;
        let path: String = r.get(1)?;
        let hidden: bool = r.get(6)?;
        if hidden {
            *names.entry(path.to_lowercase()).or_default() += 1;
            files.push(AssetUsage {
                id,
                path: path.clone(),
                bytes: r.get(2)?,
                status: "archived",
                reason: "已移入附件回收站，恢复后将重新参与当前导出与附件查找".into(),
                note: None,
                token: None,
            });
        }
        let mut digest = hash.clone();
        for i in [0, 2, 3, 5, 6] {
            digest.update(r.get::<_, i64>(i)?.to_le_bytes());
        }
        digest.update(path.as_bytes());
        let token = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            digest.finalize(),
        );
        states.insert(id, (token, r.get::<_, bool>(4)?));
    }
    for file in files {
        if !matches!(file.status, "unused" | "archived") {
            continue;
        }
        let Some((token, edited)) = states.remove(&file.id) else {
            file.reason.push_str("；仅允许处理工作空间公共附件");
            continue;
        };
        if file.status == "unused" {
            let reason = if edited {
                Some("资源存在独立编辑内容")
            } else if matches!(cache, Some(None)) {
                Some("图片文字缓存无法完整核对")
            } else {
                protected(
                    file,
                    &names,
                    &linked,
                    cache.as_ref().and_then(|v| v.as_ref()),
                )
            };
            if let Some(reason) = reason {
                file.reason.push_str("；禁止清理：");
                file.reason.push_str(reason);
                continue;
            }
        }
        file.token = Some(token);
    }
    Ok(())
}

impl Store {
    /// A single stale selection rolls back the batch. Never accept a filename
    /// from the UI and never mutate published or original snapshot bytes.
    pub fn change_assets(&self, book: i64, restore: bool, items: &[AssetSelection]) -> Result<()> {
        if items.is_empty() || items.len() > 500 {
            return Err(Error::Invalid("每次请选择 1 至 500 个附件"));
        }
        let tx = rusqlite::Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let expected = if restore { "archived" } else { "unused" };
        let mut allowed: BTreeMap<_, _> = inspect(&tx, book)?
            .files
            .into_iter()
            .filter(|f| f.status == expected)
            .filter_map(|f| Some((f.id, f.token?)))
            .collect();
        for item in items {
            if allowed.remove(&item.id).as_ref() != Some(&item.token) {
                return Err(STALE);
            }
            let n=tx.execute("INSERT INTO main.asset_quarantine(asset,hidden) VALUES(?,?)
                ON CONFLICT(asset) DO UPDATE SET hidden=excluded.hidden,version=version+1,changed=unixepoch()
                WHERE hidden<>excluded.hidden", params![item.id,!restore])?;
            if n != 1 {
                return Err(STALE);
            }
        }
        tx.commit()?;
        Ok(())
    }
}
