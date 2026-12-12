//! An index of private renderer profiles. Never interpret a name or a caller's
//! identifier as a path. Only the native picker can supply an import source.
use obobsang::Store;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
use tempfile::{Builder, NamedTempFile};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum Request {
    List {},
    Create { name: String },
    Import { name: String },
    Switch { id: String },
    Backup {},
    Export {},
}

type Result<T> = std::result::Result<T, String>;
const BUSY: &str = "工作空间正在使用中，请稍后重试";
const INVALID: &str = "工作空间列表无效或已被更改，已保留原文件";
const BAD: &str = "工作空间不存在、文件异常或已损坏";
const FAILED: &str = "无法保存工作空间，请检查权限和剩余空间";
const DEFAULT: &str = "default";
const FOLDER: &str = ".renderer-profiles";
const INDEX: &str = "index.json";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    name: String,
    imported: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Index {
    version: u8,
    selected: String,
    entries: Vec<Entry>,
}

fn name_ok(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && name.trim() == name
        && name.chars().count() <= 64
        && !name.chars().any(|c| c.is_control()
            || matches!(c, '/' | '\\' | '<' | '>' | '"' | '\'' | '&' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

fn file(path: &Path) -> Result<Option<fs::Metadata>> {
    let m = match path.symlink_metadata() {
        Ok(m) if m.is_file() => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        _ => return Err(BAD.into()),
    };
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&m) != 1 {
        return Err(BAD.into());
    }
    Ok(Some(m))
}

fn directory(path: &Path) -> Result<()> {
    if !path.symlink_metadata().is_ok_and(|m| m.is_dir())
        || path.canonicalize().as_ref().ok().map(PathBuf::as_path) != Some(path)
    {
        return Err(BAD.into());
    }
    Ok(())
}

fn validate(dir: &Path, required: bool) -> Result<()> {
    directory(dir)?;
    for f in [
        "notes.sqlite",
        "renderer-storage.sqlite",
        "renderer-styles.sqlite",
        "renderer-recent.sqlite",
    ] {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            file(&dir.join(format!("{f}{suffix}")))?;
        }
    }
    if required && !healthy(dir) {
        return Err(BAD.into());
    }
    let web = dir.join("webview");
    if web.try_exists().map_err(|_| BAD)? || web.is_symlink() {
        directory(&web)?;
    }
    Ok(())
}

impl Index {
    fn read(root: &Path) -> Result<Self> {
        let folder = root.join(FOLDER);
        directory(&folder)?;
        let path = folder.join(INDEX);
        let Some(meta) = file(&path)? else {
            return Ok(Self {
                version: 1,
                selected: DEFAULT.into(),
                entries: vec![Entry {
                    id: DEFAULT.into(),
                    name: "工作空间".into(),
                    imported: false,
                }],
            });
        };
        if meta.len() > 128 * 1024 {
            return Err(INVALID.into());
        }
        let data: Self =
            serde_json::from_slice(&fs::read(path).map_err(|_| INVALID)?).map_err(|_| INVALID)?;
        let mut names = HashSet::new();
        let mut ids = HashSet::new();
        if data.version != 1
            || data.entries.len() > 256
            || data.entries.iter().enumerate().any(|(i, entry)| {
                !name_ok(&entry.name)
                    || !ids.insert(&entry.id)
                    || !names.insert(entry.name.to_lowercase())
                    || if i == 0 {
                        entry.id != DEFAULT || entry.imported
                    } else {
                        entry.id.len() != 32 || !entry.id.bytes().all(|b| b.is_ascii_alphanumeric())
                    }
            })
            || !ids.contains(&data.selected)
        {
            return Err(INVALID.into());
        }
        Ok(data)
    }

    fn path(&self, root: &Path, id: &str) -> Result<PathBuf> {
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or(BAD)?;
        Ok(if entry.id == DEFAULT {
            root.to_owned()
        } else {
            root.join(FOLDER).join(&entry.id)
        })
    }

    fn replace(&mut self, root: &Path, next: Self) -> Result<()> {
        if Self::read(root)? != *self {
            return Err(INVALID.into());
        }
        let folder = root.join(FOLDER);
        let mut tmp = NamedTempFile::new_in(&folder).map_err(|_| FAILED)?;
        let data = serde_json::to_vec(&next).map_err(|_| FAILED)?;
        if data.len() > 128 * 1024 {
            return Err(INVALID.into());
        }
        tmp.write_all(&data)
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|_| FAILED)?;
        tmp.persist(folder.join(INDEX)).map_err(|_| FAILED)?;
        *self = next;
        #[cfg(unix)]
        let _ = File::open(folder).and_then(|f| f.sync_all());
        Ok(())
    }
}

struct State {
    index: Index,
    pending: Option<String>,
    closing: bool,
}

pub struct Workspaces {
    _lock: File,
    root: PathBuf,
    dir: PathBuf,
    current: String,
    cli: bool,
    recovery: bool,
    state: Mutex<State>,
}

// Tauri spawns its replacement just before the old process exits.
fn lock(root: &Path) -> Result<File> {
    #[cfg(unix)]
    let handle = File::open(root).map_err(|_| FAILED)?;
    #[cfg(not(unix))]
    let handle = {
        let path = root.join(".renderer.lock");
        file(&path)?;
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|_| FAILED)?
    };
    for _ in 0..20 {
        match handle.try_lock() {
            Ok(()) => return Ok(handle),
            Err(std::fs::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(50))
            }
            Err(_) => return Err(BUSY.into()),
        }
    }
    Err(BUSY.into())
}

impl Workspaces {
    pub fn open(path: &Path, cli: bool) -> Result<Self> {
        if path.as_os_str().is_empty() || path.components().any(|c| c.as_os_str() == FOLDER) {
            return Err(BAD.into());
        }
        fs::create_dir_all(path).map_err(|_| FAILED)?;
        let root = path.canonicalize().map_err(|_| BAD)?;
        if root.components().any(|c| c.as_os_str() == FOLDER) {
            return Err(BAD.into());
        }
        let guard = lock(&root)?;
        let folder = root.join(FOLDER);
        match fs::create_dir(&folder) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(FAILED.into()),
            _ => {}
        }
        let index = Index::read(&root)?;
        let mut current = if cli {
            DEFAULT.into()
        } else {
            index.selected.clone()
        };
        let mut dir = index.path(&root, &current)?;
        let mut recovery = false;
        if current != DEFAULT && validate(&dir, true).is_err() {
            // Keep the broken entry, never initialize a replacement in its place.
            current = DEFAULT.into();
            dir = root.clone();
            recovery = true;
        }
        validate(&dir, index.entries.len() > 1)?;
        Ok(Self {
            _lock: guard,
            root,
            dir,
            current,
            cli,
            recovery,
            state: Mutex::new(State {
                index,
                pending: None,
                closing: false,
            }),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    #[cfg(target_os = "linux")]
    pub fn while_idle<T>(&self, run: impl FnOnce() -> Result<T>) -> Result<T> {
        let state = self.state.try_lock().map_err(|_| BUSY)?;
        if state.closing || state.pending.is_some() {
            return Err(BUSY.into());
        }
        let result = run();
        drop(state);
        result
    }

    pub fn list(&self) -> Result<Value> {
        let state = self.state.try_lock().map_err(|_| BUSY)?;
        Ok(
            json!({"current":self.current,"entries":state.index.entries,"restart":!self.cli,"recovery":self.recovery,
                "backup":cfg!(target_os = "linux"),"export":cfg!(target_os = "linux"),
                "webdav":cfg!(target_os = "linux"),"webdavPull":cfg!(target_os = "linux"),
                "webdavRestore":cfg!(target_os = "linux"),
                "webdavPublish":cfg!(target_os = "linux")}),
        )
    }

    pub fn create(
        &self,
        name: &str,
        imported: bool,
        pick: impl FnOnce() -> Result<Option<PathBuf>>,
    ) -> Result<Value> {
        let mut state = self.state.try_lock().map_err(|_| BUSY)?;
        if state.closing || state.pending.is_some() {
            return Err(BUSY.into());
        }
        if !name_ok(name) {
            return Err("请输入 1 至 64 字的名称，不能包含路径或 HTML 特殊字符".into());
        }
        if state.index.entries.len() >= 256 {
            return Err("已达到工作空间数量上限".into());
        }
        if state
            .index
            .entries
            .iter()
            .any(|entry| entry.name.to_lowercase() == name.to_lowercase())
        {
            return Err("工作空间名称已存在".into());
        }
        let source = if imported {
            let Some(path) = pick()? else {
                return Ok(Value::Null);
            };
            directory(&path)?;
            if path.starts_with(&self.root) || self.root.starts_with(&path) {
                return Err("不能导入本应用的配置目录或其上级目录".into());
            }
            Some(path)
        } else {
            None
        };
        validate(&self.root, true)?;
        let folder = self.root.join(FOLDER);
        directory(&folder)?;
        let temp = Builder::new()
            .prefix("")
            .rand_bytes(32)
            .tempdir_in(folder)
            .map_err(|_| FAILED)?;
        let id = temp
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(FAILED)?
            .to_owned();
        if id.len() != 32
            || !id.bytes().all(|b| b.is_ascii_alphanumeric())
            || state.index.entries.iter().any(|item| item.id == id)
        {
            return Err(FAILED.into());
        }
        let mut db = Store::open(temp.path().join("notes.sqlite")).map_err(|_| FAILED)?;
        let mut result = json!({"id":id, "name":name, "imported":imported});
        if let Some(source) = source {
            let report = db.import_workspace(&source).map_err(|e| match e {
                obobsang::Error::Invalid(message) => message,
                _ => "导入失败，请检查原件、目录权限和剩余空间",
            })?;
            result["books"] = json!(report.books.len());
            result["notes"] = json!(report.notes);
        }
        db.renderer_prepare().map_err(|_| FAILED)?;
        drop(db);
        let mut next = state.index.clone();
        next.entries.push(Entry {
            id,
            name: name.into(),
            imported,
        });
        state.index.replace(&self.root, next)?;
        let _ = temp.keep();
        Ok(result)
    }

    pub fn select(&self, id: &str) -> Result<()> {
        let mut state = self.state.try_lock().map_err(|_| BUSY)?;
        if state.closing || state.pending.is_some() {
            return Err(BUSY.into());
        }
        if id == self.current {
            return Err("当前已在此工作空间".into());
        }
        let path = state.index.path(&self.root, id)?;
        validate(&path, true)?;
        state.pending = Some(id.to_owned());
        Ok(())
    }

    // Called only by the host after the normal editor/layout flush (or on cancel).
    pub fn finish(&self, saved: bool) -> Result<bool> {
        let mut state = self.state.try_lock().map_err(|_| BUSY)?;
        if state.closing {
            return Err(BUSY.into());
        }
        let pending = state.pending.take();
        if !saved {
            return Ok(false);
        }
        if let Some(id) = pending {
            let path = state.index.path(&self.root, &id)?;
            validate(&path, true)?;
            let mut next = state.index.clone();
            next.selected = id;
            state.index.replace(&self.root, next)?;
            state.closing = true;
            return Ok(!self.cli);
        }
        state.closing = true;
        Ok(false)
    }
}

// Avoid a full SQLite integrity_check at every startup. Do not create a blank
// database if a registered profile went missing or was replaced with junk.
fn healthy(dir: &Path) -> bool {
    use rusqlite::{Connection, OpenFlags};

    let check = || -> rusqlite::Result<bool> {
        let open = |file: &str| {
            Connection::open_with_flags(
                dir.join(file),
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
            )
        };
        let db = open("notes.sqlite")?;
        let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if !(1..=6).contains(&version) ||
            db.query_row("SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN ('notes','books','history')",[],|row|row.get::<_,i64>(0))?!=3 {
            return Ok(false);
        }
        if dir.join("renderer-storage.sqlite").is_file() {
            let prefs = open("renderer-storage.sqlite")?;
            if !prefs
                .prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='prefs'")?
                .exists([])?
            {
                return Ok(false);
            }
        }
        Ok(true)
    };
    check().unwrap_or(false)
}
