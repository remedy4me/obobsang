//! Optional, profile-local restart metadata. Never remember a source directory.
//! An existing DB must match the saved identity before we can migrate or open it.
//! Separate processes update a small file under a common lock; only a session's
//! current main window may update its position. Detaching a note is independent.
use super::{DEFAULT, Space, Target, private_file, resolve_base, valid_id};
use crate::{Error, Result, Store};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::Path,
};
use tempfile::NamedTempFile;

const SETTINGS: &str = "startup.json";
const INVALID: Error = Error::Invalid("启动设置损坏或不属于当前配置目录");
const STALE: Error = Error::Invalid("启动设置已变化，请重新打开工作空间设置");
const UNAVAILABLE: Error = Error::Invalid(
    "原工作空间不可用，未创建空库。请指定有效的 --space-id 或显式使用 --space-id=default",
);
const LIMIT: usize = 256 * 1024;
const FALLBACK: &str = "上次的工作空间已不可用，已打开现有默认库。请在切换工作空间中核对启动设置。";

/// An empty %u in a Linux desktop entry leaves just --open.
pub fn automatic(args: &[OsString]) -> bool {
    args.is_empty() || (args.len() == 1 && args[0] == "--open")
}

#[derive(Debug, Default)]
pub(super) struct Guard {
    existing: bool,
    expected: Option<String>,
    notice: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Position {
    pub book: Option<i64>,
    pub tree: bool,
    pub note: Option<i64>,
    pub owner: Option<i64>,
    pub revision: Option<i64>,
    pub top: u32,
}

#[derive(Debug, Serialize)]
pub struct Session {
    pub remember: bool,
    pub enabled: bool,
    pub version: String,
    pub lease: Option<String>,
    pub position: Option<Position>,
    pub notice: Option<&'static str>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pointer {
    id: String,
    key: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Slot {
    key: String,
    lease: String,
    position: Option<Position>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Preferences {
    profile: String,
    version: String,
    last: Option<Pointer>,
    slots: BTreeMap<String, Slot>,
}

fn random() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
fn hash(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(out, "{byte:02x}").unwrap();
    }
    out
}
fn profile(base: &Path) -> String {
    hash(base.as_os_str().as_encoded_bytes())
}

fn file(path: &Path, lock: bool) -> Result<Option<File>> {
    let mut options = OpenOptions::new();
    options.read(true).write(lock).create(lock);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        #[cfg(target_os = "linux")]
        options.custom_flags(
            (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
        );
    }
    match path.symlink_metadata() {
        Ok(meta) if !private_file(&meta) => return Err(INVALID),
        Ok(_) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if !lock {
                return Ok(None);
            }
        }
        Err(e) => return Err(e.into()),
    }
    let f = options.open(path)?;
    if !private_file(&f.metadata()?) {
        return Err(INVALID);
    }
    Ok(Some(f))
}
impl Preferences {
    fn load(base: &Path) -> Result<Self> {
        let Some(f) = file(&base.join(SETTINGS), false)? else {
            return Ok(Self {
                profile: profile(base),
                version: String::new(),
                last: None,
                slots: BTreeMap::new(),
            });
        };
        let mut bytes = Vec::new();
        f.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > LIMIT {
            return Err(INVALID);
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| INVALID)?;
        crate::unique_json::check(text).map_err(|_| INVALID)?;
        let prefs: Self = serde_json::from_str(text).map_err(|_| INVALID)?;
        let id_ok = |id: &str| id == DEFAULT || valid_id(id);
        if prefs.profile != profile(base)
            || !valid_id(&prefs.version)
            || prefs
                .last
                .as_ref()
                .is_some_and(|p| !id_ok(&p.id) || !valid_id(&p.key))
            || prefs
                .slots
                .iter()
                .any(|(id, s)| !id_ok(id) || !valid_id(&s.lease) || !valid_id(&s.key))
        {
            return Err(INVALID);
        }
        Ok(prefs)
    }
    fn save(&self, base: &Path) -> Result<()> {
        let bytes = serde_json::to_vec(self).map_err(|_| INVALID)?;
        if bytes.len() > LIMIT {
            return Err(Error::Invalid(
                "保存的会话过多，请先关闭部分工作空间的位置恢复",
            ));
        }
        let mut tmp = NamedTempFile::new_in(base)?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist(base.join(SETTINGS)).map_err(|e| e.error)?;
        #[cfg(unix)]
        File::open(base)?.sync_all()?;
        Ok(())
    }
}
fn lock(base: &Path) -> Result<File> {
    let f = file(&base.join("startup.lock"), true)?.ok_or(INVALID)?;
    for _ in 0..100 {
        match f.try_lock() {
            Ok(()) => return Ok(f),
            Err(fs::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
        }
    }
    Err(Error::Invalid("启动设置正忙，请稍后重试"))
}

fn position(db: &Connection, pos: Position) -> Result<Option<Position>> {
    if pos.top > 100_000_000 {
        return Err(INVALID);
    }
    let book = match pos.book {
        Some(id)
            if db
                .prepare_cached("SELECT 1 FROM books WHERE id=?")?
                .exists([id])? =>
        {
            Some(id)
        }
        Some(_) => return Ok(None),
        None => None,
    };
    let mut next = Position {
        book,
        tree: book.is_some() && pos.tree,
        ..Position::default()
    };
    if let (Some(note), Some(owner), Some(revision)) = (pos.note, pos.owner, pos.revision)
        && book.is_none_or(|b| b == owner)
        && let Some(current) = db
            .query_row(
                "SELECT revision FROM notes WHERE id=? AND book=? AND trash=0",
                (note, owner),
                |r| r.get::<_, i64>(0),
            )
            .optional()?
    {
        next.note = Some(note);
        next.owner = Some(owner);
        next.revision = Some(current);
        if current == revision {
            next.top = pos.top;
        }
    }
    Ok((book.is_some() || next.note.is_some()).then_some(next))
}

impl Space {
    fn database_key(&self, db: &Connection, create: bool) -> Result<String> {
        let dir = self.directory();
        let path = dir.join("notes.sqlite");
        if db.path().map(Path::new) != Some(path.as_path())
            || dir.canonicalize()? != dir
            || !private_file(&path.symlink_metadata()?)
        {
            return Err(UNAVAILABLE);
        }
        if create && !db.table_exists(None, "restart_identity")? {
            db.execute_batch("CREATE TABLE IF NOT EXISTS restart_identity(row_id INTEGER PRIMARY KEY CHECK(row_id=1), value TEXT NOT NULL);
                INSERT OR IGNORE INTO restart_identity VALUES(1,lower(hex(randomblob(16))))")?;
        }
        let id: String = db.query_row(
            "SELECT value FROM main.restart_identity WHERE row_id=1",
            [],
            |r| r.get(0),
        )?;
        if !valid_id(&id) {
            return Err(UNAVAILABLE);
        }
        let mut key = format!("{}:{}:{}", profile(&self.base), self.current.id, id);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = path.metadata()?;
            key.push_str(&format!(":{}:{}", meta.dev(), meta.ino()));
        }
        Ok(hash(key.as_bytes()))
    }

    fn existing_db(&self, write: bool) -> Result<Connection> {
        let dir = self.directory();
        for name in [
            "notes.sqlite",
            "notes.sqlite-wal",
            "notes.sqlite-shm",
            "notes.sqlite-journal",
        ] {
            match dir.join(name).symlink_metadata() {
                Ok(meta) if private_file(&meta) && (name != "notes.sqlite" || meta.len() > 0) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound && name != "notes.sqlite" => (),
                _ => return Err(UNAVAILABLE),
            }
        }
        let flags = if write {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        } else {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        };
        let db = Connection::open_with_flags(
            dir.join("notes.sqlite"),
            flags | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.execute_batch("PRAGMA trusted_schema=OFF;")?;
        if db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))? != 6
            || !db.table_exists(None, "notes")?
            || !db.table_exists(None, "books")?
        {
            return Err(UNAVAILABLE);
        }
        if let Some(expected) = &self.resume.expected
            && &self.database_key(&db, false)? != expected
        {
            return Err(UNAVAILABLE);
        }
        Ok(db)
    }

    /// Resolve before claiming the single-instance listener. Never infer a
    /// source path from a remembered linked workspace ID.
    pub fn startup(base: &Path, target: Target, automatic: bool) -> Result<Self> {
        if !automatic || target != Target::Default {
            let mut chosen = Self::select(base, target)?;
            // A first named launch legitimately has only a marker. A known
            // existing copy must not be re-created on an explicit switch.
            if chosen.current.id != DEFAULT
                && let Ok(prefs) = chosen.settings()
                && (prefs.slots.contains_key(&chosen.current.id)
                    || prefs.last.is_some_and(|p| p.id == chosen.current.id))
            {
                chosen.resume.existing = true;
                chosen.existing_db(false).map_err(|_| UNAVAILABLE)?;
            }
            return Ok(chosen);
        }
        let base = resolve_base(base)?;
        let try_resume = || -> Result<Self> {
            let prefs = Preferences::load(&base)?;
            let (id, key) = if let Some(pointer) = prefs.last {
                (pointer.id, pointer.key)
            } else if let Some(slot) = prefs.slots.get(DEFAULT) {
                (DEFAULT.to_owned(), slot.key.clone())
            } else {
                return Self::select(&base, Target::Default);
            };
            let mut space = Self::select(&base, Target::Existing(id))?;
            space.resume = Guard {
                existing: true,
                expected: Some(key),
                notice: None,
            };
            space.existing_db(false)?;
            Ok(space)
        };
        if let Ok(space) = try_resume() {
            return Ok(space);
        }
        if Preferences::load(&base).is_ok_and(|prefs| match prefs.last {
            Some(last) => last.id == DEFAULT,
            None => prefs.slots.contains_key(DEFAULT),
        }) {
            return Err(UNAVAILABLE);
        }
        let mut fallback = Self::select(&base, Target::Default)?;
        fallback.resume = Guard {
            existing: true,
            expected: Preferences::load(&base)
                .ok()
                .and_then(|prefs| prefs.slots.get(DEFAULT).map(|slot| slot.key.clone())),
            notice: Some(FALLBACK),
        };
        fallback.existing_db(false).map_err(|_| UNAVAILABLE)?;
        Ok(fallback)
    }
    pub fn open_store(&self) -> Result<Store> {
        if self.resume.existing {
            let db = self.existing_db(true).map_err(|_| UNAVAILABLE)?;
            // Use the same SQLite schema policy as the normal desktop writer.
            db.execute_batch("PRAGMA trusted_schema=ON;")?;
            Store::prepare(db)
        } else {
            Store::open(self.directory().join("notes.sqlite"))
        }
    }
}

impl Space {
    fn describe(
        &self,
        db: &Connection,
        prefs: &Preferences,
        show_position: bool,
    ) -> Result<Session> {
        let slot = prefs.slots.get(&self.current.id);
        let valid = slot.filter(|s| self.database_key(db, false).is_ok_and(|key| key == s.key));
        let mut notice = self.resume.notice;
        if slot.is_some() && valid.is_none() {
            notice = Some("工作空间的数据库已更换，已跳过上次位置。可在工作空间设置中重新启用。");
        }
        let mut cursor = None;
        if show_position && let Some(saved) = valid.and_then(|s| s.position) {
            cursor = position(db, saved)?;
            if cursor.as_ref().and_then(|p| p.note) != saved.note || cursor.is_none() {
                notice = Some("上次打开的文档或笔记本不可用，已跳过。");
            }
        }
        Ok(Session {
            remember: prefs.last.is_some(),
            enabled: valid.is_some(),
            version: prefs.version.clone(),
            lease: valid.map(|s| s.lease.clone()),
            position: cursor,
            notice,
        })
    }
    fn settings(&self) -> Result<Preferences> {
        Preferences::load(&self.base)
    }
    pub fn session(&self, store: &Store, begin: bool, pending: bool) -> Result<Session> {
        let Ok(mut prefs) = self.settings() else {
            return Ok(Session {
                remember: false,
                enabled: false,
                version: "invalid".into(),
                lease: None,
                position: None,
                notice: Some("启动设置不可读，已跳过恢复。请在切换工作空间中重置。"),
            });
        };
        if begin && (prefs.last.is_some() || prefs.slots.contains_key(&self.current.id)) {
            let _lock = lock(&self.base)?;
            prefs = self.settings()?;
            let mut changed = false;
            if !pending && self.resume.notice.is_none() {
                changed = self.track(&store.0, &mut prefs)?;
            }
            if let Some(slot) = prefs.slots.get_mut(&self.current.id)
                && self
                    .database_key(&store.0, false)
                    .is_ok_and(|key| key == slot.key)
            {
                slot.lease = random();
                changed = true;
            }
            if changed {
                prefs.save(&self.base)?;
            }
        }
        self.describe(
            &store.0,
            &prefs,
            begin && !pending && self.resume.notice.is_none(),
        )
    }
    fn track(&self, db: &Connection, prefs: &mut Preferences) -> Result<bool> {
        if let Some(last) = &mut prefs.last {
            let key = self.database_key(db, true)?;
            if last.id != self.current.id || last.key != key {
                *last = Pointer {
                    id: self.current.id.clone(),
                    key,
                };
                return Ok(true);
            }
        }
        Ok(false)
    }
    /// Empty desktop launches forwarded into a running process should never
    /// change the chosen library. On fallback the original selection is kept.
    pub fn forwarded_notice(&self) -> Option<&'static str> {
        match self.settings() {
            Ok(prefs) if prefs.last.as_ref().is_none_or(|p| p.id == self.current.id) => None,
            _ => Some(FALLBACK),
        }
    }
    pub fn activate(&self, store: &Store) -> Result<()> {
        if self.settings()?.last.is_none() {
            return Ok(());
        }
        let _lock = lock(&self.base)?;
        let mut prefs = self.settings()?;
        if self.track(&store.0, &mut prefs)? {
            prefs.save(&self.base)?;
        }
        Ok(())
    }
    pub fn configure(
        &self,
        store: &Store,
        version: &str,
        remember: bool,
        enabled: bool,
        cursor: Option<Position>,
    ) -> Result<Session> {
        let _lock = lock(&self.base)?;
        let mut prefs = match self.settings() {
            Ok(prefs) if prefs.version == version => prefs,
            Err(_) if version == "invalid" && file(&self.base.join(SETTINGS), false)?.is_some() => {
                Preferences {
                    profile: profile(&self.base),
                    version: random(),
                    last: None,
                    slots: BTreeMap::new(),
                }
            }
            _ => return Err(STALE),
        };
        let key = if enabled || remember {
            self.database_key(&store.0, true)?
        } else {
            String::new()
        };
        prefs.version = random();
        prefs.last = remember.then(|| Pointer {
            id: self.current.id.clone(),
            key: key.clone(),
        });
        if enabled {
            let cursor = cursor.map(|p| position(&store.0, p)).transpose()?.flatten();
            prefs.slots.insert(
                self.current.id.clone(),
                Slot {
                    key,
                    lease: random(),
                    position: cursor,
                },
            );
        } else {
            prefs.slots.remove(&self.current.id);
        }
        prefs.save(&self.base)?;
        self.describe(&store.0, &prefs, false)
    }
    pub fn save_position(
        &self,
        store: &Store,
        lease: &str,
        cursor: Option<Position>,
    ) -> Result<()> {
        let _lock = lock(&self.base)?;
        let mut prefs = self.settings()?;
        let slot = prefs
            .slots
            .get_mut(&self.current.id)
            .filter(|s| s.lease == lease)
            .ok_or(STALE)?;
        if slot.key != self.database_key(&store.0, false)? {
            return Err(STALE);
        }
        let next = cursor.map(|p| position(&store.0, p)).transpose()?.flatten();
        if slot.position != next {
            slot.position = next;
            prefs.save(&self.base)?;
        }
        Ok(())
    }
}
