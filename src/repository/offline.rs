//! Explicit Linux-only restore of a downloaded snapshot, never a workspace
//! update. No network client or remote configuration is involved. Keep both
//! selected directories open across native confirmation and publication.
use super::{
    INDEX_MAX, OBJECT_MAX, Result, invalid, key, object, private_dir, relative, valid_id,
    webdav::graph, write_entry,
};
use rustix::{
    fs::{self as rfs, CWD, Mode, OFlags, RenameFlags, ResolveFlags, openat2},
    io::Errno,
};
use std::{
    fs::{self, File},
    io::Read,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Component, Path, PathBuf},
};
use tempfile::TempDir;
use uuid::Uuid;

const DIR: OFlags = OFlags::DIRECTORY
    .union(OFlags::RDONLY)
    .union(OFlags::CLOEXEC);

fn pinned(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

// A repository entry may not cross a mount, escape this fd or follow a
// symlink. Check with O_PATH first, without opening a device or blocking on a FIFO.
fn child(dir: &File, path: &Path, flags: OFlags) -> Result<File> {
    openat2(
        dir,
        path,
        flags | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
    )
    .map(File::from)
    .map_err(|_| invalid())
}

pub struct Folder {
    path: PathBuf,
    dir: File,
}

impl Folder {
    pub fn open(path: &Path) -> Result<Self> {
        if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
            return Err(invalid());
        }
        let dir = openat2(CWD, path, DIR, Mode::empty(), ResolveFlags::NO_SYMLINKS)
            .map_err(|_| invalid())?
            .into();
        let folder = Self {
            path: path.to_owned(),
            dir,
        };
        folder.validate()?;
        Ok(folder)
    }

    pub(super) fn validate(&self) -> Result<()> {
        let info = self.dir.metadata()?;
        let current = self.path.symlink_metadata()?;
        if !current.is_dir()
            || (info.dev(), info.ino()) != (current.dev(), current.ino())
            || fs::read_link(pinned(&self.dir))? != self.path
        {
            return Err(invalid());
        }
        Ok(())
    }

    fn read(&self, path: &Path, limit: u64) -> Result<Vec<u8>> {
        let fd = child(&self.dir, path, OFlags::PATH)?;
        let info = fd.metadata()?;
        if !info.is_file() || info.nlink() != 1 || info.len() > limit {
            return Err(invalid());
        }
        let mut data = Vec::with_capacity(info.len() as usize);
        File::open(pinned(&fd))?
            .take(limit + 1)
            .read_to_end(&mut data)?;
        if data.len() as u64 != info.len() {
            return Err(invalid());
        }
        Ok(data)
    }

    pub(super) fn head(&self) -> Result<String> {
        let id =
            String::from_utf8(self.read(Path::new("refs/latest"), 40)?).map_err(|_| invalid())?;
        valid_id(&id)?;
        Ok(id)
    }

    pub(super) fn index(&self, id: &str) -> Result<Vec<u8>> {
        valid_id(id)?;
        self.read(&Path::new("indexes").join(id), INDEX_MAX)
    }

    pub(super) fn object(&self, id: &str) -> Result<Vec<u8>> {
        self.read(&object(Path::new(""), id)?, OBJECT_MAX)
    }
}

// Never interpret a recovered name as an absolute path. Each new directory
// and file is private even if the user's usual umask is permissive.
fn create_file(stage: &File, name: &str) -> Result<(File, File)> {
    let path = Path::new(relative(name)?);
    let mut parent = stage.try_clone()?;
    for part in path.parent().ok_or_else(invalid)?.iter() {
        match rfs::mkdirat(&parent, part, Mode::RWXU) {
            Ok(()) => parent.sync_all()?,
            Err(Errno::EXIST) => (),
            Err(_) => return Err(invalid()),
        }
        parent = child(&parent, Path::new(part), DIR)?;
    }
    let output = rfs::openat(
        &parent,
        path.file_name().ok_or_else(invalid)?,
        OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::WRONLY,
        Mode::RUSR | Mode::WUSR,
    )
    .map_err(|_| invalid())?;
    Ok((parent, output.into()))
}

pub struct Restored {
    pub name: String,
    pub files: usize,
    pub bytes: u64,
    /// False means publication already happened. Never remove or overwrite it.
    pub durable: bool,
}

// TempDir normally removes by pathname. If a third party replaces that
// pathname, never delete the replacement during error cleanup.
struct PrivateTree {
    temp: TempDir,
    dir: File,
}

impl PrivateTree {
    fn new(parent: &File) -> Result<Self> {
        let temp = private_dir(&pinned(parent))?;
        let leaf = temp.path().file_name().ok_or_else(invalid)?;
        let dir = child(parent, Path::new(leaf), DIR)?;
        let tree = Self { temp, dir };
        if tree.dir.metadata()?.mode() & 0o777 != 0o700 {
            return Err(invalid());
        }
        Ok(tree)
    }

    fn same(&self) -> bool {
        let Ok(selected) = self.dir.metadata() else {
            return false;
        };
        self.temp.path().symlink_metadata().is_ok_and(|current| {
            current.is_dir() && (selected.dev(), selected.ino()) == (current.dev(), current.ino())
        })
    }
}

impl Drop for PrivateTree {
    fn drop(&mut self) {
        if !self.same() {
            self.temp.disable_cleanup(true);
        }
    }
}

struct Staged<'a> {
    source: &'a Folder,
    parent: &'a Folder,
    tree: PrivateTree,
    tip: String,
    packed: Vec<u8>,
    files: usize,
    bytes: u64,
}

impl<'a> Staged<'a> {
    fn copy(source: &'a Folder, parent: &'a Folder, secret: &str) -> Result<Self> {
        source.validate()?;
        parent.validate()?;
        let src = source.dir.metadata()?;
        let dst = parent.dir.metadata()?;
        if parent.path.starts_with(&source.path) || (src.dev(), src.ino()) == (dst.dev(), dst.ino())
        {
            return Err(invalid());
        }

        let cipher = key(secret)?;
        let tip = source.head()?;
        let packed = source.index(&tip)?;
        // Use the same stricter key verifier, size limits, path checks and
        // authenticated object graph as a download, not the legacy CLI format.
        let index = graph::index(&cipher, &tip, &packed)?;
        let tree = PrivateTree::new(&parent.dir)?;
        graph::inspect(
            &index,
            &cipher,
            |id| source.object(id),
            |entry| {
                let (dir, out) = create_file(&tree.dir, &entry.path)?;
                // Reauthenticate and hash the actual bytes written, including
                // repeated chunks. Never trust a previous read for this pass.
                write_entry(&entry, out, |id, limit| {
                    graph::decode(&cipher, &source.object(id)?, limit)
                })?;
                dir.sync_all()?;
                Ok(())
            },
        )?;
        tree.dir.sync_all()?;
        Ok(Self {
            source,
            parent,
            tree,
            tip,
            packed,
            files: index.count,
            bytes: index.size,
        })
    }

    fn publish(mut self, id: Uuid) -> Result<Restored> {
        let leaf = self.tree.temp.path().file_name().ok_or_else(invalid)?;
        let name = format!("obobsang-restored-{}", id.simple());
        if self.source.head()? != self.tip || self.source.index(&self.tip)? != self.packed {
            return Err(invalid());
        }
        self.source.validate()?;
        self.parent.validate()?;
        if !self.tree.same()
            || fs::read_link(pinned(&self.tree.dir))? != self.parent.path.join(leaf)
        {
            return Err(invalid());
        }
        let dir = &self.parent.dir;
        rfs::renameat_with(dir, leaf, dir, name.as_str(), RenameFlags::NOREPLACE)
            .map_err(|_| invalid())?;
        self.tree.temp.disable_cleanup(true);
        let durable = dir.sync_all().is_ok()
            && self.parent.validate().is_ok()
            && fs::read_link(pinned(&self.tree.dir)).ok() == Some(self.parent.path.join(&name));
        Ok(Restored {
            name,
            files: self.files,
            bytes: self.bytes,
            durable,
        })
    }
}

/// Restore only the local tip to a new, independent, private plaintext tree.
/// The host must first confirm that the user wants plaintext at this location.
pub fn restore_download(source: &Folder, parent: &Folder, secret: &str) -> Result<Restored> {
    Staged::copy(source, parent, secret)?.publish(Uuid::new_v4())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::{create, hash};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::{Value, json};
    use std::{
        os::unix::fs::symlink,
        time::{Duration, UNIX_EPOCH},
    };

    fn secret() -> String {
        STANDARD.encode([21; 32])
    }

    fn fixture(root: &Path) -> (Folder, Folder) {
        let data = root.join("data");
        let repo = root.join("encrypted");
        let output = root.join("output");
        fs::create_dir_all(data.join("资料")).unwrap();
        fs::create_dir(&output).unwrap();
        for name in ["a", "资料/b", "资料/empty"] {
            let path = data.join(name);
            fs::write(
                &path,
                if name.ends_with("empty") {
                    ""
                } else {
                    "duplicate"
                },
            )
            .unwrap();
            File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_millis(1_710_000_000_123))
                .unwrap();
        }
        create(&data, &repo, &secret()).unwrap();
        (Folder::open(&repo).unwrap(), Folder::open(&output).unwrap())
    }

    #[test]
    fn private_copy_matches_the_local_tip_including_empty_and_repeated_chunks() {
        let root = tempfile::tempdir().unwrap();
        let (source, target) = fixture(root.path());
        let tip = source.head().unwrap();
        let receipt = restore_download(&source, &target, &secret()).unwrap();
        assert!(receipt.durable);
        assert_eq!((receipt.files, receipt.bytes), (3, 18));
        let copy = target.path.join(receipt.name);
        assert_eq!(copy.metadata().unwrap().mode() & 0o777, 0o700);
        for name in ["a", "资料/b", "资料/empty"] {
            let original = root.path().join("data").join(name);
            let output = copy.join(name);
            assert_eq!(fs::read(&output).unwrap(), fs::read(&original).unwrap());
            let meta = output.metadata().unwrap();
            assert_eq!(meta.mode() & 0o077, 0);
            assert_eq!(
                meta.modified().unwrap(),
                original.metadata().unwrap().modified().unwrap()
            );
        }
        assert_eq!(source.head().unwrap(), tip);
        assert_eq!(fs::read_dir(&target.path).unwrap().count(), 1);
    }

    #[test]
    fn download_limits_key_verifier_and_authenticated_graph_are_mandatory() {
        let root = tempfile::tempdir().unwrap();
        let (source, target) = fixture(root.path());
        let reject = || {
            assert!(restore_download(&source, &target, &secret()).is_err());
            assert_eq!(fs::read_dir(&target.path).unwrap().count(), 0);
        };
        let index = source.path.join("indexes").join(source.head().unwrap());
        let raw = fs::read(&index).unwrap();
        let original: Value =
            serde_json::from_slice(&zstd::decode_all(raw.as_slice()).unwrap()).unwrap();
        for (field, value) in [
            ("aesKeyVerifyVal", json!("")),
            ("size", json!(graph::MAX_LOGICAL + 1)),
            (
                "files",
                json!([
                    original["files"][0],
                    original["files"][0],
                    original["files"][2]
                ]),
            ),
        ] {
            let mut patched = original.clone();
            patched[field] = value;
            fs::write(
                &index,
                zstd::encode_all(patched.to_string().as_bytes(), 1).unwrap(),
            )
            .unwrap();
            reject();
        }
        fs::write(index, raw).unwrap();
        let chunk = object(&source.path, &hash(b"duplicate")).unwrap();
        let mut bytes = fs::read(&chunk).unwrap();
        bytes[0] ^= 1;
        fs::write(chunk, bytes).unwrap();
        reject();
    }

    #[test]
    fn rejects_nested_outputs_links_and_special_files() {
        let root = tempfile::tempdir().unwrap();
        let (source, target) = fixture(root.path());
        let inside = Folder::open(&source.path.join("objects")).unwrap();
        assert!(restore_download(&source, &inside, &secret()).is_err());
        let alias = root.path().join("alias");
        symlink(root.path(), &alias).unwrap();
        assert!(Folder::open(&alias.join("output")).is_err());
        let chunk = object(&source.path, &hash(b"duplicate")).unwrap();
        let spare = root.path().join("spare");
        fs::rename(&chunk, &spare).unwrap();
        for kind in ["symlink", "hardlink", "fifo"] {
            match kind {
                "symlink" => symlink(&spare, &chunk).unwrap(),
                "hardlink" => fs::hard_link(&spare, &chunk).unwrap(),
                _ => rfs::mkfifoat(CWD, &chunk, Mode::RUSR).unwrap(),
            }
            assert!(restore_download(&source, &target, &secret()).is_err());
            assert_eq!(fs::read_dir(&target.path).unwrap().count(), 0);
            fs::remove_file(&chunk).unwrap();
        }
    }

    #[test]
    fn changed_tip_index_or_picked_directory_aborts_before_publication() {
        for change in ["tip", "index", "source", "destination"] {
            let root = tempfile::tempdir().unwrap();
            let (source, target) = fixture(root.path());
            let staged = Staged::copy(&source, &target, &secret()).unwrap();
            let moved = root.path().join("moved");
            match change {
                "tip" => fs::write(source.path.join("refs/latest"), "e".repeat(40)).unwrap(),
                "index" => {
                    fs::write(source.path.join("indexes").join(&staged.tip), b"changed").unwrap()
                }
                _ => {
                    let folder = if change == "source" {
                        &source.path
                    } else {
                        &target.path
                    };
                    fs::rename(folder, &moved).unwrap();
                    fs::create_dir(folder).unwrap();
                }
            }
            assert!(staged.publish(Uuid::new_v4()).is_err(), "{change}");
            assert_eq!(fs::read_dir(&target.path).unwrap().count(), 0);
            if change == "destination" {
                assert_eq!(fs::read_dir(&moved).unwrap().count(), 0);
            }
        }
    }

    #[test]
    fn collisions_and_stage_replacements_do_not_overwrite_or_delete_other_data() {
        let root = tempfile::tempdir().unwrap();
        let (source, target) = fixture(root.path());
        let id = Uuid::new_v4();
        let taken = target
            .path
            .join(format!("obobsang-restored-{}", id.simple()));
        let staged = Staged::copy(&source, &target, &secret()).unwrap();
        fs::create_dir(&taken).unwrap();
        assert!(staged.publish(id).is_err());
        assert!(taken.is_dir());
        assert_eq!(fs::read_dir(&target.path).unwrap().count(), 1);

        let staged = Staged::copy(&source, &target, &secret()).unwrap();
        let slot = staged.tree.temp.path().to_owned();
        fs::rename(&slot, root.path().join("moved")).unwrap();
        fs::create_dir(&slot).unwrap();
        fs::write(slot.join("keep"), "untouched").unwrap();
        assert!(staged.publish(Uuid::new_v4()).is_err());
        assert_eq!(fs::read(slot.join("keep")).unwrap(), b"untouched");
    }
}
