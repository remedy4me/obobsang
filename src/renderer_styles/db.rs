//! Fixed private filenames, bounded reads, one atomic write transaction.
//! This database is separate from documents and the original workspace.
use super::{BAD, Error, LIMIT, Result, SNIPPET_LIMIT, Value, fail};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

const UNSAFE: Error = Error::Invalid("样式配置路径无效或包含链接");
const IN_USE: Error = Error::Invalid("无法确认数据库颜色是否仍被使用，请先隐藏该色号");
const FILE: &str = "renderer-styles.sqlite";
const APP: i64 = 0x4f425354;

pub(super) fn folder(path: &Path) -> Result<PathBuf> {
    let full = std::path::absolute(path)?;
    if !full.is_dir() || full.canonicalize()? != full {
        return Err(UNSAFE);
    }
    Ok(full)
}

fn regular(path: &Path) -> Result<bool> {
    let m = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err.into()),
    };
    if !m.is_file() {
        return Err(UNSAFE);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if m.nlink() != 1 {
            return Err(UNSAFE);
        }
    }
    Ok(true)
}

pub(super) fn open(profile: &Path) -> Result<Connection> {
    let path = profile.join(FILE);
    if !regular(&path)? {
        let mut new = fs::OpenOptions::new();
        new.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            new.mode(0o600);
        }
        if let Err(err) = new.open(&path)
            && err.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(err.into());
        }
    }
    for suffix in ["", "-journal", "-wal", "-shm"] {
        regular(&profile.join(format!("{FILE}{suffix}")))?;
    }
    let mut db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(std::time::Duration::from_secs(3))?;
    db.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY; PRAGMA secure_delete=ON;",
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let id: i64 = tx.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    if id == 0 && !tx.prepare("SELECT 1 FROM sqlite_schema")?.exists([])? {
        tx.execute_batch(
            "CREATE TABLE appearance(name TEXT PRIMARY KEY, content TEXT NOT NULL) WITHOUT ROWID;",
        )?;
        tx.pragma_update(None, "application_id", APP)?;
    } else if id != APP
        || tx
            .prepare("SELECT 1 FROM sqlite_schema WHERE name!='appearance' OR type!='table'")?
            .exists([])?
    {
        return Err(BAD);
    }
    tx.commit()?;
    Ok(db)
}

fn decode(raw: &str) -> Result<Value> {
    let raw = raw.trim_start_matches('\u{feff}');
    crate::unique_json::check(raw).map_err(|_| BAD)?;
    serde_json::from_str(raw).map_err(|_| BAD)
}

pub(super) fn source(data: &Path, relative: &str, limit: usize) -> Result<Option<Value>> {
    let path = data.join(relative);
    #[cfg(target_os = "linux")]
    let file = {
        use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
        match openat2(
            CWD,
            &path,
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        ) {
            Ok(fd) => fs::File::from(fd),
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(_) => return Err(UNSAFE),
        }
    };
    #[cfg(not(target_os = "linux"))]
    let file = {
        if !regular(&path)? {
            return Ok(None);
        }
        if path.canonicalize()? != path {
            return Err(UNSAFE);
        }
        fs::File::open(&path)?
    };
    let meta = file.metadata()?;
    if !meta.is_file() || !regular(&path)? {
        return Err(UNSAFE);
    }
    if meta.len() > limit as u64 {
        return Err(LIMIT);
    }
    let mut raw = String::new();
    (&file).take((limit + 1) as u64).read_to_string(&mut raw)?;
    let end = file.metadata()?;
    if raw.len() as u64 != meta.len()
        || end.len() != meta.len()
        || meta.modified()? != end.modified()?
    {
        return Err(BAD);
    }
    decode(&raw).map(Some)
}

pub(super) fn read(tx: &Transaction<'_>, key: &str) -> Result<Option<Value>> {
    let raw = tx
        .query_row(
            "SELECT CASE WHEN length(CAST(content AS BLOB))<=?2 THEN content END
        FROM appearance WHERE name=?1",
            params![key, SNIPPET_LIMIT],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    raw.as_deref().map(decode).transpose()
}

pub(super) fn write(tx: &Transaction<'_>, name: &str, value: &Value) -> Result<()> {
    let raw = serde_json::to_string(value).map_err(|_| BAD)?;
    if raw.len() > SNIPPET_LIMIT {
        return Err(LIMIT);
    }
    tx.execute(
        "INSERT INTO appearance(name,content) VALUES(?,?)
        ON CONFLICT(name) DO UPDATE SET content=excluded.content WHERE excluded.content<>content",
        params![name, raw],
    )?;
    Ok(())
}

pub(super) fn initial(tx: &Transaction<'_>, name: &str, value: &Value) -> Result<()> {
    if read(tx, name)?.is_some() {
        return Err(Error::Invalid("已有本地配置，未覆盖任何样式或片段"));
    }
    write(tx, name, value)
}

fn used(value: &Value, removed: &[i64]) -> Option<i64> {
    match value {
        Value::Array(a) => a.iter().find_map(|v| used(v, removed)),
        Value::Object(o) => o.iter().find_map(|(k, v)| {
            if k.eq_ignore_ascii_case("color") {
                let i = v
                    .as_i64()
                    .or_else(|| v.as_str()?.trim().parse::<i64>().ok());
                if i.is_some_and(|n| removed.contains(&n)) {
                    return i;
                }
            }
            used(v, removed)
        }),
        _ => None,
    }
}

// Check current resource data across all scopes, including values,
// group caches, options, filters, templates and automations. No DB creation.
pub(super) fn check_usage(tx: &Transaction<'_>, profile: &Path, removed: &[i64]) -> Result<()> {
    if let Some(protected) = read(tx, "protected")? {
        let ids: Vec<i64> = serde_json::from_value(protected).map_err(|_| BAD)?;
        if ids.iter().any(|i| removed.contains(i)) {
            return Err(Error::Invalid(
                "导入的数据库色号可能仍被原工作空间引用，请改为隐藏",
            ));
        }
    }
    let path = profile.join("notes.sqlite");
    if !regular(&path)? {
        return Ok(());
    }
    for suffix in ["-journal", "-wal", "-shm"] {
        regular(&profile.join(format!("notes.sqlite{suffix}")))?;
    }
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| IN_USE)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; PRAGMA temp_store=MEMORY;")?;
    let mut sql = db
        .prepare(
            "SELECT path, CASE WHEN length(CAST(coalesce(edited,data) AS BLOB)) <= 67108864
            THEN coalesce(edited,data) END FROM main.resources
         WHERE path GLOB 'storage/av/*.json' OR path GLOB '*/storage/av/*.json' LIMIT 4097",
        )
        .map_err(|_| IN_USE)?;
    let mut rows = sql.query([])?;
    let (mut budget, mut remaining) = (64usize << 20, 4096usize);
    while let Some(row) = rows.next()? {
        remaining = remaining.checked_sub(1).ok_or(IN_USE)?;
        let path = row.get::<_, String>(0)?;
        let Some(id) = path
            .rsplit('/')
            .next()
            .and_then(|p| p.strip_suffix(".json"))
            .filter(|v| crate::api::valid(v))
        else {
            continue;
        };
        let raw = row.get_ref(1)?.as_bytes().map_err(|_| IN_USE)?;
        budget = budget.checked_sub(raw.len()).ok_or(IN_USE)?;
        let av = decode(std::str::from_utf8(raw).map_err(|_| IN_USE)?).map_err(|_| IN_USE)?;
        if !av.is_object() {
            return Err(IN_USE);
        }
        if let Some(index) = used(&av, removed) {
            return Err(fail(format!(
                "attribute view custom color [{index}] is still in use by attribute view [{id}]"
            )));
        }
    }
    Ok(())
}
