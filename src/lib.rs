pub mod anchors;
pub mod api;
pub mod assets;
pub mod attributes;
pub mod av;
pub mod backup;
pub mod block_dom;
pub mod blocks;
pub mod book_state;
pub mod cards;
mod chunker;
pub mod clipboard;
pub mod duplicate;
#[cfg(target_os = "linux")]
pub mod encrypted_notebook;
mod export;
mod format;
pub mod graph;
pub mod inline_object;
#[cfg(target_os = "linux")]
pub mod instance;
pub mod launch;
pub mod live;
pub mod local_sync;
pub mod markdown;
pub mod math;
pub mod math_edit;
pub mod mcp;
pub mod md_import;
#[cfg(target_os = "linux")]
pub mod md_tree;
pub mod media;
pub mod native_history;
pub mod navigation;
mod notebook;
mod notebook_document;
pub mod ocr;
pub mod ocr_cache;
pub mod ocr_engine;
mod ocr_links;
pub mod organize;
pub mod outline_edit;
pub mod package;
mod paragraph;
pub mod pdf;
pub mod plugin_data;
pub mod plugin_runtime;
pub mod plugins;
pub mod preview;
pub mod renderer_config;
mod renderer_media;
pub mod renderer_recent;
pub mod renderer_styles;
pub mod repository;
pub mod rich_table;
pub mod rich_title;
pub mod search;
mod siyuan;
pub mod slash;
pub mod source_block;
pub mod spaces;
pub mod tab_heads;
pub mod table_edit;
pub mod tags;
pub mod templates;
pub mod title_edit;
mod unique_json;
pub mod web_export;
mod worker;
pub mod workspace;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("数据库错误：{0}")]
    Db(#[from] rusqlite::Error),
    #[error("文件读写失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("导入失败：{0}")]
    File(String),
    #[error("笔记已在其他窗口更改，请另存副本以保留当前编辑")]
    Conflict,
    #[error("{msg}")]
    Api {
        code: i64,
        msg: String,
        data: serde_json::Value,
    },
    #[error("{0}")]
    Invalid(&'static str),
}

pub type Result<T> = std::result::Result<T, Error>;
pub struct Store(Connection, av::CoverCache, api::fulltext::Cache);
#[derive(Debug, Serialize)]
pub struct Link {
    pub id: i64,
    pub title: String,
    pub incoming: bool,
}

#[derive(Serialize, Debug)]
pub struct Book {
    pub id: i64,
    pub name: String,
    pub workspace: Option<i64>,
}
#[derive(Serialize, Debug)]
pub struct Note {
    pub id: i64,
    pub book: i64,
    pub title: String,
    pub body: String,
    pub revision: i64,
    pub trash: bool,
    pub imported: bool,
    pub structured: bool,
    pub notebook_document: bool,
}
#[derive(Serialize, Debug)]
pub struct Summary {
    pub id: i64,
    pub title: String,
    pub preview: String,
    pub updated: i64,
}
#[derive(Deserialize, Serialize, Debug)]
pub struct Draft {
    pub title: String,
    pub body: String,
}
#[derive(Serialize, Debug)]
pub struct Version {
    pub revision: i64,
    pub updated: i64,
    pub title: String,
}

fn check(d: &Draft) -> Result<()> {
    if d.title.len() > 4096
        || d.body.len() > 8 * 1024 * 1024
        || d.title.contains('\0')
        || d.body.contains('\0')
    {
        return Err(Error::Invalid("笔记过大或包含空字符"));
    }
    Ok(())
}
impl Store {
    /// Open a current database for querying without creating or migrating it.
    pub fn read_only(path: impl AsRef<Path>) -> Result<Self> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.execute_batch("PRAGMA trusted_schema=OFF;")?;
        backup::verify(&db)?;
        book_state::init(&db, true)?;
        db.execute_batch("PRAGMA query_only=ON;")?;
        Ok(Self(db, Default::default(), Default::default()))
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::prepare(Connection::open(path)?)
    }

    /// Explicit write integrations must name an existing, current profile.
    /// Do not create a database on a typo or migrate an unrelated SQLite file.
    pub fn open_writer(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if !path.is_file() {
            return Err(Error::Invalid("需要现有数据库文件"));
        }
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        backup::verify(&db)?;
        Self::prepare(db)
    }

    fn prepare(mut db: Connection) -> Result<Self> {
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;",
        )?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version = tx.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?;
        match version {
            0 => tx.execute_batch(include_str!("schema.sql"))?,
            1..=6 => (),
            _ => return Err(Error::Invalid("数据库版本过新，请升级应用")),
        }
        if version < 2 {
            tx.execute_batch(include_str!("links.sql"))?;
        }
        if version < 3 {
            tx.execute_batch(include_str!("workspace.sql"))?;
        }
        if version < 4 {
            tx.execute_batch(include_str!("blocks.sql"))?;
        }
        if version < 5 {
            tx.execute_batch(
                "ALTER TABLE resources ADD COLUMN edited BLOB;
                ALTER TABLE resources ADD COLUMN revision INTEGER NOT NULL DEFAULT 1;
                PRAGMA user_version=5;",
            )?;
        }
        if version < 6 {
            tx.execute_batch(
                "CREATE TABLE attachments(
                id INTEGER PRIMARY KEY, note INTEGER NOT NULL REFERENCES notes(id),
                path TEXT NOT NULL UNIQUE, data BLOB NOT NULL);
                CREATE INDEX attachments_by_note ON attachments(note);
                PRAGMA user_version=6;",
            )?;
        }
        tx.execute_batch("CREATE TABLE IF NOT EXISTS workspace_origins(
            workspace INTEGER PRIMARY KEY REFERENCES workspaces(id),
            full_import INTEGER NOT NULL);
            UPDATE main.books SET source_path=strftime('%Y%m%d%H%M%S','now','localtime')||'-'||lower(substr(hex(randomblob(5)),1,7))
            WHERE workspace IS NULL AND source_path IS NULL;")?;
        // The old by_book prefix could filter trash, but could not serve
        // global recency or break timestamp ties without a temporary sort.
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS source_file ON notes(source_path) WHERE source_path IS NOT NULL;
             CREATE INDEX IF NOT EXISTS recent_notes ON notes(trash,updated DESC,id DESC);
             CREATE INDEX IF NOT EXISTS recent_book ON notes(trash,book,updated DESC,id DESC);
             CREATE INDEX IF NOT EXISTS active_book ON notes(book,id DESC) WHERE trash=0;
             DROP INDEX IF EXISTS by_book;",
        )?;
        siyuan::migrate_titles(&tx)?;
        // Provenance for the renderer only. A legacy book with the same
        // name cannot safely be identified as an untouched placeholder.
        if version == 0 {
            tx.execute(
                "INSERT INTO migrations(name)
                SELECT 'bootstrap-book-v1:'||source_path FROM main.books
                WHERE id=1 AND workspace IS NULL AND name='我的笔记'",
                [],
            )?;
        }
        siyuan::migrate_bodies(&tx)?;
        if tx.execute(
            "INSERT OR IGNORE INTO migrations(name) VALUES('inline-title-index-v1')",
            [],
        )? != 0
        {
            // Previous builds refused rich title sources during import.
            tx.execute_batch(include_str!("title_refs.sql"))?;
        }
        ocr::init(&tx)?;
        pdf::init(&tx)?;
        local_sync::init(&tx)?;
        native_history::init(&tx)?;
        tags::init(&tx)?;
        plugins::init(&tx)?;
        book_state::init(&tx, false)?;
        tx.commit()?;
        Ok(Self(db, Default::default(), Default::default()))
    }
    pub fn books(&self) -> Result<Vec<Book>> {
        let mut q = self
            .0
            .prepare("SELECT id,name,workspace FROM books ORDER BY pinned DESC,workspace,sort,CASE WHEN workspace IS NOT NULL THEN source_path END DESC,id")?;
        Ok(q.query_map([], |r| {
            Ok(Book {
                id: r.get(0)?,
                name: r.get(1)?,
                workspace: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn list(
        &self,
        book: Option<i64>,
        trash: bool,
        query: &str,
        offset: u32,
    ) -> Result<Vec<Summary>> {
        let query = query.trim();
        if query.len() > 1024 || query.contains('\0') {
            return Err(Error::Invalid("搜索词无效"));
        }
        let indexed = query.chars().count() >= 3;
        let clause = if indexed {
            "id IN (SELECT rowid FROM search WHERE search MATCH ?3)"
        } else {
            "(?3='' OR instr(lower(title),lower(?3)) OR instr(lower(body),lower(?3)))"
        };
        let clause = if !query.is_empty() && !trash && self.prepare_ocr_search()? {
            let image_match = if indexed {
                "SELECT rowid FROM ocr_fts WHERE ocr_fts MATCH ?3"
            } else {
                "SELECT asset FROM ocr_texts WHERE instr(lower(text),lower(?3))"
            };
            format!(
                "({clause} OR id IN (SELECT note FROM visible_ocr WHERE asset IN ({image_match})))"
            )
        } else {
            clause.to_owned()
        };
        let needle = if indexed {
            format!("\"{}\"", query.replace('"', "\"\""))
        } else {
            query.to_string()
        };
        let scope = if book.is_some() { "book=?1 AND" } else { "" };
        let mut q = self.0.prepare(&format!(
            "SELECT id,title,substr(body,1,100),updated FROM notes
             WHERE {scope} trash=?2 AND {clause}
             ORDER BY updated DESC,id DESC LIMIT 100 OFFSET ?4"
        ))?;
        Ok(q.query_map(params![book, trash, needle, offset], |r| {
            Ok(Summary {
                id: r.get(0)?,
                title: r.get(1)?,
                preview: r.get(2)?,
                updated: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn get(&self, id: i64) -> Result<Note> {
        Ok(self.0.query_row(
            concat!("SELECT n.id,n.book,n.title,n.body,n.revision,n.trash,n.source_id IS NOT NULL,n.structure IS NOT NULL,",
               include_str!("notebook_document.sql"), " FROM notes n JOIN books b ON b.id=n.book WHERE n.id=?"),
            [id],
            |r| {
                Ok(Note {
                    id: r.get(0)?,
                    book: r.get(1)?,
                    title: r.get(2)?,
                    body: r.get(3)?,
                    revision: r.get(4)?,
                    trash: r.get(5)?,
                    imported: r.get(6)?,
                    structured:r.get(7)?,
                    notebook_document: r.get(8)?,
                })
            },
        )?)
    }
    pub fn create(&self, book: i64, d: Draft) -> Result<i64> {
        check(&d)?;
        self.0.execute(
            "INSERT INTO main.notes(book,title,body) VALUES(?,?,?)",
            params![book, d.title, d.body],
        )?;
        Ok(self.0.last_insert_rowid())
    }
    pub fn import(&mut self, book: i64, files: Vec<String>) -> Result<Vec<i64>> {
        if files.is_empty()
            || files.len() > 500
            || files.iter().map(String::len).sum::<usize>() > 32 * 1024 * 1024
        {
            return Err(Error::Invalid(
                "每批可导入 1 至 500 个文件，总计不超过 32 MiB",
            ));
        }
        let tx = self.0.transaction()?;
        let mut ids = Vec::new();
        for raw in files {
            let (source_id, d) = siyuan::parse(&raw)?;
            check(&d)?;
            if siyuan::existing_document(&tx, &source_id)?.is_some() {
                return Err(Error::Invalid("发现重复的思源文档，整批导入已取消"));
            }
            tx.execute(
                "INSERT INTO main.notes(book,title,body,source_id,source) VALUES(?,?,?,?,?)",
                params![book, d.title, d.body, source_id, raw],
            )?;
            ids.push(tx.last_insert_rowid());
        }
        tx.commit()?;
        Ok(ids)
    }
    pub fn links(&self, id: i64) -> Result<Vec<Link>> {
        let mut stmt = self.0.prepare(
            concat!(include_str!("adjacent.sql"),
                "SELECT n.id,n.title,0 AS incoming FROM adjacent a JOIN notes n ON a.other=n.id WHERE a.outgoing>0
                 UNION ALL
                 SELECT n.id,n.title,1 FROM adjacent a JOIN notes n ON a.other=n.id WHERE a.incoming>0
                 ORDER BY 3,2,1"),
        )?;
        Ok(stmt
            .query_map([id], |r| {
                Ok(Link {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    incoming: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn original(&self, id: i64) -> Result<String> {
        Ok(self
            .0
            .query_row("SELECT source FROM notes WHERE id=?", [id], |r| r.get(0))?)
    }
    pub fn save(&self, id: i64, revision: i64, d: Draft) -> Result<i64> {
        check(&d)?;
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let (same, mut structure, changed): (bool, Option<String>, bool) = tx
            .query_row(
                "SELECT body=?,structure,title<>? FROM notes WHERE id=? AND revision=? AND trash=0",
                params![d.body, d.title, id, revision],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or(Error::Conflict)?;
        if let Some(raw) = structure.as_ref() {
            let mut root: serde_json::Value =
                serde_json::from_str(raw.trim_start_matches('\u{feff}'))
                    .map_err(|_| Error::Invalid("文档结构无效"))?;
            siyuan::write_title(&mut root, &d.title)?;
            if changed {
                self.sync_notebook_title(id, revision, &d.title, &mut root)?;
            }
            let now = blocks::stamp(&self.0)?;
            blocks::touch(&mut root, &now)?;
            if !same {
                if siyuan::has_rich_table(&root) {
                    return Err(Error::Invalid(
                        "含富文本表格的文档不能整体转换为纯文本，请使用块编辑",
                    ));
                }
                let mut paragraphs = vec![];
                for part in d.body.split("\n\n") {
                    if paragraphs.len() >= 50000 {
                        return Err(Error::Invalid("段落过多"));
                    }
                    paragraphs.push(blocks::paragraph(&self.0, &now, part)?);
                }
                root["Children"] = serde_json::Value::Array(paragraphs);
            }
            structure = Some(root.to_string());
        }
        let next = self.write_revision(id, revision, d, structure)?;
        tx.commit()?;
        Ok(next)
    }
    pub fn trash(&self, id: i64, revision: i64, trash: bool) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if trash && notebook::document_book(&tx, id)?.is_some() {
            return Err(Error::Invalid("笔记本文档不能移到回收站"));
        }
        let changed = tx.execute(
            "UPDATE main.notes SET trash=?,revision=revision+1,updated=unixepoch()
             WHERE id=? AND revision=? AND trash<>?",
            params![trash, id, revision, trash],
        )?;
        if changed == 0 {
            return Err(Error::Conflict);
        }
        tx.commit()?;
        Ok(())
    }
    pub fn history(&self, id: i64) -> Result<Vec<Version>> {
        let mut q = self.0.prepare(
            "SELECT revision,updated,title FROM history WHERE note=?1 AND EXISTS(SELECT 1 FROM notes WHERE id=?1) ORDER BY revision DESC",
        )?;
        Ok(q.query_map([id], |r| {
            Ok(Version {
                revision: r.get(0)?,
                updated: r.get(1)?,
                title: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn restore(&self, id: i64, revision: i64, version: i64) -> Result<i64> {
        let tx = self.0.unchecked_transaction()?;
        let next = self.restore_revision(id, revision, version)?;
        tx.commit()?;
        Ok(next)
    }
    // A tag batch may restore several notes in the same outer transaction.
    fn restore_revision(&self, id: i64, revision: i64, version: i64) -> Result<i64> {
        let (mut d, mut structure): (Draft, Option<String>) = self.0.query_row(
            "SELECT title,body,structure FROM history WHERE note=? AND revision=?",
            params![id, version],
            |r| {
                Ok((
                    Draft {
                        title: r.get(0)?,
                        body: r.get(1)?,
                    },
                    r.get(2)?,
                ))
            },
        )?;
        if let Some(raw) = structure.as_deref()
            && let Some(body) = siyuan::upgraded_body(raw, &d.body)
        {
            d.body = body;
        }
        if notebook::document_book(&self.0, id)?.is_some() {
            let raw = structure
                .as_deref()
                .ok_or(Error::Invalid("历史版本缺少笔记本文档结构"))?;
            let mut root = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
                .map_err(|_| Error::Invalid("历史文档结构无效"))?;
            self.sync_notebook_title(id, revision, &d.title, &mut root)?;
            structure = Some(root.to_string());
        }
        let removed = blocks::removed_ids(&self.0, id, structure.as_deref().unwrap_or("{}"))?;
        let next = self.write_revision(id, revision, d, structure)?;
        blocks::check_unlinked(&self.0, id, &removed)?;
        Ok(next)
    }
}
