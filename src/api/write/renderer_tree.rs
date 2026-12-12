//! Trusted desktop renderer only. Nothing here is registered on HTTP, CLI,
//! MCP or the plugin dispatcher. Document plans are optimistic, not capabilities.
use super::{
    BAD, CONFLICT, active, api, blocks, by_path, check_links, doc, expect_revision,
    insert_document, keys, md_import, native, raw_document, required_string, sibling, siyuan,
    title,
};
use crate::{
    Draft, Error, Result, Store,
    api::{paths, target},
};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde_json::{Value, json};

const REORDER: &str = "/api/filetree/reorderDocs";
const CREATE: &str = "/api/filetree/createDocByParent";
const CREATE_CONFLICT: Error = Error::Invalid("document ID already exists");
const PLAN_CHANGED: Error = Error::Invalid("document creation plan changed");
const NO_PARENT: Error = Error::Invalid("parent document unavailable");
const INVALID_TITLE: Error = Error::Invalid("invalid document title");
const FORMAT: Error = Error::Invalid("unsupported document title format");

impl Store {
    /// Returns a kernel-style envelope for a recognized tree endpoint. A
    /// denied write is a handled failure, never a request to try another API.
    pub fn renderer_tree(&self, path: &str, body: &Value, allow_write: bool) -> Option<Value> {
        let own = match path {
            "/api/attr/setBlockAttrs" if body["attrs"].get("icon").is_some() => true,
            "/api/notebook/lsNotebooks"
            | "/api/notebook/getNotebookConf"
            | "/api/history/getNotebookHistory" => {
                return Some(self.renderer_books_read(path, body));
            }
            "/api/notebook/getNotebookInfo"
            | "/api/filetree/listDocsByPath"
            | "/api/filetree/listDocTreeRange"
            | "/api/filetree/locateDocTreeItem"
            | "/api/filetree/listDocTree"
            | "/api/filetree/getPinnedDocs"
            | "/api/filetree/getDailyNoteInfo"
            | "/api/filetree/searchDocs"
            | "/api/filetree/getDocCreateTarget"
            | "/api/filetree/getDocCreateSavePath"
            | "/api/filetree/getRefCreateSavePath"
            | "/api/filetree/getShorthandSavePath"
            | "/api/filetree/planDocCreate"
            | "/api/filetree/resolveDocPath"
            | "/api/filetree/getHPathByPath"
            | "/api/filetree/getHPathsByPaths"
            | "/api/filetree/getIDsByHPath"
            | "/api/filetree/getDocPaths"
            | "/api/filetree/getPathByID"
            | "/api/filetree/getHPathByID"
            | "/api/filetree/getFullHPathByID"
            | "/api/block/checkBlockRef"
            | "/api/block/getDocInfo"
            | "/api/block/getDocsInfo"
            | "/api/block/getDocTitle" => return Some(self.api(path, body)),
            CREATE | REORDER | "/api/filetree/renameDoc" | "/api/filetree/removeDocs" => true,
            "/api/notebook/createNotebook"
            | "/api/notebook/closeNotebook"
            | "/api/notebook/removeNotebook"
            | "/api/notebook/setNotebookIcon"
            | "/api/history/rollbackNotebookHistory" => true,
            "/api/filetree/moveDocs"
            | "/api/filetree/removeDoc"
            | "/api/filetree/createDailyNote"
            | "/api/filetree/setDocSortMode"
            | "/api/filetree/updatePinnedDocs"
            | "/api/history/rollbackDocHistory" => true,
            "/api/notebook/renameNotebook"
            | "/api/notebook/openNotebook"
            | "/api/notebook/reorder"
            | "/api/notebook/changeSortNotebook" => false,
            _ => return None,
        };
        if !allow_write {
            return Some(json!({"code":-1,"msg":"文件树为只读","data":null}));
        }
        if !own {
            return Some(self.write_api(path, body));
        }
        let result = (|| -> Result<Value> {
            if !body.is_object()
                || serde_json::to_vec(body).map_err(|_| BAD)?.len() > super::super::MAX_BODY
            {
                return Err(BAD);
            }
            if self.0.is_readonly("main")? {
                return Err(Error::Invalid("数据库为只读"));
            }
            let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
            let data = match path {
                CREATE => create(&tx, body)?,
                REORDER => reorder(&tx, body)?,
                "/api/filetree/renameDoc" => rename(self, &tx, body)?,
                "/api/filetree/removeDocs"
                | "/api/filetree/removeDoc"
                | "/api/filetree/createDailyNote"
                | "/api/filetree/setDocSortMode"
                | "/api/filetree/updatePinnedDocs"
                | "/api/filetree/moveDocs"
                | "/api/history/rollbackDocHistory" => {
                    super::super::renderer_nav::write(self, &tx, path, body)?
                }
                _ => self.renderer_books_write(&tx, path, body)?,
            };
            if path == REORDER && body["preview"] == true {
                // Run all hierarchy, attachment and order-file guards under the
                // same transaction as the actual gesture, then discard it.
                tx.rollback()?;
            } else {
                tx.commit()?;
            }
            Ok(data)
        })();
        Some(match result {
            Ok(data) => json!({"code":0,"msg":"","data":data}),
            Err(error) => {
                let (msg, reason) = match error {
                    Error::Invalid(message) => (
                        message,
                        match message {
                            "document ID already exists" => "documentIDConflict",
                            "document creation plan changed" => "planChanged",
                            "parent document unavailable" => "parentUnavailable",
                            "invalid document title" => "invalidTitle",
                            "unsupported document title format" => "unsupportedTitleFormat",
                            _ => "writeFailed",
                        },
                    ),
                    Error::Conflict => ("内容已变化，请刷新后重试", "planChanged"),
                    _ => ("无法完成文件树操作", "writeFailed"),
                };
                let data = if path == CREATE {
                    json!({"reason":reason,"commitState":"none","stage":"source","completed":[]})
                } else {
                    Value::Null
                };
                json!({"code":-1,"msg":msg,"data":data})
            }
        })
    }
}

fn name(raw: &str) -> Result<&str> {
    if raw.is_empty() || title(raw).ok() == Some(raw) {
        Ok(raw)
    } else {
        Err(INVALID_TITLE)
    }
}

// The kernel keeps the fallback display name in the title property. A
// literal "Untitled" remains distinguishable from an intentionally blank name.
fn set_name(root: &mut Value, text: &str) -> Result<()> {
    let visible = if text.is_empty() { "Untitled" } else { text };
    siyuan::write_title(root, visible)?;
    let props = root["Properties"].as_object_mut().ok_or(BAD)?;
    if text.is_empty() {
        props.insert("custom-sy-title-empty".into(), json!("true"));
    } else {
        props.remove("custom-sy-title-empty");
    }
    Ok(())
}

fn rename(store: &Store, db: &Connection, body: &Value) -> Result<Value> {
    keys(body, &["notebook", "path", "title", "ifRevision"])?;
    let b = active(db, required_string(body, "notebook")?)?;
    let found = by_path(db, required_string(body, "path")?, Some(b.id))?;
    expect_revision(body, found.revision)?;
    let text = name(required_string(body, "title")?)?;
    let mut root = raw_document(db, found.row)?;
    if found.title == text && root["Properties"]["custom-sy-title-empty"] != "true"
        || text.is_empty() && root["Properties"]["custom-sy-title-empty"] == "true"
    {
        return Ok(Value::Null);
    }
    if root.get("DocumentTitle").is_some() {
        return Err(FORMAT);
    }
    if !text.is_empty() && sibling(db, b.id, found.parent, text)?.is_some_and(|id| id != found.row)
    {
        return Err(CONFLICT);
    }
    set_name(&mut root, text)?;
    blocks::touch(&mut root, &blocks::stamp(db)?)?;
    let mut draft = Draft {
        title: text.into(),
        body: store.get(found.row)?.body,
    };
    if text.is_empty() {
        draft.title = "Untitled".into();
    }
    store.write_revision(found.row, found.revision, draft, Some(root.to_string()))?;
    Ok(Value::Null)
}

fn parent_row(db: &Connection, book: i64, id: &Value) -> Result<Option<i64>> {
    if id.is_null() {
        return Ok(None);
    }
    let p = doc(db, id.as_str().ok_or(BAD)?).map_err(|_| NO_PARENT)?;
    if p.book.id != book {
        return Err(NO_PARENT);
    }
    Ok(Some(p.row))
}

fn validate_plan(db: &Connection, body: &Value, book: &paths::Book) -> Result<()> {
    let origin = target::resolve(db, &book.id, &body["parentID"], None)?;
    if origin["resolved"]["depth"].as_u64().unwrap_or_default() >= 7 {
        return Err(Error::Invalid("文档层级已达上限"));
    }
    if body
        .get("expectedParentRevision")
        .is_some_and(|v| !v.is_string() || *v != origin["start"]["revision"])
    {
        return Err(PLAN_CHANGED);
    }
    if let Some(expected) = body.get("expectedTarget") {
        keys(expected, &["notebook", "purpose", "revision"])?;
        active(db, required_string(expected, "notebook")?)?;
        let actual = target::query(db, "/api/filetree/getDocCreateTarget", expected)?;
        if actual["target"]["notebook"] != book.id || expected["revision"] != actual["revision"] {
            return Err(PLAN_CHANGED);
        }
    }
    if let Some(list) = body.get("nameConditions") {
        let list = list.as_array().filter(|l| l.len() <= 128).ok_or(BAD)?;
        for condition in list {
            keys(condition, &["parentID", "title", "expectedID"])?;
            let p = condition.get("parentID").ok_or(BAD)?;
            if !p.is_null()
                && !origin["resolved"]["segments"]
                    .as_array()
                    .is_some_and(|parts| parts.iter().any(|part| part["id"] == *p))
            {
                return Err(PLAN_CHANGED);
            }
            let text = title(required_string(condition, "title")?).map_err(|_| INVALID_TITLE)?;
            if text != condition["title"] {
                return Err(INVALID_TITLE);
            }
            let current = target::resolve(db, &book.id, p, Some(text))?;
            if current["nameConditions"][0] != *condition {
                return Err(PLAN_CHANGED);
            }
        }
    }
    Ok(())
}

fn create(db: &Connection, body: &Value) -> Result<Value> {
    keys(
        body,
        &[
            "notebook",
            "parentID",
            "title",
            "markdown",
            "id",
            "expectedParentRevision",
            "expectedTarget",
            "nameConditions",
            "listDocTree",
            "sortTargetID",
            "sortPosition",
        ],
    )?;
    if body.get("listDocTree").is_some_and(|v| !v.is_boolean()) {
        return Err(BAD);
    }
    let notebook = required_string(body, "notebook")?;
    active(db, notebook)?;
    let book = paths::notebook(db, notebook)?;
    let parent = parent_row(db, book.row, body.get("parentID").ok_or(BAD)?)?;
    let id = native(required_string(body, "id")?)?;
    api::listing::stamp(&id[..14]).ok_or(BAD)?;
    let markdown = required_string(body, "markdown")?;
    if markdown.contains('\0') {
        return Err(BAD);
    }
    let header = &body["title"];
    if header["format"] != "plain" {
        return Err(FORMAT);
    }
    keys(header, &["format", "text"])?;
    let text = name(required_string(header, "text")?)?;
    if db
        .prepare_cached(
            "SELECT 1 FROM source_blocks WHERE block=?1
         UNION ALL SELECT 1 FROM main.books WHERE source_path=?1
         UNION ALL SELECT 1 FROM main.notes WHERE source_id=?1 LIMIT 1",
        )?
        .exists([id])?
    {
        return Err(CREATE_CONFLICT);
    }
    validate_plan(db, body, &book)?;
    if !text.is_empty() && sibling(db, book.row, parent, text)?.is_some() {
        return Err(CONFLICT);
    }
    let mut root = json!({"ID":id,"Type":"NodeDocument","Spec":"2","Properties":{"id":id,"type":"doc","updated":&id[..14]},"Children":[]});
    md_import::set_markdown(db, &mut root, &blocks::stamp(db)?, markdown)?;
    check_links(&root)?;
    set_name(&mut root, text)?;
    let row = insert_document(db, book.row, parent, &root)?;
    if body.get("sortTargetID").is_some() || body.get("sortPosition").is_some() {
        place(
            db,
            &[id],
            required_string(body, "sortTargetID")?,
            required_string(body, "sortPosition")?,
            false,
        )?;
    }
    let chain = paths::Cache::default().chain(db, &book, row)?;
    let document = paths::document(&book, &chain)?;
    Ok(json!({"id":id,"document":document}))
}

fn reorder(db: &Transaction<'_>, body: &Value) -> Result<Value> {
    keys(
        body,
        &[
            "sourceIDs",
            "targetID",
            "position",
            "preview",
            "respectSort",
            "removeSorts",
        ],
    )?;
    if body["respectSort"] != true
        || body.get("removeSorts").is_some_and(|v| v != false)
        || body.get("preview").is_some_and(|v| !v.is_boolean())
    {
        return Err(BAD);
    }
    let sources = api::string_array(body, "sourceIDs", true)?;
    if sources.is_empty() || sources.len() > 64 {
        return Err(BAD);
    }
    let anchor = required_string(body, "targetID")?;
    let dest = doc(db, anchor)?;
    let mut paths = Vec::new();
    let mut moved = false;
    for id in &sources {
        let item = doc(db, id)?;
        moved |= item.parent != dest.parent || item.book.id != dest.book.id;
        paths.push(api::load(db, id)?.ok_or(BAD)?.path(db, false)?);
    }
    if moved {
        let target = api::load(db, anchor)?.ok_or(BAD)?;
        let path = target.path(db, false)?;
        let dir = path.rsplit_once('/').ok_or(BAD)?.0;
        let parent = if dir.is_empty() {
            "/".to_owned()
        } else {
            format!("{dir}.sy")
        };
        super::super::renderer_nav::move_docs(
            db,
            &json!({"fromPaths":paths,"toNotebook":target.book,"toPath":parent}),
        )?;
    }
    place(
        db,
        &sources,
        anchor,
        required_string(body, "position")?,
        moved,
    )
}

fn place(
    db: &Connection,
    sources: &[&str],
    anchor: &str,
    position: &str,
    force: bool,
) -> Result<Value> {
    if sources.is_empty() || sources.len() > 64 || !matches!(position, "before" | "after") {
        return Err(BAD);
    }
    let dest = doc(db, anchor)?;
    let folder: String = db.query_row(
        "SELECT source_path FROM books WHERE id=?",
        [dest.book.id],
        |r| r.get(0),
    )?;
    let book = paths::notebook(db, &folder)?;
    let mut moving = Vec::new();
    for id in sources {
        let item = doc(db, id)?;
        if item.book.id != dest.book.id
            || item.parent != dest.parent
            || item.row == dest.row
            || moving.contains(&item.row)
        {
            return Err(Error::Invalid("排序需要同一目录下互不重复的文档"));
        }
        moving.push(item.row);
    }
    let (path, current) = api::listing::manual_siblings(db, &book, dest.parent)?;
    let mut order: Vec<_> = current
        .iter()
        .copied()
        .filter(|id| !moving.contains(id))
        .collect();
    if order.len() + moving.len() != current.len() {
        return Err(BAD);
    }
    let at =
        order.iter().position(|id| *id == dest.row).ok_or(BAD)? + usize::from(position == "after");
    order.splice(at..at, moving);
    let changed = force || order != current;
    if changed {
        // Same export overlay as document duplication, original sort.json
        // remains intact and no body revisions or history are manufactured.
        crate::duplicate::source_order(db, book.row, &format!("{folder}/.siyuan/sort.json"))?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS copy_ranks(note INTEGER PRIMARY KEY REFERENCES notes(id) ON DELETE CASCADE)")?;
        let mut rank =
            db.prepare("UPDATE main.notes SET position=?1 WHERE id=?2 AND position<>?1")?;
        let mut mark = db.prepare("INSERT OR IGNORE INTO copy_ranks(note) VALUES(?)")?;
        for (i, id) in order.into_iter().enumerate() {
            rank.execute((i as i64 + 1, id))?;
            mark.execute([id])?;
        }
    }
    Ok(json!({"changed":changed,"conflict":false,"notebook":folder,"parentPath":path}))
}
