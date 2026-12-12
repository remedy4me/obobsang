//! Linux host only. The caller owns the active Store/profile pair, has flushed
//! pending edits, and supplies an existing directory from the native picker.
//! Snapshot notes.sqlite only, not settings, recovery records or external files.
use obobsang::{Store, repository::private_dir};
use rustix::fs::{self as rfs, CWD, Mode, OFlags, RenameFlags};
use std::{
    fs::{self, File},
    io::ErrorKind,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;

const BAD_SOURCE: &str = "当前笔记库文件异常或已移动，未生成备份";
const BAD_TARGET: &str = "请选择应用配置以外的本地目录，不能使用符号链接";
const FAILED: &str = "备份失败，请检查笔记库完整性、目录权限和剩余空间";

// Pin the selected directory, including while SQLite copies a large database.
// Never follow a symlink on the way down or resolve a new parent at publish.
pub(super) fn pin(path: &Path) -> Option<File> {
    let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return None;
    }
    let mut dir = rfs::openat(CWD, "/", flags, Mode::empty()).ok()?;
    for part in parts {
        let Component::Normal(name) = part else {
            return None;
        };
        dir = rfs::openat(&dir, name, flags, Mode::empty()).ok()?;
    }
    Some(dir.into())
}

pub(super) fn pinned(dir: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
}

pub(super) fn source_id(dir: &Path) -> Option<(u64, u64)> {
    let db = dir.join("notes.sqlite").symlink_metadata().ok()?;
    // A live SQLite file consists of whole pages (minimum 512 bytes). Do not
    // open and close a second raw descriptor: that can release process locks.
    if !db.is_file() || db.nlink() != 1 || db.len() == 0 || !db.len().is_multiple_of(512) {
        return None;
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        match dir.join(format!("notes.sqlite{suffix}")).symlink_metadata() {
            Ok(meta) if meta.is_file() && meta.nlink() == 1 => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            _ => return None,
        }
    }
    Some((db.dev(), db.ino()))
}

pub(super) fn save(notes: &Store, profile: &Path, parent: &Path) -> Result<String, String> {
    save_with_id(notes, profile, parent, Uuid::new_v4())
}

// An ID, never a caller-provided filename. A collision must not replace a file.
pub(super) fn save_with_id(
    notes: &Store,
    profile: &Path,
    parent: &Path,
    id: Uuid,
) -> Result<String, String> {
    let source = pin(profile).ok_or(BAD_SOURCE)?;
    let src = pinned(&source);
    let before = source_id(&src).ok_or(BAD_SOURCE)?;
    let root = profile
        .ancestors()
        .find(|p| p.ends_with(".renderer-profiles"))
        .and_then(Path::parent)
        .unwrap_or(profile);
    if parent.starts_with(root)
        || parent
            .components()
            .any(|c| c.as_os_str() == ".renderer-profiles")
    {
        return Err(BAD_TARGET.into());
    }
    let target = pin(parent).ok_or(BAD_TARGET)?;
    let dst = pinned(&target);
    if fs::read_link(&dst).as_deref().ok() != Some(parent) {
        return Err(BAD_TARGET.into());
    }

    // Store::backup snapshots committed WAL pages, verifies the resulting
    // database and syncs it. A private stage contains any failed SQLite sidecars.
    let stage = private_dir(&dst).map_err(|_| FAILED)?;
    let file = stage.path().join("notes.sqlite");
    notes.backup(&file).map_err(|_| FAILED)?;
    if fs::read_link(&src).as_deref().ok() != Some(profile) || source_id(&src) != Some(before) {
        return Err(BAD_SOURCE.into());
    }
    if fs::read_link(&dst).as_deref().ok() != Some(parent) {
        return Err(BAD_TARGET.into());
    }
    let name = format!("obobsang-notes-{}.sqlite", id.simple());
    rfs::renameat_with(CWD, &file, &target, name.as_str(), RenameFlags::NOREPLACE)
        .map_err(|_| "无法发布备份，请检查目标目录或同名文件")?;
    drop(stage);
    target
        .sync_all()
        .map_err(|_| format!("已生成备份 {name}，但无法确认目录已写入磁盘。请在目标目录核对。"))?;
    Ok(name)
}
