//! Construct the set of operations allowed for a single preview. The original
//! path remains immutable even when a user moves a local subtree.
use super::{Action, Change, Hash, Preview, Scan, Update, depends_on_resources, field};
use crate::{Error, Result};
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};

struct Existing {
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
    Replace {
        id: i64,
        revision: i64,
        local: bool,
    },
}

pub(super) struct Job {
    pub name: String,
    pub update: Update,
    pub target: Target,
}

impl Job {
    pub fn accepts(&self, action: Action) -> bool {
        matches!(
            (&self.target, action),
            (Target::Add { .. }, Action::Add)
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
        "SELECT n.id,n.source_id,n.source_path,n.revision,n.trash,n.source,h.digest,coalesce(h.revision,1),n.book,n.parent
         FROM main.notes n JOIN main.books b ON b.id=n.book LEFT JOIN sync_heads h ON h.note=n.id
         WHERE b.workspace=? AND (n.source_path IS NOT NULL OR EXISTS(
             SELECT 1 FROM source_blocks WHERE block=b.source_path AND note=n.id
         )) ORDER BY n.id")?;
    let mut rows = stmt.query([workspace])?;
    let mut notes = BTreeMap::new();
    while let Some(row) = rows.next()? {
        // A generated notebook root may reuse an existing boxDoc.json, so
        // creation need not bump a metadata revision. It still reserves the
        // ID and invalidates the preview, but has no imported file to match.
        if matches!(row.get_ref(2)?, rusqlite::types::ValueRef::Null) {
            field(hash, b"local-notebook-document");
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
    let mut changes = Vec::new();
    let mut ids = Ids::default();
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
        let target = if let Some(old) = previous {
            if old.path != name {
                preview.add("moved", old.path, &name);
                continue;
            }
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
        changes.push(Candidate {
            job: Job {
                name,
                target,
                update,
            },
            title: draft.title,
            blocked,
        });
    }
    matching &= originals.is_empty();
    for (_, old) in originals {
        preview.add("missing", old.path, "源文档缺失，本地保留");
    }

    let mut jobs = Vec::new();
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
            detail: blocked.map(String::from).unwrap_or(title),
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
