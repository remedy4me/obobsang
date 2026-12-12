//! SiYuan stores a single ordering for a data directory. Imported notebooks
//! share it. Independent books export separately and have independent orders.
use super::{
    TagChange, collect, documents,
    order_file::{self, Groups},
};
use crate::{Error, Result, Store, api::natural_labels};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const PATH: &str = ".siyuan/tag-sort.json";
const STALE: Error = Error::Invalid("标签或排序已变化，请刷新后重试");
const MULTIPLE: &str = "标签来自多个工作空间，请先选择笔记本后再调整顺序。";
const INVALID: &str = "无法读取当前标签排序格式，保留原文件并按自然顺序显示。";

#[derive(Debug, Serialize)]
pub struct TagOrder {
    pub labels: Vec<String>,
    pub token: String,
    pub editable: bool,
    pub reason: String,
}

// Positive keys are immutable workspace IDs. Negative keys are independent
// book IDs, which cannot share order files with one another on export.
fn scope(db: &Connection, book: i64) -> Result<i64> {
    Ok(db.query_row(
        "SELECT coalesce(workspace,-id) FROM books WHERE id=?",
        [book],
        |r| r.get(0),
    )?)
}

pub(crate) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS tag_order_state(
           scope INTEGER PRIMARY KEY, revision INTEGER NOT NULL, content BLOB
         );
         CREATE TABLE IF NOT EXISTS tag_order_undo(
           token TEXT NOT NULL, scope INTEGER NOT NULL, revision INTEGER NOT NULL,
           changed INTEGER NOT NULL, previous BLOB, PRIMARY KEY(token,scope)
         );
         CREATE TRIGGER IF NOT EXISTS forget_tag_order AFTER DELETE ON tag_undo BEGIN
           DELETE FROM tag_order_undo WHERE token=old.token;
         END;",
    )?;
    Ok(())
}

#[derive(Default)]
struct State {
    revision: i64,
    edited: Option<Vec<u8>>,
}

impl State {
    fn load(db: &Connection, key: i64) -> Result<Self> {
        if !db.table_exists(None, "tag_order_state")? {
            return Ok(Self::default());
        }
        Ok(db
            .query_row(
                "SELECT revision,content FROM tag_order_state WHERE scope=?",
                [key],
                |r| {
                    Ok(Self {
                        revision: r.get(0)?,
                        edited: r.get(1)?,
                    })
                },
            )
            .optional()?
            .unwrap_or_default())
    }
    fn groups(&self, db: &Connection, key: i64) -> Result<Groups> {
        if let Some(bytes) = &self.edited {
            return order_file::parse(bytes);
        }
        let source: Option<Vec<u8>> = db
            .query_row(
                "SELECT data FROM resources WHERE workspace=? AND path=?",
                (key, PATH),
                |r| r.get(0),
            )
            .optional()?;
        source
            .as_deref()
            .map(order_file::parse)
            .unwrap_or_else(|| Ok(Groups::new()))
    }
}

pub(crate) fn overlay(db: &Connection, book: i64) -> Result<Option<Vec<u8>>> {
    let key: i64 = db.query_row(
        "SELECT coalesce(workspace,-id) FROM available_books WHERE id=?",
        [book],
        |r| r.get(0),
    )?;
    Ok(State::load(db, key)?.edited)
}

fn save(db: &Connection, key: i64, content: Option<&[u8]>) -> Result<()> {
    db.execute(
        "INSERT INTO tag_order_state(scope,revision,content) VALUES(?,1,?)
         ON CONFLICT(scope) DO UPDATE SET content=excluded.content,revision=tag_order_state.revision+1",
        (key,content))?;
    Ok(())
}

// No common order exists for tags in unrelated data directories. Only
// notebooks that actually contributed tags count toward this decision.
pub(crate) fn api_groups(db: &Connection, scopes: &BTreeSet<i64>) -> Result<Groups> {
    if scopes.len() != 1 {
        return Ok(Groups::new());
    }
    let key = *scopes.first().unwrap();
    match State::load(db, key)?.groups(db, key) {
        Err(Error::Invalid(_)) => Ok(Groups::new()),
        other => other,
    }
}

fn parent(label: &str) -> &str {
    label.rfind('/').map_or("", |i| &label[..=i])
}
fn leaf(label: &str) -> &str {
    label.rsplit('/').next().unwrap_or_default()
}

#[derive(Default)]
struct Visible {
    scopes: BTreeSet<i64>,
    groups: BTreeMap<String, BTreeSet<String>>,
    bytes: usize,
}

impl Visible {
    fn add(&mut self, key: i64, label: &str) -> Result<()> {
        self.scopes.insert(key);
        if label.split('/').count() > 60 {
            return Err(Error::Invalid("标签层级过深"));
        }
        // Work upward to the first previously seen ancestor. A virtual
        // parent is a movable sibling even without a direct occurrence.
        let mut path = label;
        while !path.is_empty() {
            let prefix = parent(path);
            let group = self.groups.entry(prefix.to_owned()).or_default();
            if !group.insert(path.to_owned()) {
                break;
            }
            self.bytes += path.len() + 96;
            if self.bytes > 32 * 1024 * 1024 {
                return Err(Error::Invalid("标签树过大"));
            }
            path = prefix.strip_suffix('/').unwrap_or_default();
        }
        Ok(())
    }

    fn siblings(&self, prefix: &str) -> Vec<String> {
        let mut list: Vec<_> = self
            .groups
            .get(prefix)
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        list.sort_by(|a, b| natural_labels(leaf(a), leaf(b)));
        list
    }

    fn flatten(&self, groups: &Groups) -> Vec<String> {
        let mut sorted = BTreeMap::new();
        for (prefix, labels) in &self.groups {
            let saved = groups.get(prefix);
            let mut visible = Vec::with_capacity(labels.len());
            if let Some(saved) = saved {
                visible.extend(saved.iter().filter(|s| labels.contains(*s)).cloned());
            }
            let included: BTreeSet<_> = visible.iter().map(String::as_str).collect();
            let mut rest: Vec<_> = labels
                .iter()
                .filter(|s| !included.contains(s.as_str()))
                .cloned()
                .collect();
            rest.sort_by(|a, b| natural_labels(leaf(a), leaf(b)));
            visible.extend(rest);
            sorted.insert(prefix, visible);
        }
        let mut stack = sorted.remove(&String::new()).unwrap_or_default();
        stack.reverse();
        let mut result = Vec::new();
        while let Some(label) = stack.pop() {
            if let Some(children) = sorted.remove(&format!("{label}/")) {
                stack.extend(children.into_iter().rev());
            }
            result.push(label);
        }
        result
    }
}

struct View {
    order: TagOrder,
    key: Option<i64>,
    groups: Groups,
    visible: Visible,
}

fn view(db: &Connection, book: Option<i64>) -> Result<View> {
    let mut visible = Visible::default();
    if let Some(book) = book {
        visible.scopes.insert(scope(db, book)?);
    }
    documents(db, book, |_, _, key, root| {
        collect(root, "", &mut |_, label| visible.add(key, &label))
    })?;
    let mut reason = "";
    let mut groups = Groups::new();
    let mut key = None;
    let mut hash = Sha256::new();
    hash.update(book.unwrap_or_default().to_le_bytes());
    if visible.scopes.len() == 1 {
        let id = *visible.scopes.first().unwrap();
        let state = State::load(db, id)?;
        hash.update(id.to_le_bytes());
        hash.update(state.revision.to_le_bytes());
        match state.groups(db, id) {
            Ok(order) => {
                key = Some(id);
                groups = order;
            }
            Err(Error::Invalid(_)) => reason = INVALID,
            Err(e) => return Err(e),
        }
    } else if visible.scopes.is_empty() {
        reason = "暂无可排序的标签。";
    } else {
        reason = MULTIPLE;
    }
    let labels = visible.flatten(&groups);
    for label in &labels {
        hash.update((label.len() as u64).to_le_bytes());
        hash.update(label.as_bytes());
    }
    let order = TagOrder {
        labels,
        token: super::digest_token(hash),
        editable: key.is_some(),
        reason: reason.to_owned(),
    };
    Ok(View {
        order,
        key,
        groups,
        visible,
    })
}

impl Store {
    pub fn tag_order(&self, book: Option<i64>) -> Result<TagOrder> {
        let tx = self.0.unchecked_transaction()?;
        Ok(view(&tx, book)?.order)
    }
    pub fn reorder_tag(
        &self,
        book: Option<i64>,
        label: &str,
        target: &str,
        position: &str,
        token: &str,
    ) -> Result<bool> {
        if token.len() != 64 {
            return Err(STALE);
        }
        let tx = self.0.unchecked_transaction()?;
        let changed = reorder_in(&tx, book, label, target, position, Some(token))?;
        tx.commit()?;
        Ok(changed)
    }
}

pub(crate) fn reorder_in(
    db: &Connection,
    book: Option<i64>,
    label: &str,
    target: &str,
    position: &str,
    token: Option<&str>,
) -> Result<bool> {
    let mut current = view(db, book)?;
    let key = current.key.ok_or(Error::Invalid(
        "当前范围不支持排序，请选择笔记本或检查排序配置",
    ))?;
    if token.is_some_and(|t| current.order.token != t) {
        return Err(STALE);
    }
    let siblings = current.visible.siblings(parent(label));
    let changed = order_file::move_tag(&mut current.groups, &siblings, label, target, position)?;
    if changed {
        save(db, key, Some(&order_file::encode(&current.groups)?))?;
    }
    Ok(changed)
}

// Keep a workspace's saved slot if the same tag is still active in a
// notebook outside the selected scope. Do not remove an unrelated hidden
// label merely because it was selected in another imported workspace.
pub(super) type Affected = BTreeMap<i64, BTreeSet<String>>;

pub(super) fn bind(
    db: &Connection,
    book: Option<i64>,
    change: &TagChange,
    affected: &mut Affected,
    hash: &mut Sha256,
) -> Result<()> {
    for (&key, names) in affected.iter_mut() {
        let state = State::load(db, key)?;
        hash.update(key.to_le_bytes());
        hash.update(state.revision.to_le_bytes());
        let groups = state.groups(db, key)?;
        // Do not rename or remove shared ordering slots while another
        // book in this workspace is hidden and its labels are outside scope.
        if groups.is_empty() || (key>0 && db.prepare_cached(
            "SELECT 1 FROM main.books b JOIN book_flags f ON f.book=b.id WHERE b.workspace=? AND (f.closed OR f.trashed)"
        )?.exists([key])?) {
            names.clear();
            continue;
        }
        if key > 0
            && let Some(selected) = book
        {
            let mut stmt = db.prepare_cached("SELECT id FROM books WHERE workspace=? AND id<>?")?;
            for other in stmt.query_map((key, selected), |r| r.get::<_, i64>(0))? {
                if names.is_empty() {
                    break;
                }
                documents(db, Some(other?), |_, _, _, root| {
                    collect(root, "", &mut |_, label| {
                        match change {
                            TagChange::Rename { old, .. }
                                if change.replacement(&label).is_some() =>
                            {
                                names.remove(old);
                            }
                            TagChange::Remove { .. } => {
                                names.remove(&label);
                            }
                            _ => (),
                        }
                        Ok(())
                    })
                })?;
            }
        }
        hash.update(serde_json::to_vec(names).map_err(|_| STALE)?);
    }
    Ok(())
}

pub(super) fn apply(
    db: &Connection,
    token: &str,
    change: &TagChange,
    affected: Affected,
) -> Result<()> {
    for (key, names) in affected {
        let state = State::load(db, key)?;
        let mut changed = false;
        if !names.is_empty() {
            let mut groups = state.groups(db, key)?;
            changed = match change {
                TagChange::Rename { .. } => order_file::change(&mut groups, change)?,
                TagChange::Remove { .. } => order_file::change(
                    &mut groups,
                    &TagChange::Remove {
                        labels: names.into_iter().collect(),
                    },
                )?,
            };
            if changed {
                save(db, key, Some(&order_file::encode(&groups)?))?;
            }
        }
        // Even an initially empty order can be changed manually after the
        // batch. Guard that revision so undo never rewrites a later move.
        let previous = if changed {
            state.edited.as_deref()
        } else {
            None
        };
        db.execute(
            "INSERT INTO tag_order_undo(token,scope,revision,changed,previous) VALUES(?,?,?,?,?)",
            (
                token,
                key,
                state.revision + i64::from(changed),
                changed,
                previous,
            ),
        )?;
    }
    Ok(())
}

pub(super) fn undo(db: &Connection, token: &str) -> Result<()> {
    let mut stm = db.prepare_cached(
        "SELECT scope, revision, changed, previous FROM tag_order_undo WHERE token=?",
    )?;
    let mut rows = stm.query([token])?;
    while let Some(row) = rows.next()? {
        let key = row.get(0)?;
        if State::load(db, key)?.revision != row.get::<_, i64>(1)? {
            return Err(Error::Invalid(
                "标签顺序已调整，无法整批撤销，请查看单篇历史",
            ));
        }
        if row.get::<_, bool>(2)? {
            save(db, key, row.get::<_, Option<Vec<u8>>>(3)?.as_deref())?;
        }
    }
    Ok(())
}
