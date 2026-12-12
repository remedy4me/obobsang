//! Explicit CLI block links. Never dispatch an external URL or open a file.
use crate::{Error, Result, Store, api};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Target {
    pub id: i64,
    pub block: String,
}

impl Store {
    /// A link supplied at startup has no source workspace to disambiguate
    /// duplicate IDs, unlike a link clicked in a specific document.
    pub fn launch_target(&self, link: &str) -> Result<Target> {
        let invalid = Error::Invalid("无效的思源块链接");
        let Some(rest) = link.strip_prefix("siyuan://blocks/") else {
            return Err(invalid);
        };
        let block = rest.split(['?', '#']).next().unwrap_or_default();
        if !api::valid(block) || link.contains(|c: char| c.is_whitespace() || c.is_control()) {
            return Err(invalid);
        }
        let mut stmt = self.0.prepare(
            "SELECT b.note FROM source_blocks b JOIN notes n ON b.note=n.id
             WHERE b.block=?1 AND n.trash=0 LIMIT 2",
        )?;
        let mut rows = stmt.query([block])?;
        let Some(row) = rows.next()? else {
            return Err(Error::Invalid("链接目标尚未导入或已在回收站"));
        };
        let id = row.get(0)?;
        if rows.next()?.is_some() {
            return Err(Error::Invalid("有多篇文档包含同一块 ID，请在笔记本内打开"));
        }
        Ok(Target {
            id,
            block: block.to_owned(),
        })
    }
}
