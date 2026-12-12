use crate::{Error, Result, Store};
use rusqlite::{Connection, OpenFlags, backup::Backup};
use std::{path::Path, time::Duration};
use tempfile::NamedTempFile;

pub(crate) fn verify(db: &Connection) -> Result<()> {
    if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? != 6 {
        return Err(Error::Invalid("只支持当前版本的 obobsang 数据库"));
    }
    for table in [
        "books",
        "notes",
        "history",
        "source_blocks",
        "source_refs",
        "workspaces",
        "resources",
        "attachments",
        "search",
    ] {
        if !db
            .prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?")?
            .exists([table])?
        {
            return Err(Error::Invalid("备份缺少数据表"));
        }
    }
    if db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? != "ok"
        || db.prepare("PRAGMA foreign_key_check")?.exists([])?
    {
        return Err(Error::Invalid("备份未通过完整性检查"));
    }
    Ok(())
}

fn copy_database(source: &Connection, output: &Path) -> Result<()> {
    if output.try_exists()? {
        return Err(Error::Invalid("目标文件已存在，不能覆盖"));
    }
    let parent = output.parent().ok_or(Error::Invalid("无效的目标路径"))?;
    let temp = NamedTempFile::new_in(if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    })?;
    {
        let mut dest = Connection::open(temp.path())?;
        Backup::new(source, &mut dest)?.run_to_completion(512, Duration::from_millis(1), None)?;
        dest.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA trusted_schema=OFF;")?;
        verify(&dest)?;
        dest.close().map_err(|(_, e)| e)?;
    }
    temp.as_file().sync_all()?;
    temp.persist_noclobber(output).map_err(|e| e.error)?;
    Ok(())
}

impl Store {
    pub fn backup(&self, output: &Path) -> Result<()> {
        copy_database(&self.0, output)
    }
}

pub fn copy_from(source: &Path, output: &Path) -> Result<()> {
    let input = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    copy_database(&input, output)
}

pub fn check_file(source: &Path) -> Result<()> {
    let input = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    input.execute_batch("PRAGMA trusted_schema=OFF;")?;
    verify(&input)
}
