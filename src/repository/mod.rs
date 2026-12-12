//! SiYuan DejaVu snapshots. Local operations never update an existing workspace or repository.
#[cfg(target_os = "linux")]
pub mod automatic;
mod codec;
mod history;
#[cfg(target_os = "linux")]
pub mod merge;
#[cfg(target_os = "linux")]
pub mod offline;
pub mod webdav;
use crate::{
    Error, Result,
    chunker::{Chunker, MAX_SIZE},
    workspace::{children, read},
};
use aes_gcm::Aes256Gcm;
use base64::{Engine, engine::general_purpose::STANDARD};
use codec::{compress, decompress, hash, key, open, random_id, seal};
pub use history::{HistoryItem, create_from, list, restore_at};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
pub use webdav::s3;
use zeroize::Zeroizing;

const INDEX_MAX: u64 = 64 << 20;
const OBJECT_MAX: u64 = 16 << 20;
const TOTAL_MAX: u64 = 1 << 40;
const FILE_MAX: usize = 1_000_000;

#[derive(Serialize, Deserialize)]
struct Index {
    id: String,
    created: i64,
    files: Vec<String>,
    count: usize,
    size: u64,
    #[serde(rename = "aesKeyVerifyVal", default)]
    verify: String,
    #[serde(default)]
    memo: String,
    #[serde(rename = "systemID", default)]
    device: String,
    #[serde(rename = "systemName", default)]
    name: String,
    #[serde(rename = "systemOS", default)]
    os: String,
    #[serde(rename = "checkIndexID", default)]
    check: String,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    id: String,
    path: String,
    updated: i64,
    size: u64,
    chunks: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Snapshot {
    pub id: String,
    pub files: usize,
    pub bytes: u64,
    pub path: PathBuf,
}

impl Entry {
    fn content_id(&self) -> String {
        let mut data = format!("file-v2\0{}\0{}\0{}", self.path, self.updated, self.size);
        for id in &self.chunks {
            data.push('\0');
            data.push_str(id)
        }
        hash(data.as_bytes())
    }
    fn legacy_id(&self) -> String {
        hash(format!("{}{}", self.path, self.updated / 1000).as_bytes())
    }
}

fn invalid() -> Error {
    Error::Invalid("仓库文件损坏、缺失或格式不兼容")
}
fn json<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| invalid())
}
fn valid_id(id: &str) -> Result<()> {
    if id.len() != 40
        || !id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err(invalid());
    }
    Ok(())
}

fn relative(path: &str) -> Result<&str> {
    let local = path.strip_prefix('/').ok_or_else(invalid)?;
    if local.len() > 4096
        || local.split('/').count() > 128
        || local
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == ".." || s.contains(['\\', ':', '\0']))
    {
        return Err(Error::Invalid("不支持的仓库文件路径"));
    }
    Ok(local)
}

fn millis(t: SystemTime) -> Result<i64> {
    let n = match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_millis() as i128,
        Err(e) => -(e.duration().as_nanos().div_ceil(1_000_000) as i128),
    };
    n.try_into().map_err(|_| invalid())
}
fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().ok_or_else(invalid)?)?;
    let mut out = File::create_new(path)?;
    out.write_all(bytes)?;
    out.sync_all()?;
    Ok(())
}
fn directory(path: &Path) -> Result<()> {
    if !fs::symlink_metadata(path)?.is_dir() {
        return Err(Error::Invalid("需要真实目录，不支持符号链接"));
    }
    Ok(())
}
fn object(root: &Path, id: &str) -> Result<PathBuf> {
    valid_id(id)?;
    Ok(root.join("objects").join(&id[..2]).join(&id[2..]))
}
fn put(root: &Path, cipher: &Aes256Gcm, id: &str, data: &[u8]) -> Result<()> {
    let path = object(root, id)?;
    if !path.try_exists()? {
        save(&path, &seal(cipher, &compress(data)?)?)?
    }
    Ok(())
}
fn get(root: &Path, cipher: &Aes256Gcm, id: &str, limit: u64) -> Result<Vec<u8>> {
    let path = object(root, id)?;
    directory(path.parent().ok_or_else(invalid)?)?;
    decompress(&open(cipher, &read(&path, OBJECT_MAX)?)?, limit)
}

fn build(source: &Path, root: &Path, cipher: &Aes256Gcm) -> Result<Index> {
    let mut index = Index {
        id: random_id()?,
        created: millis(SystemTime::now())?,
        files: Vec::new(),
        count: 0,
        size: 0,
        verify: STANDARD.encode(seal(cipher, b"siyuan")?),
        memo: "obobsang".into(),
        device: random_id()?,
        name: "obobsang".into(),
        os: std::env::consts::OS.into(),
        check: String::new(),
    };
    let mut pending = vec![(source.to_owned(), String::new())];
    while let Some((folder, prefix)) = pending.pop() {
        for path in children(&folder)? {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(invalid)?;
            let full = format!("{prefix}/{name}");
            relative(&full)?;
            if path.is_dir() {
                pending.push((path, full));
                continue;
            }
            let file = File::open(path)?;
            let meta = file.metadata()?;
            let mut entry = Entry {
                id: String::new(),
                path: full,
                size: meta.len(),
                updated: millis(meta.modified()?)?,
                chunks: Vec::new(),
            };
            index.size = index.size.checked_add(entry.size).ok_or_else(invalid)?;
            if index.files.len() >= FILE_MAX || index.size > TOTAL_MAX {
                return Err(Error::Invalid("快照超过大小或文件数上限"));
            }
            let mut chunks = Chunker::new(&file);
            let mut bytes = 0u64;
            while let Some(data) = chunks.next_chunk()? {
                bytes += data.len() as u64;
                if bytes > entry.size || entry.chunks.len() >= 350000 {
                    return Err(invalid());
                }
                let id = hash(data);
                put(root, cipher, &id, data)?;
                entry.chunks.push(id);
            }
            if bytes != entry.size || file.metadata()?.modified()? != meta.modified()? {
                return Err(Error::Invalid("生成快照时文件发生变化"));
            }
            entry.id = entry.content_id();
            put(root, cipher, &entry.id, &json(&entry)?)?;
            index.files.push(entry.id);
        }
    }
    index.count = index.files.len();
    if index.count == 0 {
        return Err(Error::Invalid("源目录没有可备份的文件"));
    }
    save(
        &root.join("indexes").join(&index.id),
        &compress(&json(&index)?)?,
    )?;
    save(&root.join("refs/latest"), index.id.as_bytes())?;
    Ok(index)
}

fn restore_latest(root: &Path, output: &Path, cipher: &Aes256Gcm) -> Result<Index> {
    directory(&root.join("refs"))?;
    let latest = String::from_utf8(read(&root.join("refs/latest"), 40)?).map_err(|_| invalid())?;
    let index = read_index(root, &latest, cipher)?;
    checkout(root, output, cipher, index)
}

fn read_index(root: &Path, latest: &str, cipher: &Aes256Gcm) -> Result<Index> {
    valid_id(latest)?;
    directory(&root.join("objects"))?;
    directory(&root.join("indexes"))?;
    let packed = read(&root.join("indexes").join(latest), INDEX_MAX)?;
    let index: Index =
        serde_json::from_slice(&decompress(&packed, INDEX_MAX)?).map_err(|_| invalid())?;
    if index.id != latest
        || index.count != index.files.len()
        || index.count == 0
        || index.count > FILE_MAX
        || index.size > TOTAL_MAX
    {
        return Err(invalid());
    }
    if !index.verify.is_empty()
        && open(
            cipher,
            &STANDARD.decode(&index.verify).map_err(|_| invalid())?,
        )? != b"siyuan"
    {
        return Err(invalid());
    }
    Ok(index)
}

fn checkout(root: &Path, output: &Path, cipher: &Aes256Gcm, index: Index) -> Result<Index> {
    let mut total = 0u64;
    for id in &index.files {
        let file: Entry =
            serde_json::from_slice(&get(root, cipher, id, OBJECT_MAX)?).map_err(|_| invalid())?;
        if &file.id != id
            || file.chunks.is_empty()
            || (file.content_id() != *id && file.legacy_id() != *id)
        {
            return Err(invalid());
        }
        total = total.checked_add(file.size).ok_or_else(invalid)?;
        if total > index.size {
            return Err(invalid());
        }
        let dest = output.join(relative(&file.path)?);
        fs::create_dir_all(dest.parent().ok_or_else(invalid)?)?;
        write_entry(&file, File::create_new(dest)?, |id, limit| {
            get(root, cipher, id, limit).map(Zeroizing::new)
        })?;
    }
    if total != index.size {
        return Err(invalid());
    }
    Ok(index)
}

// The ordinary CLI checkout and the stricter Linux offline reader both
// create new files, verify the exact chunk stream, and preserve Go's mtime.
fn write_entry(
    file: &Entry,
    mut out: File,
    mut load: impl FnMut(&str, u64) -> Result<Zeroizing<Vec<u8>>>,
) -> Result<()> {
    let mut remaining = file.size;
    for chunk in &file.chunks {
        let data = load(chunk, remaining.min(MAX_SIZE as u64))?;
        if hash(&data) != *chunk || (data.is_empty() && file.chunks.len() != 1) {
            return Err(invalid());
        }
        remaining -= data.len() as u64;
        out.write_all(&data)?;
    }
    if remaining != 0 {
        return Err(invalid());
    }
    let delta = Duration::from_millis(file.updated.unsigned_abs());
    let modified = if file.updated < 0 {
        UNIX_EPOCH.checked_sub(delta)
    } else {
        UNIX_EPOCH.checked_add(delta)
    };
    out.set_modified(modified.ok_or_else(invalid)?)?;
    out.sync_all()?;
    Ok(())
}

fn run(
    source: &Path,
    output: &Path,
    secret: &str,
    operation: impl FnOnce(&Path, &Path, &Aes256Gcm) -> Result<Index>,
) -> Result<Snapshot> {
    directory(source)?;
    let source = source.canonicalize()?;
    let parent = output.parent().ok_or_else(invalid)?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    }
    .canonicalize()?;
    if parent.starts_with(&source) || output.try_exists()? {
        return Err(Error::Invalid("请在源目录外选择尚不存在的目标目录"));
    }
    let output = parent.join(output.file_name().ok_or_else(invalid)?);
    let cipher = key(secret)?;
    let stage = private_dir(&parent)?;
    let index = operation(&source, stage.path(), &cipher)?;
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        renameat_with(CWD, stage.path(), CWD, &output, RenameFlags::NOREPLACE)
            .map_err(std::io::Error::from)?;
    }
    #[cfg(not(target_os = "linux"))]
    {
        if output.try_exists()? {
            return Err(Error::Invalid("目标目录已存在"));
        }
        fs::rename(stage.path(), &output)?;
    }
    let _ = stage.keep();
    Ok(Snapshot {
        id: index.id,
        files: index.count,
        bytes: index.size,
        path: output,
    })
}
pub fn create(source: &Path, output: &Path, secret: &str) -> Result<Snapshot> {
    run(source, output, secret, build)
}
pub fn restore(source: &Path, output: &Path, secret: &str) -> Result<Snapshot> {
    run(source, output, secret, restore_latest)
}

pub fn private_dir(parent: &Path) -> Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".obobsang-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    Ok(builder.tempdir_in(parent)?)
}
