//! Check the final state, so unlinking a block and removing it can be one pull.
use crate::{Error, Result};
use rusqlite::{Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// Call after all writes have fired the source_blocks/source_refs triggers.
/// Do not reject pre-existing unresolved references unrelated to this pull.
pub(super) fn check(db: &Connection, workspace: i64, removed: &HashSet<String>) -> Result<()> {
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
