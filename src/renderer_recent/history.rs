//! The browser history picker consumes virtual keys. A path is compared to
//! authorized database rows only. Never join it to a file system path.
use super::*;
const PAGE: i64 = 32;
const ARCHIVE: &str = "
    SELECT h.doc,h.title,h.body,unixepoch(h.created,'utc'),h.op,b.source_path,'/history/'||h.path
      FROM native_history h JOIN books b ON b.id=h.book
      WHERE b.source_path IS NOT NULL
      AND NOT EXISTS(SELECT 1 FROM source_blocks s JOIN main.notes n ON n.id=s.note
                     WHERE s.block=h.doc AND n.book<>h.book)
      AND NOT EXISTS(SELECT 1 FROM main.notes n WHERE n.source_id=h.doc AND n.book<>h.book)
      AND h.path NOT IN (SELECT path FROM native_history GROUP BY path HAVING count(*)>1)
      AND h.doc NOT IN (SELECT doc FROM native_history GROUP BY doc HAVING min(book)<>max(book))
    UNION ALL ";
const DELETED:&str="SELECT d.doc,n.title,n.body,d.created,'delete',b.source_path,d.path
    FROM renderer_doc_bin d JOIN notes n ON n.id=d.note JOIN books b ON b.id=d.book
    WHERE n.trash=1 AND n.revision=d.revision AND n.book=d.book AND n.parent IS d.parent AND d.root=d.note
    UNION ALL ";
const REVISIONS:&str="SELECT json_extract(ltrim(h.structure,char(65279)),'$.ID'),h.title,h.body,h.updated,'update',b.source_path,
      '/history/local-'||n.id||'-'||h.revision||'-update/'||b.source_path||'/'||
            json_extract(ltrim(h.structure,char(65279)),'$.ID')||'.sy'
      FROM history h JOIN notes n ON n.id=h.note JOIN books b ON b.id=n.book
      WHERE b.source_path IS NOT NULL AND h.structure IS NOT NULL AND n.trash=0
      AND json_extract(ltrim(h.structure,char(65279)),'$.ID')=
           coalesce(n.source_id,json_extract(ltrim(n.structure,char(65279)),'$.ID'))";
fn cte(db: &Connection) -> Result<String> {
    // A writer may install the optional tables after this reader opened.
    // Read sqlite_schema within this snapshot before preparing the union.
    let mut available =
        db.prepare_cached("SELECT 1 FROM main.sqlite_schema WHERE type='table' AND name=?")?;
    let archives = if available.exists(["native_history"])? {
        ARCHIVE
    } else {
        ""
    };
    let deleted = if available.exists(["renderer_doc_bin"])? {
        DELETED
    } else {
        ""
    };
    Ok(format!(
        "WITH records(doc,title,body,created,op,folder,path) AS ({archives}{deleted}{REVISIONS})"
    ))
}

pub(super) fn read(db: &Connection, path: &str, args: &Value) -> Result<Value> {
    match path {
        "/api/history/getDocHistoryContent" => content(db, args),
        "/api/history/getDocHistorySnapshots" => {
            let id = args["id"].as_str().filter(|s| valid(s)).ok_or(INVALID)?;
            let created = args["created"].as_array().ok_or(INVALID)?;
            if created.len() > 32 {
                return Err(TOO_LARGE);
            }
            let op = args["op"].as_str().unwrap_or("all");
            let sql = cte(db)?;
            let mut q=db.prepare(&format!("{sql} SELECT created,min(path) FROM records WHERE doc=?1 AND (?2 IN ('','all') OR op=?2)
                AND created IN (SELECT cast(value AS INTEGER) FROM json_each(?3)) GROUP BY created HAVING count(*)=1"))?;
            let mut results = std::collections::HashMap::new();
            let mut rows = q.query(params![id, op, args["created"].to_string()])?;
            while let Some(row) = rows.next()? {
                let stamp = row.get::<_, i64>(0)?.to_string();
                let path: String = row.get(1)?;
                if safe_path(&path) {
                    results.insert(stamp, path);
                }
            }
            let mut entries = Vec::new();
            for value in created {
                if let Some(key) = results.get(value.as_str().ok_or(INVALID)?) {
                    entries.push(json!({"created":value,"historyPath":key,"snapshots":[]}));
                }
            }
            Ok(json!({"histories":entries}))
        }
        _ => search(db, path.ends_with("/getHistoryItems"), args),
    }
}

fn content(db: &Connection, args: &Value) -> Result<Value> {
    let sql = cte(db)?;
    let path = args["historyPath"].as_str().ok_or(INVALID)?;
    if !safe_path(path) {
        return Err(INVALID);
    }
    let mut stmt = db.prepare(&format!(
        "{sql} SELECT doc,body,folder FROM records WHERE path=? LIMIT 2"
    ))?;
    let mut rows = stmt.query([path])?;
    let row = rows.next()?.ok_or(PRIVATE)?;
    let root: String = row.get(0)?;
    let folder: String = row.get(2)?;
    if !valid(&root) || !valid(&folder) || !path.ends_with(&format!("/{root}.sy")) {
        return Err(PRIVATE);
    }
    if row.get_ref(1)?.as_bytes().map_err(|_| INVALID)?.len() > 8 * 1024 * 1024 {
        return Err(TOO_LARGE);
    }
    let text: String = row.get(1)?;
    if rows.next()?.is_some() {
        return Err(PRIVATE);
    }
    // Use the stock Markdown/text viewer. No active DOM from archived documents.
    Ok(json!({"id":root,"rootID":root,"content":text,"isLargeDoc":true}))
}

fn safe_path(path: &str) -> bool {
    path.starts_with("/history/")
        && path.len() <= 4096
        && path.ends_with(".sy")
        && path[1..].split('/').all(|p| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
        })
}

fn search(db: &Connection, items: bool, args: &Value) -> Result<Value> {
    let sql = cte(db)?;
    let kind = args["type"].as_i64().unwrap_or(1);
    let query = args["query"].as_str().unwrap_or_default().trim();
    let folder = args["notebook"].as_str().unwrap_or("").trim();
    let op = args["op"].as_str().unwrap_or("").trim();
    let page = args["page"].as_i64().unwrap_or(1).clamp(1, 10000000);
    let mut args_sql: Vec<rusqlite::types::Value> = Vec::new();
    let mut filter = String::from(" WHERE created > unixepoch()-2592000");
    if !matches!(kind, 0 | 1 | 3) || (!folder.is_empty() && folder != "%" && !valid(folder)) {
        filter.push_str(" AND 0");
    }
    if !matches!(op, "" | "all") {
        filter.push_str(" AND op=?");
        args_sql.push(op.to_owned().into());
    }
    if !matches!(folder, "" | "%") {
        filter.push_str(" AND folder=?");
        args_sql.push(folder.to_owned().into());
    }
    if items {
        let created = args["created"].as_str().ok_or(INVALID)?;
        filter.push_str(" AND created=?");
        args_sql.push(created.parse::<i64>().unwrap_or(-1).into());
    }
    if query.len() > 1024 {
        return Err(TOO_LARGE);
    }
    if !query.is_empty() && kind == 3 {
        filter.push_str(" AND doc=?");
        args_sql.push(query.to_owned().into());
    } else {
        for (i, word) in query.split_whitespace().enumerate() {
            if i >= 32 {
                return Err(TOO_LARGE);
            }
            filter.push_str(if kind == 0 {
                " AND instr(lower(title),lower(?))>0"
            } else {
                " AND instr(lower(title||char(10)||body),lower(?))>0"
            });
            args_sql.push(word.to_owned().into());
        }
    }
    let total = if items {
        "count(*)"
    } else {
        "count(distinct created)"
    };
    let count: i64 = db.query_row(
        &format!("{sql} SELECT {total} FROM records {filter}"),
        rusqlite::params_from_iter(&args_sql),
        |r| r.get(0),
    )?;
    let mut out = json!({"totalCount":count,"pageCount":(count+PAGE-1)/PAGE});
    let (fields, order) = if items {
        ("doc,title,path,op,folder", "ORDER BY path,doc,op")
    } else {
        ("created,count(*)", "GROUP BY created ORDER BY created DESC")
    };
    args_sql.push(((page - 1) * PAGE).into());
    let mut stmt = db.prepare(&format!(
        "{sql} SELECT {fields} FROM records {filter} {order} LIMIT {PAGE} OFFSET ?"
    ))?;
    let mut rows = stmt.query(rusqlite::params_from_iter(&args_sql))?;
    let mut result = Vec::new();
    let mut counts = json!({});
    while let Some(row) = rows.next()? {
        if items {
            let id: String = row.get(0)?;
            let title: String = row.get(1)?;
            let path: String = row.get(2)?;
            let op: String = row.get(3)?;
            let notebook: String = row.get(4)?;
            if !valid(&id)
                || !valid(&notebook)
                || !safe_path(&path)
                || !matches!(
                    op.as_str(),
                    "clean" | "update" | "delete" | "format" | "sync" | "replace" | "outline"
                )
            {
                return Err(PRIVATE);
            }
            result.push(json!({"id":id,"title":title,"path":path,"op":op,"notebook":notebook}));
        } else {
            let created = row.get::<_, i64>(0)?.to_string();
            counts[&created] = json!(row.get::<_, i64>(1)?);
            result.push(json!(created));
        }
    }
    if items {
        out["items"] = Value::Array(result)
    } else {
        out["histories"] = Value::Array(result);
        out["itemCounts"] = counts
    }
    Ok(out)
}
