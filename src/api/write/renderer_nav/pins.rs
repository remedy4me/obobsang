use super::*;

const INVALID: Error = Error::Invalid("置顶文档配置无效或版本过新，已保留原文件");
const LIMIT: usize = 16 * 1024 * 1024;

fn parse(data: &[u8]) -> Result<Value> {
    if data.len() > LIMIT {
        return Err(INVALID);
    }
    let raw = std::str::from_utf8(data).map_err(|_| INVALID)?;
    crate::unique_json::check(raw)?;
    let value: Value = serde_json::from_str(raw).map_err(|_| INVALID)?;
    keys(&value, &["version", "docs"]).map_err(|_| INVALID)?;
    if value["version"] != 1 {
        return Err(INVALID);
    }
    let docs = value["docs"]
        .as_array()
        .filter(|list| list.len() <= 100000)
        .ok_or(INVALID)?;
    let mut seen = HashSet::new();
    for item in docs {
        keys(item, &["id", "notebook"]).map_err(|_| INVALID)?;
        if !item["id"]
            .as_str()
            .is_some_and(|id| api::valid(id) && seen.insert(id))
            || !item["notebook"].as_str().is_some_and(api::valid)
        {
            return Err(INVALID);
        }
    }
    Ok(value)
}

pub(crate) fn overlay(
    db: &Connection,
    workspace: Option<i64>,
    folder: Option<&str>,
) -> Result<Option<Vec<u8>>> {
    let content: Option<Vec<u8>> = db
        .query_row(
            "SELECT content FROM renderer_pin_state WHERE scope=?",
            [workspace.unwrap_or(0)],
            |r| r.get(0),
        )
        .optional()?;
    let Some(data) = content else { return Ok(None) };
    if workspace.is_some() {
        return Ok(Some(data));
    }
    // Local books export separately. Never include another local notebook.
    let mut raw = parse(&data)?;
    let folder = folder.ok_or(INVALID)?;
    let docs = raw["docs"].as_array_mut().ok_or(INVALID)?;
    docs.retain(|d| d["notebook"] == folder);
    if docs.is_empty() {
        return Ok(None);
    }
    Ok(Some(raw.to_string().into_bytes()))
}

fn patch(
    db: &Connection,
    scope: i64,
    edit: impl FnOnce(&mut Vec<Value>) -> Result<()>,
) -> Result<()> {
    let data: Option<Vec<u8>> = db
        .query_row(
            "SELECT content FROM renderer_pins WHERE scope=?",
            [scope],
            |r| r.get(0),
        )
        .optional()?;
    let mut raw = match data {
        Some(v) => parse(&v)?,
        None => json!({"version":1,"docs":[]}),
    };
    let items = raw["docs"].as_array_mut().ok_or(INVALID)?;
    let before = items.clone();
    edit(items)?;
    if *items == before {
        return Ok(());
    }
    if items.len() > 100000 {
        return Err(INVALID);
    }
    let bytes = raw.to_string().into_bytes();
    if bytes.len() > LIMIT {
        return Err(INVALID);
    }
    db.execute(
        "INSERT INTO renderer_pin_state(scope,content) VALUES(?,?)
        ON CONFLICT(scope) DO UPDATE SET content=excluded.content",
        (scope, bytes),
    )?;
    Ok(())
}

pub(super) fn update(db: &Connection, body: &Value) -> Result<Value> {
    keys(body, &["action", "ids", "targetID", "after"])?;
    let ids = api::string_array(body, "ids", true)?;
    let pin = match required_string(body, "action")? {
        "pin" => true,
        "unpin" => false,
        _ => return Err(BAD),
    };
    let at = body
        .get("targetID")
        .map(|v| v.as_str().ok_or(BAD))
        .transpose()?
        .unwrap_or_default();
    let after = body
        .get("after")
        .map(|v| v.as_bool().ok_or(BAD))
        .transpose()?
        .unwrap_or(false);
    if ids.is_empty() {
        return Err(BAD);
    }
    let mut scope = None;
    let mut selected = HashSet::new();
    let mut incoming = Vec::new();
    if !pin {
        // Unpin closed books without opening them. Read each configuration
        // once, including a multiple-selection request from the pinned dock.
        for id in ids {
            selected.insert(native(id)?);
        }
        let mut query = db.prepare("SELECT scope,content FROM renderer_pins")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let raw = parse(row.get_ref(1)?.as_blob().map_err(|_| INVALID)?)?;
            if raw["docs"]
                .as_array()
                .ok_or(INVALID)?
                .iter()
                .any(|v| selected.contains(v["id"].as_str().unwrap_or_default()))
                && scope.replace(row.get(0)?).is_some()
            {
                return Err(SCOPE);
            }
        }
    } else {
        for id in ids {
            if !selected.insert(native(id)?) {
                continue;
            }
            let dest = target(db, id)?;
            if dest.root != id {
                return Err(BAD);
            }
            let folder: String = db.query_row(
                "SELECT source_path FROM books WHERE id=?",
                [dest.book.id],
                |r| r.get(0),
            )?;
            if folder == id {
                if notebook::document_book(db, dest.row)? != Some(dest.book.id) {
                    return Err(BAD);
                }
            } else {
                docs::doc(db, id)?;
            }
            incoming.push(json!({"id":id,"notebook":folder}));
            let key = dest.book.workspace.unwrap_or(0);
            if scope.replace(key).is_some_and(|prev| prev != key) {
                return Err(SCOPE);
            }
        }
    }
    let Some(scope) = scope else {
        return Ok(Value::Null);
    };
    if pin && selected.contains(at) {
        return Ok(Value::Null);
    }
    patch(db, scope, |docs| {
        docs.retain(|item| !selected.contains(item["id"].as_str().unwrap_or_default()));
        let index = if pin && !at.is_empty() {
            docs.iter()
                .position(|item| item["id"] == at)
                .ok_or(Error::Conflict)?
                + usize::from(after)
        } else {
            0
        };
        docs.splice(index..index, incoming);
        Ok(())
    })?;
    Ok(Value::Null)
}

pub(super) fn remove(db: &Connection, scope: i64, ids: &HashSet<String>) -> Result<()> {
    patch(db, scope, |items| {
        items.retain(|item| !ids.contains(item["id"].as_str().unwrap_or_default()));
        Ok(())
    })
}

pub(super) fn relocate(db: &Connection, scope: i64) -> Result<()> {
    patch(db, scope, |items| {
        let mut query=db.prepare_cached("SELECT b.source_path FROM source_blocks s JOIN notes n ON n.id=s.note
            JOIN books b ON b.id=n.book WHERE s.block=?1 AND n.trash=0 AND coalesce(b.workspace,0)=?2
            AND json_extract(ltrim(n.structure,char(65279)),'$.ID')=?1 LIMIT 2")?;
        for item in items {
            let mut rows = query.query((item["id"].as_str().ok_or(INVALID)?, scope))?;
            if let Some(row) = rows.next()? {
                let folder: String = row.get(0)?;
                if rows.next()?.is_some() {
                    return Err(DUPLICATE);
                }
                item["notebook"] = json!(folder);
            }
        }
        Ok(())
    })
}

pub(in crate::api::write) fn remove_book(db: &Connection, scope: i64, book: &str) -> Result<()> {
    patch(db, scope, |items| {
        items.retain(|item| item["notebook"] != book);
        Ok(())
    })
}
