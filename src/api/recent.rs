//! Desktop RecentUpdatedBlocks selects paragraphs, not documents. Neither
//! notes.updated nor a document's own updated attribute orders its children.
//! Stream one tree at a time and retain the best sixteen hits only.
use super::{
    bookmarks::{ial, normalize, walk},
    children::{kind, static_content},
    escape,
    order::{children, id},
    paths::{self, Book, Cache},
    properties, valid,
};
use crate::{Error, Result, attributes::decode, siyuan};
use rusqlite::Connection;
use serde_json::{Value, json};

const LIMIT: usize = 16;
const TOO_LARGE: Error = Error::Invalid("最近更新块扫描超限");

struct Hit {
    row: i64,
    book: i64,
    updated: String,
    data: Value,
}

fn tags(n: &Value, out: &mut Vec<String>) {
    if kind(n) == "NodeTextMark"
        && n["TextMarkType"]
            .as_str()
            .is_some_and(|s| s.split_ascii_whitespace().any(|t| t == "tag"))
    {
        out.push(format!("#{}#", escape(&siyuan::mark_text(n))));
    }
    for child in children(n) {
        tags(child, out);
    }
}

// Go's reader contract always strips source Markdown, block memo and the
// corresponding IAL key. Return the display text, never inline memo content.
fn paragraph(
    node: &Value,
    parent: &str,
    root: &str,
    book: &str,
    updated: &str,
    content: &str,
) -> Result<Value> {
    let mut fields = properties(node);
    let attrs = fields.as_object_mut().ok_or_else(paths::unavailable)?;
    attrs.remove("memo");
    for value in attrs.values_mut() {
        *value = json!(ial(value.as_str().unwrap_or_default()));
    }
    let label = |key: &str| {
        escape(&decode(
            node["Properties"][key].as_str().unwrap_or_default(),
        ))
    };
    let mut tag = vec![];
    tags(node, &mut tag);
    let mut text = escape(&normalize(content));
    if let Some((index, _)) = text.char_indices().nth(5120) {
        text.truncate(index);
        text.push_str("...");
    }
    let key = id(node);
    // kernel/sql/database.go:nSort assigns every paragraph 10. The flat
    // SQL result carries no expanded refs, hierarchy or flashcard objects.
    Ok(json!({"id":key,"parentID":parent,"rootID":root,"box":book,
        "name":label("name"),"alias":label("alias"),"memo":"","tag":tag.join(" "),
        "content":text,"fcontent":"","markdown":"","folded":false,"type":"NodeParagraph","subType":"",
        "refText":"","refs":null,"defID":"","defPath":"","ial":fields,"children":null,"depth":0,
        "count":0,"refCount":0,"sort":10,"created":&key[..14],"updated":updated,
        "riffCardID":"","riffCard":null}))
}

pub(super) fn query(db: &Connection) -> Result<Value> {
    let mut stmt=db.prepare_cached("SELECT n.id,n.structure,n.book,b.source_path FROM notes n
        JOIN books b ON b.id=n.book
        LEFT JOIN resources r ON r.workspace=b.workspace AND r.path=b.source_path||'/.siyuan/conf.json'
        WHERE n.structure IS NOT NULL AND n.trash=0 AND b.source_path IS NOT NULL AND
        coalesce(json_extract(CAST(coalesce(r.edited,r.data) AS TEXT),'$.closed'),0)=0
        ORDER BY n.id")?;
    let mut rows = stmt.query([])?;
    let mut best = Vec::<Hit>::new();
    let mut budget = 256usize * 1024 * 1024;
    while let Some(row) = rows.next()? {
        let book: &str = row.get_ref(3)?.as_str().map_err(|_| paths::unavailable())?;
        if !valid(book) {
            continue;
        }
        let raw = row.get_ref(1)?.as_str().map_err(|_| paths::unavailable())?;
        budget = budget.checked_sub(raw.len()).ok_or(TOO_LARGE)?;
        let doc: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
            .map_err(|_| paths::unavailable())?;
        if !valid(id(&doc)) {
            continue;
        }
        walk(&doc, "", &mut |node, parent| {
            if kind(node) != "NodeParagraph" {
                return Ok(());
            }
            let updated = node["Properties"]["updated"].as_str().unwrap_or_default();
            // SQL orders by updated alone. Keep document/AST order for ties.
            let index = best.partition_point(|entry| entry.updated.as_str() >= updated);
            if index >= LIMIT {
                return Ok(());
            }
            let mut content = String::new();
            static_content(node, &mut content);
            if content.chars().nth(1).is_none() {
                return Ok(());
            }
            let data = paragraph(node, parent, id(&doc), book, updated, &content)?;
            if data.to_string().len() > 1024 * 1024 {
                return Err(TOO_LARGE);
            }
            best.insert(
                index,
                Hit {
                    row: row.get(0)?,
                    book: row.get(2)?,
                    updated: updated.into(),
                    data,
                },
            );
            best.truncate(LIMIT);
            Ok(())
        })?;
    }
    let mut cache = Cache::default();
    let mut output = vec![];
    for mut hit in best {
        let book = Book {
            row: hit.book,
            id: hit.data["box"]
                .as_str()
                .ok_or_else(paths::unavailable)?
                .to_owned(),
            name: String::new(),
        };
        let chain = cache.chain(db, &book, hit.row)?;
        hit.data["path"] = json!(paths::physical(&chain));
        hit.data["hPath"] = json!(escape(&paths::human(&chain)));
        output.push(hit.data);
    }
    Ok(Value::Array(output))
}
