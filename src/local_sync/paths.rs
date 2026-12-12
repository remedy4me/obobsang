//! Plan structural changes from a full snapshot of both hierarchies. A
//! filename disappearing is never enough to authorize a cascade.
use super::{Existing, Scan, depends_on_resources};
use crate::Result;
use rusqlite::Connection;
use std::collections::{BTreeMap, HashMap, HashSet};

type Branch = std::result::Result<Vec<(i64, String)>, &'static str>;
#[derive(Default)]
pub(super) struct Paths {
    pub moves: HashMap<i64, Branch>,
    pub blocked: HashMap<i64, &'static str>,
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |p| p.0)
}
fn parent_key(path: &str) -> Option<&str> {
    folder(path).rsplit_once('/').map(|p| p.1)
}
fn stem(path: &str) -> &str {
    path.strip_suffix(".sy").unwrap_or("")
}

struct Tree<'a> {
    books: &'a BTreeMap<String, i64>,
    docs: &'a BTreeMap<String, Existing>,
    source: &'a Scan,
    children: HashMap<&'a str, Vec<&'a str>>,
    incoming: HashMap<&'a str, usize>,
    counts: HashMap<i64, usize>,
    protected: HashSet<i64>,
}
impl Tree<'_> {
    fn reason(&self, key: &str, old: &Existing) -> Option<&'static str> {
        let book = old.path.split('/').next().unwrap_or_default();
        if key == book {
            return Some("笔记本文档不可移动或移入回收站");
        }
        if !self.source.books.contains(book) || self.books.get(book) != Some(&old.book) {
            return Some("来源笔记本缺失、未打开或归属已改变");
        }
        if old.trash {
            return Some("本地已在回收站");
        }
        if old.local {
            return Some("保留本地修改");
        }
        if self.protected.contains(&old.id) {
            return Some("存在本地附件或依赖已变化的资源");
        }
        let mut current = old;
        for _ in 0..=128 {
            if current.book != old.book || current.trash {
                break;
            }
            let Some(parent) = parent_key(&current.path) else {
                return current.parent.map(|_| "本地父文档已变化");
            };
            let Some(origin) = self.docs.get(parent) else {
                break;
            };
            if Some(origin.id) != current.parent || stem(&origin.path) != folder(&current.path) {
                break;
            }
            current = origin;
        }
        Some("本地层级已变化或父文档不可用")
    }

    fn branch(&self, key: &str, old: &Existing, to: &str) -> Branch {
        if old.path.split('/').next() != to.split('/').next() {
            return Err("暂不支持跨笔记本移动");
        }
        if let Some(reason) = self.reason(key, old) {
            return Err(reason);
        }
        if parent_key(&old.path) == parent_key(to) {
            return Err("须随整棵父文档子树移动，不能单独选择");
        }
        if let Some(parent) = parent_key(to) {
            let Some(target) = self.docs.get(parent) else {
                return Err("请先导入目标父文档");
            };
            if stem(&target.path) != folder(to)
                || target.local
                || target.trash
                || target.book != old.book
                || parent == to.split('/').next().unwrap_or_default()
            {
                return Err("目标父文档已修改或位置不确定");
            }
        }
        let mut output = Vec::new();
        let mut stack = vec![(old, to)];
        while let Some((node, path)) = stack.pop() {
            let children = self
                .children
                .get(stem(&node.path))
                .map_or(&[][..], Vec::as_slice);
            if self.counts.get(&node.id).copied().unwrap_or(0) != children.len()
                || self.incoming.get(stem(path)).copied().unwrap_or(0) != children.len()
            {
                return Err("子文档有增减、已移动或包含本地文档");
            }
            output.push((node.id, path.to_owned()));
            for &child in children {
                let local = &self.docs[child];
                let Some((new, digest)) = self.source.docs.get(child) else {
                    return Err("子文档在源目录中缺失");
                };
                if local.parent != Some(node.id)
                    || local.local
                    || local.trash
                    || local.book != old.book
                    || *digest != local.baseline
                    || folder(new) != stem(path)
                    || self.protected.contains(&local.id)
                {
                    return Err("子文档有修改、位置冲突或资源风险");
                }
                stack.push((local, new));
            }
        }
        Ok(output)
    }
}

pub(super) fn inspect(
    db: &Connection,
    workspace: i64,
    books: &BTreeMap<String, i64>,
    docs: &BTreeMap<String, Existing>,
    source: &Scan,
    affected: bool,
) -> Result<Paths> {
    let mut paths = Paths::default();
    if docs.iter().all(|(key, n)| {
        source
            .docs
            .get(key)
            .is_some_and(|(path, _)| *path == n.path)
    }) {
        return Ok(paths);
    }
    let mut tree = Tree {
        books,
        docs,
        source,
        children: HashMap::new(),
        incoming: HashMap::new(),
        counts: HashMap::new(),
        protected: HashSet::new(),
    };
    for (key, n) in docs {
        tree.children.entry(folder(&n.path)).or_default().push(key);
    }
    for (path, _) in source.docs.values() {
        *tree.incoming.entry(folder(path)).or_default() += 1;
    }
    let mut stmt=db.prepare("SELECT n.parent,count(*) FROM main.notes n
        JOIN main.books b ON b.id=n.book WHERE b.workspace=? AND n.parent IS NOT NULL GROUP BY n.parent")?;
    for r in stmt.query_map([workspace], |r| Ok((r.get(0)?, r.get(1)?)))? {
        let (parent, count) = r?;
        tree.counts.insert(parent, count);
    }
    let mut deps = db.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM attachments WHERE note=n.id),
        CASE WHEN ?2 THEN n.structure END FROM main.notes n WHERE id=?1",
    )?;
    for (key, n) in docs {
        if source.docs.get(key).is_some_and(|(p, _)| p == &n.path) {
            continue;
        }
        let (attached, raw): (bool, Option<String>) =
            deps.query_row((n.id, affected), |r| Ok((r.get(0)?, r.get(1)?)))?;
        if attached
            || raw
                .as_deref()
                .map(depends_on_resources)
                .transpose()?
                .unwrap_or(false)
        {
            tree.protected.insert(n.id);
        }
    }
    let mut duplicate = db.prepare_cached(
        "SELECT 1 FROM source_blocks s
        CROSS JOIN source_blocks other ON other.block=s.block AND other.note<>s.note
        CROSS JOIN main.notes n ON n.id=other.note
        CROSS JOIN main.books b ON b.id=n.book
        WHERE s.note=?1 AND b.workspace=?2 LIMIT 1",
    )?;
    let mut referenced = db.prepare_cached(
        "SELECT 1 FROM source_blocks s
        CROSS JOIN source_refs r ON r.target=s.block
        CROSS JOIN main.notes n ON n.id=r.note
        CROSS JOIN main.books b ON b.id=n.book
        WHERE s.note=?1 AND n.id<>?1 AND b.workspace=?2 LIMIT 1",
    )?;
    for (key, old) in docs {
        if let Some((to, _)) = source.docs.get(key) {
            if to != &old.path {
                paths.moves.insert(old.id, tree.branch(key, old, to));
            }
            continue;
        }
        let reason = if let Some(reason) = tree.reason(key, old) {
            reason
        } else if tree.counts.contains_key(&old.id)
            || tree.children.contains_key(stem(&old.path))
            || tree.incoming.contains_key(stem(&old.path))
        {
            "存在子文档，不能连带回收"
        } else if duplicate.exists((old.id, workspace))? {
            "文档中的块 ID 存在歧义"
        } else if referenced.exists((old.id, workspace))? {
            "文档或其中的块仍被引用"
        } else {
            continue;
        };
        paths.blocked.insert(old.id, reason);
    }
    Ok(paths)
}
