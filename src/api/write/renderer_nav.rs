//! Original renderer navigation commands. Only SQL-backed identities are
//! accepted; historyPath is never opened as a filesystem path.
use super::{
    BAD, DUPLICATE, SCOPE, active, docs, expect_revision, keys, native, required_string, target,
};
use crate::{Error, Result, Store, api, notebook};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use std::collections::HashSet;

mod pins;
pub(crate) use pins::overlay;
pub(super) use pins::remove_book;

pub(crate) fn init(db: &Connection, reader: bool) -> Result<()> {
    for (table, fields) in [
        (
            "renderer_pin_state",
            "scope INTEGER PRIMARY KEY, content BLOB NOT NULL",
        ),
        (
            "renderer_doc_bin",
            "note INTEGER PRIMARY KEY REFERENCES notes(id),root INTEGER NOT NULL,doc TEXT NOT NULL,book INTEGER NOT NULL,parent INTEGER,revision INTEGER NOT NULL,created INTEGER NOT NULL,members INTEGER NOT NULL,path TEXT UNIQUE NOT NULL",
        ),
    ] {
        if !db.table_exists(None, table)? {
            let schema = if reader { "temp" } else { "main" };
            db.execute_batch(&format!("CREATE TABLE {schema}.{table}({fields})"))?;
        }
    }
    if !reader {
        db.execute_batch("CREATE INDEX IF NOT EXISTS renderer_bin_root ON renderer_doc_bin(root)")?;
    }
    db.execute_batch(
        "CREATE TEMP VIEW renderer_pins AS
        SELECT scope,content FROM renderer_pin_state
        UNION ALL SELECT workspace,coalesce(edited,data) FROM resources r
        WHERE path='storage/pinned-docs.json' AND NOT EXISTS(
            SELECT 1 FROM renderer_pin_state p WHERE p.scope=r.workspace)",
    )?;
    Ok(())
}

mod recycle;

pub(super) fn write(
    store: &Store,
    tx: &Transaction<'_>,
    path: &str,
    body: &Value,
) -> Result<Value> {
    match path {
        "/api/filetree/setDocSortMode" => set_child_mode(store, tx, body),
        "/api/filetree/updatePinnedDocs" => pins::update(tx, body),
        "/api/filetree/createDailyNote" => daily(store, tx, body),
        "/api/filetree/removeDoc" | "/api/filetree/removeDocs" => {
            recycle::trash(tx, body, path.ends_with("Docs"))
        }
        "/api/filetree/moveDocs" => move_docs(tx, body),
        "/api/history/rollbackDocHistory" => recycle::restore(store, tx, body),
        _ => Err(BAD),
    }
}

pub(crate) fn ordinary(db: &Connection, row: i64) -> Result<Value> {
    let root = super::raw_document(db, row)?;
    if docs::doc(db, root["ID"].as_str().ok_or(BAD)?)?.row != row {
        return Err(DUPLICATE);
    }
    Ok(root)
}

fn daily(store: &Store, db: &Connection, body: &Value) -> Result<Value> {
    keys(body, &["notebook", "app", "date", "selection"])?;
    if !(body["app"].is_null() || body["app"].is_string()) || body.get("selection").is_some() {
        return Err(Error::Invalid("暂不支持有歧义的日记目录"));
    }
    let (clock, day) = api::daily::day(db, &body["date"])?;
    let id = required_string(body, "notebook")?;
    let book = active(db, id)?;
    if body["date"].as_str().is_some_and(|s| !s.is_empty()) {
        let preview = api::daily::info(db, body)?;
        if let Some(key) = preview["id"].as_str().filter(|id| !id.is_empty()) {
            let note = docs::doc(db, key)?;
            let root = super::raw_document(db, note.row)?;
            if note.book.id != book.id {
                return Err(SCOPE);
            }
            if root["Properties"][format!("custom-dailynote-{day}")] == day {
                return Ok(json!({"id":key}));
            }
        }
    }
    let row = store.daily_at(db, book.id, clock, &day, true)?;
    let root = ordinary(db, row)?;
    let book = api::paths::notebook(db, id)?;
    let chain = api::paths::Cache::default().chain(db, &book, row)?;
    if chain.len() > 7 {
        return Err(BAD);
    }
    Ok(json!({"id":root["ID"]}))
}

pub(super) fn move_docs(tx: &Transaction<'_>, body: &Value) -> Result<Value> {
    docs::move_docs(tx, body, false)?;
    let folder = required_string(body, "toNotebook")?;
    let book = active(tx, folder)?;
    pins::relocate(tx, book.workspace.unwrap_or(0))?;
    Ok(Value::Null)
}

fn set_child_mode(store: &Store, db: &Connection, body: &Value) -> Result<Value> {
    const KEY: &str = "custom-sy-subdoc-sort-mode";
    keys(body, &["id", "sortMode", "ifRevision"])?;
    let id = required_string(body, "id")?;
    let item = docs::doc(db, id)?;
    expect_revision(body, item.revision)?;
    let mode = body.get("sortMode").ok_or(BAD)?;
    let next = if mode.is_null() {
        None
    } else {
        Some(
            mode.as_i64()
                .filter(|n| (0..=14).contains(n))
                .ok_or(BAD)?
                .to_string(),
        )
    };
    let mut root = super::raw_document(db, item.row)?;
    let props = root["Properties"].as_object_mut().ok_or(BAD)?;
    if props.get(KEY).is_some_and(|v| {
        !v.as_str()
            .is_some_and(|s| s.parse::<u8>().is_ok_and(|n| n <= 14))
    }) {
        return Err(BAD);
    }
    if props.get(KEY).and_then(Value::as_str) != next.as_deref() {
        if let Some(value) = next {
            props.insert(KEY.to_string(), json!(value));
        } else {
            props.remove(KEY);
        }
        crate::blocks::touch(&mut root, &crate::blocks::stamp(db)?)?;
        let note = store.get(item.row)?;
        store.write_revision(
            item.row,
            item.revision,
            crate::Draft {
                title: note.title,
                body: note.body,
            },
            Some(root.to_string()),
        )?;
    }
    let doc = api::load(db, id)?.ok_or(BAD)?;
    let book = api::paths::notebook(db, &doc.book)?;
    let effective = api::listing::child_mode(db, &book, item.row)?;
    Ok(
        json!({"box":doc.book,"id":id,"path":doc.path(db,false)?,"sortMode":mode,"effectiveSortMode":effective}),
    )
}
