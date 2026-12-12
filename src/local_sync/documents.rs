//! Construct the set of operations allowed for a single preview. The original
//! path remains immutable even when a user moves a local subtree.
use super::{Action, Change, Hash, Preview, Scan, Update, depends_on_resources, field};
use crate::{Error, Result};
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};

#[path = "paths.rs"]
mod paths;

struct Existing {
    title: String,
    id: i64,
    revision: i64,
    path: String,
    book: i64,
    parent: Option<i64>,
    trash: bool,
    local: bool,
    baseline: Hash,
}

pub(super) enum Parent {
    Existing(i64),
    Pending(String),
}

pub(super) enum Target {
    Add {
        key: String,
        book: i64,
        parent: Option<Parent>,
        position: i64,
    },
    Move {
        id: i64,
        revision: i64,
        book: i64,
        parent: Option<i64>,
        branch: Vec<(i64, String)>,
        changed: bool,
    },
    Recycle {
        id: i64,
        revision: i64,
    },
    Replace {
        id: i64,
        revision: i64,
        local: bool,
    },
}

pub(super) struct Job {
    pub name: String,
    pub update: Option<Update>,
    pub target: Target,
}

impl Job {
    pub fn accepts(&self, action: Action) -> bool {
        matches!(
            (&self.target, action),
            (Target::Add { .. }, Action::Add)
                | (Target::Move { .. }, Action::Move)
                | (Target::Recycle { .. }, Action::Recycle)
                | (Target::Replace { local: false, .. }, Action::Update)
                | (
                    Target::Replace { local: true, .. },
                    Action::KeepLocal | Action::UseSource
                )
        )
    }
}

fn existing(
    db: &Connection,
    workspace: i64,
    hash: &mut Sha256,
) -> Result<BTreeMap<String, Existing>> {
    let mut stmt=db.prepare(
        "SELECT n.id,n.source_id,coalesce(p.path,n.source_path),n.revision,n.trash,
                CASE WHEN h.note IS NULL THEN n.source END,h.digest,coalesce(h.revision,1),n.book,n.parent,
                CASE WHEN EXISTS(SELECT 1 FROM book_flags f WHERE f.book=n.book AND (f.closed OR f.trashed))
                  THEN '' ELSE n.title END
         FROM main.notes n JOIN main.books b ON b.id=n.book LEFT JOIN sync_heads h ON h.note=n.id
         LEFT JOIN sync_paths p ON p.note=n.id
         WHERE b.workspace=? ORDER BY n.id")?;
    let mut rows = stmt.query([workspace])?;
    let mut notes = BTreeMap::new();
    while let Some(row) = rows.next()? {
        // Local notes can add children or references to a pending removal.
        // Hash their identity and version, never treat them as source files.
        if matches!(row.get_ref(2)?, rusqlite::types::ValueRef::Null) {
            field(hash, b"local-note");
            hash.update(row.get::<_, i64>(0)?.to_le_bytes());
            hash.update(row.get::<_, i64>(3)?.to_le_bytes());
            continue;
        }
        let key: String = row.get(1)?;
        let baseline = match row.get::<_, Option<Hash>>(6)? {
            Some(digest) => digest,
            None => Sha256::digest(
                row.get_ref(5)?
                    .as_str()
                    .map_err(|_| Error::Invalid("文档原文无效"))?
                    .as_bytes(),
            )
            .into(),
        };
        let revision = row.get(3)?;
        let state = Existing {
            title: row.get(10)?,
            id: row.get(0)?,
            path: row.get(2)?,
            revision,
            trash: row.get(4)?,
            local: row.get::<_, i64>(7)? != revision,
            book: row.get(8)?,
            parent: row.get(9)?,
            baseline,
        };
        field(hash, key.as_bytes());
        field(hash, state.path.as_bytes());
        hash.update(state.id.to_le_bytes());
        hash.update(state.revision.to_le_bytes());
        hash.update(state.book.to_le_bytes());
        hash.update(state.parent.unwrap_or_default().to_le_bytes());
        hash.update(state.baseline);
        hash.update([state.local as u8, state.trash as u8]);
        notes.insert(key, state);
    }
    Ok(notes)
}

struct Candidate {
    job: Job,
    title: String,
    blocked: Option<&'static str>,
}

// Match exactly the IDs indexed by the SQLite triggers, including nested
// blocks. Track only digests for this batch, never whole documents.
#[derive(Default)]
struct Ids {
    owners: HashMap<Hash, usize>,
    ambiguous: HashSet<usize>,
}
impl Ids {
    fn register(
        &mut self,
        db: &Connection,
        workspace: i64,
        raw: &str,
        index: usize,
        owner: Option<i64>,
    ) -> Result<()> {
        let mut stmt=db.prepare_cached(
            "SELECT j.value,EXISTS(
                SELECT 1 FROM source_blocks s JOIN main.notes n ON s.note=n.id JOIN main.books b ON b.id=n.book
                WHERE s.block=j.value AND b.workspace=?2 AND (?3 IS NULL OR s.note<>?3)
             ) FROM json_tree(ltrim(?1,char(65279))) j WHERE j.key='ID' AND j.type='text' AND j.value<>''")?;
        let mut rows = stmt.query(params![raw, workspace, owner])?;
        while let Some(row) = rows.next()? {
            if row.get::<_, bool>(1)? {
                self.ambiguous.insert(index);
            }
            let id = row
                .get_ref(0)?
                .as_str()
                .map_err(|_| Error::Invalid("块 ID 无效"))?;
            let key = Sha256::digest(id.as_bytes()).into();
            if let Some(other) = self.owners.insert(key, index) {
                self.ambiguous.extend([index, other]);
            }
        }
        Ok(())
    }
}

pub(super) fn collect(
    db: &Connection,
    workspace: i64,
    books: &BTreeMap<String, i64>,
    source: Scan,
    affected: bool,
    hash: &mut Sha256,
    preview: &mut Preview,
) -> Result<(Vec<Job>, bool, HashSet<Hash>)> {
    let mut originals = existing(db, workspace, hash)?;
    let mut paths = paths::inspect(db, workspace, books, &originals, &source, affected)?;
    let mut changes = Vec::new();
    let mut ids = Ids::default();
    let mut malformed = false;
    let mut docs = source.docs.into_iter().collect::<Vec<_>>();
    // A parent file sorts after its directory on some filesystems. Make
    // depth a primary key so both planning and insertion see ancestors first.
    docs.sort_by_cached_key(|(_, (name, _))| name.matches('/').count());
    let mut matching = true;
    let mut placed: HashMap<String, Option<i64>> = HashMap::new();
    for (key, (name, digest)) in docs {
        let previous = originals.remove(&key);
        matching &= previous
            .as_ref()
            .is_some_and(|p| p.path == name && p.baseline == digest);
        let (folder, _) = name
            .rsplit_once('/')
            .ok_or(Error::Invalid("文档缺少所属笔记本"))?;
        let notebook = folder.split('/').next().unwrap_or_default();
        let notebook_document = folder == notebook && key == notebook;
        let book = books.get(notebook).copied();
        let parent_name = folder.contains('/').then(|| format!("{folder}.sy"));
        let parent = parent_name
            .as_ref()
            .and_then(|path| placed.get(path).copied());
        let in_tree = book.is_some() && (parent_name.is_none() || parent.is_some());
        let existing_id = previous.as_ref().map(|p| p.id);
        let target = if let Some(old) = &previous {
            if old.path != name {
                let route = paths.moves.remove(&old.id).ok_or(super::STALE)?;
                match route {
                    Ok(branch) if in_tree && parent != Some(None) => Target::Move {
                        id: old.id,
                        revision: old.revision,
                        book: old.book,
                        parent: parent.flatten(),
                        branch,
                        changed: old.baseline != digest,
                    },
                    route => {
                        let reason = route
                            .err()
                            .unwrap_or("目标父文档暂不可用，请先新增或处理其位置");
                        preview.add(
                            "moved",
                            old.path.clone(),
                            &format!("移至 {name} · {reason}"),
                        );
                        continue;
                    }
                }
            } else {
                let aligned = in_tree
                    && !old.trash
                    && book == Some(old.book)
                    && parent != Some(None)
                    && old.parent == parent.flatten();
                if aligned {
                    placed.insert(name.clone(), Some(old.id));
                }
                if digest == old.baseline {
                    if old.local || !aligned {
                        preview.add("local", name, "保留本地修改");
                    } else {
                        preview.unchanged += 1;
                    }
                    continue;
                }
                if !aligned {
                    preview.add("conflict", name, "本地文档或祖先已移动、缺失或在回收站");
                    continue;
                }
                Target::Replace {
                    id: old.id,
                    revision: old.revision,
                    local: old.local,
                }
            }
        } else {
            let Some(book) = book.filter(|_| in_tree) else {
                preview.add("added", name, "笔记本未导入或父文档已移动、缺失或在回收站");
                continue;
            };
            if key.is_empty()
                || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                || db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM main.notes WHERE source_id=?)",
                    [&key],
                    |r| r.get::<_, bool>(0),
                )?
            {
                malformed = true;
                preview.add("added", name, "文档 ID 无效或已存在");
                continue;
            }
            let parent = parent_name.map(|path| match parent.flatten() {
                Some(id) => Parent::Existing(id),
                None => Parent::Pending(path),
            });
            let position = source
                .positions
                .get(&format!("{notebook}/{key}"))
                .copied()
                .unwrap_or(i64::MAX);
            Target::Add {
                key,
                book,
                parent,
                position,
            }
        };
        let update = Update {
            path: source.base.join(&name),
            hash: digest,
        };
        let bytes = update.read()?;
        let (raw, draft) = match update.parse(bytes) {
            Ok(doc) => doc,
            Err(Error::Invalid(reason)) if existing_id.is_none() => {
                malformed = true;
                preview.add("added", name, reason);
                continue;
            }
            Err(e) => return Err(e),
        };
        let local_assets = if let Some(id) = existing_id {
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM attachments WHERE note=?)",
                [id],
                |r| r.get::<_, bool>(0),
            )?
        } else {
            false
        };
        ids.register(db, workspace, &raw, changes.len(), existing_id)?;
        // Sync pulls document files, never notebook configurations. A title
        // change must not rename only one side. Still allow body-only changes
        // when import gave the notebook a suffix to avoid a name collision.
        let (title_conflict, lost_hidden) = if notebook_document {
            db.query_row(
                "SELECT b.name<>?1 AND n.title IS NOT ?2,
                        json_extract(ltrim(n.structure,char(65279)),'$.Properties.custom-hidden') IS 'true'
                        AND json_extract(?3,'$.Properties.custom-hidden') IS NOT 'true'
                 FROM books b LEFT JOIN notes n ON n.id=?4 WHERE b.id=?5",
                params![crate::notebook::project_name(&draft.title), draft.title,
                        raw.trim_start_matches('\u{feff}'), existing_id, book],
                |r| Ok((r.get::<_,bool>(0)?,r.get::<_,bool>(1)?)),
            )?
        } else {
            (false, false)
        };
        let blocked = if lost_hidden {
            Some("笔记本文档的隐藏标记缺失，无法安全更新")
        } else if title_conflict {
            Some("笔记本文档标题与本地笔记本名不一致，请先处理改名")
        } else if (affected || local_assets) && depends_on_resources(&raw)? {
            Some("文档可能依赖已变化的资源")
        } else {
            None
        };
        if existing_id.is_none() && blocked.is_none() {
            placed.insert(name.clone(), None);
        }
        let mut title = draft.title;
        let mut display = name.clone();
        if let Some(Existing {
            path: old_path,
            title: old_title,
            ..
        }) = previous
        {
            if title != old_title {
                title = format!("改名「{old_title}」→「{title}」");
            }
            if let Target::Move {
                branch, changed, ..
            } = &target
            {
                display = old_path;
                let contents = if *changed {
                    "，同时采用源内容"
                } else {
                    ""
                };
                title = format!("{title} · 移至 {name}（共 {} 篇{contents}）", branch.len());
            }
        }
        changes.push(Candidate {
            job: Job {
                name: display,
                target,
                update: Some(update),
            },
            title,
            blocked,
        });
    }
    matching &= originals.is_empty();
    let mut jobs = Vec::new();
    let unavailable = super::links::indirect(
        db,
        workspace,
        originals
            .values()
            .map(|old| old.id)
            .filter(|id| !paths.blocked.contains_key(id)),
    )?;
    for id in unavailable {
        paths.blocked.insert(id, "文档可能被链接、闪卡或数据库引用");
    }
    for (_, old) in originals {
        if malformed {
            paths
                .blocked
                .entry(old.id)
                .or_insert("存在无法识别的来源文档，暂不能判断删除");
        }
        if let Some(reason) = paths.blocked.get(&old.id) {
            preview.add("missing", old.path, &format!("{} · {reason}", old.title));
            continue;
        }
        preview.changes.push(Change {
            kind: "missing",
            path: old.path.clone(),
            selectable: true,
            parent: None,
            detail: format!("{} · 源目录中缺失，可移入本地回收站", old.title),
        });
        jobs.push(Job {
            name: old.path,
            update: None,
            target: Target::Recycle {
                id: old.id,
                revision: old.revision,
            },
        });
    }
    let mut available = HashSet::new();
    for (index, change) in changes.into_iter().enumerate() {
        let Candidate {
            job,
            title,
            mut blocked,
        } = change;
        if ids.ambiguous.contains(&index) {
            blocked = Some("文档或块 ID 重复，无法安全更新");
        }
        let (kind, parent) = match &job.target {
            Target::Move { .. } => ("moved", None),
            Target::Recycle { .. } => unreachable!(),
            Target::Replace { local, .. } => (
                if *local || blocked.is_some() {
                    "conflict"
                } else {
                    "update"
                },
                None,
            ),
            Target::Add { parent, .. } => {
                let dependency = if let Some(Parent::Pending(path)) = parent {
                    if !available.contains(path) {
                        blocked = Some("新增父文档无法导入");
                    }
                    Some(path.clone())
                } else {
                    None
                };
                if blocked.is_none() {
                    available.insert(job.name.clone());
                }
                ("added", dependency)
            }
        };
        preview.changes.push(Change {
            kind,
            path: job.name.clone(),
            selectable: blocked.is_none(),
            parent,
            detail: if let Some(reason) = blocked {
                if kind == "moved" {
                    format!("{title} · {reason}")
                } else {
                    reason.to_owned()
                }
            } else {
                title
            },
        });
        if blocked.is_none() {
            if kind == "update" {
                preview.ready += 1;
            }
            jobs.push(job);
        }
    }
    Ok((jobs, matching, ids.owners.into_keys().collect()))
}
