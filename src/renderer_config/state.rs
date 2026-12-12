use super::{DAMAGED, defaults, fields};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::Path,
    time::Duration,
};
use tempfile::NamedTempFile;

const NAME: &str = "renderer-settings-v1.json";
pub(super) const LIMIT: usize = 128 * 1024;
const MAX_REVISION: u64 = 9_007_199_254_740_991;

#[derive(Serialize, Deserialize, Default)]
pub(super) struct State(pub BTreeMap<String, Section>);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Section {
    pub revision: u64,
    pub value: Value,
}

impl State {
    pub fn revision(&self) -> u64 {
        self.0.values().map(|s| s.revision).max().unwrap_or(0)
    }
    pub fn load(dir: &Path) -> Result<Self> {
        let Some(file) = file(dir, NAME, false)? else {
            return Ok(Self::default());
        };
        let mut bytes = Vec::new();
        file.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > LIMIT {
            return Err(DAMAGED);
        }
        let state: Self = serde_json::from_slice(&bytes).map_err(|_| DAMAGED)?;
        // Never pass edited configuration files directly into the privileged view.
        for (name, section) in &state.0 {
            let mut clean = defaults()[name].clone();
            fields::apply(name, &mut clean, &section.value).map_err(|_| DAMAGED)?;
            if clean != section.value || !(1..=MAX_REVISION).contains(&section.revision) {
                return Err(DAMAGED);
            }
        }
        Ok(state)
    }
    pub fn apply(&mut self, name: &str, patch: &Value) -> Result<&Value> {
        let revision = self.revision() + 1;
        if revision > MAX_REVISION {
            return Err(DAMAGED);
        }
        let section = self.0.entry(name.to_owned()).or_insert_with(|| Section {
            revision,
            value: defaults()[name].clone(),
        });
        fields::apply(name, &mut section.value, patch)?;
        section.revision = revision;
        Ok(&section.value)
    }
    pub fn save(&self, dir: &Path) -> Result<()> {
        let bytes = serde_json::to_vec(self).map_err(|_| DAMAGED)?;
        if bytes.len() > LIMIT {
            return Err(Error::Invalid("设置超过可保存的大小"));
        }
        let mut tmp = NamedTempFile::new_in(dir)?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist(dir.join(NAME)).map_err(|err| err.error)?;
        #[cfg(unix)]
        File::open(dir)?.sync_all()?;
        Ok(())
    }
}

fn safe(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return false;
        }
    }
    meta.is_file()
}
fn file(dir: &Path, name: &str, lock: bool) -> Result<Option<File>> {
    if !dir.symlink_metadata()?.is_dir() || dir.canonicalize()? != dir {
        return Err(DAMAGED);
    }
    let path = dir.join(name);
    match path.symlink_metadata() {
        Ok(meta) if !safe(&meta) => return Err(DAMAGED),
        Ok(_) => (),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            if !lock {
                return Ok(None);
            }
        }
        Err(err) => return Err(err.into()),
    }
    let mut open = OpenOptions::new();
    open.read(true).write(lock).create(lock);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
        #[cfg(target_os = "linux")]
        open.custom_flags(
            (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
        );
    }
    let file = open.open(path)?;
    if !safe(&file.metadata()?) {
        return Err(DAMAGED);
    }
    Ok(Some(file))
}
pub(super) fn lock(dir: &Path) -> Result<File> {
    let file = file(dir, "renderer-settings.lock", true)?.ok_or(DAMAGED)?;
    for _ in 0..100 {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
            Err(fs::TryLockError::Error(err)) => return Err(err.into()),
        }
    }
    Err(Error::Invalid("设置保存繁忙，请稍后重试"))
}
