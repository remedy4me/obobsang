use super::{LIMIT, Plan, Preview, STALE, UNSAFE, Version, links, plan};
use crate::repository::{
    Aes256Gcm, Error, Index, OBJECT_MAX, Result, STANDARD, Snapshot, compress, hash, invalid, json,
    millis, object, open, random_id, read, save, seal,
    webdav::{graph, open_local, publish_directory},
};
use base64::Engine;
use rustix::fs::OFlags;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    time::SystemTime,
};
use zeroize::Zeroizing;

fn directory(path: &Path) -> Result<(File, PathBuf)> {
    let fd = open_local(path, OFlags::PATH | OFlags::DIRECTORY)?;
    let real = fs::read_link(descriptor(&fd))?;
    if !real.is_absolute() || real != path.canonicalize()? {
        return Err(STALE);
    }
    Ok((fd, real))
}

fn descriptor(fd: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", fd.as_raw_fd()))
}

pub(super) struct Destination {
    fd: File,
    path: PathBuf,
    pub parent: PathBuf,
    target: PathBuf,
}

struct Input {
    root: PathBuf,
    id: String,
    index: [u8; 32],
    objects: Vec<(String, [u8; 32])>,
}

pub(super) struct Inputs {
    roots: [PathBuf; 3],
    cipher: Aes256Gcm,
    verified: Vec<Input>,
}

fn check_separate(roots: &[PathBuf], path: &Path) -> Result<()> {
    if roots.iter().any(|root| path.starts_with(root)) {
        return Err(Error::Invalid("合并目标不能位于任一输入仓库内"));
    }
    Ok(())
}

pub(super) fn validate_paths(files: &[Version]) -> Result<()> {
    let mut paths = HashSet::new();
    let mut docs = HashSet::new();
    for file in files {
        if file
            .path
            .split('/')
            .any(|p| p.ends_with(['.', ' ']) || p.len() > 255)
            || !paths.insert(file.path.to_lowercase())
            || links::document(&file.path).is_some_and(|id| !docs.insert(id))
        {
            return Err(UNSAFE);
        }
    }
    for path in &paths {
        if path
            .match_indices('/')
            .skip(1)
            .any(|(idx, _)| paths.contains(&path[..idx]))
        {
            return Err(UNSAFE);
        }
    }
    Ok(())
}

impl Inputs {
    pub fn new(paths: [&Path; 3], cipher: Aes256Gcm) -> Result<Self> {
        let [a, b, c] = paths;
        let roots = [directory(a)?.1, directory(b)?.1, directory(c)?.1];
        Ok(Self {
            roots,
            cipher,
            verified: Vec::new(),
        })
    }

    pub fn destination(&self, path: &Path) -> Result<Destination> {
        let dir = path.parent().ok_or_else(invalid)?;
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        let (fd, path_parent) = directory(dir)?;
        check_separate(&self.roots, &path_parent)?;
        let parent = descriptor(&fd);
        let target = parent.join(path.file_name().ok_or_else(invalid)?);
        match target.symlink_metadata() {
            Ok(_) => return Err(Error::Invalid("请选择尚不存在的新目录")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        Ok(Destination {
            fd,
            path: path_parent,
            parent,
            target,
        })
    }

    pub fn publish(&self, dest: Destination, stage: tempfile::TempDir) -> Result<()> {
        if fs::read_link(descriptor(&dest.fd))? != dest.path {
            return Err(STALE);
        }
        check_separate(&self.roots, &dest.path)?;
        publish_directory(stage, &dest.target)
    }

    pub fn read(&mut self, stage: Option<&Path>) -> Result<Plan> {
        let mut sources = Vec::new();
        let mut token = Sha256::new();
        token.update(b"obobsang-merge-v1\0");
        let mut known = HashMap::<String, graph::Object>::new();
        let mut indexes = HashMap::new();
        let mut remaining = graph::MAX_LOGICAL;
        let mut encoded_budget = graph::MAX_LOGICAL;
        let mut scan_budget = 1u64 << 30;
        let mut metadata = 64usize << 20;
        let mut count = 60_000usize;
        let mut scanner = links::Scanner::default();

        for root in &self.roots {
            let id = graph::local_head(root)?;
            let packed = graph::local_index(root, &id)?;
            let fingerprint: [u8; 32] = Sha256::digest(&packed).into();
            let index = graph::index(&self.cipher, &id, &packed)?;
            count = count.checked_sub(index.count).ok_or(LIMIT)?;
            remaining = remaining.checked_sub(index.size).ok_or(LIMIT)?;
            if let Some(previous) = indexes.insert(id.clone(), fingerprint) {
                if previous != fingerprint {
                    return Err(Error::Invalid("相同快照 ID 对应不同的索引"));
                }
            } else if let Some(stage) = stage {
                save(&stage.join("indexes").join(&id), &packed)?;
            }
            token.update(Sha256::digest(root.as_os_str().as_encoded_bytes()));
            token.update(fingerprint);
            let mut versions = Vec::new();
            let mut saved = Vec::new();
            let objects = graph::inspect(
                &index,
                &self.cipher,
                |oid| {
                    let bytes = graph::local_object(root, oid)?;
                    encoded_budget = encoded_budget
                        .checked_sub(bytes.len() as u64)
                        .ok_or(LIMIT)?;
                    if let Some(other) = known.get(oid) {
                        // Independently created snapshots encrypt identical content
                        // with independent nonces. A legacy ID collision is unsafe.
                        other.verify_remote(&self.cipher, &bytes)?;
                    } else if let Some(stage) = stage {
                        save(&object(stage, oid)?, &bytes)?;
                    }
                    Ok(bytes)
                },
                |file| {
                    metadata = metadata
                        .checked_sub(file.path.len() + file.chunks.len() * 40)
                        .ok_or(LIMIT)?;
                    let mut digest = Sha256::new();
                    digest.update(file.size.to_le_bytes());
                    for id in &file.chunks {
                        digest.update(id.as_bytes());
                    }
                    let links = scanner.scan(&file, || {
                        let mut data = Zeroizing::new(Vec::with_capacity(file.size as usize));
                        for id in &file.chunks {
                            let raw = graph::local_object(root, id)?;
                            scan_budget = scan_budget.checked_sub(raw.len() as u64).ok_or(LIMIT)?;
                            let packed = Zeroizing::new(open(&self.cipher, &raw)?);
                            let plain = Zeroizing::new(super::super::decompress(
                                &packed,
                                file.size - data.len() as u64,
                            )?);
                            if hash(&plain) != *id {
                                return Err(STALE);
                            }
                            data.extend_from_slice(&plain);
                        }
                        if data.len() as u64 != file.size {
                            return Err(STALE);
                        }
                        Ok(data)
                    })?;
                    versions.push(Version {
                        path: file.path,
                        id: file.id,
                        size: file.size,
                        updated: file.updated,
                        content: digest.finalize().into(),
                        links,
                    });
                    Ok(())
                },
            )?;
            for obj in objects {
                token.update(obj.encoded);
                saved.push((obj.id.clone(), obj.encoded));
                known.entry(obj.id.clone()).or_insert(obj);
                if known.len() > 150_000 {
                    return Err(LIMIT);
                }
            }
            validate_paths(&versions)?;
            sources.push(
                versions
                    .into_iter()
                    .map(|v| (v.path.clone(), v))
                    .collect::<BTreeMap<_, _>>(),
            );
            self.verified.push(Input {
                root: root.clone(),
                id,
                index: fingerprint,
                objects: saved,
            });
        }
        let preview = Preview {
            token: token
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
            base: self.verified[0].id.clone(),
            local: self.verified[1].id.clone(),
            cloud: self.verified[2].id.clone(),
            changes: Vec::new(),
            conflicts: 0,
            unscanned: scanner.unscanned,
        };
        plan::plan(preview, sources.try_into().map_err(|_| invalid())?)
    }

    /// A comparison only accepts the version previously obtained from this
    /// exact tip. The request path is never used as a filesystem path.
    pub fn text_bytes(&self, side: usize, version: &Version) -> Result<Option<Zeroizing<Vec<u8>>>> {
        if version.size > 1 << 20 {
            return Ok(None);
        }
        let input = self.verified.get(side).ok_or(STALE)?;
        let read_verified = |id: &str, limit: u64| -> Result<Zeroizing<Vec<u8>>> {
            let (_, expected) = input
                .objects
                .iter()
                .find(|(oid, _)| oid == id)
                .ok_or(STALE)?;
            let raw = graph::local_object(&input.root, id)?;
            if Sha256::digest(&raw).as_slice() != expected {
                return Err(STALE);
            }
            let packed = Zeroizing::new(open(&self.cipher, &raw)?);
            super::super::decompress(&packed, limit).map(Zeroizing::new)
        };
        let meta = read_verified(&version.id, OBJECT_MAX)?;
        let file: super::super::Entry = serde_json::from_slice(&meta).map_err(|_| STALE)?;
        if file.id != version.id
            || file.size != version.size
            || file.path != version.path
            || file.updated != version.updated
            || file.chunks.is_empty()
        {
            return Err(STALE);
        }
        // Native chunks are at least 512 KiB except for the last one.
        if file.chunks.len() > 3 {
            return Ok(None);
        }
        let mut bytes = Zeroizing::new(Vec::with_capacity(file.size as usize));
        for id in &file.chunks {
            let plain = read_verified(id, file.size - bytes.len() as u64)?;
            if hash(&plain) != *id {
                return Err(STALE);
            }
            bytes.extend_from_slice(&plain);
        }
        if bytes.len() as u64 != file.size {
            return Err(STALE);
        }
        Ok(Some(bytes))
    }

    pub fn recheck(&self, full: bool) -> Result<()> {
        for input in &self.verified {
            if full {
                for (id, encoded) in &input.objects {
                    if Sha256::digest(graph::local_object(&input.root, id)?).as_slice() != encoded {
                        return Err(STALE);
                    }
                }
            }
        }
        for input in &self.verified {
            if graph::local_head(&input.root)? != input.id
                || Sha256::digest(graph::local_index(&input.root, &input.id)?).as_slice()
                    != input.index
            {
                return Err(STALE);
            }
        }
        Ok(())
    }

    pub fn write(&self, stage: &Path, files: Vec<Version>, output: &Path) -> Result<Snapshot> {
        if files.is_empty() {
            return Err(Error::Invalid("合并结果为空，不能发布"));
        }
        let index = Index {
            id: random_id()?,
            created: millis(SystemTime::now())?,
            count: files.len(),
            size: files.iter().map(|v| v.size).sum(),
            files: files.into_iter().map(|v| v.id).collect(),
            verify: STANDARD.encode(seal(&self.cipher, b"siyuan")?),
            memo: "obobsang merge".into(),
            device: random_id()?,
            name: "obobsang".into(),
            os: std::env::consts::OS.into(),
            check: String::new(),
        };
        let packed = compress(&json(&index)?)?;
        let verified = graph::index(&self.cipher, &index.id, &packed)?;
        graph::verify(&verified, &self.cipher, |id| {
            read(&object(stage, id)?, OBJECT_MAX)
        })?;
        save(&stage.join("indexes").join(&index.id), &packed)?;
        save(&stage.join("refs/latest"), index.id.as_bytes())?;
        Ok(Snapshot {
            id: index.id,
            files: index.count,
            bytes: index.size,
            path: output.to_owned(),
        })
    }
}
