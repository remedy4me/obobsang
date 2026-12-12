//! Only fetch files reachable from the selected index. Never enumerate an
//! untrusted server's tree or follow file paths supplied by a DAV response.
use super::super::{
    Aes256Gcm, Entry, FILE_MAX, INDEX_MAX, Index, MAX_SIZE, OBJECT_MAX, STANDARD, decompress,
    directory, hash, json, object, open, relative, valid_id,
};
use super::{INVALID, Result, digest, parse};
use base64::Engine;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use zeroize::Zeroizing;

#[cfg(not(target_os = "linux"))]
use super::super::read;

#[cfg(target_os = "linux")]
pub(in crate::repository) fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    use rustix::fs::OFlags;
    use std::io::Read;

    let file = super::open_local(path, OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > limit {
        return Err(INVALID);
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != meta.len() {
        return Err(INVALID);
    }
    Ok(bytes)
}

pub(in crate::repository) const MAX_LOGICAL: u64 = 64 << 30;
const MAX_OBJECTS: usize = 100_000;

pub(super) fn reference(data: &[u8]) -> Result<&str> {
    let s = std::str::from_utf8(data).map_err(|_| INVALID)?;
    valid_id(s)?;
    Ok(s)
}

pub(in crate::repository) fn local_head(repo: &Path) -> Result<String> {
    directory(repo)?;
    for sub in ["refs", "objects", "indexes"] {
        directory(&repo.join(sub))?;
    }
    Ok(reference(&read(&repo.join("refs/latest"), 40)?)?.to_owned())
}

pub(in crate::repository) fn local_index(repo: &Path, id: &str) -> Result<Vec<u8>> {
    valid_id(id)?;
    directory(&repo.join("indexes"))?;
    read(&repo.join("indexes").join(id), INDEX_MAX)
}

pub(in crate::repository) fn local_object(repo: &Path, id: &str) -> Result<Vec<u8>> {
    let path = object(repo, id)?;
    directory(&repo.join("objects"))?;
    directory(path.parent().ok_or(INVALID)?)?;
    read(&path, OBJECT_MAX)
}

pub(in crate::repository) fn index(cipher: &Aes256Gcm, id: &str, raw: &[u8]) -> Result<Index> {
    let data = decompress(raw, INDEX_MAX)?;
    let index: Index = parse(&data)?;
    if index.id != id
        || index.count != index.files.len()
        || index.count == 0
        || index.count > MAX_OBJECTS.min(FILE_MAX)
        || index.size > MAX_LOGICAL
        || index.verify.is_empty()
        || open(
            cipher,
            &STANDARD.decode(&index.verify).map_err(|_| INVALID)?,
        )? != b"siyuan"
    {
        return Err(INVALID);
    }
    for id in &index.files {
        valid_id(id)?;
    }
    Ok(index)
}

pub(super) fn remote_object(id: &str) -> String {
    // All callers validate every file and chunk ID before dispatch.
    format!("objects/{}/{}", &id[..2], &id[2..])
}

pub(in crate::repository) struct Object {
    pub id: String,
    pub encoded: [u8; 32],
    value: [u8; 32],
    file: bool,
}

pub(in crate::repository) fn decode(
    cipher: &Aes256Gcm,
    raw: &[u8],
    limit: u64,
) -> Result<Zeroizing<Vec<u8>>> {
    let packed = Zeroizing::new(open(cipher, raw)?);
    decompress(&packed, limit).map(Zeroizing::new)
}

fn entry_hash(entry: &Entry) -> Result<[u8; 32]> {
    Ok(digest(&Zeroizing::new(json(entry)?)))
}

impl Object {
    /// Encryption nonces and compressed bytes can differ even for identical
    /// objects. Compare authenticated content before reusing the remote copy.
    pub fn verify_remote(&self, cipher: &Aes256Gcm, raw: &[u8]) -> Result<()> {
        if digest(raw) == self.encoded {
            return Ok(());
        }
        let value = if self.file {
            let plain = decode(cipher, raw, OBJECT_MAX)?;
            entry_hash(&parse(&plain)?)?
        } else {
            digest(&decode(cipher, raw, MAX_SIZE as u64)?)
        };
        if value != self.value {
            return Err(INVALID);
        }
        Ok(())
    }
}

/// Validate total size, chunk IDs and hashes (including empty chunks),
/// legacy/current file identities, duplicate paths and parent collisions.
pub(in crate::repository) fn verify(
    index: &Index,
    cipher: &Aes256Gcm,
    fetch: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<Vec<Object>> {
    inspect(index, cipher, fetch, |_| Ok(()))
}

pub(in crate::repository) fn inspect(
    index: &Index,
    cipher: &Aes256Gcm,
    mut fetch: impl FnMut(&str) -> Result<Vec<u8>>,
    mut on_file: impl FnMut(Entry) -> Result<()>,
) -> Result<Vec<Object>> {
    let mut paths = HashSet::new();
    let mut files = HashSet::new();
    let mut sizes = HashMap::new();
    let mut objects = Vec::new();
    let mut total = 0u64;
    let mut metadata = 0usize;
    let mut refs = 0usize;
    for id in &index.files {
        if !files.insert(id) || sizes.contains_key(id) {
            return Err(INVALID);
        }
        let raw = fetch(id)?;
        let plain = decode(cipher, &raw, OBJECT_MAX)?;
        metadata = metadata.checked_add(plain.len()).ok_or(INVALID)?;
        if metadata > 256 << 20 {
            return Err(INVALID);
        }
        let file: Entry = parse(&plain)?;
        refs = refs.checked_add(file.chunks.len()).ok_or(INVALID)?;
        if file.id != *id
            || file.chunks.is_empty()
            || refs > 1_000_000
            || (file.content_id() != *id && file.legacy_id() != *id)
            || relative(&file.path)?.chars().any(char::is_control)
            || !paths.insert(file.path.clone())
        {
            return Err(INVALID);
        }
        total = total.checked_add(file.size).ok_or(INVALID)?;
        if total > index.size || objects.len() >= MAX_OBJECTS {
            return Err(INVALID);
        }
        objects.push(Object {
            id: id.clone(),
            encoded: digest(&raw),
            file: true,
            value: entry_hash(&file)?,
        });
        let mut remaining = file.size;
        for chunk in &file.chunks {
            valid_id(chunk)?;
            if files.contains(chunk) {
                return Err(INVALID);
            }
            let size = if let Some(len) = sizes.get(chunk) {
                *len
            } else {
                if objects.len() >= MAX_OBJECTS {
                    return Err(INVALID);
                }
                let raw = fetch(chunk)?;
                let data = decode(cipher, &raw, remaining.min(MAX_SIZE as u64))?;
                if hash(&data) != *chunk {
                    return Err(INVALID);
                }
                objects.push(Object {
                    id: chunk.clone(),
                    encoded: digest(&raw),
                    file: false,
                    value: digest(&data),
                });
                let n = data.len() as u64;
                sizes.insert(chunk.clone(), n);
                n
            };
            if size == 0 && file.chunks.len() != 1 {
                return Err(INVALID);
            }
            remaining = remaining.checked_sub(size).ok_or(INVALID)?;
        }
        if remaining != 0 {
            return Err(INVALID);
        }
        on_file(file)?;
    }
    if total != index.size
        || paths.iter().any(|p| {
            p.match_indices('/')
                .skip(1)
                .any(|(i, _)| paths.contains(&p[..i]))
        })
    {
        return Err(INVALID);
    }
    Ok(objects)
}
