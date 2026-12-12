use super::{
    Aes256Gcm, Archive, Book, Candidate, Database, Error, Kind, Recovery, Remote, Result, STALE,
    Shared, State, Store, Zeroizing, anchored, bind, files, graph, journal, key, merge, policy,
    private_dir, random_id, write,
};
use std::path::Path;

const VERIFY: Error =
    Error::Invalid("两端内容未完全一致、版本不连续或远端凭据失效。请先使用「检查远端更新」核对");
const MAX: Error =
    Error::Invalid("达到双向同步会话的范围或恢复点容量上限，请检查本地空间并重新授权");
const UNKNOWN: Error =
    Error::Invalid("发布结果、历史、锁或版本未确认。请先手动核对两端，勿直接重试上传");

pub(super) struct Engine {
    database: Database,
    books: Vec<Book>,
    cipher: Aes256Gcm,
    remote: Remote,
    secret: Zeroizing<String>,
    token: String,
    versions: Vec<String>,
    generation: i64,
    base: Archive,
    quota: u64,
    left: usize,
    request: Option<(String, String, i64)>,
}

fn clean(candidate: &Candidate) -> Result<()> {
    if candidate.contents.bytes > policy::MAX_SIZE || candidate.contents.files > policy::MAX_COUNT {
        return Err(MAX);
    }
    if candidate.contents.books.iter().any(|b| b.closed)
        || !candidate.risks.is_empty()
        || candidate.contents.unresolved > 0
        || candidate.contents.unscanned > 0
    {
        return Err(policy::DENIED);
    }
    Ok(())
}

// Bind the actual outbound index to the ordered IDs produced by the trusted
// SQL projection, independently of the HTTP upload confirmation. The latter
// also authenticates the exact index and every encrypted object it will send.
fn verify_projection(
    root: &Path,
    contents: &crate::repository::automatic::Contents,
    cipher: &Aes256Gcm,
) -> Result<()> {
    use sha2::{Digest, Sha256};
    let id = graph::local_head(root)?;
    if id != contents.snapshot {
        return Err(STALE);
    }
    let index = graph::index(cipher, &id, &graph::local_index(root, &id)?)?;
    let mut hash = Sha256::new();
    for key in &index.files {
        hash.update(key.as_bytes());
    }
    if index.count != contents.files
        || index.size != contents.bytes
        || hash
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            != contents.digest
    {
        return Err(STALE);
    }
    Ok(())
}

fn verify_versions(previous: &[String], next: &[String]) -> Result<()> {
    if next.len() != previous.len() + 1 || !next.ends_with(previous) {
        return Err(VERIFY);
    }
    Ok(())
}

fn download(profile: &Path, remote: &Remote, secret: &str, token: &str) -> Result<Archive> {
    let directory = private_dir(profile)?;
    let root = directory.path().join("repo");
    let head = remote.pull_inner(
        &root,
        secret,
        Some(token),
        Some((policy::MAX_COUNT, policy::MAX_SIZE)),
    )?;
    Ok(Archive {
        directory: Some(directory),
        root,
        tip: head.latest.ok_or(VERIFY)?,
    })
}

impl Engine {
    pub(super) fn preview(
        state: &State,
        profile: &Path,
        book: i64,
        mut remote: Remote,
        secret: Zeroizing<String>,
    ) -> Result<Self> {
        let database = Database::open(profile, book)?;
        if !database
            .store
            .0
            .prepare("SELECT 1 FROM books WHERE id=? AND workspace IS NOT NULL")?
            .exists([book])?
        {
            return Err(policy::DENIED);
        }
        let destination = remote.track(state.signal.cancel.clone());
        let cipher = key(&secret)?;
        let token = remote.head()?.token;
        let versions = remote.ordered_versions(&token)?;
        let base = download(profile, &remote, &secret, &token)?;
        let local = database.capture_limited(
            Some(&base),
            &cipher,
            &state.signal,
            (policy::MAX_COUNT, policy::MAX_SIZE),
        )?;
        clean(&local)?;
        if local.contents.changed() || versions.first() != Some(&base.tip) {
            return Err(VERIFY);
        }
        remote.check_anchor(
            &token,
            &base.tip,
            &graph::local_index(&base.root, &base.tip)?,
        )?;
        if database.version()? != local.generation {
            return Err(STALE);
        }
        let books = local.contents.books.clone();
        {
            let mut info = state.report();
            info.destination = destination;
            info.files = local.contents.files;
            info.bytes = local.contents.bytes;
            info.documents = local.contents.documents;
            info.books = books.clone();
            info.latest = base.tip.clone();
            info.version = token.clone();
            info.confirmation = Some(random_id()?);
        }
        Ok(Self {
            database,
            books,
            cipher,
            remote,
            secret,
            token,
            versions,
            generation: local.generation,
            base,
            quota: 512 << 20,
            left: 32,
            request: None,
        })
    }

    fn generation(&self) -> Result<i64> {
        self.database.version()
    }

    pub(super) fn confirm(&mut self, state: &State, ready: &dyn Fn() -> bool) -> Result<()> {
        state.guard(ready)?;
        if self.generation()? != self.generation {
            return Err(STALE);
        }
        self.remote
            .recheck_download(&self.token, &self.base.root, &self.cipher)?;
        state.guard(ready)?;
        if self.generation()? != self.generation {
            return Err(STALE);
        }
        let info = state.report().clone();
        bind(
            &self.base,
            &self.cipher,
            &info.space_id,
            self.database.book,
            &info.destination,
        )?;
        journal::retain(&mut self.base)?;
        let mut record = Recovery::stage(
            &self.database.profile,
            Kind::Start,
            &self.base,
            &self.base,
            &self.base,
        )?;
        record.complete()?;
        let mut info = state.report();
        info.base = Some(self.base.root.clone());
        info.recovery = Some(record);
        info.confirmation = None;
        Ok(())
    }

    fn baseline(&self, state: &State) -> Result<()> {
        let info = state.report();
        let archive = anchored(
            &self.database.profile,
            &self.base.root,
            &self.cipher,
            &info.space_id,
            self.database.book,
            &info.destination,
        )?;
        if archive.tip != self.base.tip {
            return Err(VERIFY);
        }
        Ok(())
    }

    pub(super) fn probe(&mut self, state: &State) -> Result<bool> {
        self.baseline(state)?;
        let next = self.remote.head()?;
        self.remote.check_anchor(
            &next.token,
            &self.base.tip,
            &graph::local_index(&self.base.root, &self.base.tip)?,
        )?;
        let generation = self.generation()?;
        if next.token == self.token && generation == self.generation {
            return Ok(false);
        }
        if next.token != self.token && next.latest.as_ref() == Some(&self.base.tip) {
            return Err(VERIFY);
        }
        let nonce = random_id()?;
        self.request = Some((nonce.clone(), next.token, generation));
        state.report().request = Some(nonce);
        Ok(true)
    }

    fn retain(&mut self, bytes: u64) -> Result<()> {
        self.left = self.left.checked_sub(1).ok_or(MAX)?;
        self.quota = self.quota.checked_sub(bytes).ok_or(MAX)?;
        Ok(())
    }

    fn advance(
        &mut self,
        state: &State,
        next: Archive,
        token: String,
        versions: Vec<String>,
        generation: i64,
    ) -> Result<()> {
        let mut report = state.report();
        bind(
            &next,
            &self.cipher,
            &report.space_id,
            self.database.book,
            &report.destination,
        )?;
        let record = report.recovery.as_mut().ok_or(VERIFY)?;
        record.complete()?;
        report.latest = next.tip.clone();
        report.version = token.clone();
        report.base = Some(next.root.clone());
        self.base = next;
        self.token = token;
        self.versions = versions;
        self.generation = generation;
        Ok(())
    }

    pub(super) fn run(
        &mut self,
        state: &State,
        nonce: &str,
        store: &Store,
        ready: &dyn Fn() -> bool,
    ) -> Result<()> {
        write::bound(store, &self.database)?;
        let (wanted, token, generation) = self.request.take().ok_or(VERIFY)?;
        if nonce != wanted || self.generation()? != generation {
            return Err(STALE);
        }
        state.guard(ready)?;
        self.baseline(state)?;
        let versions = self.remote.ordered_versions(&token)?;
        let from_cloud = token != self.token;
        if from_cloud {
            verify_versions(&self.versions, &versions)?
        }
        self.remote.check_anchor(
            &token,
            &self.base.tip,
            &graph::local_index(&self.base.root, &self.base.tip)?,
        )?;
        let local = self.database.capture_limited(
            Some(&self.base),
            &self.cipher,
            &state.signal,
            (policy::MAX_COUNT, policy::MAX_SIZE),
        )?;
        clean(&local)?;
        if local.generation != generation || local.contents.books != self.books {
            return Err(STALE);
        }
        let current = files::delta(&self.base, &local.archive, &self.cipher, &state.signal)?;
        policy::allow(
            &self.base,
            &current,
            &self.books,
            &self.cipher,
            &state.signal,
        )?;
        if !from_cloud && current.is_empty() {
            self.generation = generation;
            return Ok(());
        }
        let downloaded = download(&self.database.profile, &self.remote, &self.secret, &token)?;
        if versions.first() != Some(&downloaded.tip) {
            return Err(VERIFY);
        }
        if from_cloud {
            self.receive(
                state,
                store,
                ready,
                local,
                RemoteChange {
                    token,
                    versions,
                    downloaded,
                },
                current,
            )
        } else {
            if downloaded.tip != self.base.tip || versions != self.versions {
                return Err(VERIFY);
            }
            self.publish(state, ready, local, downloaded, current)
        }
    }

    fn receive(
        &mut self,
        state: &State,
        store: &Store,
        ready: &dyn Fn() -> bool,
        mut local: Candidate,
        cloud: RemoteChange,
        current: files::Batch,
    ) -> Result<()> {
        let RemoteChange {
            token,
            versions,
            mut downloaded,
        } = cloud;
        let signal = &state.signal;
        let delta = files::delta(&self.base, &downloaded, &self.cipher, signal)?;
        policy::allow(&self.base, &delta, &self.books, &self.cipher, signal)?;
        policy::disjoint(&current, &delta)?;
        if delta.is_empty() {
            return Err(VERIFY);
        }
        let incoming = self.combine(&local.archive, &downloaded, signal)?;
        policy::allow(&local.archive, &incoming, &self.books, &self.cipher, signal)?;
        if !equivalent(&incoming, &delta) {
            return Err(VERIFY);
        }
        write::validate(&self.database.store, self.database.book, &incoming)?;
        self.remote
            .recheck_download(&token, &downloaded.root, &self.cipher)?;
        state.guard(ready)?;
        self.retain(
            local.contents.bytes
                + graph::index(
                    &self.cipher,
                    &downloaded.tip,
                    &graph::local_index(&downloaded.root, &downloaded.tip)?,
                )?
                .size,
        )?;
        journal::retain(&mut local.archive)?;
        journal::retain(&mut downloaded)?;
        let record = Recovery::stage(
            &self.database.profile,
            Kind::Pull,
            &self.base,
            &local.archive,
            &downloaded,
        )?;
        state.report().recovery = Some(record);
        let undo_token = random_id()?;
        let undo_db = Database::open(&self.database.profile, self.database.book)?;
        let undo_generation = undo_db.version()?;
        self.remote.check_anchor(
            &token,
            &self.base.tip,
            &graph::local_index(&self.base.root, &self.base.tip)?,
        )?;
        state.guard(ready)?;
        if self.generation()? != local.generation {
            return Err(STALE);
        }
        let applied =
            write::apply_checked(store, &undo_db, &incoming, undo_generation, true, || {
                state.guard(ready)
            })?;
        let ids = applied.ids();
        *state.undo.lock().map_err(|_| VERIFY)? =
            Some(applied.into_undo(undo_token.clone(), undo_db));
        {
            let mut report = state.report();
            report.undo_base = Some(self.base.root.clone());
            report.undo = Some(undo_token);
            report.applied = ids;
            report.downloads += 1;
            report.changes = incoming.incoming.into_iter().map(|f| f.path).collect();
            report.outgoing = !current.is_empty();
        }
        // Never publish in the same operation as an inbound SQLite commit.
        // If local edits were also pending, a new generation-bound check will
        // verify them against the downloaded version before publication.
        let generation = local.generation;
        self.advance(state, downloaded, token, versions, generation)
    }

    fn combine(&self, local: &Archive, cloud: &Archive, signal: &Shared) -> Result<files::Batch> {
        let preview = merge::preview(&self.base.root, &local.root, &cloud.root, &self.secret)?;
        if preview.conflicts != 0 {
            return Err(policy::CONFLICT);
        }
        signal.checkpoint()?;
        let directory = private_dir(&self.database.profile)?;
        let root = directory.path().join("repo");
        let result = merge::apply(
            &self.base.root,
            &local.root,
            &cloud.root,
            &root,
            &self.secret,
            &preview.token,
            vec![],
        )?;
        let merged = Archive {
            root,
            directory: Some(directory),
            tip: result.id,
        };
        files::delta(local, &merged, &self.cipher, signal)
    }

    fn publish(
        &mut self,
        state: &State,
        ready: &dyn Fn() -> bool,
        mut local: Candidate,
        downloaded: Archive,
        changes: files::Batch,
    ) -> Result<()> {
        self.remote
            .recheck_download(&self.token, &downloaded.root, &self.cipher)?;
        verify_projection(&local.archive.root, &local.contents, &self.cipher)?;
        let review = self
            .remote
            .review_upload(&local.archive.root, &self.secret, &self.token)?;
        self.retain(local.contents.bytes)?;
        state.guard(ready)?;
        journal::retain(&mut local.archive)?;
        let guard = || {
            state.guard(ready)?;
            self.baseline(state)?;
            if self.generation()? != local.generation || review.local != local.archive.tip {
                return Err(STALE);
            }
            verify_projection(&local.archive.root, &local.contents, &self.cipher)
        };
        guard()?;
        let record = Recovery::stage(
            &self.database.profile,
            Kind::Publish,
            &self.base,
            &local.archive,
            &local.archive,
        )?;
        state.report().recovery = Some(record);
        let result = self.remote.push_guarded(
            &local.archive.root,
            &self.secret,
            &self.token,
            &review.confirmation,
            &guard,
        )?;
        if !result.catalog_current
            || result.sequence_current == Some(false)
            || !result.lease_released
            || result.latest != local.archive.tip
        {
            return Err(UNKNOWN);
        }
        let token = self.remote.head()?.token;
        let versions = self.remote.ordered_versions(&token)?;
        verify_versions(&self.versions, &versions)?;
        if versions.first() != Some(&result.latest) {
            return Err(UNKNOWN);
        }
        self.remote.check_anchor(
            &token,
            &result.latest,
            &graph::local_index(&local.archive.root, &result.latest)?,
        )?;
        {
            let mut report = state.report();
            report.uploads += 1;
            report.outgoing = false;
            report.changes = changes.incoming.into_iter().map(|file| file.path).collect();
        }
        self.advance(state, local.archive, token, versions, local.generation)
    }
}

struct RemoteChange {
    token: String,
    versions: Vec<String>,
    downloaded: Archive,
}

fn equivalent(a: &files::Batch, b: &files::Batch) -> bool {
    use std::collections::BTreeMap;
    fn entries(batch: &files::Batch) -> BTreeMap<&str, &str> {
        batch
            .incoming
            .iter()
            .map(|i| (i.path.as_str(), i.raw.as_str()))
            .collect()
    }
    entries(a) == entries(b)
}
