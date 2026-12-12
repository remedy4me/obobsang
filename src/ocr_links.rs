//! Materialized links from the current note tree to locally visible images.
//! Never open a file, URL or image blob when refreshing the index.
use crate::Result;
use rusqlite::{Connection, params};
use serde_json::Value;
use std::borrow::Cow;

pub(crate) fn init(db: &Connection) -> Result<()> {
    let first: bool = db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='ocr_pending')",
        [],
        |row| row.get(0),
    )?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS ocr_links(
            note INTEGER NOT NULL, asset INTEGER NOT NULL, block TEXT NOT NULL,
            PRIMARY KEY(note,asset,block)
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS ocr_links_asset ON ocr_links(asset,note);
         CREATE TABLE IF NOT EXISTS ocr_pending(note INTEGER PRIMARY KEY);

         CREATE TRIGGER IF NOT EXISTS ocr_note_insert AFTER INSERT ON main.notes BEGIN
            INSERT OR IGNORE INTO ocr_pending VALUES(new.id);
         END;
         CREATE TRIGGER IF NOT EXISTS ocr_note_update
         AFTER UPDATE OF structure,book,parent,source_path,trash ON main.notes BEGIN
            INSERT OR IGNORE INTO ocr_pending VALUES(new.id);
         END;
         CREATE TRIGGER IF NOT EXISTS ocr_note_delete AFTER DELETE ON main.notes BEGIN
            INSERT OR IGNORE INTO ocr_pending VALUES(old.id);
         END;
         CREATE TRIGGER IF NOT EXISTS ocr_book_update
         AFTER UPDATE OF workspace,source_path ON main.books
         WHEN new.workspace IS NOT old.workspace OR new.source_path IS NOT old.source_path BEGIN
            INSERT OR IGNORE INTO ocr_pending SELECT id FROM notes WHERE book=new.id;
         END;
         CREATE TRIGGER IF NOT EXISTS ocr_resource_delete AFTER DELETE ON resources BEGIN
            INSERT OR IGNORE INTO ocr_pending SELECT note FROM ocr_links WHERE asset=old.id;
         END;
         CREATE TRIGGER IF NOT EXISTS ocr_attachment_insert AFTER INSERT ON attachments BEGIN
            INSERT OR IGNORE INTO ocr_pending VALUES(new.note);
         END;
         CREATE TRIGGER IF NOT EXISTS ocr_attachment_update AFTER UPDATE OF path,note ON attachments BEGIN
            INSERT OR IGNORE INTO ocr_pending VALUES(old.note),(new.note);
         END;
         CREATE TRIGGER IF NOT EXISTS ocr_attachment_delete AFTER DELETE ON attachments BEGIN
            INSERT OR IGNORE INTO ocr_pending VALUES(old.note);
         END;",
    )?;
    if first {
        db.execute(
            "INSERT INTO ocr_pending SELECT id FROM notes WHERE structure IS NOT NULL",
            [],
        )?;
    }
    Ok(())
}

// Match reader.js: remove the query/fragment before decoding exactly once.
// A malformed escape or invalid UTF-8 makes decodeURIComponent fail.
fn image_path(src: &str) -> Option<Cow<'_, str>> {
    let raw = src.split(['?', '#']).next()?;
    let path = if raw.contains('%') {
        let mut buf = Vec::with_capacity(raw.len());
        let mut bytes = raw.bytes();
        while let Some(b) = bytes.next() {
            buf.push(if b == b'%' {
                let hi = (bytes.next()? as char).to_digit(16)?;
                let lo = (bytes.next()? as char).to_digit(16)?;
                (hi * 16 + lo) as u8
            } else {
                b
            });
        }
        Cow::Owned(String::from_utf8(buf).ok()?)
    } else {
        Cow::Borrowed(raw)
    };
    if !path.starts_with("assets/")
        || path.contains(['\0', '\\'])
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return None;
    }
    let (_, ext) = path.rsplit_once('.')?;
    ["png", "jpg", "jpeg"]
        .iter()
        .any(|kind| ext.eq_ignore_ascii_case(kind))
        .then_some(path)
}

fn walk(
    node: &Value,
    owner: &str,
    record: &mut impl FnMut(&str, &str) -> Result<()>,
) -> Result<()> {
    let Some(children) = node["Children"].as_array() else {
        return Ok(());
    };
    if node["Type"] == "NodeImage" {
        if let Some(dest) = children.iter().find(|n| n["Type"] == "NodeLinkDest")
            && let Some(path) = dest["Data"].as_str().and_then(image_path)
        {
            record(owner, &path)?;
        }
        return Ok(());
    }
    let owner = node["ID"]
        .as_str()
        .filter(|id| !id.is_empty())
        .unwrap_or(owner);
    for child in children {
        walk(child, owner, record)?;
    }
    Ok(())
}

/// Called in the caller's transaction after import (including resources).
/// Resources are immutable. Only attachments can be added to an imported note.
/// The four point lookups use the same scope order as Store::assets.
pub(crate) fn refresh(db: &Connection) -> Result<()> {
    let mut pending = db.prepare_cached(
        "SELECT p.note,n.structure,b.workspace,b.source_path,
                substr(n.source_path,1,length(n.source_path)-3)
         FROM ocr_pending p LEFT JOIN main.notes n ON n.id=p.note AND n.trash=0
         LEFT JOIN main.books b ON b.id=n.book",
    )?;
    let mut rows = pending.query([])?;
    let Some(mut row) = rows.next()? else {
        return Ok(());
    };
    let mut clear = db.prepare_cached("DELETE FROM ocr_links WHERE note=?")?;
    let mut link = db.prepare_cached(
        "INSERT OR IGNORE INTO ocr_links(note,asset,block)
         SELECT ?1,coalesce(
             (SELECT -id FROM attachments WHERE note=?1 AND path=?3),
             (SELECT id FROM resources WHERE workspace=?4 AND path=?5||'/'||?3),
             (SELECT id FROM resources WHERE workspace=?4 AND path=?6||'/'||?3),
             (SELECT id FROM resources WHERE workspace=?4 AND path=?3)
         ),?2",
    )?;
    loop {
        let note: i64 = row.get(0)?;
        clear.execute([note])?;
        // Skip parsing text-only notes. JSON may escape the image type,
        // including inside DocumentTitle's serialized inline AST.
        if let Ok(raw) = row.get_ref(1)?.as_str()
            && (raw.contains("NodeImage") || raw.contains(r"\u"))
            && let Ok(root) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}'))
            && root["Type"] == "NodeDocument"
            && let Some(id) = root["ID"].as_str().filter(|id| !id.is_empty())
        {
            let workspace: Option<i64> = row.get(2)?;
            let book = row.get_ref(3)?.as_str().ok();
            let doc = row.get_ref(4)?.as_str().ok();
            let mut record = |block: &str, path: &str| {
                link.execute(params![note, block, path, workspace, doc, book])?;
                Ok(())
            };
            walk(&root, id, &mut record)?;
            if root.get("DocumentTitle").is_some()
                && let Ok(Some(title)) = crate::rich_title::read(&root)
            {
                for node in &title.nodes {
                    walk(node, id, &mut record)?;
                }
            }
        }
        let Some(next) = rows.next()? else { break };
        row = next;
    }
    db.execute("DELETE FROM ocr_pending", [])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn image(path: &str) -> Value {
        json!({"Type":"NodeImage","Children":[
            {"Type":"NodeBang"},{"Type":"NodeOpenBracket"},{"Type":"NodeLinkText","Data":"text"},
            {"Type":"NodeCloseBracket"},{"Type":"NodeOpenParen"},{"Type":"NodeLinkDest","Data":path},
            {"Type":"NodeCloseParen"}]})
    }

    fn links(db: &Connection) -> Vec<(i64, i64, String)> {
        db.prepare("SELECT note,asset,block FROM ocr_links ORDER BY note,asset,block")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn import_edit_move_and_attachment_shadowing() -> Result<()> {
        let store = crate::Store::open(":memory:")?;
        let db = store.0.unchecked_transaction()?;
        init(&db)?;
        db.execute_batch(
            "INSERT INTO workspaces(id) VALUES (10),(11);
             INSERT INTO main.books(id,name,workspace,source_path) VALUES(2,'A',10,'A'),(3,'B',10,'B'),(4,'C',11,'C');"
        )?;
        let img = image("assets/a%20%E4%B9%A6%23.JpEg?width=2#frag");
        let title = json!([image("assets/title.PNG#page")]);
        let mut link = image("assets/other.jpg");
        link["Type"] = json!("NodeLink");
        let root = json!({"Type":"NodeDocument","ID":"doc","Spec":"7",
            "DocumentTitle":{"spec":1,"format":"inline-ast","content":title.to_string()},
            "Children":[{"Type":"NodeBlockquote","ID":"container","Children":[
            {"Type":"NodeParagraph","ID":"owner","Children":[img,img,link,
            image("assets/skip.webp"),image("assets/missing.jpg"),image("https://host/assets/other.jpg")]}]}]});
        db.execute(
            "INSERT INTO main.notes(id,book,title,body,source,source_path)
            VALUES(7,2,'Title','',?,'A/doc.sy')",
            [format!("\u{feff}{root}")],
        )?;
        db.execute_batch(
            "INSERT INTO resources(id,workspace,path,data) VALUES
            (1,10,'assets/a 书#.JpEg',X'01'), (2,10,'A/assets/a 书#.JpEg',X'02'),
            (3,10,'A/doc/assets/a 书#.JpEg',X'03'), (4,10,'assets/title.PNG',X'04'),
            (5,10,'assets/other.jpg',X'05'), (6,10,'assets/skip.webp',X'06'),
            (7,11,'assets/a 书#.JpEg',X'07');",
        )?;
        refresh(&db)?;
        let expected = |asset| vec![(7, asset, "owner".into()), (7, 4, "doc".into())];
        assert_eq!(links(&db), expected(3));
        let before = db.total_changes();
        init(&db)?;
        refresh(&db)?;
        assert_eq!(db.total_changes(), before);
        db.execute("DELETE FROM resources WHERE id=3", [])?;
        refresh(&db)?;
        assert_eq!(links(&db), expected(2));
        db.execute("UPDATE main.notes SET source_path=NULL WHERE id=7", [])?;
        refresh(&db)?;
        assert_eq!(links(&db), expected(2));
        db.execute("UPDATE main.notes SET book=3 WHERE id=7", [])?;
        refresh(&db)?;
        assert_eq!(links(&db), expected(1));
        db.execute(
            "INSERT INTO attachments(id,note,path,data) VALUES(15,7,'assets/a 书#.JpEg',X'01')",
            [],
        )?;
        refresh(&db)?;
        assert_eq!(links(&db), expected(-15));
        db.execute("UPDATE main.notes SET trash=1 WHERE id=7", [])?;
        refresh(&db)?;
        assert!(links(&db).is_empty());
        db.execute_batch(
            "UPDATE main.notes SET trash=0, book=4 WHERE id=7; DELETE FROM attachments WHERE id=15;",
        )?;
        refresh(&db)?;
        assert_eq!(links(&db), vec![(7, 7, "owner".into())]);
        db.execute("UPDATE main.notes SET structure=NULL WHERE id=7", [])?;
        refresh(&db)?;
        assert!(links(&db).is_empty());
        Ok(())
    }

    #[test]
    fn first_init_indexes_existing_notes_and_refresh_obeys_rollback() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE books(id INTEGER PRIMARY KEY,workspace INTEGER,source_path TEXT);
             CREATE TABLE notes(id INTEGER PRIMARY KEY,book INTEGER,parent INTEGER,source_path TEXT,structure TEXT,trash INTEGER);
             CREATE TABLE resources(id INTEGER PRIMARY KEY,workspace INTEGER,path TEXT);
             CREATE TABLE attachments(id INTEGER PRIMARY KEY,note INTEGER,path TEXT);
             INSERT INTO main.books VALUES(1,NULL,NULL);
             INSERT INTO attachments VALUES(1,1,'assets/test.jpg');"
        )?;
        let root = json!({"Type":"NodeDocument","ID":"doc","Children":[image("assets/test.jpg")]});
        db.execute(
            "INSERT INTO main.notes VALUES(1,1,NULL,NULL,?,0)",
            [root.to_string()],
        )?;
        init(&db)?;
        {
            let tx = db.unchecked_transaction()?;
            refresh(&tx)?;
            assert_eq!(links(&tx), vec![(1, -1, "doc".into())]);
            tx.rollback()?;
        }
        assert!(links(&db).is_empty());
        let tx = db.unchecked_transaction()?;
        refresh(&tx)?;
        assert_eq!(links(&tx), vec![(1, -1, "doc".into())]);
        tx.execute("DELETE FROM main.notes WHERE id=1", [])?;
        refresh(&tx)?;
        assert!(links(&tx).is_empty());
        Ok(())
    }

    #[test]
    fn paths_are_decoded_exactly_once() {
        assert_eq!(
            image_path("assets%2Fone+two%2520%3F.jpg#x").as_deref(),
            Some("assets/one+two%20?.jpg")
        );
        for bad in [
            "assets/no%.jpg",
            "assets/%FF.jpg",
            "assets/x%00.png",
            "assets/../x.png",
            "assets/ok.gif",
            "file:///assets/x.png",
            "/assets/url.png",
            "assets/x?ext=.jpg",
        ] {
            assert!(image_path(bad).is_none(), "{bad}");
        }
    }
}
