use super::*;
use crate::encrypted_notebook::paths::{child, directory};
use rustix::fs::{Dir, FileType};
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Component, Path},
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Entry {
    pub bytes: usize,
    identity: (u64, u64, i64, i64),
}
impl Entry {
    fn of(file: &File) -> Result<Self> {
        let m = file.metadata()?;
        if !m.is_file() || m.nlink() != 1 {
            return Err(PATH);
        }
        Ok(Self {
            bytes: usize::try_from(m.len()).map_err(|_| LARGE)?,
            identity: (m.dev(), m.ino(), m.ctime(), m.ctime_nsec()),
        })
    }
}
pub(super) struct Source {
    root: File,
    pub files: BTreeMap<String, Entry>,
    pub name: String,
    count: usize,
}
impl Source {
    pub fn new(path: &Path) -> Result<Self> {
        if !path.is_absolute() || path.components().any(|v| matches!(v, Component::ParentDir)) {
            return Err(PATH);
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(PATH)?
            .to_owned();
        if name.trim().is_empty() || name.chars().any(char::is_control) {
            return Err(PATH);
        }
        let root = directory(path)?;
        let mut scan = Self {
            root: root.try_clone()?,
            files: BTreeMap::new(),
            name,
            count: 0,
        };
        scan.walk(&root, "", 0)?;
        Ok(scan)
    }
    fn walk(&mut self, dir: &File, path: &str, depth: usize) -> Result<()> {
        if depth > 32 || path.len() > 2048 {
            return Err(LARGE);
        }
        let mut names = HashSet::new();
        for row in Dir::read_from(dir).map_err(std::io::Error::from)? {
            let entry = row.map_err(std::io::Error::from)?;
            let name = entry.file_name().to_str().map_err(|_| PATH)?;
            if matches!(name, "." | "..") {
                continue;
            }
            self.count += 1;
            if self.count > 20000 {
                return Err(LARGE);
            }
            if name.starts_with('.') {
                continue;
            }
            if name.trim() != name
                || name.contains(['\\', ':', '?', '#', '%'])
                || name.chars().any(char::is_control)
            {
                return Err(PATH);
            }
            if !names.insert(name.to_lowercase()) {
                return Err(DUP);
            }
            let rel = format!("{path}{name}");
            match entry.file_type() {
                FileType::Directory => {
                    self.walk(&child(dir, name, true)?, &format!("{rel}/"), depth + 1)?
                }
                FileType::RegularFile => {
                    if markdown(&rel) || suffix(&rel).is_some() {
                        let file = child(dir, name, false)?;
                        self.files.insert(rel, Entry::of(&file)?);
                    }
                }
                _ => return Err(PATH),
            }
        }
        Ok(())
    }
    pub fn read(&self, path: &str, max: usize) -> Result<Vec<u8>> {
        let entry = self.files.get(path).ok_or(PATH)?;
        if entry.bytes > max {
            return Err(LARGE);
        }
        let mut file = self.root.try_clone()?;
        let mut parts = path.split('/').peekable();
        while let Some(name) = parts.next() {
            file = child(&file, name, parts.peek().is_some())?;
        }
        if Entry::of(&file)? != *entry {
            return Err(STALE);
        }
        let mut bytes = Vec::with_capacity(entry.bytes);
        (&file)
            .take(entry.bytes as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() != entry.bytes || Entry::of(&file)? != *entry {
            return Err(STALE);
        }
        Ok(bytes)
    }
}
pub fn markdown(s: &str) -> bool {
    s.rsplit_once('.')
        .is_some_and(|(_, e)| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}
