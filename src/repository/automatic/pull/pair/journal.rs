//! The recovery marker is *not* a credential or permission to sync. Never
//! contact a server or open a database based on a marker found at startup.
use super::{Archive, Error, Result, graph, repository};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

const INFO: &str = "pair-intent-v1.json";
const DONE: &str = "pair-complete-v1";
const INVALID: Error = Error::Invalid("无法保存或核对本机加密恢复记录，已停止同步");

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Start,
    Pull,
    Publish,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    at: i64,
    kind: Kind,
    base: String,
    next: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Recovery {
    pub at: i64,
    pub kind: Kind,
    pub previous: PathBuf,
    pub local: PathBuf,
    pub next: PathBuf,
    pub completed: bool,
}
fn slot(name: &str) -> bool {
    name.strip_prefix(".obobsang-")
        .is_some_and(|s| s.len() == 6 && s.bytes().all(|c| c.is_ascii_alphanumeric()))
}
fn label(profile: &Path, repo: &Path) -> Result<String> {
    let parent = repo.parent().ok_or(INVALID)?;
    if repo.file_name() != Some("repo".as_ref())
        || parent.parent() != Some(profile)
        || repo.canonicalize()? != repo
    {
        return Err(INVALID);
    }
    let name = parent
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| slot(s))
        .ok_or(INVALID)?;
    Ok(name.to_owned())
}
fn sync(path: &Path) -> Result<()> {
    if !path.symlink_metadata()?.is_dir() {
        return Err(INVALID);
    }
    File::open(path)?.sync_all()?;
    Ok(())
}

// Ciphertexts were written and fsynced individually. Flush the new directory
// entries too before any potentially irreversible remote or SQLite commit.
pub(super) fn retain(archive: &mut Archive) -> Result<()> {
    if archive.directory.is_none() {
        return Ok(());
    }
    let root = &archive.root;
    for entry in fs::read_dir(root.join("objects"))? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() || entry.file_name().len() != 2 {
            return Err(INVALID);
        }
        sync(&entry.path())?;
    }
    for part in ["objects", "refs", "indexes"] {
        sync(&root.join(part))?;
    }
    sync(root)?;
    sync(root.parent().ok_or(INVALID)?)?;
    if let Some(dir) = archive.directory.take() {
        let _ = dir.keep();
    }
    Ok(())
}

impl Recovery {
    pub(super) fn stage(
        profile: &Path,
        kind: Kind,
        previous: &Archive,
        local: &Archive,
        next: &Archive,
    ) -> Result<Self> {
        let record = Record {
            at: chrono::Utc::now().timestamp_millis(),
            kind,
            base: label(profile, &previous.root)?,
            next: label(profile, &next.root)?,
        };
        label(profile, &local.root)?;
        let dir = local.root.parent().ok_or(INVALID)?;
        repository::save(&dir.join(INFO), &repository::json(&record)?)?;
        sync(dir)?;
        sync(profile)?;
        Ok(Self {
            at: record.at,
            kind,
            previous: previous.root.clone(),
            local: local.root.clone(),
            next: next.root.clone(),
            completed: false,
        })
    }
    pub(super) fn complete(&mut self) -> Result<()> {
        let dir = self.local.parent().ok_or(INVALID)?;
        repository::save(&dir.join(DONE), b"1")?;
        sync(dir)?;
        self.completed = true;
        Ok(())
    }
}
pub(super) fn recent(profile: &Path) -> Result<Vec<Recovery>> {
    if !profile.is_absolute() || profile.canonicalize()? != profile {
        return Err(INVALID);
    }
    let mut items = vec![];
    for (count, item) in fs::read_dir(profile)?.enumerate() {
        if count >= 20_000 {
            return Err(INVALID);
        }
        let item = item?;
        if !item.file_type()?.is_dir() || !item.file_name().to_str().is_some_and(slot) {
            continue;
        }
        let dir = item.path();
        let Ok(raw) = graph::read(&dir.join(INFO), 1024) else {
            continue;
        };
        let Ok(record) = serde_json::from_slice::<Record>(&raw) else {
            continue;
        };
        if !slot(&record.base) || !slot(&record.next) {
            continue;
        }
        let local = dir.join("repo");
        let previous = profile.join(&record.base).join("repo");
        let next = profile.join(&record.next).join("repo");
        if [&local, &previous, &next]
            .into_iter()
            .any(|p| !p.canonicalize().is_ok_and(|canonical| canonical == *p))
        {
            continue;
        }
        let completed = graph::read(&dir.join(DONE), 1).is_ok_and(|b| b == b"1");
        items.push(Recovery {
            at: record.at,
            kind: record.kind,
            previous,
            local,
            next,
            completed,
        });
    }
    items.sort_by_key(|r| std::cmp::Reverse(r.at));
    items.truncate(32);
    Ok(items)
}
