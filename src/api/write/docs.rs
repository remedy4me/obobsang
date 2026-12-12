use super::{
    BAD, DUPLICATE, SCOPE, Target, active, expect_revision, keys, native, raw_document,
    required_string, target,
};
use crate::{Draft, Error, Result, Store, api, blocks, md_import, notebook, siyuan};
use rusqlite::{Connection, Transaction, params};
use serde_json::{Value, json};
use std::collections::HashSet;

#[path = "renderer_tree.rs"]
mod renderer_tree;

const CONFLICT: Error = Error::Invalid("同级文档重名或路径不唯一");
const PATH: Error = Error::Invalid("文档路径无效或已变化");

fn title(raw: &str) -> Result<&str> {
    let text = raw.trim();
    if text.is_empty()
        || matches!(text, "." | "..")
        || text.chars().count() > 512
        || text.contains(char::is_control)
        || text.contains('\\')
    {
        return Err(PATH);
    }
    Ok(text)
}

pub(super) fn sibling(
    db: &Connection,
    book: i64,
    parent: Option<i64>,
    title: &str,
) -> Result<Option<i64>> {
    let mut q = db.prepare_cached(
        "SELECT id FROM notes WHERE book=? AND parent IS ? AND title=? AND trash=0 LIMIT 2",
    )?;
    let mut rows = q.query(params![book, parent, title])?;
    let first = rows.next()?.map(|r| r.get(0)).transpose()?;
    if rows.next()?.is_some() {
        return Err(CONFLICT);
    }
    Ok(first)
}

pub(super) fn doc(db: &Connection, id: &str) -> Result<Target> {
    let found = target(db, id)?;
    if found.root != id || notebook::document_book(db, found.row)?.is_some() {
        return Err(Error::Invalid("需要普通文档 ID"));
    }
    // Source indexes deduplicate IDs. Verify the actual root, including a
    // duplicate occurrence in the same document, before moving or trashing.
    let loaded = api::load(db, id)?.ok_or(PATH)?;
    loaded.find(id)?;
    if loaded.root["Type"] != "NodeDocument" || loaded.root["Properties"]["custom-hidden"] == "true"
    {
        return Err(PATH);
    }
    Ok(found)
}

pub(super) fn by_path(db: &Connection, path: &str, book: Option<i64>) -> Result<Target> {
    let id = path
        .strip_suffix(".sy")
        .and_then(|p| p.rsplit_once('/'))
        .ok_or(PATH)?
        .1;
    let found = doc(db, id)?;
    if book.is_some_and(|b| b != found.book.id)
        || api::load(db, id)?.ok_or(PATH)?.path(db, false)? != path
    {
        return Err(PATH);
    }
    Ok(found)
}

// The importer turns HTML into plain text. Inspect only actual link destinations,
// so code samples and text cannot be mistaken for an external link.
pub(super) fn check_links(node: &Value) -> Result<()> {
    let url = if node["Type"] == "NodeLinkDest" {
        node["Data"].as_str()
    } else {
        node["TextMarkAHref"].as_str()
    };
    if let Some(raw) = url {
        let decoded = siyuan::decode_entities(raw);
        let url = decoded.trim();
        if !api::safe_link(&decoded)
            || url.starts_with('/')
            || url.contains('\\')
            || url.split('/').any(|part| part == "..")
        {
            return Err(Error::Invalid("写入接口不支持该链接或资源路径"));
        }
    }
    if let Some(children) = node["Children"].as_array() {
        for child in children {
            check_links(child)?;
        }
    }
    Ok(())
}

fn create(db: &Connection, body: &Value) -> Result<Value> {
    keys(body, &["notebook", "path", "markdown"])?;
    let book = active(db, required_string(body, "notebook")?)?;
    let path = required_string(body, "path")?;
    let markdown = required_string(body, "markdown")?;
    if markdown.contains('\0') {
        return Err(BAD);
    }
    let mut remaining = path.strip_prefix('/').unwrap_or(path);
    let parts: Vec<_> = remaining.split('/').collect();
    if parts.len() > 128 {
        return Err(PATH);
    }
    let mut parent = None;
    let now = blocks::stamp(db)?;
    for (i, part) in parts.iter().enumerate() {
        let name = title(part)?;
        if name != *part {
            return Err(PATH);
        }
        // A Spec 6 title containing a literal slash can also name this path.
        if db.prepare_cached(
            "SELECT 1 FROM notes WHERE book=?1 AND parent IS ?2 AND trash=0
             AND instr(title,'/')>0 AND (title=?3 OR substr(?3,1,length(title)+1)=title||'/') LIMIT 1",
        )?.exists(params![book.id, parent, remaining])? {
            return Err(CONFLICT);
        }
        remaining = remaining[name.len()..].strip_prefix('/').unwrap_or("");
        let last = i + 1 == parts.len();
        if let Some(row) = sibling(db, book.id, parent, name)? {
            if last {
                return Err(CONFLICT);
            }
            let root = raw_document(db, row)?;
            if root["Properties"]["custom-hidden"] == "true"
                || root["Type"] != "NodeDocument"
                || root.get("DocumentTitle").is_some()
            {
                return Err(PATH);
            }
            let owner = target(db, root["ID"].as_str().ok_or(PATH)?)?;
            if owner.row != row {
                return Err(DUPLICATE);
            }
            parent = Some(row);
            continue;
        }
        let id = notebook::fresh_folder(db)?;
        let mut root = json!({"ID":id,"Type":"NodeDocument","Spec":"2","Properties":{"id":id,"type":"doc","updated":now},"Children":[]});
        md_import::set_markdown(db, &mut root, &now, if last { markdown } else { "" })?;
        check_links(&root)?;
        siyuan::write_title(&mut root, name)?;
        let row = insert_document(db, book.id, parent, &root)?;
        if last {
            return Ok(json!(id));
        }
        parent = Some(row);
    }
    Err(PATH)
}

fn insert_document(db: &Connection, book: i64, parent: Option<i64>, root: &Value) -> Result<i64> {
    let raw = root.to_string();
    let (_, draft) = siyuan::parse(&raw)?;
    crate::check(&draft)?;
    if db
        .prepare_cached(
            "SELECT 1 FROM json_tree(?1) j WHERE j.key='ID' AND (EXISTS(
                SELECT 1 FROM source_blocks WHERE block=j.value) OR EXISTS(
                SELECT 1 FROM main.books WHERE source_path=j.value)) LIMIT 1",
        )?
        .exists([&raw])?
    {
        return Err(DUPLICATE);
    }
    // A local document is not an imported source. Materialise only its
    // current tree and let the normal structure trigger index all blocks.
    db.execute(
        "INSERT INTO main.notes(book,parent,title,body) VALUES(?,?,?,?)",
        params![book, parent, draft.title, draft.body],
    )?;
    let row = db.last_insert_rowid();
    db.execute("UPDATE main.notes SET structure=? WHERE id=?", (raw, row))?;
    Ok(row)
}

pub(super) fn move_docs(tx: &Transaction<'_>, body: &Value, by_id: bool) -> Result<()> {
    let (book, parent, sources) = if by_id {
        keys(body, &["fromIDs", "toID", "ifRevision"])?;
        let dest = native(required_string(body, "toID")?)?;
        let (book, parent) = if tx
            .prepare("SELECT 1 FROM main.books WHERE source_path=?")?
            .exists([dest])?
        {
            let b = active(tx, dest)?;
            // The notebook document, when present, is a virtual root.
            if tx
                .prepare("SELECT 1 FROM source_blocks WHERE block=?")?
                .exists([dest])?
            {
                let owner = target(tx, dest)?;
                if notebook::document_book(tx, owner.row)? != Some(b.id) {
                    return Err(DUPLICATE);
                }
            }
            (b, None)
        } else {
            let dest = doc(tx, dest)?;
            (dest.book, Some(dest.row))
        };
        (book, parent, api::string_array(body, "fromIDs", true)?)
    } else {
        keys(body, &["fromPaths", "toNotebook", "toPath", "ifRevision"])?;
        let b = active(tx, required_string(body, "toNotebook")?)?;
        let path = required_string(body, "toPath")?;
        let parent = if path == "/" {
            None
        } else {
            Some(by_path(tx, path, Some(b.id))?.row)
        };
        (b, parent, api::string_array(body, "fromPaths", true)?)
    };
    if sources.is_empty()
        || sources.len() > 64
        || sources.len() > 1 && body.get("ifRevision").is_some()
    {
        return Err(BAD);
    }
    let mut rows = HashSet::new();
    let mut moves = Vec::new();
    for source in sources {
        let note = if by_id {
            doc(tx, source)?
        } else {
            by_path(tx, source, None)?
        };
        if !rows.insert(note.row) {
            return Err(DUPLICATE);
        }
        if note.book.workspace != book.workspace {
            return Err(SCOPE);
        }
        expect_revision(body, note.revision)?;
        moves.push(note);
    }
    let mut ancestor=tx.prepare_cached("WITH RECURSIVE ancestors(id,parent) AS (
        SELECT id,parent FROM notes WHERE id=? UNION SELECT n.id,n.parent FROM notes n JOIN ancestors a ON a.parent=n.id)
        SELECT id FROM ancestors")?;
    for note in &moves {
        let mut chain = ancestor.query([note.parent])?;
        while let Some(row) = chain.next()? {
            if rows.contains(&row.get::<_, i64>(0)?) {
                return Err(Error::Invalid("不能同时移动祖先和后代文档"));
            }
        }
        if sibling(tx, book.id, parent, &note.title)?.is_some_and(|id| id != note.row) {
            return Err(CONFLICT);
        }
        if note.book.id != book.id || note.parent != parent {
            Store::move_note_in(tx, note.row, note.revision, parent, book.id)?;
        }
    }
    Ok(())
}

pub(super) fn write(
    store: &Store,
    tx: &Transaction<'_>,
    path: &str,
    body: &Value,
) -> Result<Value> {
    let by_id = path.ends_with("ByID");
    match path {
        "/api/filetree/createDocWithMd" => return create(tx, body),
        "/api/filetree/moveDocs" | "/api/filetree/moveDocsByID" => {
            move_docs(tx, body, by_id)?;
            return Ok(Value::Null);
        }
        _ => (),
    }
    let rename = path.starts_with("/api/filetree/rename");
    let found = if by_id {
        keys(
            body,
            if rename {
                &["id", "title", "ifRevision"]
            } else {
                &["id", "ifRevision"]
            },
        )?;
        doc(tx, required_string(body, "id")?)?
    } else {
        keys(
            body,
            if rename {
                &["notebook", "path", "title", "ifRevision"]
            } else {
                &["notebook", "path", "ifRevision"]
            },
        )?;
        let b = active(tx, required_string(body, "notebook")?)?;
        by_path(tx, required_string(body, "path")?, Some(b.id))?
    };
    expect_revision(body, found.revision)?;
    if rename {
        let name = title(required_string(body, "title")?)?;
        if name == found.title {
            return Ok(Value::Null);
        }
        if sibling(tx, found.book.id, found.parent, name)?.is_some() {
            return Err(CONFLICT);
        }
        let mut root = raw_document(tx, found.row)?;
        siyuan::write_title(&mut root, name)?;
        blocks::touch(&mut root, &blocks::stamp(tx)?)?;
        let note = store.get(found.row)?;
        store.write_revision(
            found.row,
            found.revision,
            Draft {
                title: name.into(),
                body: note.body,
            },
            Some(root.to_string()),
        )?;
    } else {
        // Never orphan child notes, even if they were independently trashed.
        if tx
            .prepare("SELECT 1 FROM main.notes WHERE parent=?")?
            .exists([found.row])?
        {
            return Err(Error::Invalid("请先移动子文档，仅支持移入回收站的叶文档"));
        }
        if tx.execute("UPDATE main.notes SET trash=1,revision=revision+1,updated=unixepoch() WHERE id=? AND revision=? AND trash=0",(found.row,found.revision))?!=1{return Err(Error::Conflict)}
    }
    Ok(Value::Null)
}
