//! A desktop space owns its own database, backups and single-instance listener.
//! Source locations only identify a space. The application's files always live
//! under the local profile, outside the source. A directory argument never
//! authorizes an automatic import.
use crate::{Error, Result, Store, workspace::directory};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

mod reopen;
pub use reopen::{Position, Session, automatic};

const ARG: Error = Error::Invalid(
    "请仅指定一个工作空间，使用 --workspace 加目录绝对路径，或 --space-id 加本地工作空间 ID",
);
const BAD_ID: Error = Error::Invalid("找不到该工作空间或本地记录损坏");
const BAD_PATH: Error =
    Error::Invalid("请输入存在的工作空间目录绝对路径，不能包含控制字符或符号链接");
const OVERLAP: Error = Error::Invalid("工作空间源目录与应用的本地数据目录不能相互包含");
const DEFAULT: &str = "default";
const MARKER: &str = "space.json";

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Default,
    Existing(String),
    Source(PathBuf),
}

/// Extract the option before forwarding the remaining arguments to the
/// instance listener. Keep all '=' characters in paths, as Electron does.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<(Target, Vec<OsString>)> {
    let mut args = args.into_iter();
    let mut rest = Vec::new();
    let mut selected = None;
    while let Some(arg) = args.next() {
        let Some(raw) = arg.to_str() else {
            if arg.as_encoded_bytes().starts_with(b"--workspace=")
                || arg.as_encoded_bytes().starts_with(b"--space-id=")
            {
                return Err(ARG);
            }
            rest.push(arg);
            continue;
        };
        let (key, value) = raw
            .split_once('=')
            .map_or((raw, None), |(k, v)| (k, Some(v)));
        if !matches!(key, "--workspace" | "--space-id") {
            rest.push(arg);
            continue;
        }
        if selected.is_some() {
            return Err(ARG);
        }
        let next;
        let value = if let Some(v) = value {
            v
        } else {
            next = args.next().ok_or(ARG)?;
            next.to_str().ok_or(ARG)?
        };
        selected = Some(match key {
            "--workspace" if valid_path(Path::new(value)) => Target::Source(value.into()),
            "--space-id" if value == DEFAULT => Target::Default,
            "--space-id" if valid_id(value) => Target::Existing(value.to_owned()),
            _ => return Err(ARG),
        });
    }
    Ok((selected.unwrap_or(Target::Default), rest))
}

fn valid_id(id: &str) -> bool {
    matches!(id.len(), 32 | 64)
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn valid_path(path: &Path) -> bool {
    path.is_absolute()
        && path
            .to_str()
            .is_some_and(|v| v.len() <= 4096 && !v.chars().any(char::is_control))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub linked: bool,
}

impl Entry {
    fn default_space() -> Self {
        Self {
            id: DEFAULT.into(),
            name: "默认工作空间".into(),
            linked: false,
        }
    }
    fn valid(&self) -> bool {
        valid_id(&self.id)
            && self.linked == (self.id.len() == 64)
            && !self.name.trim().is_empty()
            && self.name.chars().count() <= 128
            && !self.name.chars().any(char::is_control)
    }
}

#[derive(Debug, Serialize)]
pub struct Context {
    pub current: Entry,
    pub channel: String,
    pub offer: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct Catalog {
    pub items: Vec<Entry>,
    pub unreadable: usize,
}

#[derive(Debug)]
pub struct Space {
    base: PathBuf,
    pub current: Entry,
    source: Option<PathBuf>,
    channel: String,
    resume: reopen::Guard,
}

fn private_file(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return false;
        }
    }
    meta.is_file()
}

fn read_entry(base: &Path, id: &str) -> Result<Entry> {
    if !valid_id(id) {
        return Err(BAD_ID);
    }
    let catalog = base.join("spaces");
    let location = catalog.join(id);
    if !directory(&catalog)? || !directory(&location)? {
        return Err(BAD_ID);
    }
    let marker = location.join(MARKER);
    let meta = marker.symlink_metadata()?;
    if !private_file(&meta) || meta.len() > 2048 {
        return Err(BAD_ID);
    }
    let entry: Entry = serde_json::from_slice(&fs::read(marker)?).map_err(|_| BAD_ID)?;
    if entry.id != id || !entry.valid() {
        return Err(BAD_ID);
    }
    Ok(entry)
}

fn create_dir(path: &Path) -> Result<()> {
    let builder = &mut fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && directory(path)? => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn register(base: &Path, entry: Entry) -> Result<Entry> {
    if !entry.valid() {
        return Err(Error::Invalid(
            "工作空间名称需为 1 至 128 个字符，不能包含控制字符",
        ));
    }
    let catalog = base.join("spaces");
    create_dir(&catalog)?;
    let location = catalog.join(&entry.id);
    match location.symlink_metadata() {
        Ok(_) => return read_entry(base, &entry.id),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    // Publish a complete directory, including the immutable marker. A second
    // launch racing this one will see a non-empty destination and use it.
    let pending = tempfile::Builder::new()
        .prefix(".creating-")
        .tempdir_in(&catalog)?;
    let mut f = fs::File::create_new(pending.path().join(MARKER))?;
    f.write_all(&serde_json::to_vec(&entry).map_err(|_| BAD_ID)?)?;
    f.sync_all()?;
    drop(f);
    match fs::rename(pending.path(), &location) {
        Ok(()) => {
            let _ = pending.keep();
            Ok(entry)
        }
        Err(_) if directory(&location)? => read_entry(base, &entry.id),
        Err(e) => Err(e.into()),
    }
}

// Resolve an app data path even when its tail has not yet been created.
// Check for an overlapping source before the first mkdir.
fn resolve_base(base: &Path) -> Result<PathBuf> {
    let mut path = if base.is_absolute() {
        base.to_owned()
    } else {
        std::env::current_dir()?.join(base)
    };
    let mut tail = Vec::new();
    while !path.try_exists()? {
        tail.push(path.file_name().ok_or(BAD_PATH)?.to_owned());
        if !path.pop() {
            return Err(BAD_PATH);
        }
    }
    let mut out = path.canonicalize()?;
    out.extend(tail.into_iter().rev());
    Ok(out)
}

fn normalize(base: &Path, root: &Path) -> Result<PathBuf> {
    if !valid_path(root) || !directory(root)? {
        return Err(BAD_PATH);
    }
    let canonical = root.canonicalize()?;
    if canonical.parent().is_none() || base.starts_with(&canonical) || canonical.starts_with(base) {
        return Err(OVERLAP);
    }
    // Address a workspace and the equivalent data path with the same key.
    let data = canonical.join("data");
    let source = if directory(&data)? { data } else { canonical };
    if !valid_path(&source) {
        return Err(BAD_PATH);
    }
    Ok(source)
}

fn source_entry(source: &Path) -> Entry {
    let mut digest = Sha256::new();
    digest.update(b"obobsang:space:v1\0");
    digest.update(source.as_os_str().as_encoded_bytes());
    let label = if source.file_name().is_some_and(|v| v == "data") {
        source.parent().unwrap_or(source)
    } else {
        source
    };
    let name = label
        .file_name()
        .and_then(|v| v.to_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("思源工作空间")
        .chars()
        .take(128)
        .collect();
    Entry {
        id: {
            use std::fmt::Write;
            let mut id = String::with_capacity(64);
            for byte in digest.finalize() {
                write!(id, "{byte:02x}").expect("string write");
            }
            id
        },
        name,
        linked: true,
    }
}

impl Space {
    pub fn select(base: &Path, target: Target) -> Result<Self> {
        let base = resolve_base(base)?;
        let source = if let Target::Source(root) = &target {
            Some(normalize(&base, root)?)
        } else {
            None
        };
        fs::create_dir_all(&base)?;
        let current = match target {
            Target::Default => Entry::default_space(),
            Target::Existing(id) if id == DEFAULT => Entry::default_space(),
            Target::Existing(id) => read_entry(&base, &id)?,
            Target::Source(_) => register(&base, source_entry(source.as_ref().ok_or(BAD_PATH)?))?,
        };
        let space = Self {
            base,
            current,
            source,
            channel: uuid::Uuid::new_v4().simple().to_string(),
            resume: reopen::Guard::default(),
        };
        if space.current.id != DEFAULT {
            // SQLite also opens sidecars next to the main database.
            for file in [
                "notes.sqlite",
                "notes.sqlite-wal",
                "notes.sqlite-shm",
                "notes.sqlite-journal",
            ] {
                match space.directory().join(file).symlink_metadata() {
                    Ok(meta) if !private_file(&meta) => return Err(BAD_ID),
                    Ok(_) => (),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e.into()),
                }
            }
        }
        Ok(space)
    }

    pub fn base(&self) -> &Path {
        &self.base
    }

    pub fn directory(&self) -> PathBuf {
        if self.current.id == DEFAULT {
            self.base.clone()
        } else {
            self.base.join("spaces").join(&self.current.id)
        }
    }

    pub fn catalog(&self) -> Result<Catalog> {
        let catalog = self.base.join("spaces");
        let mut items = Vec::new();
        let mut unreadable = 0;
        if directory(&catalog)? {
            for child in fs::read_dir(&catalog)? {
                let id = child?.file_name();
                let Some(id) = id.to_str().filter(|v| valid_id(v)) else {
                    continue;
                };
                match read_entry(&self.base, id) {
                    Ok(entry) => items.push(entry),
                    Err(_) => unreadable += 1,
                }
            }
            items.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        }
        items.insert(0, Entry::default_space());
        Ok(Catalog { items, unreadable })
    }

    pub fn create(&self, name: &str) -> Result<Entry> {
        if name.chars().any(char::is_control) {
            return Err(Error::Invalid("工作空间名称不能包含控制字符"));
        }
        register(
            &self.base,
            Entry {
                name: name.trim().to_owned(),
                id: uuid::Uuid::new_v4().simple().to_string(),
                linked: false,
            },
        )
    }

    pub fn open(&self, target: Target) -> Result<Self> {
        let next = Self::select(&self.base, target)?;
        if next.current.id == self.current.id {
            return Err(Error::Invalid("已经在这个工作空间中"));
        }
        Ok(next)
    }

    pub fn argument(&self) -> OsString {
        if let Some(path) = &self.source {
            let mut arg = OsString::from("--workspace=");
            arg.push(path);
            arg
        } else {
            OsString::from(format!("--space-id={}", self.current.id))
        }
    }

    pub fn context(&self, store: &Store) -> Result<Context> {
        let mut offer = None;
        if let Some(root) = &self.source {
            let fingerprint = Sha256::digest(root.as_os_str().as_encoded_bytes());
            let known = store
                .0
                .query_row(
                    "SELECT 1 FROM sync_roots WHERE root_hash=? LIMIT 1",
                    [fingerprint.as_slice()],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !known {
                offer = Some(root.clone());
            }
        }
        Ok(Context {
            current: self.current.clone(),
            channel: self.channel.clone(),
            offer,
        })
    }
}
