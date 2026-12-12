//! Manage native tags in the active local copies. Never edit the imported source.
use crate::{Error, Result, Store, blocks, organize::Marker, siyuan};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fmt::Write};

pub(crate) fn collect(
    node: &Value,
    owner: &str,
    visit: &mut impl FnMut(&str, String) -> Result<()>,
) -> Result<()> {
    if mutate::skip(node) {
        return Ok(());
    }
    let block = if crate::blocks::is_block(node) {
        node["ID"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(owner)
    } else {
        owner
    };
    let mut record = |value: &str| -> Result<()> {
        let label = mutate::decoded(value);
        if !label.is_empty() {
            visit(block, label)?;
        }
        Ok(())
    };
    if node["Type"] == "NodeDocument" {
        if let Some(list) = node["Properties"]["tags"].as_str() {
            list.split(',').try_for_each(record)?;
        }
    } else if node["Type"] == "NodeTextMark"
        && node["TextMarkType"]
            .as_str()
            .is_some_and(|t| t.split_whitespace().any(|t| t == "tag"))
        && let Some(raw) = node["TextMarkTextContent"].as_str()
    {
        record(raw)?;
    }
    if let Some(children) = node["Children"].as_array() {
        for child in children {
            collect(child, block, visit)?;
        }
    }
    Ok(())
}

// The final predicate includes escaped JSON keys in documents written by other tools.
const CANDIDATES: &str = r"SELECT id,title,structure,book,revision,
    coalesce((SELECT workspace FROM books WHERE id=notes.book),-book) FROM notes
    WHERE (?1 IS NULL OR book=?1) AND trash=0 AND structure IS NOT NULL
    AND (instr(structure,'TextMarkType') OR instr(structure,'tags') OR instr(structure,'\u'))
    ORDER BY id DESC";

pub(crate) fn document_matches(root: &Value, tag: &str) -> bool {
    !tag.is_empty()
        && root["Properties"]["tags"].as_str().is_some_and(|list| {
            list.split(',').any(|v| {
                let label = mutate::decoded(v).to_ascii_lowercase();
                label == tag || label.strip_prefix(tag).is_some_and(|s| s.starts_with('/'))
            })
        })
}

fn tree(raw: &str) -> Result<Value> {
    serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|_| Error::Invalid("笔记结构无效"))
}

// The API counts duplicates directly in its tree, while the location browser
// needs every occurrence. Both readers release each document after visiting it.
pub(crate) fn documents(
    db: &Connection,
    book: Option<i64>,
    mut visit: impl FnMut(i64, &str, i64, &Value) -> Result<()>,
) -> Result<()> {
    let mut stmt = db.prepare_cached(CANDIDATES)?;
    let mut rows = stmt.query([book])?;
    while let Some(row) = rows.next()? {
        let note = row.get(0)?;
        let title: String = row.get(1)?;
        let root = tree(
            row.get_ref(2)?
                .as_str()
                .map_err(|_| Error::Invalid("笔记结构无效"))?,
        )?;
        visit(note, &title, row.get(5)?, &root)?;
    }
    Ok(())
}

pub(crate) fn markers(db: &Connection, book: Option<i64>) -> Result<Vec<Marker>> {
    let mut markers = Vec::new();
    let mut remaining = siyuan::MAX_DOCUMENT_BYTES;
    documents(db, book, |note, title, _, root| {
        collect(root, "", &mut |block, label| {
            remaining = remaining
                .checked_sub(96 + title.len() + block.len() + label.len())
                .ok_or(Error::Invalid("标签位置过多，请选择单个笔记本后重试"))?;
            markers.push(Marker {
                note,
                title: title.to_owned(),
                block: block.to_owned(),
                label,
            });
            Ok(())
        })
    })?;
    markers.sort_by(|a, b| a.label.cmp(&b.label));
    Ok(markers)
}

mod mutate;
pub(crate) mod order;
pub(crate) mod order_file;
pub use order::TagOrder;

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TagChange {
    Rename { old: String, new: String },
    Remove { labels: Vec<String> },
}

pub(crate) fn valid(label: &str) -> bool {
    label.len() <= 1024
        && !label.contains(['#', ','])
        && !label.ends_with('\u{200d}')
        && !label.chars().any(char::is_control)
        && label
            .split('/')
            .all(|part| !part.is_empty() && part.trim() == part)
}

impl TagChange {
    fn validate(&self) -> Result<()> {
        match self {
            Self::Rename { old, new } if valid(old) && valid(new) && old != new => Ok(()),
            Self::Remove { labels }
                if (1..=500).contains(&labels.len())
                    && labels.iter().all(|s| valid(s))
                    && labels.iter().collect::<HashSet<_>>().len() == labels.len() =>
            {
                Ok(())
            }
            _ => Err(Error::Invalid(
                "请检查标签名、层级和重复项。每次最多移除 500 个标签",
            )),
        }
    }
    pub(crate) fn replacement(&self, label: &str) -> Option<String> {
        match self {
            Self::Rename { old, new } => label
                .strip_prefix(old)
                .filter(|suffix| suffix.is_empty() || suffix.starts_with('/'))
                .map(|suffix| format!("{new}{suffix}")),
            Self::Remove { labels } => labels.iter().any(|s| s == label).then(String::new),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct TagNote {
    pub id: i64,
    pub book: i64,
    pub title: String,
    pub revision: i64,
    pub count: usize,
}
#[derive(Debug, Serialize)]
pub struct TagPreview {
    pub token: String,
    pub notes: Vec<TagNote>,
    #[serde(skip)]
    affected: order::Affected,
    pub total: usize,
}
#[derive(Debug, Serialize)]
pub struct TagBatch {
    pub undo: String,
    pub documents: usize,
    pub total: usize,
}

// Store only the post-edit revision numbers, never another copy of the workspace.
// Any later revision of any member invalidates the WHOLE group. A note can
// therefore be in at most one active group, even after many batch operations.
pub(crate) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
      "CREATE TABLE IF NOT EXISTS tag_undo(
        note INTEGER PRIMARY KEY REFERENCES notes(id), token TEXT NOT NULL, revision INTEGER NOT NULL
      );
      CREATE INDEX IF NOT EXISTS tag_undo_group ON tag_undo(token);
      CREATE TRIGGER IF NOT EXISTS invalidate_tag_undo AFTER UPDATE OF revision,book,trash ON notes
      WHEN new.revision<>old.revision OR new.book<>old.book OR new.trash<>old.trash
      BEGIN
        DELETE FROM tag_undo WHERE token=(SELECT token FROM tag_undo WHERE note=old.id);
      END;"
    )?;
    order::init(db)
}

const STALE: Error = Error::Invalid("预览范围、操作或笔记已变化，请重新预览");
const EXPIRED: Error = Error::Invalid("操作已撤销或相关笔记已更改，无法整批撤销，可查看单篇历史");

fn digest_token(hash: Sha256) -> String {
    let mut token = String::with_capacity(64);
    for b in hash.finalize() {
        write!(token, "{b:02x}").expect("String write");
    }
    token
}

pub(crate) const NO_MATCH: &str = "当前范围没有匹配的标签，请刷新列表";
fn plan(db: &Connection, book: Option<i64>, change: &TagChange) -> Result<TagPreview> {
    plan_checked(db, book, change, |_, _| Ok(()))
}

pub(crate) fn plan_checked(
    db: &Connection,
    book: Option<i64>,
    change: &TagChange,
    mut check: impl FnMut(&TagNote, &str) -> Result<()>,
) -> Result<TagPreview> {
    change.validate()?;
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(&(book, change)).map_err(|_| STALE)?);
    let mut stmt = db.prepare_cached(CANDIDATES)?;
    let mut rows = stmt.query([book])?;
    let mut notes = Vec::new();
    let mut affected = order::Affected::new();
    let mut total = 0;
    let now = blocks::stamp(db)?;
    while let Some(row) = rows.next()? {
        let raw = row
            .get_ref(2)?
            .as_str()
            .map_err(|_| Error::Invalid("无效的文档结构"))?;
        let mut root = tree(raw)?;
        let key = row.get::<_, i64>(5)?;
        if matches!(change, TagChange::Remove { .. }) {
            collect(&root, "", &mut |_, label| {
                if change.replacement(&label).is_some() {
                    affected.entry(key).or_default().insert(label);
                }
                Ok(())
            })?;
        }
        let count = mutate::apply(&mut root, change, &now)?;
        if count == 0 {
            continue;
        }
        if let TagChange::Rename { old, .. } = change {
            affected.entry(key).or_default().insert(old.clone());
        }
        crate::unique_json::check(raw.trim_start_matches('\u{feff}'))?;
        let note = TagNote {
            id: row.get(0)?,
            title: row.get(1)?,
            book: row.get(3)?,
            revision: row.get(4)?,
            count,
        };
        drop(root);
        check(&note, raw)?;
        hash.update(serde_json::to_vec(&note).map_err(|_| STALE)?);
        hash.update(Sha256::digest(raw.as_bytes()));
        total += count;
        notes.push(note);
    }
    if notes.is_empty() {
        return Err(Error::Invalid(NO_MATCH));
    }
    order::bind(db, book, change, &mut affected, &mut hash)?;
    let token = digest_token(hash);
    Ok(TagPreview {
        affected,
        notes,
        total,
        token,
    })
}

impl Store {
    pub fn preview_tags(&self, book: Option<i64>, change: &TagChange) -> Result<TagPreview> {
        let tx = self.0.unchecked_transaction()?;
        plan(&tx, book, change)
    }

    pub fn apply_tags(
        &self,
        book: Option<i64>,
        change: &TagChange,
        token: &str,
    ) -> Result<TagBatch> {
        if token.len() != 64 {
            return Err(STALE);
        }
        let tx = self.0.unchecked_transaction()?;
        let preview = plan(&tx, book, change)?;
        if preview.token != token {
            return Err(STALE);
        }
        let result = self.apply_tag_plan(&tx, change, preview)?;
        tx.commit()?;
        Ok(result)
    }

    pub(crate) fn apply_tag_plan(
        &self,
        tx: &rusqlite::Transaction<'_>,
        change: &TagChange,
        preview: TagPreview,
    ) -> Result<TagBatch> {
        let undo = uuid::Uuid::new_v4().to_string();
        let now = blocks::stamp(tx)?;
        // Reopen one affected tree at a time under the same snapshot. A
        // large tag subtree must not retain every document in memory.
        for note in &preview.notes {
            let (raw, body): (String, String) = tx.query_row(
                "SELECT structure,body FROM notes WHERE id=? AND revision=? AND trash=0",
                (note.id, note.revision),
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let mut root = tree(&raw)?;
            let protected = siyuan::has_rich_table(&root).then(|| root.clone());
            if mutate::apply(&mut root, change, &now)? != note.count {
                return Err(STALE);
            }
            blocks::touch(&mut root, &now)?;
            if let Some(old) = protected {
                crate::rich_table::check_edit(&old, &root)?;
            }
            let changed = serde_json::to_string(&root).map_err(|_| STALE)?;
            let (_, mut draft) = siyuan::parse(&changed)?;
            if draft.body != body {
                let (_, old) = siyuan::parse(&raw)?;
                if old.body == draft.body {
                    draft.body = body;
                } else if old.body != body {
                    return Err(Error::Invalid("正文与块结构不一致，已取消整批标签修改"));
                }
            }
            draft.title = note.title.clone();
            let revision = self.write_revision(note.id, note.revision, draft, Some(changed))?;
            tx.execute(
                "INSERT INTO tag_undo(note,token,revision) VALUES(?,?,?)",
                (note.id, &undo, revision),
            )?;
        }
        order::apply(tx, &undo, change, preview.affected)?;
        Ok(TagBatch {
            undo,
            documents: preview.notes.len(),
            total: preview.total,
        })
    }

    pub fn undo_tags(&self, token: &str) -> Result<usize> {
        let tx = self.0.unchecked_transaction()?;
        // The trigger invalidates all members on the first write. Collect
        // the full set before writing and roll back on any missing history.
        let notes = tx
            .prepare_cached("SELECT note,revision FROM tag_undo WHERE token=? ORDER BY note")?
            .query_map([token], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if notes.is_empty() {
            return Err(EXPIRED);
        }
        order::undo(&tx, token)?;
        for &(id, revision) in &notes {
            self.restore_revision(id, revision, revision - 1)?;
        }
        tx.commit()?;
        Ok(notes.len())
    }
}
