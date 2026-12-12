//! Opt-in, session-only one-way snapshot backup. The worker owns every
//! credential, never holds the editor's Store, and never applies a download.
//! The separately confirmed two-way session is in pull::pair.
pub mod pull;
mod snapshot;
use super::{
    Error, Result, key, random_id,
    webdav::{Published, Remote},
};
use serde::{Deserialize, Serialize};
use snapshot::{Archive, Candidate, Database};
pub use snapshot::{Book, Change, Contents};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub(super) const MAX_FILES: usize = 20_000;
pub(super) const MAX_BYTES: u64 = 16 << 30;
const CANCEL: &str = "备份已取消";
const STALE: Error = Error::Invalid("本地内容或工作空间已变化，请重新预览并确认");
const CONFLICT: Error =
    Error::Invalid("远端版本已变化。请下载远端到独立新目录，核对差异并按需合并快照");
const BAD: Error = Error::Invalid("当前备份状态不允许此操作，请刷新");
const REVIEW: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Stopped,
    Preparing,
    Review,
    Starting,
    Waiting,
    Checking,
    Pausing,
    Paused,
    Stopping,
    Blocked,
}
#[derive(Clone, Serialize, Debug, Default)]
pub struct Status {
    pub phase: Phase,
    pub space: String,
    pub space_id: String,
    pub book: i64,
    pub destination: String,
    pub interval: u64,
    pub latest: Option<String>,
    pub token: String,
    pub confirmation: Option<String>,
    #[serde(skip)]
    expires: Option<Instant>,
    pub contents: Option<Contents>,
    pub checks: u64,
    pub publications: u64,
    pub uploaded: usize,
    pub reused: usize,
    pub checked_at: Option<i64>,
    pub published_at: Option<i64>,
    pub message: String,
    pub base: Option<PathBuf>,
    pub local: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Control {
    Confirm { confirmation: String },
    Check,
    Pause,
    Resume,
    Stop,
}

struct Shared {
    status: Mutex<Status>,
    notify: Condvar,
    cancel: Arc<AtomicBool>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn checkpoint(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Error::Invalid(CANCEL));
        }
        Ok(())
    }
    fn command(&self, control: Control) -> Result<Status> {
        let mut s = self.lock();
        let new = match control {
            Control::Confirm { confirmation }
                if s.phase == Phase::Review
                    && s.expires.is_some_and(|t| Instant::now() < t)
                    && s.confirmation.as_deref() == Some(confirmation.as_str()) =>
            {
                s.confirmation = None;
                Phase::Starting
            }
            Control::Check if s.phase == Phase::Waiting => Phase::Checking,
            Control::Resume if s.phase == Phase::Paused => {
                self.cancel.store(false, Ordering::Relaxed);
                Phase::Checking
            }
            Control::Pause if s.phase == Phase::Waiting => Phase::Paused,
            Control::Pause if s.phase == Phase::Checking => {
                self.cancel.store(true, Ordering::Relaxed);
                Phase::Pausing
            }
            Control::Stop if matches!(s.phase, Phase::Blocked | Phase::Stopped) => Phase::Stopped,
            Control::Stop => {
                s.confirmation = None;
                self.cancel.store(true, Ordering::Relaxed);
                Phase::Stopping
            }
            _ => return Err(BAD),
        };
        s.phase = new;
        s.expires = None;
        self.notify.notify_all();
        Ok(s.clone())
    }

    fn wait(&self) -> Result<Phase> {
        let mut state = self.lock();
        let start = Instant::now();
        loop {
            let time = match state.phase {
                Phase::Waiting => Duration::from_secs(state.interval * 60),
                Phase::Review => state.expires.ok_or(BAD)?.saturating_duration_since(start),
                Phase::Paused => Duration::from_secs(3600),
                Phase::Pausing => {
                    state.phase = Phase::Paused;
                    continue;
                }
                Phase::Stopping => return Err(Error::Invalid(CANCEL)),
                other => return Ok(other),
            };
            let remaining = if state.phase == Phase::Paused {
                time
            } else {
                time.saturating_sub(start.elapsed())
            };
            if remaining.is_zero() {
                if state.phase == Phase::Review {
                    return Err(Error::Invalid("备份预览已过期，请重新核对"));
                }
                state.phase = Phase::Checking;
                return Ok(state.phase);
            }
            state = self
                .notify
                .wait_timeout(state, remaining)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }
}

struct Worker {
    shared: Arc<Shared>,
    handle: JoinHandle<()>,
}
#[derive(Default)]
struct Slot {
    closed: bool,
    worker: Option<Worker>,
    pull: Option<pull::Lease>,
    pair: Option<pull::pair::Lane>,
}

/// Bind an instance to one already-open desktop space, not a user-controlled
/// source directory. The only database opened is its read-only notes.sqlite.
pub struct Service {
    profile: PathBuf,
    space: String,
    space_id: String,
    slot: Mutex<Slot>,
}

impl Service {
    pub fn new(profile: PathBuf, space: String, space_id: String) -> Self {
        Self {
            profile,
            space,
            space_id,
            slot: Mutex::default(),
        }
    }
    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn status(&self) -> Status {
        self.slot()
            .worker
            .as_ref()
            .map(|w| w.shared.lock().clone())
            .unwrap_or_default()
    }
    pub fn control(&self, control: Control) -> Result<Status> {
        self.slot()
            .worker
            .as_ref()
            .ok_or(BAD)?
            .shared
            .command(control)
    }
    /// Intervals are in minutes. Preview reads and authenticates the remote
    /// but never writes, probes conditional PUT or acquires a remote lease.
    pub fn preview(
        &self,
        book: i64,
        minutes: u64,
        mut remote: Remote,
        secret: Zeroizing<String>,
        expected: String,
    ) -> Result<Status> {
        if !matches!(minutes, 1 | 5 | 15 | 30 | 60)
            || book <= 0
            || secret.is_empty()
            || secret.len() > 8192
            || !(expected == "empty"
                || expected.len() == 64 && expected.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(Error::Invalid(
                "请核对笔记本、间隔、仓库密钥及上次下载的版本号",
            ));
        }
        let mut slot = self.slot();
        if slot.pair.as_ref().is_some_and(pull::pair::Lane::active) {
            return Err(Error::Invalid("请先停止双向自动同步"));
        }
        if slot.pull.as_ref().is_some_and(pull::Lease::active) {
            return Err(Error::Invalid("请先关闭检查更新窗口"));
        }
        if slot.closed {
            return Err(BAD);
        }
        if let Some(worker) = &slot.worker
            && !matches!(worker.shared.lock().phase, Phase::Stopped | Phase::Blocked)
        {
            return Err(Error::Invalid("请先停止本工作空间的现有备份"));
        }
        if let Some(old) = slot.worker.take() {
            let _ = old.handle.join();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let destination = remote.track(cancel.clone());
        let status = Status {
            phase: Phase::Preparing,
            space: self.space.clone(),
            space_id: self.space_id.clone(),
            destination,
            book,
            interval: minutes,
            ..Status::default()
        };
        let shared = Arc::new(Shared {
            status: Mutex::new(status.clone()),
            notify: Condvar::new(),
            cancel,
        });
        let signal = shared.clone();
        let profile = self.profile.clone();
        let handle = std::thread::Builder::new()
            .name("snapshot-backup".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut engine = Engine {
                        database: Database::open(&profile, book)?,
                        remote,
                        secret,
                        expected,
                        signal: &signal,
                        base: None,
                        local: None,
                        books: vec![],
                        risks: BTreeSet::new(),
                        generation: 0,
                        enabled: false,
                    };
                    let result = engine.run();
                    engine.retain(!matches!(result, Err(Error::Invalid(CANCEL))));
                    result
                }))
                .unwrap_or(Err(Error::Invalid("备份工作异常中断，请先核对远端版本")));
                // Engine, credentials, and HTTP client have all been dropped.
                let mut s = signal.lock();
                s.confirmation = None;
                s.expires = None;
                if let Some(contents) = &mut s.contents {
                    contents.changes.clear();
                }
                s.phase = if let Err(e) = result
                    && !matches!(e, Error::Invalid(CANCEL))
                {
                    s.message = match e {
                        Error::Invalid(text) => text,
                        _ => "读取数据、写入加密快照或连接远端失败，请检查后重新预览",
                    }
                    .into();
                    Phase::Blocked
                } else {
                    Phase::Stopped
                };
            })?;
        slot.worker = Some(Worker { shared, handle });
        Ok(status)
    }

    /// Notify and join the worker, including lease cleanup, on application exit.
    pub fn shutdown(&self) {
        let mut slot = self.slot();
        slot.closed = true;
        drop(slot.pull.take());
        drop(slot.pair.take());
        if let Some(w) = slot.worker.take() {
            let _ = w.shared.command(Control::Stop);
            let _ = w.handle.join();
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.shutdown()
    }
}

struct Engine<'a> {
    database: Database,
    remote: Remote,
    secret: Zeroizing<String>,
    expected: String,
    signal: &'a Shared,
    base: Option<Archive>,
    local: Option<Candidate>,
    books: Vec<Book>,
    risks: BTreeSet<[u8; 32]>,
    generation: i64,
    enabled: bool,
}

impl Engine<'_> {
    fn head(&self) -> Result<Option<String>> {
        self.signal.checkpoint()?;
        let head = self.remote.head()?;
        if head.token != self.expected {
            return Err(CONFLICT);
        }
        if !head.catalog_current || head.sequence_current == Some(false) {
            return Err(Error::Invalid(
                "远端快照列表或序号不完整，请先核对并手动修复",
            ));
        }
        Ok(head.latest)
    }
    fn run(&mut self) -> Result<()> {
        let latest = self.head()?;
        if latest.is_some() {
            self.base = Some(Archive::download(
                &self.database.profile,
                &self.remote,
                &self.secret,
                &self.expected,
            )?);
        }
        let cipher = key(&self.secret)?;
        let candidate = self
            .database
            .capture(self.base.as_ref(), &cipher, self.signal)?;
        let review =
            self.remote
                .review_upload(&candidate.archive.root, &self.secret, &self.expected)?;
        self.books = candidate.contents.books.clone();
        self.risks = candidate.risks.clone();
        {
            let mut s = self.signal.lock();
            self.signal.checkpoint()?;
            s.phase = Phase::Review;
            s.contents = Some(candidate.contents.clone());
            s.latest = latest;
            s.token = self.expected.clone();
            s.confirmation = Some(random_id()?);
            s.expires = Some(Instant::now() + REVIEW);
        }
        self.local = Some(candidate);
        if self.signal.wait()? != Phase::Starting {
            return Err(BAD);
        }
        self.signal.checkpoint()?;
        if self.database.version()? != self.local.as_ref().ok_or(BAD)?.generation {
            return Err(STALE);
        }
        self.enabled = true;
        self.head()?;
        self.publish(&review.confirmation)?;
        self.bind(&cipher)?;
        self.waiting();
        loop {
            if self.signal.wait()? != Phase::Checking {
                return Err(BAD);
            }
            match self.check(&cipher) {
                Ok(()) => (),
                Err(Error::Invalid(CANCEL)) => {
                    self.local = None;
                }
                Err(e) => return Err(e),
            }
            self.waiting();
        }
    }

    fn waiting(&self) {
        let mut s = self.signal.lock();
        match s.phase {
            Phase::Stopping => (),
            Phase::Pausing => s.phase = Phase::Paused,
            _ => {
                s.phase = Phase::Waiting;
                s.checks += 1;
                s.checked_at = Some(chrono::Utc::now().timestamp());
            }
        }
    }
    fn check(&mut self, cipher: &super::Aes256Gcm) -> Result<()> {
        if self.database.version()? == self.generation {
            self.head()?;
            return Ok(());
        }
        let next = self
            .database
            .capture(self.base.as_ref(), cipher, self.signal)?;
        if next.contents.books != self.books {
            return Err(STALE);
        }
        self.local = Some(next);
        self.head()?;
        let next = self.local.as_ref().ok_or(BAD)?;
        if next.contents.removed > 0 {
            return Err(Error::Invalid(
                "检测到文件移除或移动，请重新预览，检查影响后再确认",
            ));
        }
        if !next.risks.is_subset(&self.risks) {
            return Err(Error::Invalid(
                "发现新的缺失引用或无法扫描的文档，请检查依赖后重新预览",
            ));
        }
        if !next.contents.changed() {
            return self.publish("");
        }
        let review = self
            .remote
            .review_upload(&next.archive.root, &self.secret, &self.expected)?;
        self.publish(&review.confirmation)?;
        self.bind(cipher)
    }

    fn bind(&self, cipher: &super::Aes256Gcm) -> Result<()> {
        let base = self.base.as_ref().ok_or(BAD)?;
        let status = self.signal.lock().clone();
        pull::bind(
            base,
            cipher,
            &status.space_id,
            self.database.book,
            &status.destination,
        )
    }

    fn publish(&mut self, confirmation: &str) -> Result<()> {
        self.signal.checkpoint()?;
        let next = self.local.as_ref().ok_or(BAD)?;
        if self.database.version()? != next.generation {
            return Err(STALE);
        }
        if !next.contents.changed() {
            self.risks = next.risks.clone();
            self.generation = next.generation;
            self.local = None;
            return Ok(());
        }
        let result = self.remote.push_checked(
            &next.archive.root,
            &self.secret,
            &self.expected,
            confirmation,
        )?;
        self.record(&result);
        if !result.catalog_current
            || result.sequence_current == Some(false)
            || !result.lease_released
        {
            return Err(Error::Invalid(
                "主引用已发布，但历史列表、序号或锁状态未确认，请检查远端后再继续",
            ));
        }
        let observed = self.remote.head()?;
        if observed.latest.as_ref() != Some(&result.latest)
            || !observed.catalog_current
            || observed.sequence_current == Some(false)
        {
            return Err(CONFLICT);
        }
        self.expected = observed.token;
        self.signal.lock().token = self.expected.clone();
        let current = self.local.take().ok_or(BAD)?;
        self.base = Some(current.archive);
        self.generation = current.generation;
        self.risks = current.risks;
        Ok(())
    }

    fn record(&self, result: &Published) {
        let mut s = self.signal.lock();
        s.publications += 1;
        s.published_at = Some(chrono::Utc::now().timestamp());
        s.uploaded = result.uploaded;
        s.reused = result.reused;
        s.latest = Some(result.latest.clone());
        s.token.clear();
        if let Some(candidate) = &self.local {
            let mut contents = candidate.contents.clone();
            contents.changes.clear();
            s.contents = Some(contents);
        }
    }

    fn retain(&mut self, failed: bool) {
        if !self.enabled {
            return;
        }
        let mut s = self.signal.lock();
        if let Some(a) = self.base.take() {
            s.base = Some(a.keep())
        }
        if failed && let Some(c) = self.local.take() {
            s.local = Some(c.archive.keep())
        }
    }
}

#[cfg(test)]
mod tests;
