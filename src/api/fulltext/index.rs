//! Private, disposable SQLite database per Store. The source connection can
//! remain query_only; no changes to schema, triggers, snapshots or backups.
use super::syntax;
use crate::{
    Error, Result,
    api::{
        bookmarks::{ial, normalize, walk},
        children::{container, kind, static_content, subtype},
        order::{children, id, is_block},
        properties, valid,
    },
    attributes::decode,
    siyuan,
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

const INVALID: Error = Error::Invalid("搜索索引中的文档结构无效");
const LARGE: Error = Error::Invalid("文档过大，无法构建块索引");

pub(super) struct Index {
    pub db: Connection,
    stamp: Option<(i64, u64)>,
}

impl Index {
    pub fn new() -> Result<Self> {
        // An empty SQLite filename creates a private temporary file removed
        // automatically at close. Keep the page cache small, spill to disk.
        let db = Connection::open("")?;
        db.execute_batch("
            PRAGMA cache_size=-4096;
            PRAGMA temp_store=FILE;
            PRAGMA mmap_size=0;
            PRAGMA synchronous=OFF;
            PRAGMA journal_mode=OFF;
            PRAGMA max_page_count=1048576;
            PRAGMA trusted_schema=OFF;
            CREATE TABLE docs(
                note INTEGER PRIMARY KEY,revision INTEGER,book INTEGER,box TEXT,book_name TEXT,
                parent INTEGER,root TEXT,title TEXT,local INTEGER,workspace INTEGER,path TEXT,hpath TEXT
            );
            CREATE INDEX parents ON docs(parent);
            CREATE INDEX doc_roots ON docs(root);
            CREATE TABLE blocks(
                note INTEGER,ordinal INTEGER,id TEXT,owner TEXT,kind TEXT,sub TEXT,
                sort INTEGER,created TEXT,updated TEXT,name TEXT,alias TEXT,tag TEXT,
                content TEXT,fcontent TEXT,ial TEXT,plain TEXT
            );
            CREATE INDEX blocks_by_note ON blocks(note,ordinal);
            CREATE INDEX blocks_by_id ON blocks(id);
            CREATE INDEX blocks_by_owner ON blocks(note,owner);
            CREATE VIRTUAL TABLE ft USING fts5(content,name,alias,tag,rank_length,tokenize='ascii');
            CREATE TABLE incoming(note INTEGER,target TEXT,source TEXT,is_ref INTEGER,PRIMARY KEY(note,target,source)) WITHOUT ROWID;
            CREATE TABLE anchors(note INTEGER,target TEXT,source TEXT,anchor TEXT);
            CREATE INDEX anchor_target ON anchors(target);
            CREATE INDEX anchor_note ON anchors(note,source,target);
            CREATE INDEX incoming_target ON incoming(target);
            CREATE TABLE labels(note INTEGER,label TEXT,source TEXT,kind TEXT); CREATE INDEX labels_by_note ON labels(note);
            CREATE TABLE hits(block INTEGER PRIMARY KEY,source INTEGER,score REAL);
            CREATE TABLE stage(note INTEGER PRIMARY KEY);
        ")?;
        Ok(Self { db, stamp: None })
    }
    pub fn refresh(&mut self, source: &Connection, signal: &super::Signal) -> Result<()> {
        let version = source.pragma_query_value(None, "data_version", |r| r.get(0))?;
        let stamp = (version, source.total_changes());
        if self.stamp == Some(stamp) {
            return Ok(());
        }
        let tx = self.db.transaction()?;
        tx.execute_batch("DELETE FROM stage;")?;
        {
            let mut notes=source.prepare_cached("
                SELECT n.id,n.revision,n.book,b.source_path,b.name,n.parent,n.title,n.source_id,b.workspace
                FROM notes n JOIN books b ON n.book=b.id
                LEFT JOIN resources r ON r.workspace=b.workspace AND r.path=b.source_path||'/.siyuan/conf.json'
                WHERE n.trash=0 AND coalesce(json_extract(CAST(coalesce(r.edited,r.data) AS TEXT),'$.closed'),0)=0
                  AND coalesce(json_extract(CAST(coalesce(r.edited,r.data) AS TEXT),'$.encrypted'),0)=0
                ORDER BY n.id")?;
            let mut rows = notes.query([])?;
            let mut stage = tx.prepare_cached("INSERT INTO stage VALUES(?)")?;
            let mut update=tx.prepare_cached("INSERT INTO docs(note,revision,book,box,book_name,parent,title)
                VALUES (?,?,?,?,?,?,?) ON CONFLICT(note) DO UPDATE SET revision=excluded.revision,
                book=excluded.book,box=excluded.box,book_name=excluded.book_name,parent=excluded.parent,
                title=excluded.title WHERE docs.revision<>excluded.revision OR docs.book<>excluded.book
                OR docs.parent IS NOT excluded.parent OR docs.title<>excluded.title
                OR docs.box<>excluded.box OR docs.book_name<>excluded.book_name")?;
            let mut fetch=source.prepare_cached("SELECT structure,CASE WHEN structure IS NULL THEN body END,updated FROM notes WHERE id=?")?;
            while let Some(row) = rows.next()? {
                signal.check()?;
                let note: i64 = row.get(0)?;
                let book: i64 = row.get(2)?;
                let folder = row
                    .get::<_, Option<String>>(3)?
                    .unwrap_or_else(|| format!("local-{book}"));
                if row.get::<_, Option<String>>(7)?.as_deref() == Some(folder.as_str()) {
                    continue;
                }
                let title: String = row.get(6)?;
                stage.execute([note])?;
                let changed = update.execute(params![
                    note,
                    row.get::<_, i64>(1)?,
                    book,
                    folder,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    title
                ])?;
                if changed == 0 {
                    continue;
                }
                if self.stamp.is_some() {
                    remove(&tx, note)?;
                }
                let mut raw = fetch.query([note])?;
                let data = raw.next()?.ok_or(INVALID)?;
                let mut doc = if let Some(text) = data.get::<_, Option<String>>(0)? {
                    serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}'))
                        .map_err(|_| INVALID)?
                } else {
                    json!({"ID":format!("local-{note}"),"Type":"NodeDocument","Children":[
                       {"ID":format!("body-{note}"),"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":data.get::<_,String>(1)?}]}]})
                };
                let local = !valid(id(&doc)) || !valid(&folder);
                if local && id(&doc).is_empty() {
                    doc["ID"] = json!(format!("local-{note}"));
                }
                tx.prepare_cached("UPDATE docs SET root=?,local=?,workspace=? WHERE note=?")?
                    .execute((id(&doc), local, row.get::<_, Option<i64>>(8)?, note))?;
                let mut ordinal = 0;
                let mut budget = 64usize * 1024 * 1024;
                let mut visit = |node: &Value, parent: &str| -> Result<()> {
                    signal.check()?;
                    if kind(node) == "NodeAttributeView" {
                        return Ok(());
                    }
                    let item = Block::new(node, parent, &title);
                    budget = budget
                        .checked_sub(item.content.len() + item.first.len() + item.tag.len() + 128)
                        .ok_or(LARGE)?;
                    item.insert(&tx, note, ordinal)?;
                    ordinal += 1;
                    Ok(())
                };
                if local && !valid(id(&doc)) {
                    visit(&doc, "")?;
                    for n in children(&doc) {
                        visit(n, id(&doc))?;
                    }
                } else {
                    walk(&doc, "", &mut visit)?;
                }
                if doc.get("DocumentTitle").is_some()
                    && let Some(title) = crate::rich_title::read(&doc)?
                {
                    let mut plain = String::new();
                    for node in &title.nodes {
                        refs(&tx, note, node, id(&doc))?;
                        append_plain(node, &mut plain);
                    }
                    tx.prepare_cached("UPDATE blocks SET plain=? WHERE note=? AND ordinal=0")?
                        .execute((plain, note))?;
                }
                refs(&tx, note, &doc, "")?;
            }
        }
        if self.stamp.is_some() {
            let mut removed =
                tx.prepare("SELECT note FROM docs WHERE note NOT IN (SELECT note FROM stage)")?;
            let mut rows = removed.query([])?;
            while let Some(row) = rows.next()? {
                signal.check()?;
                remove(&tx, row.get(0)?)?;
            }
        }
        // Parent changes affect descendants even when their revisions are
        // unchanged. Recalculate paths from metadata, never from source_path.
        tx.execute_batch("DELETE FROM docs WHERE note NOT IN (SELECT note FROM stage);
            UPDATE docs SET path=NULL,hpath=NULL;
            WITH RECURSIVE tree(note,path,hpath,depth) AS (
                SELECT note,'/'||root,'/'||title,1 FROM docs WHERE parent IS NULL
                  OR NOT EXISTS(SELECT 1 FROM docs p WHERE p.note=docs.parent AND p.book=docs.book)
                UNION ALL
                SELECT c.note,t.path||'/'||c.root,t.hpath||'/'||c.title,t.depth+1 FROM docs c
                JOIN tree t ON t.note=c.parent JOIN docs p ON p.note=t.note AND p.book=c.book WHERE t.depth<129
            ) UPDATE docs SET path=tree.path||'.sy',hpath=tree.hpath FROM tree WHERE docs.note=tree.note;
            DELETE FROM stage;")?;
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM docs WHERE path IS NULL)",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(INVALID);
        }
        tx.commit()?;
        self.stamp = Some(stamp);
        Ok(())
    }
}

fn remove(db: &Connection, note: i64) -> Result<()> {
    for statement in [
        "DELETE FROM ft WHERE rowid IN (SELECT rowid FROM blocks WHERE note=?)",
        "DELETE FROM blocks WHERE note=?",
        "DELETE FROM incoming WHERE note=?",
        "DELETE FROM anchors WHERE note=?",
        "DELETE FROM labels WHERE note=?",
    ] {
        db.prepare_cached(statement)?.execute([note])?;
    }
    Ok(())
}

fn refs(db: &Connection, note: i64, node: &Value, owner: &str) -> Result<()> {
    let owner = if is_block(node) && !id(node).is_empty() {
        id(node)
    } else {
        owner
    };
    if kind(node) == "NodeDocument" {
        if let Some(tags) = node["Properties"]["tags"].as_str() {
            for label in decode(tags).split(',').filter(|s| !s.is_empty()) {
                db.prepare_cached("INSERT INTO labels VALUES(?,?,?,?)")?
                    .execute((note, label, owner, "tag"))?;
            }
        }
    } else if kind(node) == "NodeTextMark" {
        let has = |t: &str| {
            node["TextMarkType"]
                .as_str()
                .is_some_and(|s| s.split_whitespace().any(|v| v == t))
        };
        if has("tag") {
            db.prepare_cached("INSERT INTO labels VALUES(?,?,?,?)")?
                .execute((note, siyuan::mark_text(node), owner, "textmark tag"))?;
        }
        let target = if has("a") {
            node["TextMarkAHref"]
                .as_str()
                .and_then(|s| s.strip_prefix("siyuan://blocks/"))
                .and_then(|s| s.split('?').next())
        } else if has("block-ref") {
            node["TextMarkBlockRefID"].as_str()
        } else {
            None
        };
        if let Some(target) = target {
            if !has("a") {
                db.prepare_cached("INSERT INTO anchors VALUES(?,?,?,?)")?
                    .execute((
                        note,
                        target,
                        owner,
                        node["TextMarkTextContent"].as_str().unwrap_or_default(),
                    ))?;
            }
            db.prepare_cached("INSERT INTO incoming VALUES(?,?,?,?) ON CONFLICT DO UPDATE SET is_ref=max(is_ref,excluded.is_ref)")?
                .execute((note, target, owner,!has("a")))?;
        }
    }
    for child in children(node) {
        refs(db, note, child, owner)?;
    }
    Ok(())
}

pub(in crate::api) fn sort(kind: &str) -> i64 {
    match kind {
        "NodeDocument" => 0,
        "NodeHeading" => 5,
        "NodeParagraph" | "NodeCodeBlock" | "NodeMathBlock" | "NodeTable" | "NodeHTMLBlock" => 10,
        "NodeList" | "NodeListItem" | "NodeMindmap" | "NodeMindmapItem" | "NodeBlockquote" => 20,
        "NodeSuperBlock" => 30,
        _ => 100,
    }
}

fn tags(n: &Value, out: &mut Vec<String>) {
    if kind(n) == "NodeDocument" {
        if let Some(tags) = n["Properties"]["tags"].as_str() {
            for t in decode(tags)
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                out.push(format!("#{t}#"));
            }
        }
        return;
    }
    if kind(n) == "NodeTextMark"
        && n["TextMarkType"]
            .as_str()
            .is_some_and(|s| s.split_ascii_whitespace().any(|t| t == "tag"))
    {
        out.push(format!("#{}#", siyuan::mark_text(n)));
    }
    for child in children(n) {
        tags(child, out);
    }
}

pub(in crate::api) struct Block<'a> {
    node: &'a Value,
    parent: &'a str,
    pub(in crate::api) content: String,
    pub(in crate::api) first: String,
    pub(in crate::api) tag: String,
}

impl<'a> Block<'a> {
    pub(in crate::api) fn new(node: &'a Value, parent: &'a str, title: &str) -> Self {
        let mut content = String::new();
        let mut first = String::new();
        if kind(node) == "NodeDocument" {
            content.push_str(title);
            first.push_str(title);
        } else {
            static_content(node, &mut content);
            if container(node) {
                let mut leaf = node;
                while container(leaf) {
                    let Some(next) = children(leaf).iter().find(|c| is_block(c)) else {
                        break;
                    };
                    leaf = next;
                }
                static_content(leaf, &mut first);
            }
        }
        let mut tag = vec![];
        tags(node, &mut tag);
        Self {
            node,
            parent,
            content: normalize(&content),
            first: normalize(&first),
            tag: tag.join(" "),
        }
    }
    fn insert(&self, db: &Connection, note: i64, ordinal: usize) -> Result<()> {
        let node = self.node;
        let key = id(node);
        let ty = kind(node);
        let attr = |name: &str| decode(node["Properties"][name].as_str().unwrap_or_default());
        let name = attr("name");
        let alias = attr("alias");
        let mut fields = properties(node);
        let attrs = fields.as_object_mut().ok_or(INVALID)?;
        attrs.remove("memo");
        for value in attrs.values_mut() {
            *value = json!(ial(value.as_str().unwrap_or_default()));
        }
        let block = db
            .prepare_cached("INSERT INTO blocks VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")?
            .insert(params![
                note,
                ordinal,
                key,
                self.parent,
                ty,
                subtype(node),
                sort(ty),
                key.get(..14).unwrap_or_default(),
                attr("updated"),
                name,
                alias,
                self.tag,
                self.content,
                self.first,
                fields.to_string(),
                plain_override(node, &self.content)
            ])?;
        // The native BM25 document length includes IAL and first-leaf
        // text even though neither is a public search column. Represent
        // their lengths, never their private values, with a disjoint token.
        let length = fields.to_string().chars().count() + self.first.chars().count();
        db.prepare_cached(
            "INSERT INTO ft(rowid,content,name,alias,tag,rank_length) VALUES(?,?,?,?,?,?)",
        )?
        .execute(params![
            block,
            syntax::encode(&self.content),
            syntax::encode(&name),
            syntax::encode(&alias),
            syntax::encode(&self.tag),
            "z ".repeat(length.min(65536))
        ])?;
        Ok(())
    }
}

// A mention must occur in visible ordinary text. Keep an alternative only
// where the searchable representation includes links, code, URLs or math.
fn append_plain(node: &Value, out: &mut String) {
    match kind(node) {
        "NodeText" => out.push_str(node["Data"].as_str().unwrap_or_default()),
        "NodeTextMark"
            if !node["TextMarkType"]
                .as_str()
                .unwrap_or_default()
                .split_whitespace()
                .any(|t| {
                    matches!(
                        t,
                        "block-ref" | "a" | "code" | "inline-math" | "tag" | "file-annotation-ref"
                    )
                }) =>
        {
            out.push_str(&siyuan::mark_text(node))
        }
        "NodeTextMark" | "NodeCodeSpan" | "NodeLink" | "NodeImage" | "NodeInlineMath"
        | "NodeInlineHTML" | "NodeBlockRef" => out.push('\0'),
        _ => {
            for n in children(node) {
                append_plain(n, out)
            }
        }
    }
}
fn plain_override(node: &Value, content: &str) -> Option<String> {
    if !matches!(kind(node), "NodeHeading" | "NodeParagraph" | "NodeTable") {
        return None;
    }
    let mut out = String::new();
    append_plain(node, &mut out);
    (out != content).then_some(out)
}
