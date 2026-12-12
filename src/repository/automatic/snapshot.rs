//! A consistent read-only SQL projection streamed straight to DejaVu. No
//! checkout or plaintext tree, no writes to the profile DB or import path.
use super::{Error, MAX_BYTES, MAX_FILES, Result, Shared};
use crate::{
    Store,
    api::valid,
    export::Target,
    repository::{
        self, Aes256Gcm, Chunker, Entry, Index, hash, json, merge::links::Audit, millis, object,
        private_dir, put, random_id, relative, save, seal, webdav::graph,
    },
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::TempDir;

const LIMIT: Error = Error::Invalid("超出自动备份的范围或容量限制，请改用手动快照");
const STALE: Error = Error::Invalid("工作空间数据或文件已变化，请重新预览");
const DIFFERENT: Error = Error::Invalid("远端与所选范围的笔记本不一致，请使用独立目录或桶");
type Stamp = (u64, u64);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Book {
    pub id: i64,
    pub name: String,
    pub folder: String,
    pub closed: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Change {
    pub path: String,
    pub kind: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct Contents {
    pub snapshot: String,
    pub books: Vec<Book>,
    pub files: usize,
    pub bytes: u64,
    pub documents: usize,
    pub assets: usize,
    pub views: usize,
    pub dependencies: usize,
    pub unscanned: usize,
    pub unresolved: usize,
    pub additions: usize,
    pub modified: usize,
    pub removed: usize,
    pub changes: Vec<Change>,
    pub digest: String,
}

impl Contents {
    pub fn changed(&self) -> bool {
        self.additions + self.modified + self.removed > 0
    }
}

pub(super) struct Database {
    pub(super) store: Store,
    path: PathBuf,
    stamp: Stamp,
    dir: Stamp,
    pub profile: PathBuf,
    pub book: i64,
}

fn stamp(path: &Path, dir: bool) -> Result<Stamp> {
    let meta = path.symlink_metadata()?;
    if (dir && !meta.is_dir()) || (!dir && (!meta.is_file() || meta.nlink() != 1)) {
        return Err(STALE);
    }
    Ok((meta.dev(), meta.ino()))
}

impl Database {
    pub fn open(profile: &Path, book: i64) -> Result<Self> {
        if !profile.is_absolute() || profile.canonicalize()? != profile {
            return Err(STALE);
        }
        let dir = stamp(profile, true)?;
        let path = profile.join("notes.sqlite");
        let inode = stamp(&path, false)?;
        let db = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.execute_batch("PRAGMA temp_store=MEMORY; PRAGMA trusted_schema=OFF;")?;
        if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? != 6 {
            return Err(STALE);
        }
        crate::book_state::init(&db, true)?;
        // OCR's ordinary exporter refreshes pending note links. Resolve
        // links for the selected books only in a private temp schema.
        db.execute_batch(
            "CREATE TEMP TABLE ocr_pending(note INTEGER PRIMARY KEY);
            CREATE TEMP TABLE ocr_links(note INTEGER,asset INTEGER,block TEXT,
                PRIMARY KEY(note,asset,block)) WITHOUT ROWID;
            CREATE TEMP VIEW visible_ocr AS SELECT * FROM temp.ocr_links;",
        )?;
        let result = Self {
            store: Store(db, Default::default(), Default::default()),
            path,
            stamp: inode,
            dir,
            profile: profile.to_path_buf(),
            book,
        };
        result.version()?;
        Ok(result)
    }
    pub fn version(&self) -> Result<i64> {
        if self.stamp != stamp(&self.path, false)?
            || self.dir != stamp(&self.profile, true)?
            || self.profile.canonicalize()? != self.profile
        {
            return Err(STALE);
        }
        Ok(self
            .store
            .0
            .query_row("PRAGMA data_version", [], |row| row.get(0))?)
    }

    pub fn capture(
        &self,
        base: Option<&Archive>,
        cipher: &Aes256Gcm,
        signal: &Shared,
    ) -> Result<Candidate> {
        self.capture_limited(base, cipher, signal, (MAX_FILES, MAX_BYTES))
    }
    pub(super) fn capture_limited(
        &self,
        base: Option<&Archive>,
        cipher: &Aes256Gcm,
        signal: &Shared,
        limits: (usize, u64),
    ) -> Result<Candidate> {
        let generation = self.version()?;
        let directory = private_dir(&self.profile)?;
        let root = directory.path().join("repo");
        fs::create_dir(&root)?;
        let previous = base
            .map(|old| old.copy_tip(&root, cipher, signal))
            .transpose()?
            .unwrap_or_default();
        let tx = self.store.0.unchecked_transaction()?;
        let books = scope(&tx, self.book)?;
        if base.is_some() {
            let remote = previous
                .keys()
                .filter_map(|p| p.strip_prefix('/')?.strip_suffix("/.siyuan/conf.json"))
                .collect::<BTreeSet<_>>();
            if books
                .iter()
                .map(|b| b.folder.as_str())
                .collect::<BTreeSet<_>>()
                != remote
            {
                return Err(DIFFERENT);
            }
        }
        tx.execute_batch("DELETE FROM temp.ocr_links; DELETE FROM temp.ocr_pending;")?;
        if tx
            .prepare("SELECT 1 FROM ocr_texts WHERE modified=1 LIMIT 1")?
            .exists([])?
        {
            for book in &books {
                tx.execute("INSERT INTO temp.ocr_pending SELECT id FROM main.notes WHERE book=? AND trash=0",[book.id])?;
            }
        }
        let mut builder = Builder::new(&root, cipher, signal, previous)?;
        let (mut files, mut remaining) = limits;
        self.store.export_contents(
            self.book,
            &mut Target::Stream(&mut |path, bytes| {
                files = files.checked_sub(1).ok_or(LIMIT)?;
                remaining = remaining.checked_sub(bytes.len() as u64).ok_or(LIMIT)?;
                builder.add(path, bytes)
            }),
        )?;
        tx.commit()?;
        let (contents, risks) = builder.finish(books)?;
        signal.checkpoint()?;
        if generation != self.version()? {
            return Err(STALE);
        }
        let archive = Archive {
            directory: Some(directory),
            root,
            tip: contents.snapshot.clone(),
        };
        Ok(Candidate {
            archive,
            contents,
            risks,
            generation,
        })
    }
}

fn scope(db: &Connection, book: i64) -> Result<Vec<Book>> {
    let workspace: Option<i64> = db
        .query_row(
            "SELECT workspace FROM available_books WHERE id=?",
            [book],
            |r| r.get(0),
        )
        .map_err(|_| STALE)?;
    let books = db
        .prepare(
            "SELECT id,name,source_path,closed FROM available_books
        WHERE id=?1 OR workspace=?2 ORDER BY id LIMIT 501",
        )?
        .query_map(params![book, workspace], |r| {
            Ok(Book {
                id: r.get(0)?,
                name: r.get(1)?,
                folder: r.get(2)?,
                closed: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if books.is_empty()
        || books.len() > 500
        || books
            .iter()
            .any(|b| !valid(&b.folder) || b.name.len() > 4096)
    {
        return Err(LIMIT);
    }
    Ok(books)
}

pub(super) struct Archive {
    pub(super) directory: Option<TempDir>,
    pub root: PathBuf,
    pub tip: String,
}

impl Archive {
    pub fn download(
        profile: &Path,
        remote: &repository::webdav::Remote,
        secret: &str,
        token: &str,
    ) -> Result<Self> {
        let directory = private_dir(profile)?;
        let root = directory.path().join("repo");
        let head = remote.pull_inner(&root, secret, Some(token), Some((MAX_FILES, MAX_BYTES)))?;
        Ok(Self {
            directory: Some(directory),
            root,
            tip: head.latest.ok_or(STALE)?,
        })
    }

    // Keep exactly the authenticated base snapshot and the new tip in
    // the next working repository. Never grow a private copy of all history.
    fn copy_tip(
        &self,
        to: &Path,
        cipher: &Aes256Gcm,
        signal: &Shared,
    ) -> Result<BTreeMap<String, Entry>> {
        if graph::local_head(&self.root)? != self.tip {
            return Err(STALE);
        }
        let packed = graph::local_index(&self.root, &self.tip)?;
        let index = graph::index(cipher, &self.tip, &packed)?;
        if index.count > MAX_FILES || index.size > MAX_BYTES {
            return Err(LIMIT);
        }
        let mut previous = BTreeMap::new();
        graph::inspect(
            &index,
            cipher,
            |id| {
                signal.checkpoint()?;
                let bytes = graph::local_object(&self.root, id)?;
                save(&object(to, id)?, &bytes)?;
                Ok(bytes)
            },
            |file| {
                previous.insert(file.path.clone(), file);
                Ok(())
            },
        )?;
        save(&to.join("indexes").join(&self.tip), &packed)?;
        Ok(previous)
    }

    pub fn keep(self) -> PathBuf {
        if let Some(directory) = self.directory {
            let _ = directory.keep();
        }
        self.root
    }
}

pub(super) struct Candidate {
    pub archive: Archive,
    pub contents: Contents,
    pub risks: BTreeSet<[u8; 32]>,
    pub generation: i64,
}

struct Builder<'a> {
    root: &'a Path,
    cipher: &'a Aes256Gcm,
    signal: &'a Shared,
    old: BTreeMap<String, Entry>,
    entries: BTreeMap<String, String>,
    paths: HashSet<String>,
    audit: Audit,
    changes: Vec<Change>,
    size: u64,
    created: i64,
}

impl<'a> Builder<'a> {
    fn new(
        root: &'a Path,
        cipher: &'a Aes256Gcm,
        signal: &'a Shared,
        old: BTreeMap<String, Entry>,
    ) -> Result<Self> {
        Ok(Self {
            root,
            cipher,
            signal,
            old,
            entries: BTreeMap::new(),
            paths: HashSet::new(),
            audit: Audit::default(),
            changes: Vec::new(),
            size: 0,
            created: millis(SystemTime::now())?,
        })
    }
    fn add(&mut self, path: &str, bytes: &[u8]) -> Result<()> {
        self.signal.checkpoint()?;
        let path = format!("/{path}");
        relative(&path)?;
        self.size += bytes.len() as u64;
        if self.size > MAX_BYTES
            || self.entries.len() >= MAX_FILES
            || path.len() > 4096
            || !self.paths.insert(path.to_lowercase())
            || path.chars().any(char::is_control)
        {
            return Err(LIMIT);
        }
        let mut file = Entry {
            path: path.clone(),
            updated: self.created,
            size: bytes.len() as u64,
            chunks: vec![],
            id: String::new(),
        };
        self.audit.add(&file, bytes)?;
        let mut chunks = Chunker::new(bytes);
        while let Some(data) = chunks.next_chunk()? {
            self.signal.checkpoint()?;
            let id = hash(data);
            put(self.root, self.cipher, &id, data)?;
            file.chunks.push(id);
        }
        let previous = self.old.remove(&path);
        let id = if let Some(old) = &previous
            && old.size == file.size
            && old.chunks == file.chunks
        {
            old.id.clone()
        } else {
            file.id = file.content_id();
            put(self.root, self.cipher, &file.id, &json(&file)?)?;
            self.changes.push(Change {
                path: path.clone(),
                kind: if previous.is_some() { "modify" } else { "add" },
            });
            file.id
        };
        self.entries.insert(path, id);
        Ok(())
    }

    fn finish(mut self, books: Vec<Book>) -> Result<(Contents, BTreeSet<[u8; 32]>)> {
        for path in self.old.into_keys() {
            self.changes.push(Change {
                path,
                kind: "remove",
            });
        }
        self.changes.sort_by(|a, b| a.path.cmp(&b.path));
        if self.entries.is_empty()
            || self.changes.iter().map(|c| c.path.len()).sum::<usize>() > 2 << 20
        {
            return Err(LIMIT);
        }
        let mut digest = Sha256::new();
        let (mut documents, mut assets, mut views) = (0, 0, 0);
        for (path, id) in &self.entries {
            if path.contains("/assets/") {
                assets += 1
            } else if path.contains("/storage/av/") {
                views += 1
            } else if path.ends_with(".sy") {
                documents += 1
            }
            digest.update(id.as_bytes());
        }
        if documents == 0 {
            return Err(Error::Invalid("没有可备份的文档，已停止自动发布"));
        }
        let (dependencies, unscanned, risks) = self.audit.finish();
        let index = Index {
            id: random_id()?,
            created: self.created,
            files: self.entries.values().cloned().collect(),
            count: self.entries.len(),
            size: self.size,
            verify: STANDARD.encode(seal(self.cipher, b"siyuan")?),
            memo: "obobsang backup".into(),
            device: random_id()?,
            name: "obobsang".into(),
            os: std::env::consts::OS.into(),
            check: String::new(),
        };
        save(
            &self.root.join("indexes").join(&index.id),
            &repository::compress(&json(&index)?)?,
        )?;
        save(&self.root.join("refs/latest"), index.id.as_bytes())?;
        let count = |kind: &str| self.changes.iter().filter(|c| c.kind == kind).count();
        Ok((
            Contents {
                snapshot: index.id,
                books,
                files: index.count,
                bytes: index.size,
                documents,
                assets,
                views,
                dependencies,
                unscanned,
                unresolved: risks.len().saturating_sub(unscanned),
                additions: count("add"),
                modified: count("modify"),
                removed: count("remove"),
                changes: self.changes,
                digest: digest
                    .finalize()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect(),
            },
            risks,
        ))
    }
}
