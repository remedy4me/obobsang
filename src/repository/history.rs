//! Read old snapshots by ID and carry verified history to a *new* repository.
use super::{
    Aes256Gcm, Entry, Error, INDEX_MAX, MAX_SIZE, OBJECT_MAX, Path, Result, Serialize, Snapshot,
    build, checkout, children, directory, fs, get, hash, invalid, key, object, read, read_index,
    relative, run, save, valid_id,
};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Serialize)]
pub struct HistoryItem {
    pub id: String,
    pub created: i64,
    pub memo: String,
    pub files: usize,
    pub bytes: u64,
    pub latest: bool,
}

fn ids(root: &Path) -> Result<(Vec<String>, String)> {
    directory(root)?;
    for sub in ["indexes", "objects", "refs"] {
        directory(&root.join(sub))?;
    }
    let latest = String::from_utf8(read(&root.join("refs/latest"), 40)?).map_err(|_| invalid())?;
    valid_id(&latest)?;
    let mut ids = Vec::new();
    for path in children(&root.join("indexes"))? {
        let name = path
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or_else(invalid)?;
        // DejaVu ignores non-index entries such as .DS_Store.
        if name.len() != 40 {
            continue;
        }
        valid_id(name)?;
        ids.push(name.to_owned());
    }
    if !ids.contains(&latest) {
        return Err(invalid());
    }
    Ok((ids, latest))
}

/// Index metadata is not encrypted by DejaVu. Check the key before returning it.
/// A successful list does not imply every referenced chunk is available locally.
pub fn list(repo: &Path, secret: &str) -> Result<Vec<HistoryItem>> {
    let (ids, latest) = ids(repo)?;
    let cipher = key(secret)?;
    let mut items = Vec::with_capacity(ids.len());
    for id in ids {
        let index = read_index(repo, &id, &cipher)?;
        for entry_id in &index.files {
            valid_id(entry_id)?;
        }
        if index.verify.is_empty() {
            // Legacy snapshots do not have a separate key verifier.
            let _ = get(repo, &cipher, &index.files[0], OBJECT_MAX)?;
        }
        items.push(HistoryItem {
            latest: id == latest,
            id,
            created: index.created,
            memo: index.memo,
            files: index.count,
            bytes: index.size,
        });
    }
    items.sort_by(|a, b| {
        b.created
            .cmp(&a.created)
            .then(b.latest.cmp(&a.latest))
            .then(a.id.cmp(&b.id))
    });
    Ok(items)
}

/// The requested index can still be recovered if refs/latest was lost.
pub fn restore_at(repo: &Path, output: &Path, secret: &str, id: &str) -> Result<Snapshot> {
    valid_id(id)?;
    run(repo, output, secret, |root, stage, cipher| {
        let index = read_index(root, id, cipher)?;
        checkout(root, stage, cipher, index)
    })
}

// Copy ciphertext, never use hard links: editing or corrupting the old repository
// must not modify a separately published snapshot. Validate the copy itself.
fn copy_object(root: &Path, stage: &Path, id: &str) -> Result<()> {
    let dest = object(stage, id)?;
    if !dest.try_exists()? {
        let source = object(root, id)?;
        directory(source.parent().ok_or_else(invalid)?)?;
        save(&dest, &read(&source, OBJECT_MAX)?)?;
    }
    Ok(())
}

fn carry_history(root: &Path, stage: &Path, cipher: &Aes256Gcm) -> Result<()> {
    let (ids, _) = ids(root)?;
    fs::create_dir(stage.join("objects"))?;
    let mut lengths = HashMap::new();
    for id in ids {
        let src = root.join("indexes").join(&id);
        let dest = stage.join("indexes").join(&id);
        let meta = fs::symlink_metadata(&src)?;
        save(&dest, &read(&src, INDEX_MAX)?)?;
        let index = read_index(stage, &id, cipher)?;
        // The Go snapshot picker orders indexes by the index file mtime.
        fs::File::options()
            .write(true)
            .open(&dest)?
            .set_modified(meta.modified()?)?;
        let mut total = 0u64;
        let mut paths = HashSet::new();
        for file_id in index.files {
            copy_object(root, stage, &file_id)?;
            let entry: Entry = serde_json::from_slice(&get(stage, cipher, &file_id, OBJECT_MAX)?)
                .map_err(|_| invalid())?;
            relative(&entry.path)?;
            if entry.id != file_id
                || entry.chunks.is_empty()
                || (entry.content_id() != file_id && entry.legacy_id() != file_id)
                || !paths.insert(entry.path)
            {
                return Err(invalid());
            }
            total = total.checked_add(entry.size).ok_or_else(invalid)?;
            if total > index.size {
                return Err(invalid());
            }
            let mut remaining = entry.size;
            for chunk in &entry.chunks {
                let len = if let Some(n) = lengths.get(chunk) {
                    *n
                } else {
                    copy_object(root, stage, chunk)?;
                    let data = get(stage, cipher, chunk, remaining.min(MAX_SIZE as u64))?;
                    if hash(&data) != *chunk {
                        return Err(invalid());
                    }
                    let len = data.len() as u64;
                    // Older snapshots often repeat every chunk in a data set.
                    // Bound this optimization independently of repository size.
                    if lengths.len() == 131_072 {
                        lengths.clear();
                    }
                    lengths.insert(chunk.clone(), len);
                    len
                };
                if len == 0 && entry.chunks.len() != 1 {
                    return Err(invalid());
                }
                remaining = remaining.checked_sub(len).ok_or_else(invalid)?;
            }
            if remaining != 0 {
                return Err(invalid());
            }
        }
        // A file cannot also be another file's ancestor in the same snapshot.
        for path in &paths {
            if path
                .match_indices('/')
                .skip(1)
                .any(|(i, _)| paths.contains(&path[..i]))
            {
                return Err(invalid());
            }
        }
        if total != index.size {
            return Err(invalid());
        }
    }
    let tags = root.join("refs/tags");
    match tags.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    directory(&tags)?;
    for tag in children(&tags)? {
        let name = tag
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or_else(invalid)?;
        relative(&format!("/{name}"))?;
        let id = String::from_utf8(read(&tag, 40)?).map_err(|_| invalid())?;
        valid_id(&id)?;
        if !stage.join("indexes").join(&id).is_file() {
            return Err(invalid());
        }
        save(&stage.join("refs/tags").join(name), id.as_bytes())?;
    }
    Ok(())
}

/// Fork an offline repository and add a snapshot without mutating the old one.
/// All historic objects must be present. Caches and cloud sync state are local
/// to the old repository and intentionally excluded.
pub fn create_from(
    source: &Path,
    output: &Path,
    secret: &str,
    previous: &Path,
) -> Result<Snapshot> {
    directory(previous)?;
    let previous = previous.canonicalize()?;
    let parent = output.parent().ok_or_else(invalid)?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    }
    .canonicalize()?;
    if parent.starts_with(&previous) {
        return Err(Error::Invalid("目标目录不能位于旧仓库中"));
    }
    run(source, output, secret, |source, stage, cipher| {
        if previous.starts_with(source) || source.starts_with(&previous) {
            return Err(Error::Invalid("源目录不能与旧仓库重叠"));
        }
        carry_history(&previous, stage, cipher)?;
        build(source, stage, cipher)
    })
}
