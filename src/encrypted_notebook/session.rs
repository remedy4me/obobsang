//! An isolated editor. No regular profile, plugin, HTTP, sync, local asset
//! extraction, generic export or user-provided SQLite statements are exposed.
use super::{
    AtomicBool, BACKUP, INVALID, Mode, NEVER, Report, SMALL, Transfer, check_cancel,
    check_password, load, paths, seal_config,
};
use crate::{Draft, Error, Note, Result, Store, Version, blocks::Edit, siyuan, workspace::Entry};
use rusqlite::{Connection, params};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

const LOCKED: Error = Error::Invalid("加密笔记本会话已锁定");
const STALE: Error = Error::Invalid("源笔记本或密钥备份已变化，请保留原件并重新解锁");
const LARGE: Error = Error::Invalid("超过临时解锁会话的容量限制");
const DOC_LIMIT: usize = 8 << 20;
const TOTAL_LIMIT: usize = 32 << 20;

// Never propagate arbitrary SQLite diagnostics, file names or source JSON.
fn redact(error: Error) -> Error {
    match error {
        Error::Conflict | Error::Invalid(_) => error,
        _ => Error::Invalid("加密会话操作失败，请检查目录权限、文件完整性和可用空间"),
    }
}

fn memory_store() -> Result<Store> {
    let db = Connection::open_in_memory()?;
    // Configure both databases BEFORE Store creates the temp views, FTS
    // indexes and triggers. In-memory journal mode also disables statement
    // subjournal spill in the bundled SQLite pager.
    db.execute_batch(
        "PRAGMA temp_store=MEMORY;
        PRAGMA page_size=4096; PRAGMA max_page_count=65536;
        PRAGMA journal_mode=MEMORY; PRAGMA temp.journal_mode=MEMORY;
        PRAGMA secure_delete=ON; PRAGMA temp.secure_delete=ON;
        PRAGMA cache_spill=OFF; PRAGMA temp.cache_spill=OFF;",
    )?;
    let store = Store::prepare(db)?;
    check_memory(&store.0)?;
    Ok(store)
}

fn check_memory(db: &Connection) -> Result<()> {
    let ok: bool = db.query_row(
        "SELECT (SELECT temp_store FROM pragma_temp_store)=2
         AND (SELECT journal_mode FROM pragma_journal_mode('main'))='memory'
         AND (SELECT journal_mode FROM pragma_journal_mode('temp'))='memory'
         AND NOT EXISTS(SELECT 1 FROM pragma_database_list WHERE name NOT IN ('main','temp')
                    OR coalesce(file,'')<>'')",
        [],
        |r| r.get(0),
    )?;
    if !ok
        || !db.query_row("PRAGMA main.secure_delete", [], |r| r.get::<_, bool>(0))?
        || !db.query_row("PRAGMA temp.secure_delete", [], |r| r.get::<_, bool>(0))?
    {
        return Err(Error::Invalid("无法保证临时会话只使用内存数据库"));
    }
    Ok(())
}

// The lexical order of the validated file list places "id.sy" before
// "id/child.sy". Resolve the full parent path, not just a document ID.
pub(super) fn insert(db: &Connection, path: &str, id: &str, raw: &str, draft: Draft) -> Result<()> {
    crate::check(&draft)?;
    let parent = path
        .rsplit_once('/')
        .map(|(parent, _)| {
            db.query_row(
                "SELECT id FROM notes WHERE source_path=?",
                [format!("{parent}.sy")],
                |r| r.get::<_, i64>(0),
            )
        })
        .transpose()?;
    db.execute(
        "INSERT INTO main.notes(book,title,body,source_id,source,source_path,parent)
        VALUES(1,?,?,?,?,?,?)",
        params![draft.title, draft.body, id, raw, path, parent],
    )?;
    Ok(())
}

// Preserve the exact original bytes of untouched documents, including any
// BOM, field order and unknown extensions. Only export current structures.
pub(super) fn current(db: &Connection, path: &str, doc: &str) -> Result<Zeroizing<Vec<u8>>> {
    let raw = Zeroizing::new(db.query_row(
        "SELECT CAST(structure AS BLOB) FROM notes
         WHERE source_path=? AND source_id=? AND trash=0",
        [path, doc],
        |r| r.get::<_, Vec<u8>>(0),
    )?);
    if siyuan::parse(std::str::from_utf8(&raw).map_err(|_| INVALID)?)?.0 != doc {
        return Err(INVALID);
    }
    Ok(raw)
}

fn check_edit_size(db: &Connection, id: i64, size: usize) -> Result<()> {
    let used: usize = db.query_row(
        "SELECT coalesce(sum(length(CAST(structure AS BLOB))),0)
        FROM notes WHERE id<>?",
        [id],
        |r| r.get(0),
    )?;
    if size > DOC_LIMIT || size + used > TOTAL_LIMIT {
        return Err(LARGE);
    }
    Ok(())
}

fn check_sizes(db: &Connection) -> Result<()> {
    let (max, total): (usize, usize) = db.query_row(
        "SELECT max(length(CAST(structure AS BLOB))),
                sum(length(CAST(structure AS BLOB))) FROM notes",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if max > DOC_LIMIT || total > TOTAL_LIMIT {
        return Err(LARGE);
    }
    Ok(())
}

fn restore(db: &Store, id: i64, revision: i64, version: i64) -> Result<i64> {
    let tx = db.0.unchecked_transaction()?;
    let (source, raw): (String, String) = tx
        .query_row(
            "SELECT n.source_id,h.structure FROM notes n JOIN history h ON h.note=n.id
         WHERE n.id=? AND n.revision=? AND h.revision=? AND n.title=h.title",
            [id, revision, version],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| Error::Conflict)?;
    check_edit_size(&tx, id, raw.len())?;
    let (doc, draft) = siyuan::parse(&raw)?;
    if doc != source {
        return Err(INVALID);
    }
    let removed = crate::blocks::removed_ids(&tx, id, &raw)?;
    let next = db.write_revision(id, revision, draft, Some(raw))?;
    crate::blocks::check_unlinked(&tx, id, &removed)?;
    tx.commit()?;
    Ok(next)
}

struct Input {
    root: File,
    dir: File,
    backup: Zeroizing<Vec<u8>>,
}

#[derive(PartialEq)]
struct Source {
    path: PathBuf,
    backup: Option<PathBuf>,
    id: String,
    identity: (u64, u64, u64, u64),
    files: paths::Entries,
    digest: [u8; 32],
}

impl Source {
    fn inspect(path: &Path, backup: Option<&Path>) -> Result<(Self, Input)> {
        let id = path
            .file_name()
            .and_then(|v| v.to_str())
            .filter(|s| super::valid(s))
            .ok_or(INVALID)?;
        let root = paths::directory(path.parent().ok_or(INVALID)?)?;
        let dir = paths::child(&root, id, true)?;
        let (a, b) = (root.metadata()?, dir.metadata()?);
        let identity = (a.dev(), a.ino(), b.dev(), b.ino());
        let files = paths::list(&dir)?;
        if files.len() > 20_000 {
            return Err(LARGE);
        }
        let (mut count, mut docs, mut all) = (0, 0u64, 0u64);
        for (name, stamp) in &files {
            let size = stamp.2;
            all = all.checked_add(size).ok_or(LARGE)?;
            if all > 32 << 30 {
                return Err(LARGE);
            }
            if !name.starts_with("assets/") && name.ends_with(".sy") {
                count += 1;
                let plain = size.checked_sub(35).ok_or(INVALID)?;
                docs += plain;
                if count > 500 || plain > DOC_LIMIT as u64 || docs > TOTAL_LIMIT as u64 {
                    return Err(LARGE);
                }
            } else if name.starts_with("storage/av/") && size > (16 << 20) + 35 {
                return Err(LARGE);
            }
        }
        let bytes = paths::read(
            match backup {
                Some(file) => paths::external(file)?,
                None => paths::open(&root, BACKUP)?,
            },
            SMALL,
        )?;
        let source = Self {
            path: path.into(),
            backup: backup.map(PathBuf::from),
            id: id.into(),
            identity,
            files,
            digest: Sha256::digest(&*bytes).into(),
        };
        Ok((
            source,
            Input {
                root,
                dir,
                backup: bytes,
            },
        ))
    }

    fn recheck(&self) -> Result<Input> {
        let (now, input) = Self::inspect(&self.path, self.backup.as_deref()).map_err(|_| STALE)?;
        if &now != self {
            return Err(STALE);
        }
        Ok(input)
    }
}

struct Editor {
    source: Source,
    db: Store,
    dirty: bool,
}

impl Editor {
    fn open(
        path: &Path,
        password: &str,
        backup: Option<&Path>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        check_cancel(cancel)?;
        let (source, input) = Source::inspect(path, backup)?;
        let (keys, _) = load(&input.dir, &source.id, password, &input.backup)?;
        let mut db = memory_store()?;
        let tx = db.0.transaction()?;
        tx.execute(
            "UPDATE main.books SET source_path=? WHERE id=1",
            [&source.id],
        )?;
        Transfer::new(&source.id, Mode::Unlock(&tx), keys)
            .cancellable(cancel)
            .run(&input.root, &input.dir, &source.files)?;
        source.recheck()?;
        check_sizes(&tx)?;
        check_cancel(cancel)?;
        tx.commit()?;
        Ok(Self {
            source,
            db,
            dirty: false,
        })
    }

    fn save(
        &self,
        output: &Path,
        password: &str,
        new_password: &str,
        cancel: &AtomicBool,
    ) -> Result<Report> {
        check_cancel(cancel)?;
        check_password(new_password)?;
        check_memory(&self.db.0)?;
        check_sizes(&self.db.0)?;
        let source = &self.source;
        let input = source.recheck()?;
        paths::publish(&input.root, output, |stage| {
            let (keys, conf) = load(&input.dir, &source.id, password, &input.backup)?;
            check_cancel(cancel)?;
            let fresh = seal_config(stage, &source.id, new_password, conf)?;
            let mode = Mode::Save(&self.db.0, stage, &fresh);
            let report = Transfer::new(&source.id, mode, keys)
                .cancellable(cancel)
                .run(&input.root, &input.dir, &source.files)?;
            source.recheck()?;
            check_cancel(cancel)?;
            Ok(report)
        })
    }
}

/// Single, private in-memory notebook editor. Authentication keys live only
/// inside unlock/save operations. Dropping or locking discards all edits.
/// The host must clear its own returned plaintext, lock on idle/suspend and
/// prevent process dumps, swap, web caches and logging of sensitive values.
pub struct Session(Option<Editor>);

impl Session {
    /// Optional, process-wide protection for a dedicated Linux worker.
    /// Call before requesting credentials. Cannot detach an existing tracer.
    pub fn disable_core_dumps() -> Result<()> {
        use rustix::process::{DumpableBehavior, set_dumpable_behavior};
        set_dumpable_behavior(DumpableBehavior::NotDumpable)
            .map_err(|_| Error::Invalid("无法禁用本进程的内存转储"))
    }

    /// Optional point-in-time check. Includes zram. The caller decides
    /// whether to proceed or warn. No system configuration is changed.
    pub fn swap_active() -> Result<bool> {
        const FAILED: Error = Error::Invalid("无法确认系统交换区状态");
        let swaps = std::fs::read_to_string("/proc/swaps").map_err(|_| FAILED)?;
        let mut lines = swaps.lines();
        if !lines
            .next()
            .is_some_and(|line| line.starts_with("Filename"))
        {
            return Err(FAILED);
        }
        Ok(lines.next().is_some())
    }

    /// Validate all supported objects before returning any document. Pass
    /// None for the native data/.siyuan/data-crypto-backup.json location.
    pub fn unlock(path: &Path, password: &str, backup: Option<&Path>) -> Result<Self> {
        Self::unlock_cancellable(path, password, backup, &NEVER)
    }

    /// Cancellation is cooperative, between authenticated objects and frames.
    pub fn unlock_cancellable(
        path: &Path,
        password: &str,
        backup: Option<&Path>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Ok(Self(Some(
            Editor::open(path, password, backup, cancel).map_err(redact)?,
        )))
    }

    fn editor(&self) -> Result<&Editor> {
        self.0.as_ref().ok_or(LOCKED)
    }
    pub fn is_locked(&self) -> bool {
        self.0.is_none()
    }
    pub fn is_dirty(&self) -> bool {
        self.0.as_ref().is_some_and(|s| s.dirty)
    }
    pub fn lock(&mut self) {
        self.0 = None;
    }

    pub fn tree(&self) -> Result<Vec<Entry>> {
        self.editor()?.db.tree(1).map_err(redact)
    }
    pub fn get(&self, id: i64) -> Result<Note> {
        self.editor()?.db.get(id).map_err(redact)
    }
    pub fn display_document(&self, id: i64, revision: i64) -> Result<Value> {
        self.editor()?
            .db
            .display_document(id, revision)
            .map_err(redact)
    }

    /// Only leaf text and paragraph/heading insertion. No deletion, title
    /// mutation, cross-notebook changes or attachment editing.
    pub fn edit(&mut self, id: i64, revision: i64, edits: Vec<Edit>) -> Result<i64> {
        let state = self.0.as_mut().ok_or(LOCKED)?;
        if edits.is_empty() || edits.len() > 128 {
            return Err(LARGE);
        }
        let mut budget = 1usize << 20;
        for edit in &edits {
            let text = match edit {
                Edit::Text { text, .. } | Edit::Insert { text, .. } => text,
                _ => return Err(Error::Invalid("临时会话只支持编辑文字和插入段落或标题块")),
            };
            budget = budget.checked_sub(text.len()).ok_or(LARGE)?;
        }
        let next = state
            .db
            .edit_with(id, revision, edits, false, |root, _| {
                let size = super::encode(root)?.len();
                check_edit_size(&state.db.0, id, size)
            })
            .map_err(redact)?
            .0;
        state.dirty = true;
        Ok(next)
    }

    pub fn history(&self, id: i64) -> Result<Vec<Version>> {
        self.editor()?.db.history(id).map_err(redact)
    }
    pub fn restore(&mut self, id: i64, revision: i64, version: i64) -> Result<i64> {
        let state = self.0.as_mut().ok_or(LOCKED)?;
        // The generic restore path may update a notebook document's title
        // source. Here all history is local to this editor and titles never
        // change. Restore the exact stored structure, even for a boxDoc.
        let next = restore(&state.db, id, revision, version).map_err(redact)?;
        state.dirty = true;
        Ok(next)
    }

    /// Re-authenticate a static source, re-encrypt under completely fresh
    /// keys and atomically publish a new data directory. A successful save
    /// closes the editor. On error, retry or explicitly discard with lock().
    pub fn save_as(&mut self, output: &Path, password: &str, new_password: &str) -> Result<Report> {
        self.save_as_cancellable(output, password, new_password, &NEVER)
    }

    /// A request arriving after the final pre-publication check cannot retract
    /// a copy. Trust the result of the operation, not the cancellation flag.
    pub fn save_as_cancellable(
        &mut self,
        output: &Path,
        password: &str,
        new_password: &str,
        cancel: &AtomicBool,
    ) -> Result<Report> {
        let report = self
            .editor()?
            .save(output, password, new_password, cancel)
            .map_err(redact)?;
        self.lock();
        Ok(report)
    }
}

#[cfg(test)]
mod tests;
