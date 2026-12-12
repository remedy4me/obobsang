//! Explicit, bounded pull of changes from a previously agreed backup. No
//! server writes. An ordinary local snapshot is never accepted as an anchor.
mod files;
pub mod pair;
mod write;
pub use files::Effect;

use super::{
    Archive, Book, Candidate, Database, Error, Phase, Remote, Result, STALE, Service, Shared,
};
use crate::{
    Store,
    repository::{self, Aes256Gcm, key, merge, private_dir, random_id, webdav::graph},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const BAD: Error = Error::Invalid("未找到本次检查或版本已过期，请重新检查");
const ANCHOR: Error = Error::Invalid("请使用此工作空间、笔记本和服务先前确认一致的加密基线");
const BUSY: Error = Error::Invalid("已有备份或检查正在进行，请先停止或取消");
const TTL: Duration = Duration::from_secs(600);
const RECEIPT: &str = "agreed-v1.bin";

fn agreement(root: &Path, id: &str, space: &str, book: i64, destination: &str) -> Result<[u8; 32]> {
    let mut digest = Sha256::new();
    digest.update(b"obobsang-agreed-snapshot-v1\0");
    for item in [
        root.as_os_str().as_encoded_bytes(),
        id.as_bytes(),
        space.as_bytes(),
        destination.as_bytes(),
    ] {
        digest.update(Sha256::digest(item));
    }
    let db = root
        .parent()
        .and_then(Path::parent)
        .ok_or(ANCHOR)?
        .join("notes.sqlite")
        .symlink_metadata()?;
    if !db.is_file() || db.nlink() != 1 {
        return Err(ANCHOR);
    }
    digest.update(db.dev().to_le_bytes());
    digest.update(db.ino().to_le_bytes());
    digest.update(book.to_le_bytes());
    digest.update(Sha256::digest(graph::local_index(root, id)?));
    Ok(digest.finalize().into())
}

pub(super) fn bind(
    base: &Archive,
    cipher: &Aes256Gcm,
    space: &str,
    book: i64,
    destination: &str,
) -> Result<()> {
    let value = agreement(&base.root, &base.tip, space, book, destination)?;
    let path = base.root.parent().ok_or(ANCHOR)?.join(RECEIPT);
    repository::save(&path, &repository::seal(cipher, &value)?)
}

fn anchored(
    profile: &Path,
    root: &Path,
    cipher: &Aes256Gcm,
    space: &str,
    book: i64,
    destination: &str,
) -> Result<Archive> {
    let parent = root.parent().ok_or(ANCHOR)?;
    if root.file_name().and_then(|n| n.to_str()) != Some("repo")
        || parent.parent() != Some(profile)
        || !parent
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(".obobsang-"))
        || root.canonicalize()? != root
    {
        return Err(ANCHOR);
    }
    let id = graph::local_head(root)?;
    let proof = graph::read(&parent.join(RECEIPT), 256).map_err(|_| ANCHOR)?;
    let digest = agreement(root, &id, space, book, destination)?;
    if repository::open(cipher, &proof)? != digest {
        return Err(ANCHOR);
    }
    Ok(Archive {
        root: root.to_owned(),
        tip: id,
        directory: None,
    })
}

#[derive(Serialize)]
pub struct Agreement {
    pub path: PathBuf,
    pub latest: String,
    pub version: String,
    pub destination: String,
    pub books: Vec<Book>,
}

#[derive(Serialize)]
pub struct Review {
    pub space: String,
    pub space_id: String,
    pub destination: String,
    pub remote_version: String,
    pub books: Vec<Book>,
    pub merge: merge::Preview,
}

#[derive(Serialize)]
pub struct Approval {
    pub confirmation: String,
    pub reason: Option<&'static str>,
    pub additions: Vec<String>,
    pub updates: Vec<String>,
    pub effects: Vec<Effect>,
    pub snapshot: String,
}

#[derive(Serialize)]
pub struct ResultPaths {
    pub previous: PathBuf,
    pub recovery: PathBuf,
    pub download: PathBuf,
    pub merged: PathBuf,
    pub remote_version: String,
    pub applied: Vec<i64>,
    pub undo: Option<String>,
    pub anchor_ready: bool,
}

struct Prepared {
    confirmation: String,
    merged: Archive,
    digest: [u8; 32],
    allowed: bool,
    effects: Vec<Effect>,
}

struct Session {
    database: Database,
    base: Archive,
    local: Candidate,
    cloud: Archive,
    remote: Remote,
    secret: Zeroizing<String>,
    cipher: Aes256Gcm,
    destination: String,
    space_id: String,
    version: String,
    token: String,
    prepared: Option<Prepared>,
}

impl Session {
    fn check(
        service: &Service,
        book: i64,
        root: &Path,
        mut remote: Remote,
        secret: Zeroizing<String>,
        signal: &Shared,
    ) -> Result<(Self, Review)> {
        let database = Database::open(&service.profile, book)?;
        if secret.is_empty() || secret.len() > 8192 {
            return Err(BAD);
        }
        let cipher = key(&secret)?;
        let destination = remote.track(signal.cancel.clone());
        let base = anchored(
            &service.profile,
            root,
            &cipher,
            &service.space_id,
            book,
            &destination,
        )?;
        let local = database.capture(Some(&base), &cipher, signal)?;
        let version = remote.head()?.token;
        remote.check_anchor(
            &version,
            &base.tip,
            &graph::local_index(&base.root, &base.tip)?,
        )?;
        let cloud = Archive::download(&service.profile, &remote, &secret, &version)?;
        signal.checkpoint()?;
        let preview = merge::preview(&base.root, &local.archive.root, &cloud.root, &secret)?;
        if preview.base != base.tip
            || preview.local != local.archive.tip
            || preview.cloud != cloud.tip
            || local.generation != database.version()?
        {
            return Err(STALE);
        }
        let token = preview.token.clone();
        let result = Review {
            space: service.space.clone(),
            space_id: service.space_id.clone(),
            destination: destination.clone(),
            remote_version: version.clone(),
            books: local.contents.books.clone(),
            merge: preview,
        };
        Ok((
            Self {
                database,
                base,
                local,
                cloud,
                remote,
                secret,
                cipher,
                destination,
                space_id: service.space_id.clone(),
                version,
                token,
                prepared: None,
            },
            result,
        ))
    }

    fn check_local(&self, token: &str) -> Result<()> {
        if token != self.token || self.database.version()? != self.local.generation {
            return Err(STALE);
        }
        Ok(())
    }

    fn recheck(&self, token: &str) -> Result<()> {
        self.check_local(token)?;
        let checked = anchored(
            &self.database.profile,
            &self.base.root,
            &self.cipher,
            &self.space_id,
            self.database.book,
            &self.destination,
        )?;
        if self.base.tip != checked.tip {
            return Err(ANCHOR);
        }
        self.remote.check_anchor(
            &self.version,
            &self.base.tip,
            &graph::local_index(&self.base.root, &self.base.tip)?,
        )?;
        Ok(())
    }

    fn prepare(
        &mut self,
        signal: &Shared,
        token: &str,
        choices: Vec<merge::Choice>,
    ) -> Result<Approval> {
        self.prepared = None;
        self.recheck(token)?;
        let dir = private_dir(&self.database.profile)?;
        let root = dir.path().join("repo");
        let snapshot = merge::apply(
            &self.base.root,
            &self.local.archive.root,
            &self.cloud.root,
            &root,
            &self.secret,
            token,
            choices,
        )?;
        let merged = Archive {
            root,
            directory: Some(dir),
            tip: snapshot.id,
        };
        let digest = files::fingerprint(&merged)?;
        let confirmation = random_id()?;
        let mut result = Approval {
            confirmation: confirmation.clone(),
            reason: None,
            additions: vec![],
            updates: vec![],
            effects: vec![],
            snapshot: merged.tip.clone(),
        };
        let validate = || {
            let batch = files::read(self, &merged, signal)?;
            write::validate(&self.database.store, self.database.book, &batch)?;
            Ok(batch)
        };
        match validate() {
            Ok(batch) if batch.is_empty() => {
                result.reason = Some("没有需要写回的文档，可保留合并副本")
            }
            Ok(batch) => {
                result.effects = batch.effects;
                for file in batch.incoming {
                    if file.add {
                        result.additions.push(file.path)
                    } else if file.modified {
                        result.updates.push(file.path)
                    }
                }
            }
            Err(Error::Invalid(reason)) => result.reason = Some(reason),
            Err(_) => result.reason = Some("无法确认文档结构和本地状态，仅允许保留独立副本"),
        }
        signal.checkpoint()?;
        self.check_local(token)?;
        self.prepared = Some(Prepared {
            confirmation,
            merged,
            digest,
            allowed: result.reason.is_none(),
            effects: result.effects.clone(),
        });
        Ok(result)
    }

    fn finish(
        mut self,
        signal: &Shared,
        confirmation: &str,
        writer: Option<(&Store, &dyn Fn() -> bool)>,
    ) -> Result<(ResultPaths, Option<write::Undo>)> {
        let pending = self.prepared.take().ok_or(BAD)?;
        if pending.confirmation != confirmation {
            return Err(BAD);
        }
        self.check_local(&self.token)?;
        signal.checkpoint()?;
        let review = merge::preview(
            &self.base.root,
            &self.local.archive.root,
            &self.cloud.root,
            &self.secret,
        )?;
        if review.token != self.token || files::fingerprint(&pending.merged)? != pending.digest {
            return Err(STALE);
        }
        let mut result = ResultPaths {
            previous: self.base.root.clone(),
            recovery: self.local.archive.root.clone(),
            download: self.cloud.root.clone(),
            merged: pending.merged.root.clone(),
            remote_version: self.version.clone(),
            anchor_ready: false,
            applied: vec![],
            undo: None,
        };
        let undo = match writer {
            None => {
                files::verify(&pending.merged, &self.cipher, signal)?;
                self.recheck(&self.token)?;
                signal.checkpoint()?;
                None
            }
            Some((store, ready)) => {
                if !pending.allowed {
                    return Err(BAD);
                }
                let batch = files::read(&self, &pending.merged, signal)?;
                if batch.effects != pending.effects {
                    return Err(STALE);
                }
                let token = random_id()?;
                self.recheck(&self.token)?;
                self.remote
                    .recheck_download(&self.version, &self.cloud.root, &self.cipher)?;
                signal.checkpoint()?;
                if !ready() {
                    return Err(write::DRAFT);
                }
                let prepared =
                    write::apply(store, &self.database, &batch, self.local.generation, || {
                        signal.checkpoint()?;
                        if !ready() {
                            return Err(write::DRAFT);
                        }
                        Ok(())
                    })?;
                // Never mark a cloud candidate as agreed if a crash or failed
                // transaction prevented the write. A receipt error cannot turn
                // a successful COMMIT into a caller-visible failed operation.
                result.anchor_ready = bind(
                    &self.cloud,
                    &self.cipher,
                    &self.space_id,
                    self.database.book,
                    &self.destination,
                )
                .is_ok();
                result.applied = prepared.ids();
                result.undo = Some(token.clone());
                Some(prepared.into_undo(token, self.database))
            }
        };
        self.local.archive.keep();
        self.cloud.keep();
        pending.merged.keep();
        Ok((result, undo))
    }
}

enum Pending {
    Empty,
    Review(Box<Session>),
    Applied(Box<write::Undo>),
}
struct State {
    signal: Shared,
    pending: Mutex<Pending>,
    deadline: Instant,
}

impl State {
    fn check(&self) -> Result<()> {
        if Instant::now() >= self.deadline {
            return Err(BAD);
        }
        self.signal.checkpoint()
    }
}

// One lease per local profile. The cleanup thread owns no credentials itself.
// A canceled operation cannot be replaced before its cleanup has completed.
pub(super) struct Lease {
    state: Arc<State>,
    timer: Option<JoinHandle<()>>,
}
impl Lease {
    fn new() -> Result<Self> {
        Self::with_limit(TTL)
    }
    fn with_limit(ttl: Duration) -> Result<Self> {
        let state = Arc::new(State {
            signal: Shared {
                status: Mutex::default(),
                notify: Default::default(),
                cancel: Arc::new(AtomicBool::new(false)),
            },
            pending: Mutex::new(Pending::Empty),
            deadline: Instant::now() + ttl,
        });
        let client = state.clone();
        let timer = std::thread::Builder::new()
            .name("check-updates".into())
            .spawn(move || {
                let signal = &client.signal;
                let guard = signal
                    .notify
                    .wait_timeout_while(
                        signal.lock(),
                        client.deadline.saturating_duration_since(Instant::now()),
                        |_| !signal.cancel.load(Ordering::Relaxed),
                    )
                    .unwrap_or_else(|p| p.into_inner());
                signal.cancel.store(true, Ordering::Relaxed);
                drop(guard);
                *client.pending.lock().unwrap_or_else(|p| p.into_inner()) = Pending::Empty;
            })?;
        Ok(Self {
            state,
            timer: Some(timer),
        })
    }
    pub(super) fn active(&self) -> bool {
        self.timer.as_ref().is_some_and(|t| !t.is_finished())
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.state.signal.close();
        if let Some(timer) = self.timer.take() {
            let _ = timer.join();
        }
    }
}
impl Shared {
    fn close(&self) {
        let _guard = self.lock();
        self.cancel.store(true, Ordering::Relaxed);
        self.notify.notify_all();
    }
}

impl Service {
    fn exchange(&self) -> Result<Arc<State>> {
        let slot = self.slot();
        let lease = slot.pull.as_ref().ok_or(BAD)?;
        lease.state.check()?;
        Ok(lease.state.clone())
    }

    fn reserve_update(&self) -> Result<Arc<State>> {
        let mut slot = self.slot();
        if slot.closed
            || slot.pair.as_ref().is_some_and(pair::Lane::active)
            || slot.pull.as_ref().is_some_and(Lease::active)
            || slot
                .worker
                .as_ref()
                .is_some_and(|w| !matches!(w.shared.lock().phase, Phase::Blocked | Phase::Stopped))
        {
            return Err(BUSY);
        }
        let lease = Lease::new()?;
        let state = lease.state.clone();
        slot.pull = Some(lease);
        Ok(state)
    }

    /// Establish a first anchor without ever enabling or publishing a backup.
    /// Every path and logical file byte must agree with the current remote.
    pub fn agree_update(
        &self,
        book: i64,
        mut remote: Remote,
        secret: Zeroizing<String>,
    ) -> Result<Agreement> {
        let state = self.reserve_update()?;
        let _active = state.pending.lock().map_err(|_| BAD)?;
        let result = (|| {
            state.check()?;
            if secret.is_empty() || secret.len() > 8192 {
                return Err(BAD);
            }
            let database = Database::open(&self.profile, book)?;
            let destination = remote.track(state.signal.cancel.clone());
            let cipher = key(&secret)?;
            let version = remote.head()?.token;
            let archive = Archive::download(&self.profile, &remote, &secret, &version)?;
            let candidate = database.capture(Some(&archive), &cipher, &state.signal)?;
            if candidate.contents.changed() {
                return Err(Error::Invalid(
                    "首次核对发现内容不同，不能认定共同基线。请手动下载并在独立目录核对",
                ));
            }
            remote.check_anchor(
                &version,
                &archive.tip,
                &graph::local_index(&archive.root, &archive.tip)?,
            )?;
            state.check()?;
            if database.version()? != candidate.generation {
                return Err(STALE);
            }
            bind(&archive, &cipher, &self.space_id, book, &destination)?;
            state.check()?;
            Ok(Agreement {
                latest: archive.tip.clone(),
                path: archive.keep(),
                version,
                destination,
                books: candidate.contents.books,
            })
        })();
        state.signal.close();
        result
    }

    /// Requires a profile-owned, encrypted anchor negotiated by this service.
    pub fn check_updates(
        &self,
        book: i64,
        base: &Path,
        remote: Remote,
        secret: Zeroizing<String>,
    ) -> Result<Review> {
        let state = self.reserve_update()?;
        let mut active = state.pending.lock().map_err(|_| BAD)?;
        state.check()?;
        match Session::check(self, book, base, remote, secret, &state.signal) {
            Ok((session, review)) => {
                state.check()?;
                *active = Pending::Review(Box::new(session));
                Ok(review)
            }
            Err(e) => {
                state.signal.close();
                Err(e)
            }
        }
    }

    pub fn compare_update(&self, token: &str, path: &str) -> Result<merge::Comparison> {
        let state = self.exchange()?;
        let active = state.pending.try_lock().map_err(|_| BUSY)?;
        let Pending::Review(session) = &*active else {
            return Err(BAD);
        };
        session.check_local(token)?;
        let result = merge::compare(
            &session.base.root,
            &session.local.archive.root,
            &session.cloud.root,
            &session.secret,
            token,
            path,
        )?;
        state.check()?;
        Ok(result)
    }

    pub fn prepare_update(&self, token: &str, choices: Vec<merge::Choice>) -> Result<Approval> {
        let state = self.exchange()?;
        let mut active = state.pending.try_lock().map_err(|_| BUSY)?;
        let Pending::Review(session) = &mut *active else {
            return Err(BAD);
        };
        session.prepare(&state.signal, token, choices)
    }

    pub fn finish_update(
        &self,
        approval: &str,
        writer: Option<(&Store, &dyn Fn() -> bool)>,
    ) -> Result<ResultPaths> {
        self.finish_confirmed(approval, writer, &[])
    }

    /// A plain Apply is deliberately insufficient for a move or trash operation.
    /// The reviewed effect list must be acknowledged separately and exactly.
    pub fn finish_changes(
        &self,
        approval: &str,
        accepted: &[Effect],
        store: &Store,
        ready: impl Fn() -> bool,
    ) -> Result<ResultPaths> {
        if accepted.is_empty() {
            return Err(BAD);
        }
        self.finish_confirmed(approval, Some((store, &ready)), accepted)
    }

    fn finish_confirmed(
        &self,
        approval: &str,
        writer: Option<(&Store, &dyn Fn() -> bool)>,
        accepted: &[Effect],
    ) -> Result<ResultPaths> {
        let state = self.exchange()?;
        let mut active = state.pending.try_lock().map_err(|_| BUSY)?;
        let Pending::Review(ref reviewed) = *active else {
            return Err(BAD);
        };
        let pending = reviewed.prepared.as_ref().ok_or(BAD)?;
        if pending.confirmation != approval {
            return Err(BAD);
        }
        if writer.is_some() && (!pending.allowed || pending.effects != accepted) {
            return Err(Error::Invalid(
                "结构变化未明确确认或写回已阻止，请重新核对移动和回收清单",
            ));
        }
        let Pending::Review(session) = std::mem::replace(&mut *active, Pending::Empty) else {
            return Err(BAD);
        };
        let result = session.finish(&state.signal, approval, writer);
        if !matches!(&result, Ok((_, Some(_)))) {
            state.signal.close();
        }
        let (paths, undo) = result?;
        if let Some(undo) = undo {
            *active = Pending::Applied(Box::new(undo));
        }
        Ok(paths)
    }

    pub fn undo_update(
        &self,
        token: &str,
        store: &Store,
        ready: impl Fn() -> bool,
    ) -> Result<Vec<i64>> {
        let state = self.exchange()?;
        let mut active = state.pending.try_lock().map_err(|_| BUSY)?;
        let Pending::Applied(undo) = &mut *active else {
            return Err(BAD);
        };
        let ids = undo.run(token, store, || ready() && state.check().is_ok())?;
        *active = Pending::Empty;
        state.signal.close();
        Ok(ids)
    }

    pub fn close_updates(&self) {
        let mut slot = self.slot();
        drop(slot.pull.take());
    }
}

#[cfg(test)]
mod tests;
