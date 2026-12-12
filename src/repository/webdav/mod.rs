//! Explicit transfer of a single verified DejaVu snapshot. Never silently
//! overwrite a local repository, merge a workspace or publish a stale fork.
#[cfg(target_os = "linux")]
mod first;
#[cfg(target_os = "linux")]
pub use first::FirstUpload;
pub(super) mod graph;
mod http;
mod lease;
pub mod s3;

use super::{
    Aes256Gcm, Error, INDEX_MAX, Index, OBJECT_MAX, Result, compress, decompress, json, key,
    private_dir, random_id, save, valid_id,
};
use crate::unique_json;
pub use http::Remote;
use http::{Guard, Resource, Session};
use lease::Lease;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::Path};

const INVALID: Error = Error::Invalid("远端仓库响应不完整、无效或超限");
const CONFLICT_TEXT: &str = "远端仓库已变化或被其他设备占用，请重新核对版本";
const CONFLICT: Error = Error::Invalid(CONFLICT_TEXT);
const UNCERTAIN: Error = Error::Invalid("未能确认远端主引用是否已发布，请先重新查询远端版本");
pub const FIRST_OCCUPIED: &str = "远端已有主引用、索引目录或同步锁，不支持首次发布。";
const LATEST: &str = "refs/latest";
const CATALOG: &str = "indexes-v2.json";

fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    unique_json::check(std::str::from_utf8(bytes).map_err(|_| INVALID)?).map_err(|_| INVALID)?;
    serde_json::from_slice(bytes).map_err(|_| INVALID)
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

#[derive(Serialize, Debug)]
pub struct Head {
    pub latest: Option<String>,
    pub token: String,
    pub indexes: usize,
    pub catalog_current: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequence_current: Option<bool>,
}

/// Read-only review of a verified upload. Bind confirmation to the exact
/// source and destination, even on the first upload to an empty directory.
#[derive(Serialize, Debug)]
pub struct UploadReview {
    pub local: String,
    pub files: usize,
    pub bytes: u64,
    pub remote: Head,
    pub confirmation: String,
}

#[derive(Serialize, Debug)]
pub struct Published {
    pub latest: String,
    pub files: usize,
    pub bytes: u64,
    pub uploaded: usize,
    pub reused: usize,
    pub catalog_current: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequence_current: Option<bool>,
    pub lease_released: bool,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Catalog {
    indexes: Vec<Summary>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Summary {
    id: String,
    #[serde(rename = "systemID", default)]
    device: String,
    #[serde(rename = "systemName", default)]
    name: String,
    #[serde(rename = "systemOS", default)]
    os: String,
}

struct State {
    head: Head,
    reference: Option<Resource>,
    catalog: Option<Resource>,
    entries: Catalog,
    sequence: Option<s3::Sequence>,
}

fn condition(value: Option<&Resource>) -> Result<Guard<'_>> {
    match value {
        Some(obj) => Ok(Guard::Match(obj.tag()?)),
        None => Ok(Guard::Absent),
    }
}

impl Session<'_> {
    fn state(&self) -> Result<State> {
        self.read_state(false)
    }

    fn read_state(&self, first_only: bool) -> Result<State> {
        if first_only && self.remote.signer().is_some() {
            return Err(INVALID);
        }
        let reference = self.get(LATEST, 40)?;
        if first_only && reference.is_some() {
            return Err(Error::Invalid(FIRST_OCCUPIED));
        }
        let mut latest = reference
            .as_ref()
            .map(|r| graph::reference(&r.data).map(str::to_string))
            .transpose()?;
        let sequence = self.sequence(reference.as_ref(), &mut latest)?;
        let catalog = self.get(CATALOG, INDEX_MAX)?;
        // A present but empty catalog has the same historical "empty"
        // token as two 404s. It must never be overwritten by a first upload.
        if first_only && catalog.is_some() {
            return Err(Error::Invalid(FIRST_OCCUPIED));
        }
        let entries: Catalog = if let Some(raw) = &catalog {
            parse(&decompress(&raw.data, INDEX_MAX)?)?
        } else {
            Catalog::default()
        };
        if entries.indexes.len() > 100_000 || latest.is_none() && !entries.indexes.is_empty() {
            return Err(INVALID);
        }
        for item in &entries.indexes {
            valid_id(&item.id)?;
        }
        let catalog_current = match &latest {
            None => true,
            Some(id) => entries.indexes.iter().any(|s| &s.id == id),
        };
        let token = if latest.is_none() {
            "empty".to_owned()
        } else {
            let mut sha = Sha256::new();
            sha.update(self.remote.base.as_bytes());
            if let Some(s) = &sequence {
                sha.update(s.hash);
                sha.update(digest(latest.as_deref().unwrap_or_default().as_bytes()));
            }
            for r in [&reference, &catalog].into_iter().flatten() {
                sha.update(digest(&r.data));
                sha.update(digest(r.etag.as_deref().unwrap_or_default().as_bytes()));
                if let Some(version) = &r.version {
                    sha.update(digest(version.as_bytes()));
                }
            }
            sha.finalize().iter().map(|b| format!("{b:02x}")).collect()
        };
        Ok(State {
            head: Head {
                latest,
                token,
                indexes: entries.indexes.len(),
                catalog_current,
                sequence_current: sequence.as_ref().map(|s| s.current),
            },
            sequence,
            reference,
            catalog,
            entries,
        })
    }

    fn expected(&self, token: &str) -> Result<State> {
        self.upload_expected(token, false)
    }

    fn upload_expected(&self, token: &str, first_only: bool) -> Result<State> {
        let state = self.read_state(first_only)?;
        if state.head.token != token {
            return Err(CONFLICT);
        }
        Ok(state)
    }

    fn put_catalog(&self, state: &mut State, index: &Index, lease: &mut Lease) -> Result<()> {
        if let Some(first) = state.entries.indexes.first()
            && first.id == index.id
        {
            return Ok(());
        }
        let mut seen = HashSet::from([index.id.clone()]);
        state
            .entries
            .indexes
            .retain(|item| seen.insert(item.id.clone()));
        state.entries.indexes.insert(
            0,
            Summary {
                id: index.id.clone(),
                device: index.device.clone(),
                name: index.name.clone(),
                os: index.os.clone(),
            },
        );
        if state.entries.indexes.len() > 100_000 {
            return Err(INVALID);
        }
        let data = json(&state.entries)?;
        if data.len() as u64 > INDEX_MAX {
            return Err(INVALID);
        }
        let packed = compress(&data)?;
        if packed.len() as u64 > INDEX_MAX {
            return Err(INVALID);
        }
        lease.tick(self, true)?;
        self.put(CATALOG, &packed, condition(state.catalog.as_ref())?)?;
        if self.required(CATALOG, INDEX_MAX)?.data != packed {
            return Err(INVALID);
        }
        Ok(())
    }
}

impl Remote {
    /// Read the current pointer and catalog, without modifying any lock or data.
    pub fn head(&self) -> Result<Head> {
        Ok(self.session().state()?.head)
    }

    // An unattended session only accepts an unambiguous, conditionally
    // writable catalogue with the current tip first and unique version IDs.
    #[cfg(target_os = "linux")]
    pub(super) fn ordered_versions(&self, expected: &str) -> Result<Vec<String>> {
        self.checkpoint()?;
        let dav = self.session();
        dav.available()?;
        let state = dav.expected(expected)?;
        let id = state.head.latest.as_ref().ok_or(CONFLICT)?;
        state.reference.as_ref().ok_or(CONFLICT)?.tag()?;
        state.catalog.as_ref().ok_or(CONFLICT)?.tag()?;
        let mut ids = HashSet::new();
        if state.head.sequence_current == Some(false)
            || state
                .entries
                .indexes
                .first()
                .is_none_or(|item| &item.id != id)
            || state
                .entries
                .indexes
                .iter()
                .any(|item| !ids.insert(&item.id))
        {
            return Err(CONFLICT);
        }
        Ok(state
            .entries
            .indexes
            .into_iter()
            .map(|item| item.id)
            .collect())
    }

    // DejaVu has a catalog, not a parent chain. The local binding separately
    // certifies that this exact index previously agreed with the chosen scope.
    #[cfg(target_os = "linux")]
    pub(super) fn check_anchor(&self, expected: &str, id: &str, packed: &[u8]) -> Result<()> {
        self.checkpoint()?;
        let dav = self.session();
        dav.available()?;
        let state = dav.expected(expected)?;
        if !state.head.catalog_current
            || state.head.sequence_current == Some(false)
            || !state.entries.indexes.iter().any(|entry| entry.id == id)
        {
            return Err(Error::Invalid(
                "远端历史中找不到一致的共同快照，请手动下载核对",
            ));
        }
        if dav.required(&format!("indexes/{id}"), INDEX_MAX)?.data != packed {
            return Err(CONFLICT);
        }
        self.checkpoint()?;
        dav.available()?;
        dav.expected(expected)?;
        Ok(())
    }

    /// The head token covers refs and catalog, not object payloads. Re-check
    /// the complete downloaded graph before a writer may use it.
    #[cfg(target_os = "linux")]
    pub(super) fn recheck_download(
        &self,
        expected: &str,
        root: &Path,
        cipher: &Aes256Gcm,
    ) -> Result<()> {
        self.checkpoint()?;
        let dav = self.session();
        dav.available()?;
        let id = graph::local_head(root)?;
        if dav.expected(expected)?.head.latest.as_ref() != Some(&id) {
            return Err(CONFLICT);
        }
        let name = format!("indexes/{id}");
        let packed = graph::local_index(root, &id)?;
        if dav.required(&name, INDEX_MAX)?.data != packed {
            return Err(CONFLICT);
        }
        let index = graph::index(cipher, &id, &packed)?;
        graph::verify(&index, cipher, |object| {
            self.checkpoint()?;
            let data = dav
                .required(&graph::remote_object(object), OBJECT_MAX)?
                .data;
            if data != graph::local_object(root, object)? {
                return Err(CONFLICT);
            }
            Ok(data)
        })?;
        self.checkpoint()?;
        if dav.required(&name, INDEX_MAX)?.data != packed {
            return Err(CONFLICT);
        }
        dav.available()?;
        dav.expected(expected)?;
        Ok(())
    }

    /// Download and verify the latest snapshot into a new encrypted repository.
    /// Restoring a plaintext workspace is a separate, explicit operation.
    pub fn pull(&self, output: &Path, secret: &str) -> Result<Head> {
        self.pull_inner(output, secret, None, None)
    }

    /// Require the same revision the user reviewed before downloading.
    pub fn pull_checked(&self, output: &Path, secret: &str, expected: &str) -> Result<Head> {
        self.pull_inner(output, secret, Some(expected), None)
    }

    pub(super) fn pull_inner(
        &self,
        output: &Path,
        secret: &str,
        expected: Option<&str>,
        limits: Option<(usize, u64)>,
    ) -> Result<Head> {
        if !cfg!(target_os = "linux") {
            return Err(Error::Invalid("此平台暂不支持无覆盖原子发布仓库目录"));
        }
        let parent = output.parent().ok_or(INVALID)?;
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        // Pin the destination directory across network requests. Even if an
        // ancestor is replaced, the publication cannot be redirected by a link.
        #[cfg(target_os = "linux")]
        let handle = open_local(
            parent,
            rustix::fs::OFlags::PATH | rustix::fs::OFlags::DIRECTORY,
        )?;
        #[cfg(target_os = "linux")]
        let parent = &{
            use std::os::fd::AsRawFd;
            std::path::PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()))
        };
        let target = parent.join(output.file_name().ok_or(INVALID)?);
        if target.symlink_metadata().is_ok() {
            return Err(Error::Invalid("目标目录已存在"));
        }
        let cipher = key(secret)?;
        let dav = self.session();
        dav.available()?;
        let state = match expected {
            Some(token) => dav.expected(token)?,
            None => dav.state()?,
        };
        let id = state
            .head
            .latest
            .as_deref()
            .ok_or(Error::Invalid("远端没有可拉取的快照"))?;
        let stage = private_dir(parent)?;
        let name = format!("indexes/{id}");
        let packed = dav.required(&name, INDEX_MAX)?.data;
        let snapshot = graph::index(&cipher, id, &packed)?;
        if limits.is_some_and(|(files, bytes)| snapshot.count > files || snapshot.size > bytes) {
            return Err(Error::Invalid("远端超出自动备份容量限制，请改用手动传输"));
        }
        save(&stage.path().join(&name), &packed)?;
        graph::verify(&snapshot, &cipher, |id| {
            self.checkpoint()?;
            let path = graph::remote_object(id);
            let data = dav.required(&path, OBJECT_MAX)?.data;
            save(&stage.path().join(path), &data)?;
            Ok(data)
        })?;
        if dav.required(&name, INDEX_MAX)?.data != packed {
            return Err(CONFLICT);
        }
        dav.expected(&state.head.token)?;
        dav.available()?;
        save(&stage.path().join(LATEST), id.as_bytes())?;
        publish_directory(stage, &target)?;
        Ok(state.head)
    }

    /// Publish the local tip. For a new remote, pass "empty"; otherwise use
    /// the token from the pull of the base snapshot. No automatic rebase.
    pub fn push(&self, repo: &Path, secret: &str, expected: &str) -> Result<Published> {
        self.push_inner(Origin::Path(repo), secret, expected, None, &|| Ok(()))
    }

    pub fn review_upload(&self, repo: &Path, secret: &str, expected: &str) -> Result<UploadReview> {
        self.review_inner(Origin::Path(repo), secret, expected)
    }

    fn review_inner(&self, repo: Origin<'_>, secret: &str, expected: &str) -> Result<UploadReview> {
        let cipher = key(secret)?;
        let local = Source::read(repo, &cipher, self)?;
        let remote = self.review_base(&self.session(), expected, &local, &cipher)?;
        Ok(UploadReview {
            local: local.index.id.clone(),
            files: local.index.count,
            bytes: local.index.size,
            remote,
            confirmation: self.confirmation(&local, expected),
        })
    }

    pub fn push_checked(
        &self,
        repo: &Path,
        secret: &str,
        expected: &str,
        confirmation: &str,
    ) -> Result<Published> {
        self.push_inner(
            Origin::Path(repo),
            secret,
            expected,
            Some(confirmation),
            &|| Ok(()),
        )
    }

    #[cfg(target_os = "linux")]
    pub(super) fn push_guarded(
        &self,
        repo: &Path,
        secret: &str,
        expected: &str,
        confirmation: &str,
        guard: &dyn Fn() -> Result<()>,
    ) -> Result<Published> {
        self.push_inner(
            Origin::Path(repo),
            secret,
            expected,
            Some(confirmation),
            guard,
        )
    }

    fn confirmation(&self, local: &Source<'_>, expected: &str) -> String {
        let mut hash = Sha256::new();
        hash.update(digest(self.base.as_bytes()));
        hash.update(digest(expected.as_bytes()));
        hash.update(digest(&local.packed));
        for obj in &local.objects {
            hash.update(obj.encoded);
        }
        hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    fn review_base(
        &self,
        dav: &Session<'_>,
        expected: &str,
        local: &Source<'_>,
        cipher: &Aes256Gcm,
    ) -> Result<Head> {
        let state = dav.upload_expected(expected, local.root.first_only())?;
        condition(state.reference.as_ref())?;
        condition(state.catalog.as_ref())?;
        if let Some(seq) = &state.sequence {
            seq.allow(&local.index.id, state.head.latest.as_deref())?;
        }
        if let Some(base) = state.head.latest.as_deref() {
            // A previous publisher committed refs/latest but lost the catalog
            // update. Re-publish that tip first to keep it in the history.
            if !state.head.catalog_current && local.index.id != base {
                return Err(Error::Invalid("请先重新发布当前快照以修复远端历史列表"));
            }
            local.verify_base(dav, base, cipher)?;
        }
        dav.available_for_upload(local.root.first_only())?;
        Ok(state.head)
    }

    fn push_inner(
        &self,
        repo: Origin<'_>,
        secret: &str,
        expected: &str,
        confirmation: Option<&str>,
        guard: &dyn Fn() -> Result<()>,
    ) -> Result<Published> {
        let cipher = key(secret)?;
        let local = Source::read(repo, &cipher, self)?;
        if confirmation.is_some_and(|value| value != self.confirmation(&local, expected)) {
            return Err(Error::Invalid("已预览的仓库发生变化，请核对后重试"));
        }
        self.checkpoint()?;
        let dav = self.session();
        self.review_base(&dav, expected, &local, &cipher)?;
        self.checkpoint()?;
        guard()?;
        dav.prepare()?;
        self.checkpoint()?;
        dav.probe()?;
        self.checkpoint()?;
        let mut lease = dav.acquire(local.root.first_only())?;
        let published = local.publish(&dav, &mut lease, &cipher, expected, guard);
        let released = lease.release(&dav).is_ok();
        published.map(|mut report| {
            report.lease_released = released;
            report
        })
    }
}

#[cfg(target_os = "linux")]
pub(super) fn open_local(path: &Path, flags: rustix::fs::OFlags) -> Result<std::fs::File> {
    use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
    let fd = openat2(
        CWD,
        path,
        flags | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )
    .map_err(std::io::Error::from)?;
    Ok(fd.into())
}

#[cfg(target_os = "linux")]
pub(super) fn publish_directory(stage: tempfile::TempDir, target: &Path) -> Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, stage.path(), CWD, target, RenameFlags::NOREPLACE)
        .map_err(std::io::Error::from)?;
    let _ = stage.keep();
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn publish_directory(_stage: tempfile::TempDir, _target: &Path) -> Result<()> {
    Err(Error::Invalid("此平台暂不支持无覆盖原子发布仓库目录"))
}

// The native first-upload path owns an open folder, not a path that a
// WebView or a later dialog could replace. Legacy CLI/sync keep their API.
#[derive(Clone, Copy)]
enum Origin<'a> {
    Path(&'a Path),
    #[cfg(target_os = "linux")]
    First(&'a super::offline::Folder),
}

impl Origin<'_> {
    fn first_only(self) -> bool {
        !matches!(self, Self::Path(_))
    }

    fn head(self) -> Result<String> {
        match self {
            Self::Path(path) => graph::local_head(path),
            #[cfg(target_os = "linux")]
            Self::First(folder) => {
                folder.validate()?;
                folder.head()
            }
        }
    }

    fn index(self, id: &str) -> Result<Vec<u8>> {
        match self {
            Self::Path(path) => graph::local_index(path, id),
            #[cfg(target_os = "linux")]
            Self::First(folder) => folder.index(id),
        }
    }

    fn object(self, id: &str) -> Result<Vec<u8>> {
        match self {
            Self::Path(path) => graph::local_object(path, id),
            #[cfg(target_os = "linux")]
            Self::First(folder) => folder.object(id),
        }
    }
}

struct Source<'a> {
    root: Origin<'a>,
    index: Index,
    packed: Vec<u8>,
    objects: Vec<graph::Object>,
}

impl<'a> Source<'a> {
    fn read(root: Origin<'a>, cipher: &Aes256Gcm, remote: &Remote) -> Result<Self> {
        let id = root.head()?;
        let packed = root.index(&id)?;
        let index = graph::index(cipher, &id, &packed)?;
        let objects = graph::verify(&index, cipher, |id| {
            remote.checkpoint()?;
            root.object(id)
        })?;
        Ok(Self {
            root,
            index,
            packed,
            objects,
        })
    }

    fn verify_base(&self, dav: &Session<'_>, base: &str, cipher: &Aes256Gcm) -> Result<()> {
        let previous = self.root.index(base).map_err(|_| CONFLICT)?;
        let remote = dav.required(&format!("indexes/{base}"), INDEX_MAX)?;
        let old = graph::index(cipher, base, &remote.data)?;
        if json(&old)? != json(&graph::index(cipher, base, &previous)?)? {
            return Err(CONFLICT);
        }
        Ok(())
    }

    fn publish(
        &self,
        dav: &Session<'_>,
        lease: &mut Lease,
        cipher: &Aes256Gcm,
        expected: &str,
        guard: &dyn Fn() -> Result<()>,
    ) -> Result<Published> {
        dav.upload_expected(expected, self.root.first_only())?;
        let id = &self.index.id;
        let mut uploaded = 0usize;
        let mut folders = HashSet::new();
        for name in ["refs", "indexes", "objects"] {
            dav.remote.checkpoint()?;
            lease.tick(dav, false)?;
            dav.mkdir(name)?;
        }
        for obj in &self.objects {
            dav.remote.checkpoint()?;
            lease.tick(dav, false)?;
            let key = graph::remote_object(&obj.id);
            if let Some(found) = dav.get(&key, OBJECT_MAX)? {
                obj.verify_remote(cipher, &found.data)?;
                continue;
            }
            let parent = key.rsplit_once('/').ok_or(INVALID)?.0;
            if folders.insert(parent.to_owned()) {
                lease.tick(dav, false)?;
                dav.mkdir(parent)?;
            }
            let data = self.root.object(&obj.id)?;
            if digest(&data) != obj.encoded {
                return Err(CONFLICT);
            }
            lease.tick(dav, false)?;
            dav.put(&key, &data, Guard::Absent)?;
            uploaded += 1;
            lease.tick(dav, false)?;
            if dav.required(&key, OBJECT_MAX)?.data != data {
                return Err(INVALID);
            }
        }
        dav.remote.checkpoint()?;
        lease.tick(dav, false)?;
        let name = format!("indexes/{id}");
        match dav.get(&name, INDEX_MAX)? {
            Some(existing) => {
                if (self.root.first_only() && existing.data != self.packed)
                    || json(&graph::index(cipher, id, &existing.data)?)? != json(&self.index)?
                {
                    return Err(CONFLICT);
                }
            }
            None => {
                dav.put(&name, &self.packed, Guard::Absent)?;
                if dav.required(&name, INDEX_MAX)?.data != self.packed {
                    return Err(INVALID);
                }
            }
        }
        // A local change during a large transfer (including a reused
        // object) must not commit the tip from an obsolete review.
        if self.root.first_only() {
            for object in &self.objects {
                lease.tick(dav, false)?;
                if digest(&self.root.object(&object.id)?) != object.encoded {
                    return Err(CONFLICT);
                }
            }
        }
        if self.root.head()? != *id || self.root.index(id)? != self.packed {
            return Err(CONFLICT);
        }
        lease.tick(dav, true)?;
        let mut state = dav.upload_expected(expected, self.root.first_only())?;
        if let Some(seq) = &state.sequence {
            seq.allow(id, state.head.latest.as_deref())?;
        }
        if let Some(base) = &state.head.latest {
            self.verify_base(dav, base, cipher)?;
        }
        lease.tick(dav, true)?;
        dav.remote.checkpoint()?;
        if state.head.latest.as_ref() != Some(id) {
            guard()?;
            dav.remote.checkpoint()?;
            let guard = condition(state.reference.as_ref())?;
            if let Err(e) = dav.put(LATEST, id.as_bytes(), guard) {
                return Err(match e {
                    Error::Invalid(CONFLICT_TEXT) => CONFLICT,
                    _ => UNCERTAIN,
                });
            }
            if dav.required(LATEST, 40).map_err(|_| UNCERTAIN)?.data != id.as_bytes() {
                return Err(UNCERTAIN);
            }
        }
        // The primary pointer is already committed. A stopped catalog update
        // must never be misreported as a rolled-back upload or blindly retried.
        let sequence_current = state
            .sequence
            .as_ref()
            .map(|seq| seq.publish(dav, lease, id).is_ok());
        let catalog_current = sequence_current != Some(false)
            && dav.put_catalog(&mut state, &self.index, lease).is_ok();
        Ok(Published {
            latest: id.clone(),
            files: self.index.count,
            bytes: self.index.size,
            uploaded,
            reused: self.objects.len() - uploaded,
            catalog_current,
            sequence_current,
            lease_released: false,
        })
    }
}
