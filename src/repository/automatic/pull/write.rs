//! Apply a validated subset in one SQLite transaction. Never touch the
//! immutable original, source-directory sync cursor or remote pointer.
use super::{Database, Error, Result, STALE, Store, files::Incoming};
use crate::{Draft, blocks, local_sync, siyuan};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{collections::HashSet, path::Path};

pub(super) const DRAFT: Error = Error::Invalid("请保存当前草稿并关闭其他编辑窗口后再试");
const BLOCKED: Error =
    Error::Invalid("仅支持已导入且打开的笔记本中的普通原生文档，路径和 ID 必须一致");
const DUPLICATE: Error = Error::Invalid("发现重复文档或块 ID，不能直接写回");
const UNDO: Error = Error::Invalid("工作空间已变化或撤销已失效，请从加密恢复点恢复到独立目录");

#[derive(Clone, Copy)]
struct Target {
    book: i64,
    parent: Option<i64>,
    existing: Option<(i64, i64)>,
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

fn target(
    db: &Connection,
    workspace: i64,
    file: &Incoming,
    pending: &HashSet<String>,
) -> Result<Target> {
    let (folder, suffix) = file.path.split_once('/').ok_or(BLOCKED)?;
    let book = db
        .query_row(
            "SELECT id FROM books WHERE workspace=? AND source_path=?",
            params![workspace, folder],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(BLOCKED)?;
    if file.id == folder
        || db
            .prepare("SELECT 1 FROM main.books WHERE source_path=?")?
            .exists([&file.id])?
    {
        return Err(BLOCKED);
    }
    let parent = if let Some((p, _)) = suffix.rsplit_once('/') {
        let path = format!("{folder}/{p}.sy");
        if pending.contains(&path) {
            None
        } else {
            Some(db.query_row("SELECT id FROM notes WHERE book=? AND trash=0 AND source_path=? AND source_id=?",
                params![book,path,p.rsplit('/').next().ok_or(BLOCKED)?],|r|r.get::<_,i64>(0)).optional()?.ok_or(BLOCKED)?)
        }
    } else {
        None
    };
    let existing = if file.add {
        if siyuan::existing_document(db, &file.id)?.is_some()
            || db
                .prepare("SELECT 1 FROM main.notes WHERE book=? AND source_path=?")?
                .exists(params![book, file.path])?
        {
            return Err(DUPLICATE);
        }
        None
    } else {
        let current=db.query_row(
            "SELECT id,revision FROM notes WHERE book=? AND trash=0 AND source_path=? AND source_id=?
             AND parent IS ? AND structure IS NOT NULL",params![book,file.path,file.id,parent],
            |r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or(BLOCKED)?;
        Some(current)
    };
    Ok(Target {
        book,
        parent,
        existing,
    })
}

pub(super) fn validate(store: &Store, selected: i64, batch: &[Incoming]) -> Result<()> {
    let db = &store.0;
    let workspace = workspace(db, selected)?;
    let mut pending = HashSet::new();
    let mut blocks = HashSet::new();
    let mut stmt=db.prepare(
        "SELECT j.value, EXISTS(SELECT 1 FROM source_blocks s
         WHERE s.block=j.value AND (?2 IS NULL OR s.note<>?2))
         FROM json_tree(ltrim(?1,char(65279))) j WHERE j.key='ID' AND j.type='text' AND j.value<>''")?;
    for file in batch {
        let t = target(db, workspace, file, &pending)?;
        let mut rows = stmt.query(params![file.raw.as_str(), t.existing.map(|x| x.0)])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            if row.get::<_, bool>(1)? || !crate::api::valid(&id) || !blocks.insert(id) {
                return Err(DUPLICATE);
            }
        }
        if file.add {
            pending.insert(file.path.clone());
        }
    }
    Ok(())
}

fn bound(store: &Store, database: &Database) -> Result<()> {
    if !store.0.is_autocommit()
        || store.0.path().map(Path::new) != Some(&database.profile.join("notes.sqlite"))
    {
        return Err(STALE);
    }
    Ok(())
}

struct Change {
    id: i64,
    revision: i64,
    added: bool,
}
pub(super) struct Applied {
    changes: Vec<Change>,
    stamp: Option<i64>,
    workspace: i64,
    writer: u64,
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

pub(super) fn apply(
    store: &Store,
    database: &Database,
    batch: &[Incoming],
    generation: i64,
    before_commit: impl FnOnce() -> Result<()>,
) -> Result<Applied> {
    bound(store, database)?;
    let tx = rusqlite::Transaction::new_unchecked(&store.0, TransactionBehavior::Immediate)?;
    if generation != database.version()? || batch.is_empty() {
        return Err(STALE);
    }
    validate(store, database.book, batch)?;
    let workspace = workspace(&tx, database.book)?;
    let mut changes = vec![];
    let mut removed = HashSet::new();
    for file in batch {
        let t = target(&tx, workspace, file, &HashSet::new())?;
        let (id, revision) = if let Some((id, rev)) = t.existing {
            removed.extend(blocks::removed_ids(&tx, id, file.raw.as_str())?);
            let draft = Draft {
                title: file.draft.title.clone(),
                body: file.draft.body.clone(),
            };
            (
                id,
                store.write_revision(id, rev, draft, Some(file.raw.to_string()))?,
            )
        } else {
            tx.execute("INSERT INTO main.notes(book,title,body,source_id,source,parent,position,source_path)
                VALUES(?,?,?,?,?,?,?,?)",params![t.book,file.draft.title,file.draft.body,file.id,file.raw.as_str(),t.parent,i64::MAX,file.path])?;
            let id = tx.last_insert_rowid();
            tx.execute("INSERT INTO sync_additions(note) VALUES(?)", [id])?;
            (id, 1)
        };
        changes.push(Change {
            id,
            revision,
            added: file.add,
        });
    }
    local_sync::links::check(&tx, workspace, &removed)?;
    for change in &changes {
        let missing=tx.prepare_cached(
            "SELECT 1 FROM source_refs r WHERE r.note=? AND NOT EXISTS(
             SELECT 1 FROM source_blocks s JOIN main.notes target ON target.id=s.note
             JOIN main.books b ON b.id=target.book WHERE s.block=r.target AND target.trash=0 AND b.workspace=?) LIMIT 1")?
            .exists(params![change.id,workspace])?;
        if missing {
            return Err(Error::Invalid("写回会留下失效引用，已回滚"));
        }
    }
    before_commit()?;
    tx.commit()?;
    Ok(Applied {
        changes,
        stamp: database.version().ok(),
        workspace,
        writer: store.0.total_changes(),
    })
}

pub(super) struct Undo {
    applied: Applied,
    token: String,
    database: Database,
}

impl Undo {
    pub fn run(&self, token: &str, store: &Store, ready: impl Fn() -> bool) -> Result<Vec<i64>> {
        if token != self.token || !ready() {
            return Err(UNDO);
        }
        bound(store, &self.database)?;
        let tx = rusqlite::Transaction::new_unchecked(&store.0, TransactionBehavior::Immediate)?;
        let batch = &self.applied;
        if Some(self.database.version()?) != batch.stamp || batch.writer != store.0.total_changes()
        {
            return Err(UNDO);
        }
        let mut removed = HashSet::new();
        for change in batch.changes.iter().rev() {
            let id = change.id;
            if change.added {
                if tx
                    .prepare("SELECT 1 FROM main.notes WHERE parent=? AND trash=0")?
                    .exists([id])?
                {
                    return Err(UNDO);
                }
                removed.extend(blocks::removed_ids(&tx, id, "{}")?);
                if tx.execute(
                    "UPDATE main.notes SET trash=1,revision=revision+1,updated=unixepoch()
                    WHERE id=? AND revision=? AND trash=0",
                    params![id, change.revision],
                )? != 1
                {
                    return Err(UNDO);
                }
            } else {
                let (draft, raw) = tx.query_row(
                    "SELECT title,body,structure FROM history WHERE note=? AND revision=?",
                    params![id, change.revision - 1],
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
                removed.extend(blocks::removed_ids(&tx, id, &raw)?);
                store.write_revision(id, change.revision, draft, Some(raw))?;
            }
        }
        local_sync::links::check(&tx, batch.workspace, &removed)?;
        if !ready() {
            return Err(DRAFT);
        }
        tx.commit()?;
        Ok(batch.ids())
    }
}
