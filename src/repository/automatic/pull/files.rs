//! Read only authenticated file objects, never a checkout path. Only bounded
//! incoming documents exist as plaintext and only for the current operation.
use super::{Aes256Gcm, Archive, Error, Result, STALE, Session, Shared, graph, repository};
use crate::{Draft, Store, siyuan};
use repository::{
    Entry,
    automatic::{MAX_BYTES, MAX_FILES},
    merge::links::{Audit, document},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

const LIMIT: Error = Error::Invalid("文档数、大小或扫描量超过安全写回上限");
const REMOVAL: Error = Error::Invalid("文档层级不完整、跨本移动或没有剩余文档，请仅保留副本核对");
const RESOURCE: Error = Error::Invalid("涉及配置、资源或数据库变化，仅允许生成独立副本");
const LINKS: Error = Error::Invalid("存在缺失依赖或未能扫描的文档，不能直接写回");

pub(super) struct Incoming {
    pub path: String,
    pub id: String,
    pub add: bool,
    pub from: Option<String>,
    pub modified: bool,
    pub raw: Zeroizing<String>,
    pub draft: Draft,
}

pub(super) fn fingerprint(repo: &Archive) -> Result<[u8; 32]> {
    if graph::local_head(&repo.root)? != repo.tip {
        return Err(STALE);
    }
    Ok(Sha256::digest(graph::local_index(&repo.root, &repo.tip)?).into())
}

pub(super) fn inspect(
    repo: &Archive,
    cipher: &Aes256Gcm,
    signal: &Shared,
    visit: impl FnMut(Entry) -> Result<()>,
) -> Result<()> {
    if graph::local_head(&repo.root)? != repo.tip {
        return Err(STALE);
    }
    let packed = graph::local_index(&repo.root, &repo.tip)?;
    let index = graph::index(cipher, &repo.tip, &packed)?;
    graph::inspect(
        &index,
        cipher,
        |id| {
            signal.checkpoint()?;
            graph::local_object(&repo.root, id)
        },
        visit,
    )?;
    if graph::local_head(&repo.root)? != repo.tip
        || graph::local_index(&repo.root, &repo.tip)? != packed
    {
        return Err(STALE);
    }
    Ok(())
}

pub(super) fn verify(repo: &Archive, cipher: &Aes256Gcm, signal: &Shared) -> Result<()> {
    inspect(repo, cipher, signal, |_| Ok(()))
}

pub(super) fn decode(
    repo: &Archive,
    cipher: &Aes256Gcm,
    file: &Entry,
) -> Result<Zeroizing<Vec<u8>>> {
    if file.size > 4 << 20 {
        return Err(LIMIT);
    }
    let mut data = Zeroizing::new(Vec::with_capacity(file.size as usize));
    for id in &file.chunks {
        let bytes = graph::local_object(&repo.root, id)?;
        let packed = Zeroizing::new(repository::open(cipher, &bytes)?);
        let plain = Zeroizing::new(repository::decompress(
            &packed,
            file.size - data.len() as u64,
        )?);
        if repository::hash(&plain) != *id {
            return Err(STALE);
        }
        data.extend_from_slice(&plain);
    }
    if data.len() as u64 != file.size {
        return Err(STALE);
    }
    Ok(data)
}

fn consistent_ids(node: &serde_json::Value) -> bool {
    let Some(kind) = node["Type"].as_str() else {
        return false;
    };
    if kind.is_empty()
        || node.get("ID").is_some_and(|id| {
            !id.as_str().is_some_and(crate::api::valid)
                || node["Properties"].get("id").is_some_and(|attr| attr != id)
        })
    {
        return false;
    }
    node.get("Children").is_none_or(|children| {
        children
            .as_array()
            .is_some_and(|nodes| nodes.iter().all(consistent_ids))
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Effect {
    Move { from: String, to: String },
    Trash { path: String },
    MoveAsset { from: String, to: String },
    HideAsset { path: String },
}

pub(super) struct Removal {
    pub path: String,
    pub id: String,
}

pub(super) struct Batch {
    pub incoming: Vec<Incoming>,
    pub removed: Vec<Removal>,
    pub effects: Vec<Effect>,
    pub before: [u8; 32],
    pub after: [u8; 32],
}
impl Batch {
    pub fn is_empty(&self) -> bool {
        self.incoming.is_empty() && self.removed.is_empty()
    }
}

// Hash the exported projection, not original source paths. Source paths
// remain immutable even for a whole moved subtree and its private resources.
type Manifest = BTreeMap<String, [u8; 32]>;
fn signature(size: u64, ids: impl IntoIterator<Item = impl AsRef<str>>) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(size.to_le_bytes());
    for id in ids {
        digest.update(id.as_ref().as_bytes())
    }
    digest.finalize().into()
}
fn bytes_signature(bytes: &[u8]) -> Result<[u8; 32]> {
    let mut chunks = repository::Chunker::new(bytes);
    let mut ids = vec![];
    while let Some(chunk) = chunks.next_chunk()? {
        ids.push(repository::hash(chunk));
    }
    Ok(signature(bytes.len() as u64, ids))
}
fn digest(manifest: &Manifest) -> [u8; 32] {
    let mut h = Sha256::new();
    for (path, value) in manifest {
        h.update(Sha256::digest(path.as_bytes()));
        h.update(value);
    }
    h.finalize().into()
}
fn projection(store: &Store, book: i64, checkpoint: &dyn Fn() -> Result<()>) -> Result<Manifest> {
    let mut actual = Manifest::new();
    let mut unchecked = 0;
    store.export_contents(
        book,
        &mut crate::export::Target::Stream(&mut |path, bytes| {
            // Rehashing large private attachments may take a while. Check for
            // shutdown, cancellation and window changes during the transaction.
            unchecked += bytes.len();
            if actual.len().is_multiple_of(64) || unchecked >= 32 << 20 {
                checkpoint()?;
                unchecked = 0;
            }
            if actual.len() >= MAX_FILES
                || actual
                    .insert(path.to_owned(), bytes_signature(bytes)?)
                    .is_some()
            {
                return Err(RESOURCE);
            }
            Ok(())
        }),
    )?;
    Ok(actual)
}
pub(super) fn verify_export(
    tx: &mut rusqlite::Transaction<'_>,
    store: &Store,
    book: i64,
    expected: [u8; 32],
    checkpoint: &dyn Fn() -> Result<()>,
) -> Result<()> {
    // Some exporters can refresh derived OCR links. Roll back those refreshes
    // even on success so the comparison itself never adds a persistent write.
    let mut sp = tx.savepoint()?;
    let actual = projection(store, book, checkpoint)?;
    sp.rollback()?;
    sp.commit()?;
    if digest(&actual) != expected {
        return Err(Error::Invalid("写回后的目录、附件或内容与预览不符，已回滚"));
    }
    Ok(())
}

fn projected(file: &Incoming, mut root: serde_json::Value) -> Result<[u8; 32]> {
    // Use exactly the same native title projection as document_inner.
    siyuan::write_title(&mut root, &file.draft.title)?;
    bytes_signature(&serde_json::to_vec(&root).map_err(|_| RESOURCE)?)
}

#[cfg(test)]
pub(super) fn fixture(store: &Store, book: i64, incoming: Vec<Incoming>) -> Batch {
    let mut data = projection(store, book, &|| Ok(())).unwrap();
    let before = digest(&data);
    let mut effects = vec![];
    for item in &incoming {
        if let Some(origin) = &item.from {
            data.remove(origin);
            effects.push(Effect::Move {
                from: origin.clone(),
                to: item.path.clone(),
            });
        }
        data.insert(
            item.path.clone(),
            projected(item, serde_json::from_str(&item.raw).unwrap()).unwrap(),
        );
    }
    Batch {
        incoming,
        removed: vec![],
        effects,
        before,
        after: digest(&data),
    }
}

fn hierarchy(docs: &BTreeMap<String, String>) -> Result<()> {
    if docs.is_empty() {
        return Err(REMOVAL);
    }
    for path in docs.values() {
        let (dir, _) = path.rsplit_once('/').ok_or(REMOVAL)?;
        let count = dir.matches('/').count();
        if count > 128 {
            return Err(REMOVAL);
        }
        if let Some((_, parent)) = dir.rsplit_once('/')
            && docs.get(parent) != Some(&format!("{dir}.sy"))
        {
            return Err(REMOVAL);
        }
    }
    Ok(())
}

// The immutable source path identifies document-scoped resources. A move
// changes only their exported path. A trash operation hides them from current
// export without deleting any resource row or changing physical bytes.
fn private_assets(
    before: &Manifest,
    after: &Manifest,
    old_docs: &BTreeMap<String, String>,
    new_docs: &BTreeMap<String, String>,
    effects: &mut Vec<Effect>,
) -> Result<()> {
    let mut relocated = std::collections::HashSet::new();
    for (path, sig) in before {
        if document(&format!("/{path}")).is_some() {
            continue;
        }
        if after.get(path) == Some(sig) {
            if let Some((owner, _)) = path.split_once("/assets/")
                && let Some((_, id)) = owner.rsplit_once('/')
                && old_docs.get(id) == Some(&format!("{owner}.sy"))
                && new_docs.get(id) != old_docs.get(id)
            {
                // An orphan left behind at the old location cannot be
                // represented by the app's document-scoped asset model.
                return Err(RESOURCE);
            }
            continue;
        }
        let (owner, suffix) = path.split_once("/assets/").ok_or(RESOURCE)?;
        let (_, id) = owner.rsplit_once('/').ok_or(RESOURCE)?;
        if old_docs.get(id) != Some(&format!("{owner}.sy"))
            || suffix.is_empty()
            || after.contains_key(path)
        {
            return Err(RESOURCE);
        }
        if let Some(next) = new_docs.get(id) {
            let to = format!(
                "{}/assets/{suffix}",
                next.strip_suffix(".sy").ok_or(RESOURCE)?
            );
            if before.contains_key(&to)
                || after.get(&to) != Some(sig)
                || !relocated.insert(to.clone())
            {
                return Err(RESOURCE);
            }
            effects.push(Effect::MoveAsset {
                from: path.clone(),
                to,
            });
        } else {
            effects.push(Effect::HideAsset { path: path.clone() });
        }
        if effects.len() > 2048 {
            return Err(LIMIT);
        }
    }
    for (path, sig) in after {
        if document(&format!("/{path}")).is_none()
            && before.get(path) != Some(sig)
            && !relocated.contains(path)
        {
            return Err(RESOURCE);
        }
    }
    Ok(())
}

pub(super) fn read(session: &Session, repo: &Archive, signal: &Shared) -> Result<Batch> {
    delta(&session.local.archive, repo, &session.cipher, signal)
}

pub(super) fn delta(
    previous: &Archive,
    repo: &Archive,
    cipher: &Aes256Gcm,
    signal: &Shared,
) -> Result<Batch> {
    let mut old = Manifest::new();
    let mut old_docs = BTreeMap::new();
    inspect(previous, cipher, signal, |file| {
        let path = file.path[1..].to_owned();
        if let Some(id) = document(&file.path)
            && old_docs.insert(id.to_owned(), path.clone()).is_some()
        {
            return Err(REMOVAL);
        }
        old.insert(path, signature(file.size, &file.chunks));
        Ok(())
    })?;
    hierarchy(&old_docs)?;
    let mut incoming = vec![];
    let mut effects = vec![];
    let mut after = Manifest::new();
    let mut docs = BTreeMap::new();
    let mut audit = Audit::default();
    let (mut budget, mut scan, mut total, mut count) =
        (16u64 << 20, 128u64 << 20, MAX_BYTES, MAX_FILES);
    inspect(repo, cipher, signal, |file| {
        total = total.checked_sub(file.size).ok_or(LIMIT)?;
        count = count.checked_sub(1).ok_or(LIMIT)?;
        let path = file.path[1..].to_owned();
        let sig = signature(file.size, &file.chunks);
        after.insert(path.clone(), sig);
        let bytes =
            if path.ends_with(".sy") || path.ends_with(".json") && path.contains("storage/av/") {
                scan = scan.checked_sub(file.size).ok_or(LIMIT)?;
                decode(repo, cipher, &file)?
            } else {
                Zeroizing::new(vec![])
            };
        audit.add(&file, &bytes)?;
        let Some(id) = document(&file.path) else {
            return Ok(());
        };
        if docs.insert(id.to_owned(), path.clone()).is_some() {
            return Err(REMOVAL);
        }
        let prior = old_docs.get(id);
        let from = prior.filter(|old| *old != &path).cloned();
        let modified = prior.is_some_and(|prev| old.get(prev) != Some(&sig));
        if prior.is_some() && from.is_none() && !modified {
            return Ok(());
        }
        if let Some(origin) = &from {
            if origin.split('/').next() != path.split('/').next() {
                return Err(REMOVAL);
            }
            effects.push(Effect::Move {
                from: origin.clone(),
                to: path.clone(),
            });
        }
        if incoming.len() >= 512 {
            return Err(LIMIT);
        }
        budget = budget.checked_sub(file.size).ok_or(LIMIT)?;
        let raw = Zeroizing::new(
            std::str::from_utf8(&bytes)
                .map_err(|_| RESOURCE)?
                .to_owned(),
        );
        let (key, draft) = siyuan::parse(&raw)?;
        crate::check(&draft)?;
        let root: serde_json::Value =
            serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| RESOURCE)?;
        if key != id || !consistent_ids(&root) {
            return Err(RESOURCE);
        }
        let data = Incoming {
            path: path.clone(),
            id: key,
            add: prior.is_none(),
            from,
            modified,
            raw,
            draft,
        };
        after.insert(path, projected(&data, root)?);
        incoming.push(data);
        Ok(())
    })?;
    hierarchy(&docs)?;
    let mut removed = vec![];
    for (id, path) in &old_docs {
        if !docs.contains_key(id) {
            if incoming.len() + removed.len() >= 512 {
                return Err(LIMIT);
            }
            removed.push(Removal {
                path: path.clone(),
                id: id.clone(),
            });
            effects.push(Effect::Trash { path: path.clone() });
        }
    }
    private_assets(&old, &after, &old_docs, &docs, &mut effects)?;
    let path_bytes = effects
        .iter()
        .map(|item| match item {
            Effect::Move { from, to } | Effect::MoveAsset { from, to } => from.len() + to.len(),
            Effect::Trash { path } | Effect::HideAsset { path } => path.len(),
        })
        .sum::<usize>();
    if path_bytes > 2 << 20 {
        return Err(LIMIT);
    }
    let (_, skipped, risks) = audit.finish();
    if skipped > 0 || !risks.is_empty() {
        return Err(LINKS);
    }
    incoming.sort_by_cached_key(|file| file.path.matches('/').count());
    removed.sort_by_cached_key(|file| std::cmp::Reverse(file.path.matches('/').count()));
    Ok(Batch {
        incoming,
        removed,
        effects,
        before: digest(&old),
        after: digest(&after),
    })
}
