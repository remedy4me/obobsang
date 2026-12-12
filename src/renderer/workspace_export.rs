//! Linux host only. The caller locks the active renderer Store after flushing
//! edits, and passes the matching profile and a native-picked local directory.
use super::backup::{pin, pinned, source_id};
use obobsang::{Store, book_state::Entry, repository::private_dir};
use rustix::fs::{Mode, OFlags, RenameFlags, openat, renameat_with};
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs::{self, File},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const BAD_SOURCE: &str = "当前笔记库文件异常或已移动，未生成导出";
const BAD_TARGET: &str = "请选择应用配置以外的本地目录，不能使用符号链接";
const BAD_SCOPE: &str = "无法确认完整的笔记本列表，未导出";
const MULTIPLE: &str = "当前笔记库有多个独立的导出范围，无法一次完整导出，请先备份笔记库";
const FAILED: &str = "导出失败，请检查笔记库完整性、目录权限和剩余空间";

// SiYuan e92c59dc kernel/model/box.go skips other folders AND documents.
// Match Lute 2001e0d93614 ast.IsNodeIDPattern, not a calendar parser.
fn node_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 22
        && bytes[14] == b'-'
        && bytes[..14].iter().all(u8::is_ascii_digit)
        && bytes[15..]
            .iter()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

// export_current covers ONE local book or ONE whole imported workspace.
// Consult the actual renderer projection: an untouched bootstrap book can
// be hidden there, but a user book with the same name must never be skipped.
fn scope(store: &Store) -> Result<(i64, BTreeSet<String>), &'static str> {
    let catalog = store.book_catalog().map_err(|_| BAD_SCOPE)?;
    let listing = store
        .renderer_tree("/api/notebook/lsNotebooks", &serde_json::json!({}), false)
        .filter(|r| r["code"] == 0)
        .ok_or(BAD_SCOPE)?;
    let mut visible = BTreeSet::new();
    for row in listing["data"]["notebooks"].as_array().ok_or(BAD_SCOPE)? {
        if !visible.insert(row["id"].as_str().ok_or(BAD_SCOPE)?) {
            return Err(BAD_SCOPE);
        }
    }

    let mut selected: Option<&Entry> = None;
    let mut folders = BTreeSet::new();
    for book in catalog.books.iter().filter(|b| !b.trashed) {
        let id = book.folder.as_deref().ok_or(BAD_SCOPE)?;
        if !visible.remove(id) {
            if book.id == 1
                && book.workspace.is_none()
                && book.documents == 0
                && book.version == 1
                && !book.closed
                && !book.pinned
            {
                continue;
            }
            return Err(BAD_SCOPE);
        }
        if !node_id(id) {
            return Err("思源无法识别此笔记本的目录 ID，未导出。请先备份笔记库。");
        }
        if let Some(first) = selected {
            if first.workspace.is_none() || first.workspace != book.workspace {
                return Err(MULTIPLE);
            }
            if first.closed && !book.closed {
                selected = Some(book);
            }
        } else {
            selected = Some(book);
        }
        folders.insert(id.to_owned());
    }
    if !visible.is_empty() {
        return Err(BAD_SCOPE);
    }
    Ok((selected.ok_or(BAD_SCOPE)?.id, folders))
}

// Open one component of the private stage. Never follow a link during the
// walk, even if an entry changes after read_dir. Do not block on a FIFO.
fn child(parent: &File, name: &OsStr, directory: bool) -> Result<File, &'static str> {
    let mut flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    if directory {
        flags |= OFlags::DIRECTORY;
    }
    let file: File = openat(parent, name, flags, Mode::empty())
        .map_err(|_| FAILED)?
        .into();
    if !directory {
        let meta = file.metadata().map_err(|_| FAILED)?;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(FAILED);
        }
    }
    Ok(file)
}

fn check_payload(
    path: &Path,
    expected: &BTreeSet<String>,
    found: &mut BTreeSet<String>,
) -> Result<(), &'static str> {
    let path = path
        .strip_prefix("data")
        .ok()
        .and_then(Path::to_str)
        .ok_or(BAD_SCOPE)?;
    if let Some(book) = path.strip_suffix("/.siyuan/conf.json")
        && !book.contains('/')
    {
        found.insert(book.to_owned());
    }
    // A resource can itself be named *.sy. Only validate document paths;
    // test the unstripped path so e.g. "assets.sy" is NOT a directory.
    if let Some(docs) = path.strip_suffix(".sy")
        && !path.starts_with("emojis/")
        && !path
            .split('/')
            .any(|p| matches!(p, "assets" | "storage" | ".siyuan"))
    {
        let (book, ids) = docs.split_once('/').ok_or(BAD_SCOPE)?;
        if !expected.contains(book) || !ids.split('/').all(node_id) {
            return Err("思源无法识别此文档的路径 ID，未导出。请先备份笔记库。");
        }
    }
    Ok(())
}

// Flush payloads and directories bottom-up before publication. The import
// limits allow 128 document levels plus 128 nested resource directories.
pub(super) fn sync_stage(root: &File, expected: &BTreeSet<String>) -> Result<(), &'static str> {
    fn walk(
        dir: &File,
        path: &mut PathBuf,
        remaining: usize,
        expected: &BTreeSet<String>,
        found: &mut BTreeSet<String>,
    ) -> Result<(), &'static str> {
        if remaining == 0 {
            return Err(FAILED);
        }
        for item in fs::read_dir(pinned(dir)).map_err(|_| FAILED)? {
            let item = item.map_err(|_| FAILED)?;
            let kind = item.file_type().map_err(|_| FAILED)?;
            if !kind.is_dir() && !kind.is_file() {
                return Err(FAILED);
            }
            let name = item.file_name();
            let file = child(dir, &name, kind.is_dir())?;
            path.push(name);
            if kind.is_dir() {
                walk(&file, path, remaining - 1, expected, found)?;
            } else {
                check_payload(path, expected, found)?;
                file.sync_all().map_err(|_| FAILED)?;
            }
            path.pop();
        }
        dir.sync_all().map_err(|_| FAILED)
    }

    let mut found = BTreeSet::new();
    walk(root, &mut PathBuf::new(), 264, expected, &mut found)?;
    if found != *expected {
        return Err(BAD_SCOPE);
    }
    Ok(())
}

pub(super) fn save(notes: &Store, profile: &Path, parent: &Path) -> Result<String, String> {
    save_with_id(notes, profile, parent, Uuid::new_v4())
}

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

    // A directory export can materialize draft IDs. Run it on a verified WAL
    // snapshot kept inside the private profile, never in the published tree.
    let expected = scope(notes)?;
    let work = private_dir(&src).map_err(|_| FAILED)?;
    let copy = work.path().join("notes.sqlite");
    notes.backup(&copy).map_err(|_| FAILED)?;
    let snapshot = Store::open_writer(&copy).map_err(|_| FAILED)?;
    snapshot.renderer_prepare().map_err(|_| FAILED)?;
    if scope(&snapshot)? != expected {
        return Err(BAD_SCOPE.into());
    }
    let (book, folders) = expected;
    let stage = private_dir(&dst).map_err(|_| FAILED)?;
    let leaf = stage.path().file_name().ok_or(FAILED)?;
    let staged = child(&target, leaf, true)?;
    let data = pinned(&staged).join("data");
    snapshot.export_current(book, &data).map_err(|_| FAILED)?;
    drop(snapshot);
    work.close().map_err(|_| FAILED)?;
    sync_stage(&staged, &folders)?;
    if fs::read_link(&src).as_deref().ok() != Some(profile) || source_id(&src) != Some(before) {
        return Err(BAD_SOURCE.into());
    }
    if fs::read_link(&dst).as_deref().ok() != Some(parent)
        || fs::read_link(pinned(&staged)).as_deref().ok() != Some(parent.join(leaf).as_path())
    {
        return Err(BAD_TARGET.into());
    }
    let name = format!("obobsang-export-{}", id.simple());
    renameat_with(
        &target,
        leaf,
        &target,
        name.as_str(),
        RenameFlags::NOREPLACE,
    )
    .map_err(|_| "无法发布导出，请检查目标目录或同名文件")?;
    let _ = stage.keep();
    target
        .sync_all()
        .map_err(|_| format!("已生成导出 {name}，但无法确认目录已写入磁盘。请在目标目录核对。"))?;
    Ok(name)
}
