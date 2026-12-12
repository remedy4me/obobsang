//! Linux file descriptors pin the input root and output parent, even if an
//! ancestor is renamed. Follow no symlinks, including on intermediate paths.
use super::{INVALID, Result};
use crate::Error;
use rustix::fs::{self as rfs, CWD, Dir, FileType, Mode, OFlags, RenameFlags};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

const UNSAFE: Error =
    Error::Invalid("仅支持独立的真实目录和普通文件，不支持硬链接、符号链接或特殊文件");
const FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::CLOEXEC)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK)
    .union(OFlags::NOCTTY);

pub(crate) fn directory(path: &Path) -> Result<File> {
    let flags = FLAGS | OFlags::DIRECTORY;
    let base = if path.is_absolute() { "/" } else { "." };
    let mut dir = rfs::openat(CWD, base, flags, Mode::empty()).map_err(std::io::Error::from)?;
    for component in path.components() {
        if !matches!(component, std::path::Component::RootDir) {
            dir = rfs::openat(&dir, component.as_os_str(), flags, Mode::empty())
                .map_err(std::io::Error::from)?;
        }
    }
    Ok(dir.into())
}

pub(crate) fn child(parent: &File, name: &str, dir: bool) -> Result<File> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err(UNSAFE);
    }
    let flags = if dir {
        FLAGS | OFlags::DIRECTORY
    } else {
        FLAGS
    };
    let file =
        File::from(rfs::openat(parent, name, flags, Mode::empty()).map_err(std::io::Error::from)?);
    let meta = file.metadata()?;
    if !dir && (!meta.is_file() || meta.nlink() != 1) {
        return Err(UNSAFE);
    }
    Ok(file)
}

pub(super) fn open(root: &File, path: &str) -> Result<File> {
    let mut parts = path.split('/').peekable();
    let mut base = root.try_clone()?;
    while let Some(name) = parts.next() {
        base = child(&base, name, parts.peek().is_some())?;
    }
    Ok(base)
}

pub(super) fn external(file: &Path) -> Result<File> {
    open(
        &directory(file.parent().ok_or(UNSAFE)?)?,
        file.file_name().and_then(|s| s.to_str()).ok_or(UNSAFE)?,
    )
}

pub(super) fn read(file: File, limit: u64) -> Result<Zeroizing<Vec<u8>>> {
    let n = file.metadata()?.len();
    if n > limit {
        return Err(Error::Invalid("笔记本文件过大"));
    }
    let mut data = Zeroizing::new(Vec::with_capacity(n as usize + 1));
    file.take(n + 1).read_to_end(&mut data)?;
    if data.len() as u64 != n {
        return Err(INVALID);
    }
    Ok(data)
}

// Recheck the source before publishing. Inode plus change time detects a
// replaced file even if its size and modification time were preserved.
pub(super) type Entries = BTreeMap<String, (u64, u64, u64, i64, i64)>;
pub(super) fn list(dir: &File) -> Result<Entries> {
    fn walk(
        dir: &File,
        base: &str,
        depth: usize,
        entries: &mut usize,
        out: &mut Entries,
    ) -> Result<()> {
        if depth > 128 || base.len() > 4096 {
            return Err(UNSAFE);
        }
        for entry in Dir::read_from(dir).map_err(std::io::Error::from)? {
            let entry = entry.map_err(std::io::Error::from)?;
            let name = entry.file_name().to_str().map_err(|_| UNSAFE)?;
            if matches!(name, "." | "..") {
                continue;
            }
            *entries += 1;
            if *entries > 100_000 {
                return Err(Error::Invalid("笔记本目录项目过多"));
            }
            match entry.file_type() {
                FileType::Directory => walk(
                    &child(dir, name, true)?,
                    &format!("{base}{name}/"),
                    depth + 1,
                    entries,
                    out,
                )?,
                FileType::RegularFile => {
                    let meta = child(dir, name, false)?.metadata()?;
                    let stamp = (
                        meta.dev(),
                        meta.ino(),
                        meta.len(),
                        meta.ctime(),
                        meta.ctime_nsec(),
                    );
                    if out.insert(format!("{base}{name}"), stamp).is_some() {
                        return Err(UNSAFE);
                    }
                }
                _ => return Err(UNSAFE),
            }
        }
        Ok(())
    }
    let mut out = Entries::new();
    walk(dir, "", 0, &mut 0, &mut out)?;
    Ok(out)
}

pub(super) fn create(root: &Path, path: &str) -> Result<File> {
    if path
        .split('/')
        .any(|n| matches!(n, "" | "." | "..") || n.contains(['\\', ':']))
    {
        return Err(UNSAFE);
    }
    let path = root.join(path);
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path.parent().ok_or(UNSAFE)?)?;
    Ok(File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?)
}

pub(super) fn write(root: &Path, path: &str, bytes: &[u8]) -> Result<()> {
    let mut out = create(root, path)?;
    out.write_all(bytes)?;
    out.sync_all()?;
    Ok(())
}

fn fd_path(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

pub(super) fn publish<T>(
    source: &File,
    output: &Path,
    op: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    let parent = directory(output.parent().ok_or(UNSAFE)?)?;
    let leaf = output.file_name().ok_or(UNSAFE)?;
    let base = fd_path(&parent);
    if fs::read_link(&base)?.starts_with(fs::read_link(fd_path(source))?)
        || fs::symlink_metadata(base.join(leaf)).is_ok()
    {
        return Err(Error::Invalid("请选择源数据目录之外、尚不存在的独立新目录"));
    }
    let stage = crate::repository::private_dir(&base)?;
    let result = op(stage.path())?;
    rfs::renameat_with(
        &parent,
        stage.path().file_name().ok_or(UNSAFE)?,
        &parent,
        leaf,
        RenameFlags::NOREPLACE,
    )
    .map_err(std::io::Error::from)?;
    let _ = stage.keep();
    Ok(result)
}
