//! Desktop-only auxiliary state for the original SiYuan renderer. No document
//! text, titles or icons are cached in recent visits. Resolve them on each read.
use crate::{Error, Result, Store, api::valid};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
mod criteria;
mod history;
mod views;
mod visits;

const INVALID: Error = Error::Invalid("参数无效或不支持此存储内容");
const PRIVATE: Error = Error::Invalid("当前资料库或文档不可用");
const TOO_LARGE: Error = Error::Invalid("本地视图或搜索条件超出容量限制");
const DB: &str = "renderer-recent.sqlite";
const APPLICATION_ID: i64 = 0x4f425252;

pub struct RendererRecent {
    profile: PathBuf,
    limit: i64,
    box_docs: bool,
}
impl RendererRecent {
    pub fn new(profile: &Path) -> Result<Self> {
        if !profile.symlink_metadata()?.is_dir() {
            return Err(PRIVATE);
        }
        Ok(Self {
            profile: profile.canonicalize()?,
            limit: 32,
            box_docs: false,
        })
    }
    pub fn with_file_tree(mut self, settings: &Value) -> Self {
        self.limit = settings["recentDocsMaxListCount"]
            .as_i64()
            .unwrap_or(32)
            .clamp(1, 1024);
        self.box_docs = settings["boxDocEnabled"].as_bool().unwrap_or(false);
        self
    }

    pub fn handle(&self, notes: &Store, path: &str, args: &Value) -> Option<Result<Value>> {
        let op = match path {
            "/api/history/searchHistory"
            | "/api/history/getHistoryItems"
            | "/api/history/getDocHistoryContent"
            | "/api/history/getDocHistorySnapshots" => path,
            _ => path.strip_prefix("/api/storage/")?,
        };
        let write = match op {
            p if p.starts_with("/api/history/") && path == op => false,
            "getCriteria" | "getRecentDocs" | "getOutlineStorage" | "getViewState" => false,
            "setCriterion"
            | "removeCriterion"
            | "clearRecentDocs"
            | "updateRecentDocOpenTime"
            | "updateRecentDocViewTime"
            | "updateRecentDocCloseTime"
            | "batchUpdateRecentDocCloseTime"
            | "setOutlineStorage"
            | "removeOutlineStorage"
            | "patchViewState"
            | "removeViewState" => true,
            _ => return None,
        };
        Some(match self.run(notes, op, args, write) {
            Ok(data) => Ok(json!({"code":0,"msg":"","data":data})),
            Err(Error::Invalid(msg)) => Ok(json!({"code":-1,"msg":msg,"data":null})),
            Err(e) => Err(e),
        })
    }
    fn run(&self, notes: &Store, op: &str, args: &Value, write: bool) -> Result<Value> {
        if serde_json::to_vec(args).map_err(|_| INVALID)?.len() > 300 * 1024 {
            return Err(TOO_LARGE);
        }
        let snapshot = notes.0.unchecked_transaction()?;
        let mut aux = self.open(&snapshot)?;
        if op.starts_with("/api/history/") {
            return history::read(&snapshot, op, args);
        }
        let tx = aux.transaction_with_behavior(if write {
            TransactionBehavior::Immediate
        } else {
            TransactionBehavior::Deferred
        })?;
        let result = match op {
            "getCriteria" | "setCriterion" | "removeCriterion" => {
                criteria::call(&snapshot, &tx, op, args)?
            }
            "getOutlineStorage" | "setOutlineStorage" | "removeOutlineStorage" => {
                views::outline(&snapshot, &tx, op, args)?
            }
            "getViewState" | "patchViewState" | "removeViewState" => {
                views::backlink(&snapshot, &tx, op, args)?
            }
            _ => self.visits(&snapshot, &tx, op, args)?,
        };
        tx.commit()?;
        snapshot.commit()?;
        Ok(result)
    }

    fn open(&self, notes: &Connection) -> Result<Connection> {
        let path = self.profile.join("notes.sqlite");
        if notes.path().map(Path::new) != Some(path.as_path())
            || self.profile.canonicalize()? != self.profile
        {
            return Err(PRIVATE);
        }
        let meta = private_file(&path)?.ok_or(PRIVATE)?;
        let mut identity = format!("{:?}", meta.created().ok());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            identity.push_str(&format!(":{}:{}", meta.dev(), meta.ino()));
        }
        let path = self.profile.join(DB);
        for suffix in ["", "-journal", "-wal", "-shm"] {
            private_file(&self.profile.join(format!("{DB}{suffix}")))?;
        }
        // SQLite otherwise inherits the process umask, which may permit
        // other local users to read saved criteria. Never chmod existing files.
        #[cfg(unix)]
        if !path.exists() {
            use std::os::unix::fs::OpenOptionsExt;
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
            {
                Ok(_) => (),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.into()),
            }
        }
        let mut db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA secure_delete=ON; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-512;")?;
        let app_id: i64 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
        if app_id == 0 {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if tx.query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))? == 0 {
                if tx.query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
                    r.get::<_, i64>(0)
                })? != 0
                {
                    return Err(PRIVATE);
                }
                tx.pragma_update(None, "application_id", APPLICATION_ID)?;
                tx.execute_batch("CREATE TABLE owner(identity TEXT NOT NULL);
                  CREATE TABLE visits(root TEXT PRIMARY KEY,note INTEGER NOT NULL,seen INTEGER NOT NULL DEFAULT 0,
                    opened INTEGER NOT NULL DEFAULT 0,closed INTEGER NOT NULL DEFAULT 0,seq INTEGER NOT NULL);
                  CREATE TABLE stored(seq INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL,key TEXT NOT NULL,
                    bytes INTEGER NOT NULL GENERATED ALWAYS AS (length(cast(val AS blob))) STORED, val TEXT NOT NULL,UNIQUE(kind,key));")?;
                tx.execute("INSERT INTO owner VALUES(?)", [&identity])?;
            }
            tx.commit()?;
        } else if app_id != APPLICATION_ID {
            return Err(PRIVATE);
        }
        if db
            .prepare("SELECT 1 FROM sqlite_schema WHERE type IN ('trigger','view')")?
            .exists([])?
            || db.query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))? != APPLICATION_ID
            || db.query_row("SELECT identity FROM owner", [], |r| r.get::<_, String>(0))?
                != identity
        {
            return Err(PRIVATE);
        }
        Ok(db)
    }
}

fn private_file(path: &Path) -> Result<Option<fs::Metadata>> {
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(PRIVATE);
        }
    }
    if !meta.is_file() {
        return Err(PRIVATE);
    }
    Ok(Some(meta))
}

// Only unique blocks belonging to an open, non-trashed, native document.
// The Store's temp views remove closed notebooks and encrypted sessions never
// use the profile store. Block IDs alone must never pick one of several notes.
fn resolve(notes: &Connection, id: &str, root: bool) -> Result<Option<i64>> {
    if !valid(id) {
        return Ok(None);
    }
    let mut stmt = notes.prepare_cached(
        "SELECT n.id,coalesce(n.source_id,json_extract(ltrim(n.structure,char(65279)),'$.ID'))
        FROM source_blocks s JOIN notes n ON n.id=s.note JOIN books b ON b.id=n.book
        WHERE s.block=? AND n.structure IS NOT NULL AND n.trash=0 LIMIT 2",
    )?;
    let mut rows = stmt.query([id])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let note = row.get(0)?;
    let doc: String = row.get(1)?;
    if rows.next()?.is_some() || (root && id != doc) || !valid(&doc) {
        return Ok(None);
    }
    Ok(Some(note))
}

fn remove(db: &Connection, kind: &str, key: &str) -> Result<Value> {
    db.execute(
        "DELETE FROM stored WHERE kind=? AND key=?",
        params![kind, key],
    )?;
    Ok(Value::Null)
}
fn load(db: &Connection, kind: &str, key: &str) -> Result<Value> {
    let value: Option<String> = db
        .query_row(
            "SELECT val FROM stored WHERE kind=? AND key=?",
            params![kind, key],
            |r| r.get(0),
        )
        .optional()?;
    match value {
        None => Ok(json!({})),
        Some(raw) if raw.len() <= 1024 * 1024 => serde_json::from_str(&raw).map_err(|_| INVALID),
        _ => Err(TOO_LARGE),
    }
}

fn save(db: &Connection, kind: &str, key: &str, value: &Value) -> Result<()> {
    let raw = serde_json::to_string(value).map_err(|_| INVALID)?;
    if raw.len() > 1024 * 1024 {
        return Err(TOO_LARGE);
    }
    if kind == "criterion" {
        db.execute("INSERT INTO stored(kind,key,val) VALUES(?,?,?) ON CONFLICT(kind,key) DO UPDATE SET val=excluded.val",params![kind,key,raw])?;
        if db.query_row(
            "SELECT count(*)>512 OR sum(bytes)>4194304 FROM stored WHERE kind='criterion'",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(TOO_LARGE);
        }
    } else {
        // Outline and backlink state are disposable caches. User-defined
        // criteria above must never be dropped to make space.
        db.execute(
            "INSERT OR REPLACE INTO stored(kind,key,val) VALUES(?,?,?)",
            params![kind, key, raw],
        )?;
        db.execute(
            "DELETE FROM stored WHERE seq IN (SELECT seq FROM (
          SELECT seq,row_number() OVER (ORDER BY seq DESC) idx,
          sum(bytes) OVER (ORDER BY seq DESC) bytes FROM stored WHERE kind=?
        ) WHERE idx>2000 OR bytes>16777216)",
            [kind],
        )?;
    }
    Ok(())
}
