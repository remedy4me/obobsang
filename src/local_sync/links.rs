//! Check the final state, so unlinking a block and removing it can be one pull.
use crate::{Error, Result};
use rusqlite::{Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// Call after all writes have fired the source_blocks/source_refs triggers.
/// Do not reject pre-existing unresolved references unrelated to this pull.
pub(crate) fn check(db: &Connection, workspace: i64, removed: &HashSet<String>) -> Result<()> {
    if removed.is_empty() {
        return Ok(());
    }
    // Keep both point lookups driven by the target ID. Otherwise SQLite
    // can scan every active note per removed block via the trash index.
    let mut stmt = db.prepare_cached(
        "SELECT n.id FROM source_refs r
         CROSS JOIN main.notes n ON n.id=r.note
         CROSS JOIN main.books b ON b.id=n.book
         WHERE r.target=?1 AND n.trash=0 AND b.workspace=?2
           AND NOT EXISTS (
             SELECT 1 FROM source_blocks s
             CROSS JOIN main.notes dest ON dest.id=s.note
             CROSS JOIN main.books other ON other.id=dest.book
             WHERE s.block=?1 AND dest.trash=0 AND other.workspace=?2
           )
         LIMIT 1",
    )?;
    for block in removed {
        if let Some(note) = stmt
            .query_row((block, workspace), |r| r.get::<_, i64>(0))
            .optional()?
        {
            let name = block_name(block);
            return Err(Error::File(format!(
                "文档 #{note} 仍在引用将被移除的块「{name}」。请同时更新引用该块的文档，或取消移除该块。本次同步已取消。"
            )));
        }
    }
    Ok(())
}

fn block_name(block: &str) -> String {
    block.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// The selected subset may refer to another source document that the user
/// skipped. Check only unresolved references from actual writes; an unrelated
/// broken link without a target in this batch must not block the pull.
pub(super) fn check_incoming(
    db: &Connection,
    workspace: i64,
    changed: &[i64],
    offered: &HashSet<super::Hash>,
) -> Result<()> {
    if offered.is_empty() || changed.is_empty() {
        return Ok(());
    }
    let mut stmt = db.prepare_cached(
        "SELECT r.target FROM source_refs r
         WHERE r.note=?1 AND NOT EXISTS (
             SELECT 1 FROM source_blocks s
             CROSS JOIN main.notes dest ON dest.id=s.note
             CROSS JOIN main.books other ON other.id=dest.book
             WHERE s.block=r.target AND dest.trash=0 AND other.workspace=?2
         )",
    )?;
    for &note in changed {
        let mut rows = stmt.query((note, workspace))?;
        while let Some(row) = rows.next()? {
            let block = row
                .get_ref(0)?
                .as_str()
                .map_err(|_| Error::Invalid("引用目标无效"))?;
            let digest: super::Hash = Sha256::digest(block.as_bytes()).into();
            if offered.contains(&digest) {
                let name = block_name(block);
                return Err(Error::File(format!(
                    "文档 #{note} 引用的块「{name}」在当前工作空间不可用。请同时勾选被引用的文档，若不可选请先解决其冲突。本次同步已取消。"
                )));
            }
        }
    }
    Ok(())
}

/// Resolve non-indexed literal block links and bindings. Stream one document
/// or resource at a time, once per group of proposed removals. This includes
/// closed books and local (unimported) notes in the same workspace.
pub(super) fn indirect(
    db: &Connection,
    workspace: i64,
    notes: impl Iterator<Item = i64>,
) -> Result<HashSet<i64>> {
    let mut ids = std::collections::HashMap::new();
    let mut blocked = HashSet::new();
    let mut blocks = db.prepare_cached("SELECT block FROM source_blocks WHERE note=?")?;
    for id in notes {
        let mut rows = blocks.query([id])?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            let block: String = row.get(0)?;
            if let Some(other) = ids.insert(block, id) {
                blocked.extend([id, other]);
            }
            count += 1;
        }
        if count == 0 {
            blocked.insert(id);
        }
    }
    if ids.is_empty() {
        return Ok(blocked);
    }
    static LINK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)(?:siyuan://blocks/|\(\(\s*)([a-z0-9-]+)").unwrap()
    });
    let mut docs = db.prepare(
        "SELECT n.id,coalesce(n.structure,n.body)
        FROM main.notes n JOIN main.books b ON n.book=b.id WHERE b.workspace=?",
    )?;
    let mut rows = docs.query([workspace])?;
    while let Some(row) = rows.next()? {
        let owner: i64 = row.get(0)?;
        let raw = row
            .get_ref(1)?
            .as_str()
            .map_err(|_| Error::Invalid("文档链接无效"))?;
        // JSON permits escaped slashes and Unicode escapes, including
        // in Markdown text and link destinations.
        let normalized;
        let raw = if (raw.contains(r"\/") || raw.contains(r"\u"))
            && let Ok(doc) =
                serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{feff}'))
        {
            normalized = doc.to_string();
            &normalized
        } else {
            raw
        };
        let unescaped;
        let raw = if raw.contains('%') {
            unescaped = crate::assets::unescape(raw);
            &unescaped
        } else {
            raw
        };
        // Older block reference nodes and query embeds store a literal
        // ID in Data instead of TextMarkBlockRefID. Do not execute queries.
        if raw.contains("NodeBlockRefID") || raw.contains("NodeBlockQueryEmbed") {
            for token in raw.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
                if let Some(&id) = ids.get(token)
                    && id != owner
                {
                    blocked.insert(id);
                }
            }
        }
        for hit in LINK.captures_iter(raw) {
            if let Some(&id) = ids.get(&hit[1])
                && id != owner
            {
                blocked.insert(id);
            }
        }
    }
    let mut files = db.prepare(
        "SELECT path,coalesce(edited,data) FROM resources WHERE workspace=? AND
        (path LIKE 'storage/riff/%' OR path LIKE 'storage/av/%' OR path LIKE '%/storage/av/%')",
    )?;
    let mut rows = files.query([workspace])?;
    while let Some(row) = rows.next()? {
        let path: String = row.get(0)?;
        let bytes = row
            .get_ref(1)?
            .as_blob()
            .map_err(|_| Error::Invalid("资源内容无效"))?;
        // SiYuan's IDs are ASCII. Also handle JSON Unicode escape sequences.
        let plain;
        let data = if path.ends_with(".json") && bytes.windows(2).any(|p| p == b"\\u") {
            let Ok(v) = serde_json::from_slice::<serde_json::Value>(bytes) else {
                blocked.extend(ids.values().copied());
                return Ok(blocked);
            };
            plain = v.to_string();
            plain.as_bytes()
        } else {
            bytes
        };
        for token in data.split(|b| !b.is_ascii_alphanumeric() && *b != b'-') {
            if !token.is_empty()
                && let Ok(key) = std::str::from_utf8(token)
                && let Some(&id) = ids.get(key)
            {
                blocked.insert(id);
            }
        }
    }
    Ok(blocked)
}
