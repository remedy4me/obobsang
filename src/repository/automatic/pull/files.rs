//! Read only authenticated file objects, never a checkout path. Only bounded
//! incoming documents exist as plaintext and only for the current operation.
use super::{Aes256Gcm, Archive, Error, Result, STALE, Session, Shared, graph, repository};
use crate::{Draft, siyuan};
use repository::{
    Entry,
    automatic::{MAX_BYTES, MAX_FILES},
    merge::links::{Audit, document},
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

const LIMIT: Error = Error::Invalid("文档数、大小或扫描量超过安全写回上限");
const REMOVAL: Error =
    Error::Invalid("涉及删除、移动或目录变更，请保留合并副本并在独立工作空间核对");
const RESOURCE: Error = Error::Invalid("涉及配置、资源或数据库变化，仅允许生成独立副本");
const LINKS: Error = Error::Invalid("存在缺失依赖或未能扫描的文档，不能直接写回");

pub(super) struct Incoming {
    pub path: String,
    pub id: String,
    pub add: bool,
    pub raw: Zeroizing<String>,
    pub draft: Draft,
}

pub(super) fn fingerprint(repo: &Archive) -> Result<[u8; 32]> {
    if graph::local_head(&repo.root)? != repo.tip {
        return Err(STALE);
    }
    Ok(Sha256::digest(graph::local_index(&repo.root, &repo.tip)?).into())
}

fn inspect(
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

fn decode(repo: &Archive, cipher: &Aes256Gcm, file: &Entry) -> Result<Zeroizing<Vec<u8>>> {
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

pub(super) fn read(session: &Session, repo: &Archive, signal: &Shared) -> Result<Vec<Incoming>> {
    let cipher = &session.cipher;
    let mut local = BTreeMap::new();
    inspect(&session.local.archive, cipher, signal, |file| {
        local.insert(file.path, (file.size, file.chunks));
        Ok(())
    })?;
    let mut batch = vec![];
    let mut audit = Audit::default();
    let (mut budget, mut scan, mut total, mut count) =
        (16u64 << 20, 128u64 << 20, MAX_BYTES, MAX_FILES);
    inspect(repo, cipher, signal, |file| {
        total = total.checked_sub(file.size).ok_or(LIMIT)?;
        count = count.checked_sub(1).ok_or(LIMIT)?;
        let path = &file.path;
        let before = local.remove(path);
        let changed = !before
            .as_ref()
            .is_some_and(|(size, chunks)| *size == file.size && chunks == &file.chunks);
        let doc = document(path);
        if changed && doc.is_none() {
            return Err(RESOURCE);
        }
        let bytes =
            if path.ends_with(".sy") || path.ends_with(".json") && path.contains("/storage/av/") {
                scan = scan.checked_sub(file.size).ok_or(LIMIT)?;
                decode(repo, cipher, &file)?
            } else {
                Zeroizing::new(vec![])
            };
        audit.add(&file, &bytes)?;
        if changed {
            if batch.len() >= 512 {
                return Err(LIMIT);
            }
            budget = budget.checked_sub(file.size).ok_or(LIMIT)?;
            let raw = Zeroizing::new(
                std::str::from_utf8(&bytes)
                    .map_err(|_| RESOURCE)?
                    .to_owned(),
            );
            let (id, draft) = siyuan::parse(&raw)?;
            crate::check(&draft)?;
            let root: serde_json::Value =
                serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| RESOURCE)?;
            if Some(id.as_str()) != doc || !consistent_ids(&root) {
                return Err(RESOURCE);
            }
            batch.push(Incoming {
                path: path[1..].to_owned(),
                id,
                add: before.is_none(),
                raw,
                draft,
            });
        }
        Ok(())
    })?;
    if !local.is_empty() {
        return Err(REMOVAL);
    }
    let (_, skipped, risks) = audit.finish();
    if skipped > 0 || !risks.is_empty() {
        return Err(LINKS);
    }
    batch.sort_by_cached_key(|file| file.path.matches('/').count());
    Ok(batch)
}
