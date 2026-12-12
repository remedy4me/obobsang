//! Apply a validated subset in one SQLite transaction. Never touch the
//! immutable original, source-directory sync cursor or remote pointer.
use super::{
    Database, Error, Result, STALE, Store,
    files::{self, Batch, Incoming},
};
use crate::{Draft, blocks, local_sync, siyuan};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::{collections::HashSet, path::Path};

pub(super) const DRAFT: Error = Error::Invalid("请保存当前草稿并关闭其他编辑窗口后再试");
const BLOCKED: Error =
    Error::Invalid("仅支持已导入、已打开的同一本内普通文档，层级与文档 ID 必须可验证");
const DUPLICATE: Error = Error::Invalid("发现重复文档或块 ID，不能直接写回");
const UNDO: Error = Error::Invalid("工作空间已变化或撤销已失效，请从加密恢复点恢复到独立目录");

#[derive(Clone, Copy)]
struct Existing {
    id: i64,
    book: i64,
    parent: Option<i64>,
    position: i64,
    revision: i64,
}

fn workspace(db: &Connection, selected: i64) -> Result<i64> {
    db.query_row(
        "SELECT workspace FROM books WHERE id=? AND workspace IS NOT NULL",
        [selected],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(BLOCKED)
}

fn scope(db: &Connection, workspace: i64, path: &str, key: &str) -> Result<i64> {
    let (folder, _) = path.split_once('/').ok_or(BLOCKED)?;
    if path.rsplit('/').next().and_then(|n| n.strip_suffix(".sy")) != Some(key)
        || !crate::api::valid(key)
        || path.matches('/').count() > 129
        || db
            .prepare("SELECT 1 FROM main.books WHERE source_path=?")?
            .exists([key])?
    {
        return Err(BLOCKED);
    }
    db.query_row(
        "SELECT id FROM books WHERE workspace=? AND source_path=?",
        params![workspace, folder],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(BLOCKED)
}

// Always follow the live parent chain. source_path is an immutable pointer
// to the original file and must still be available after any number of moves.
fn parent(db: &Connection, book: i64, path: &str) -> Result<Option<i64>> {
    let (folder, rest) = path.split_once('/').ok_or(BLOCKED)?;
    let Some((prefix, _)) = rest.rsplit_once('/') else {
        return Ok(None);
    };
    let mut parent = None;
    let mut find = db.prepare_cached(
        "SELECT id FROM notes WHERE book=? AND source_id=? AND parent IS ?
        AND trash=0 AND source_path IS NOT NULL AND structure IS NOT NULL",
    )?;
    for key in prefix.split('/') {
        if key == folder || !crate::api::valid(key) {
            return Err(BLOCKED);
        }
        parent = Some(
            find.query_row(params![book, key, parent], |r| r.get::<_, i64>(0))
                .optional()?
                .ok_or(BLOCKED)?,
        );
    }
    Ok(parent)
}

fn existing(db: &Connection, workspace: i64, path: &str, key: &str) -> Result<Existing> {
    let book = scope(db, workspace, path, key)?;
    let parent = parent(db, book, path)?;
    let result = db
        .query_row(
            "SELECT id,revision,position FROM notes
         WHERE book=? AND trash=0 AND source_path IS NOT NULL AND source_id=?
         AND parent IS ? AND structure IS NOT NULL
         AND json_extract(ltrim(structure,char(65279)),'$.ID')=source_id",
            params![book, key, parent],
            |r| {
                Ok(Existing {
                    id: r.get(0)?,
                    revision: r.get(1)?,
                    position: r.get(2)?,
                    book,
                    parent,
                })
            },
        )
        .optional()?
        .ok_or(BLOCKED)?;
    if crate::notebook::document_book(db, result.id)?.is_some() {
        return Err(BLOCKED);
    }
    Ok(result)
}

fn target(db: &Connection, workspace: i64, file: &Incoming) -> Result<(i64, Option<Existing>)> {
    let book = scope(db, workspace, &file.path, &file.id)?;
    if file.add {
        if file.from.is_some()
            || siyuan::existing_document(db, &file.id)?.is_some()
            || db
                .prepare("SELECT 1 FROM main.notes WHERE book=? AND source_path=?")?
                .exists(params![book, file.path])?
        {
            return Err(DUPLICATE);
        }
        Ok((book, None))
    } else {
        let current = existing(
            db,
            workspace,
            file.from.as_deref().unwrap_or(&file.path),
            &file.id,
        )?;
        if current.book != book {
            return Err(BLOCKED);
        }
        Ok((book, Some(current)))
    }
}

pub(super) fn validate(store: &Store, selected: i64, batch: &Batch) -> Result<()> {
    let db = &store.0;
    let workspace = workspace(db, selected)?;
    let mut pending = HashSet::new();
    let mut blocks = HashSet::new();
    let mut stmt = db.prepare(
        "SELECT j.value,EXISTS(SELECT 1 FROM source_blocks s WHERE s.block=j.value AND (?2 IS NULL OR s.note<>?2))
        FROM json_tree(ltrim(?1,char(65279))) j WHERE j.key='ID' AND j.type='text' AND j.value<>''")?;
    for file in &batch.incoming {
        let (book, current) = target(db, workspace, file)?;
        let prefix = file.path.rsplit_once('/').ok_or(BLOCKED)?.0;
        if !pending.contains(&format!("{prefix}.sy")) {
            parent(db, book, &file.path)?;
        }
        pending.insert(file.path.clone());
        let mut rows = stmt.query(params![file.raw.as_str(), current.map(|n| n.id)])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            if row.get::<_, bool>(1)? || !crate::api::valid(&id) || !blocks.insert(id) {
                return Err(DUPLICATE);
            }
        }
    }
    for item in &batch.removed {
        existing(db, workspace, &item.path, &item.id)?;
    }
    Ok(())
}

pub(super) fn bound(store: &Store, database: &Database) -> Result<()> {
    if !store.0.is_autocommit()
        || store.0.path().map(Path::new) != Some(&database.profile.join("notes.sqlite"))
    {
        return Err(STALE);
    }
    Ok(())
}

enum Kind {
    Added,
    Trashed,
    Edited { text: bool, moved: Option<Existing> },
}
struct Change {
    id: i64,
    revision: i64,
    kind: Kind,
}
pub(super) struct Applied {
    changes: Vec<Change>,
    stamp: Option<i64>,
    workspace: i64,
    writer: u64,
    before: [u8; 32],
    structural: bool,
}
impl Applied {
    pub fn ids(&self) -> Vec<i64> {
        self.changes.iter().map(|c| c.id).collect()
    }
    pub fn into_undo(self, token: String, database: Database) -> Undo {
        Undo {
            applied: self,
            token,
            database,
        }
    }
}

fn trash(
    tx: &Transaction<'_>,
    id: i64,
    revision: i64,
    removed: &mut HashSet<String>,
) -> Result<()> {
    if crate::notebook::document_book(tx, id)?.is_some()
        || tx
            .prepare("SELECT 1 FROM main.notes WHERE parent=? AND trash=0")?
            .exists([id])?
    {
        return Err(Error::Invalid(
            "仍有子文档或目标为笔记本根文档，不能移入回收站",
        ));
    }
    removed.extend(blocks::removed_ids(tx, id, "{}")?);
    if tx.execute(
        "UPDATE main.notes SET trash=1,revision=revision+1,updated=unixepoch()
        WHERE id=? AND revision=? AND trash=0",
        params![id, revision],
    )? != 1
    {
        return Err(STALE);
    }
    Ok(())
}

pub(super) fn apply(
    store: &Store,
    database: &Database,
    batch: &Batch,
    generation: i64,
    checkpoint: impl Fn() -> Result<()>,
) -> Result<Applied> {
    apply_checked(store, database, batch, generation, false, checkpoint)
}

pub(super) fn apply_checked(
    store: &Store,
    database: &Database,
    batch: &Batch,
    generation: i64,
    always_verify: bool,
    checkpoint: impl Fn() -> Result<()>,
) -> Result<Applied> {
    bound(store, database)?;
    let mut tx = rusqlite::Transaction::new_unchecked(&store.0, TransactionBehavior::Immediate)?;
    if generation != database.version()? || batch.is_empty() {
        return Err(STALE);
    }
    validate(store, database.book, batch)?;
    let workspace = workspace(&tx, database.book)?;
    let structural = !batch.effects.is_empty() || always_verify;
    let mut changes = vec![];
    let mut removed = HashSet::new();
    // Collect every pre-move identity before the first parent changes.
    let targets = batch
        .incoming
        .iter()
        .map(|file| target(&tx, workspace, file))
        .collect::<Result<Vec<_>>>()?;
    let deleting = batch
        .removed
        .iter()
        .map(|file| existing(&tx, workspace, &file.path, &file.id))
        .collect::<Result<Vec<_>>>()?;
    for (file, (book, current)) in batch.incoming.iter().zip(targets) {
        let parent = parent(&tx, book, &file.path)?;
        if let Some(old) = current {
            let id = old.id;
            let mut revision = old.revision;
            let moved = if parent != old.parent {
                if file.from.is_none() {
                    return Err(BLOCKED);
                }
                Store::move_note_in(&tx, id, revision, parent, book)?;
                revision += 1;
                Some(old)
            } else {
                None
            };
            if file.modified {
                removed.extend(blocks::removed_ids(&tx, id, file.raw.as_str())?);
                let draft = Draft {
                    title: file.draft.title.clone(),
                    body: file.draft.body.clone(),
                };
                revision = store.write_revision(id, revision, draft, Some(file.raw.to_string()))?;
            }
            changes.push(Change {
                id,
                revision,
                kind: Kind::Edited {
                    text: file.modified,
                    moved,
                },
            });
        } else {
            tx.execute("INSERT INTO main.notes(book,title,body,source_id,source,parent,position,source_path)
                VALUES(?,?,?,?,?,?,?,?)",params![book,file.draft.title,file.draft.body,file.id,file.raw.as_str(),parent,i64::MAX,file.path])?;
            let id = tx.last_insert_rowid();
            tx.execute("INSERT INTO sync_additions(note) VALUES(?)", [id])?;
            changes.push(Change {
                id,
                revision: 1,
                kind: Kind::Added,
            });
        }
    }
    // Children move out or enter trash before their former parent.
    for old in deleting {
        trash(&tx, old.id, old.revision, &mut removed)?;
        changes.push(Change {
            id: old.id,
            revision: old.revision + 1,
            kind: Kind::Trashed,
        });
    }
    local_sync::links::check(&tx, workspace, &removed)?;
    for change in &changes {
        if matches!(change.kind, Kind::Trashed) {
            continue;
        }
        let missing = tx.prepare_cached(
            "SELECT 1 FROM source_refs r WHERE r.note=? AND NOT EXISTS(
             SELECT 1 FROM source_blocks s JOIN main.notes target ON target.id=s.note
             JOIN main.books b ON b.id=target.book WHERE s.block=r.target AND target.trash=0 AND b.workspace=?) LIMIT 1")?
            .exists(params![change.id,workspace])?;
        if missing {
            return Err(Error::Invalid("写回会留下失效引用，已回滚"));
        }
    }
    if structural {
        files::verify_export(&mut tx, store, database.book, batch.after, &checkpoint)?;
        // A subtree may also have hidden children, attachment overlays or
        // depth limits. Exercise the inverse transaction before publishing.
        tx.execute_batch("SAVEPOINT test_restore")?;
        restore(store, &tx, &changes, workspace)?;
        files::verify_export(&mut tx, store, database.book, batch.before, &checkpoint)?;
        tx.execute_batch("ROLLBACK TO test_restore; RELEASE test_restore")?;
    }
    checkpoint()?;
    if generation != database.version()? {
        return Err(STALE);
    }
    tx.commit()?;
    Ok(Applied {
        changes,
        stamp: database.version().ok(),
        workspace,
        writer: store.0.total_changes(),
        before: batch.before,
        structural,
    })
}

pub(super) struct Undo {
    applied: Applied,
    token: String,
    database: Database,
}

fn restore(store: &Store, tx: &Transaction<'_>, changes: &[Change], workspace: i64) -> Result<()> {
    let mut removed = HashSet::new();
    for change in changes.iter().rev() {
        let id = change.id;
        match change.kind {
            Kind::Added => trash(tx, id, change.revision, &mut removed)?,
            Kind::Trashed => {
                if tx.execute(
                    "UPDATE main.notes SET trash=0,revision=revision+1,updated=unixepoch()
                        WHERE id=? AND revision=? AND trash=1",
                    params![id, change.revision],
                )? != 1
                {
                    return Err(UNDO);
                }
            }
            Kind::Edited { text, moved } => {
                let mut revision = change.revision;
                if text {
                    let (draft, raw) = tx.query_row(
                        "SELECT title,body,structure FROM history WHERE note=? AND revision=?",
                        params![id, revision - 1],
                        |r| {
                            Ok((
                                Draft {
                                    title: r.get(0)?,
                                    body: r.get(1)?,
                                },
                                r.get::<_, String>(2)?,
                            ))
                        },
                    )?;
                    removed.extend(blocks::removed_ids(tx, id, &raw)?);
                    revision = store.write_revision(id, revision, draft, Some(raw))?;
                }
                if let Some(old) = moved {
                    Store::move_note_in(tx, id, revision, old.parent, old.book)?;
                    if tx.execute(
                        "UPDATE main.notes SET position=? WHERE id=? AND revision=?",
                        params![old.position, id, revision + 1],
                    )? != 1
                    {
                        return Err(UNDO);
                    }
                }
            }
        }
    }
    local_sync::links::check(tx, workspace, &removed)
}

impl Undo {
    pub fn run(&self, token: &str, store: &Store, ready: impl Fn() -> bool) -> Result<Vec<i64>> {
        if token != self.token || !ready() {
            return Err(UNDO);
        }
        bound(store, &self.database)?;
        let mut tx =
            rusqlite::Transaction::new_unchecked(&store.0, TransactionBehavior::Immediate)?;
        let batch = &self.applied;
        if Some(self.database.version()?) != batch.stamp || batch.writer != store.0.total_changes()
        {
            return Err(UNDO);
        }
        restore(store, &tx, &batch.changes, batch.workspace)?;
        let checkpoint = || ready().then_some(()).ok_or(DRAFT);
        if batch.structural {
            files::verify_export(
                &mut tx,
                store,
                self.database.book,
                batch.before,
                &checkpoint,
            )?;
        }
        checkpoint()?;
        if Some(self.database.version()?) != batch.stamp {
            return Err(UNDO);
        }
        tx.commit()?;
        Ok(batch.ids())
    }
}
