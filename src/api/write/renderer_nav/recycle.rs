use super::*;
const LIMIT: usize = 4096;
const STALE: Error = Error::Invalid("回收记录已变化、原父文档不可用或存在同名文档");
const UNSAFE: Error = Error::Invalid("子树过大、存在隐藏或未生成原生 ID 的文档，未移入回收站");

pub(super) fn trash(tx: &Connection, body: &Value, many: bool) -> Result<Value> {
    let (book, paths) = if many {
        keys(body, &["paths"])?;
        (None, api::string_array(body, "paths", true)?)
    } else {
        keys(body, &["notebook", "path", "ifRevision"])?;
        let item = active(tx, required_string(body, "notebook")?)?;
        (Some(item.id), vec![required_string(body, "path")?])
    };
    if paths.is_empty() || paths.len() > 64 {
        return Err(BAD);
    }
    let mut ids = HashSet::new();
    let mut scope = None;
    let mut groups = Vec::new();
    let mut budget = 128 * 1024 * 1024usize;
    // Build a complete plan before changing visibility. A stale or overlapping
    // second selection must not partially delete an earlier branch.
    let mut walk=tx.prepare("WITH RECURSIVE branch(id,level) AS (
        SELECT ?1,0 UNION ALL SELECT n.id,b.level+1 FROM main.notes n JOIN branch b ON n.parent=b.id
        WHERE n.trash=0 AND b.level<128 LIMIT 4097)
        SELECT n.id,n.book,b.level,octet_length(n.structure) FROM branch b JOIN main.notes n ON n.id=b.id")?;
    for path in paths {
        let root = docs::by_path(tx, path, book)?;
        expect_revision(body, root.revision)?;
        let current = root.book.workspace.unwrap_or(0);
        if scope.replace(current).is_some_and(|prev| prev != current) {
            return Err(SCOPE);
        }
        let mut rows = walk.query([root.row])?;
        let mut members = Vec::new();
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            if root.book.id != row.get::<_, i64>(1)?
                || row.get::<_, i64>(2)? >= 128
                || ids.len() >= LIMIT
            {
                return Err(UNSAFE);
            }
            budget = budget
                .checked_sub(row.get::<_, Option<usize>>(3)?.ok_or(UNSAFE)?)
                .ok_or(UNSAFE)?;
            let item = super::super::load_target(tx, id)?;
            native(&item.root)?;
            if !ids.insert(item.root.clone()) || ordinary(tx, id)?["ID"] != item.root {
                return Err(DUPLICATE);
            }
            members.push(item);
        }
        let folder: String = tx.query_row(
            "SELECT source_path FROM books WHERE id=?",
            [root.book.id],
            |r| r.get(0),
        )?;
        groups.push((root.row, folder, members));
    }
    let key: String = tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
    let now: i64 = tx.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
    let mut mark=tx.prepare("UPDATE main.notes SET trash=1,revision=revision+1,updated=? WHERE id=? AND revision=? AND trash=0")?;
    let mut archive=tx.prepare("INSERT OR REPLACE INTO renderer_doc_bin(note,root,doc,book,parent,revision,created,members,path)
        VALUES(?,?,?,?,?,?,?,?,?)")?;
    for (root, folder, items) in &groups {
        tx.execute("DELETE FROM renderer_doc_bin WHERE root=?", [root])?;
        for item in items {
            let path = format!("/history/deleted-{key}-delete/{folder}/{}.sy", item.root);
            if mark.execute((now, item.row, item.revision))? != 1 {
                return Err(STALE);
            }
            archive.execute(params![
                item.row,
                root,
                item.root,
                item.book.id,
                item.parent,
                item.revision + 1,
                now,
                items.len(),
                path
            ])?;
        }
    }
    pins::remove(tx, scope.ok_or(BAD)?, &ids)?;
    Ok(Value::Null)
}

pub(super) fn restore(store: &Store, db: &Connection, body: &Value) -> Result<Value> {
    keys(body, &["historyPath"])?;
    let path = required_string(body, "historyPath")?;
    if path.starts_with("/history/local-") {
        return restore_update(store, db, path);
    }
    if !path.starts_with("/history/deleted-") {
        return Err(Error::Invalid("该历史来源需要在历史比较中确认后还原"));
    }
    let (root, book, parent, expected, folder, title): (
        i64,
        i64,
        Option<i64>,
        usize,
        String,
        String,
    ) = db
        .query_row(
            "SELECT d.root,d.book,d.parent,d.members,b.source_path,
        CASE WHEN json_extract(ltrim(n.structure,char(65279)),'$.Properties.custom-sy-title-empty')='true' THEN '' ELSE n.title END
        FROM renderer_doc_bin d JOIN books b ON b.id=d.book JOIN notes n ON n.id=d.note
        WHERE d.note=d.root AND d.path=?",
            [path],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()?
        .ok_or(STALE)?;
    if active(db, &folder)?.id != book || expected > LIMIT || expected == 0 {
        return Err(STALE);
    }
    if let Some(id) = parent {
        ordinary(db, id)?;
        let b = api::paths::notebook(db, &folder)?;
        api::paths::Cache::default().chain(db, &b, id)?;
    }
    if !title.is_empty() && docs::sibling(db, book, parent, &title)?.is_some() {
        return Err(STALE);
    }
    // Fail the whole restore if any child was independently edited, restored,
    // moved, or replaced by another deletion, even under the same root ID.
    let mut stmt=db.prepare("SELECT d.note,d.doc,d.revision
        FROM renderer_doc_bin d JOIN notes n ON n.id=d.note WHERE d.root=? AND n.book=? AND n.book=d.book
        AND n.trash=1 AND n.revision=d.revision AND n.parent IS d.parent
        AND json_extract(ltrim(n.structure,char(65279)),'$.ID')=d.doc LIMIT 4097")?;
    let items = stmt
        .query_map((root, book), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if items.len() != expected {
        return Err(STALE);
    }
    let mut update=db.prepare("UPDATE main.notes SET trash=0,revision=revision+1,updated=unixepoch() WHERE id=? AND revision=? AND trash=1")?;
    for (id, doc, rev) in items {
        if super::super::owner(db, &doc)? != id || update.execute((id, rev))? != 1 {
            return Err(STALE);
        }
    }
    db.execute("DELETE FROM renderer_doc_bin WHERE root=?", [root])?;
    Ok(Value::Null)
}

fn restore_update(store: &Store, db: &Connection, path: &str) -> Result<Value> {
    let mut components = path.trim_start_matches("/history/local-").split('-');
    let row = components
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .ok_or(BAD)?;
    let version = components
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .ok_or(BAD)?;
    let current = super::super::load_target(db, row)?;
    docs::doc(db, &current.root)?;
    let (folder,raw,title):(String,String,String)=db.query_row(
        "SELECT b.source_path,h.structure,h.title FROM history h JOIN books b ON b.id=? WHERE h.note=? AND h.revision=? AND h.structure IS NOT NULL",
        (current.book.id,row,version),|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(STALE)?;
    if path
        != format!(
            "/history/local-{row}-{version}-update/{folder}/{}.sy",
            current.root
        )
    {
        return Err(STALE);
    }
    let (id, _) = crate::siyuan::parse(&raw)?;
    if id != current.root
        || db
            .prepare(
                "SELECT 1 FROM json_tree(ltrim(?1,char(65279))) j WHERE j.key='ID' AND (
        EXISTS(SELECT 1 FROM source_blocks WHERE block=j.value AND note<>?2)
        OR EXISTS(SELECT 1 FROM main.books WHERE source_path=j.value)) LIMIT 1",
            )?
            .exists((&raw, row))?
    {
        return Err(DUPLICATE);
    }
    if title != current.title
        && docs::sibling(db, current.book.id, current.parent, &title)?.is_some()
    {
        return Err(STALE);
    }
    store.restore_revision(row, current.revision, version)?;
    Ok(Value::Null)
}
