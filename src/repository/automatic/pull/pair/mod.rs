//! Session-only, independently authorized synchronization. A UI timer probes
//! for work. Nothing can commit without a fresh, exclusive, draft-free step.
mod engine;
mod journal;
mod policy;
use super::{
    Aes256Gcm, Archive, Book, Candidate, Database, Error, Remote, Result, STALE, Service, Shared,
    Store, Zeroizing, anchored, bind, files, graph, key, merge, private_dir, random_id, repository,
    write,
};
use engine::Engine;
pub use journal::{Kind, Recovery};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

const BAD: Error = Error::Invalid("同步会话或授权已过期，请重新核对");
const BUSY: Error = Error::Invalid("已有备份、同步或更新检查正在进行");
const CANCEL: Error = Error::Invalid("同步已停止。请核对最近恢复记录，已提交的更改不会自动撤销");
const UNTIL: Duration = Duration::from_secs(300);
const ACTIVE: Duration = Duration::from_secs(30 * 60);

#[derive(Default, Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Stopped,
    Preparing,
    Review,
    Waiting,
    Checking,
    Pending,
    Applying,
    Stopping,
    Blocked,
}

#[derive(Default, Debug, Clone, Serialize)]
pub struct Status {
    pub phase: Phase,
    pub session: String,
    pub space_id: String,
    pub space: String,
    pub book: i64,
    pub books: Vec<Book>,
    pub destination: String,
    pub interval: u64,
    pub documents: usize,
    pub files: usize,
    pub bytes: u64,
    pub confirmation: Option<String>,
    pub request: Option<String>,
    pub latest: String,
    pub version: String,
    pub checks: u64,
    pub checked_at: Option<i64>,
    pub uploads: u64,
    pub downloads: u64,
    pub outgoing: bool,
    pub changes: Vec<String>,
    pub applied: Vec<i64>,
    pub message: String,
    pub base: Option<PathBuf>,
    pub recovery: Option<Recovery>,
    pub undo: Option<String>,
    #[serde(skip)]
    undo_base: Option<PathBuf>,
}

struct State {
    signal: Shared,
    engine: Mutex<Option<Engine>>,
    status: Mutex<Status>,
    undo: Mutex<Option<write::Undo>>,
}

fn message(e: &Error) -> String {
    match e {
        Error::Invalid("备份已取消") => "同步已取消，请检查上次操作结果。",
        Error::Invalid(text) => text,
        _ => "连接中断、数据校验或本地写入失败，请核对两端版本及本机恢复记录。",
    }
    .to_owned()
}

impl State {
    fn report(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn current(&self) -> Result<()> {
        self.signal.checkpoint()?;
        if self
            .signal
            .lock()
            .expires
            .is_none_or(|until| Instant::now() >= until)
        {
            self.signal.close();
            return Err(BAD);
        }
        Ok(())
    }
    fn guard(&self, ready: &dyn Fn() -> bool) -> Result<()> {
        self.current()?;
        if !ready() {
            return Err(write::DRAFT);
        }
        Ok(())
    }
    fn expire(&self, ttl: Duration) {
        self.signal.lock().expires = Some(Instant::now() + ttl);
        self.signal.notify.notify_all();
    }
    fn stop(&self) {
        self.signal.close();
        let mut s = self.report();
        if !matches!(s.phase, Phase::Stopped | Phase::Blocked) {
            s.phase = Phase::Stopping;
        }
        s.confirmation = None;
        s.request = None;
    }
    fn cancel_on_error(&self, engine: &mut Option<Engine>, error: &Error) {
        *engine = None;
        let mut s = self.report();
        s.confirmation = None;
        s.request = None;
        s.phase = Phase::Blocked;
        s.message = message(error);
        drop(s);
        self.signal.close();
    }
    fn operate(
        &self,
        phase: Phase,
        working: Phase,
        action: impl FnOnce(&mut Option<Engine>) -> Result<Phase>,
    ) -> Result<Status> {
        let mut engine = self.engine.try_lock().map_err(|_| BUSY)?;
        self.current()?;
        {
            let mut s = self.report();
            if s.phase != phase {
                return Err(BAD);
            }
            s.phase = working;
            s.request = None;
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| action(&mut engine)))
            .unwrap_or(Err(Error::Invalid("同步异常中断，请先核对本地与远端")));
        match result {
            Ok(next) if self.current().is_ok() => {
                self.expire(if matches!(next, Phase::Review | Phase::Pending) {
                    UNTIL
                } else {
                    ACTIVE
                });
                let mut s = self.report();
                if self.signal.cancel.load(Ordering::Acquire) {
                    return Err(CANCEL);
                }
                s.phase = next;
                if next == Phase::Waiting {
                    s.checks += 1;
                    s.checked_at = Some(chrono::Utc::now().timestamp());
                }
                Ok(s.clone())
            }
            other => {
                let error = if self.signal.cancel.load(Ordering::Acquire) {
                    CANCEL
                } else {
                    other.unwrap_err()
                };
                self.cancel_on_error(&mut engine, &error);
                Err(error)
            }
        }
    }
    fn watch(&self) {
        let mut guard = self.signal.lock();
        let expired = loop {
            if self.signal.cancel.load(Ordering::Acquire) {
                break false;
            }
            let Some(until) = guard.expires else {
                break true;
            };
            let remaining = until.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break true;
            }
            guard = self
                .signal
                .notify
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        };
        self.signal.cancel.store(true, Ordering::Release);
        drop(guard);
        *self.engine.lock().unwrap_or_else(|p| p.into_inner()) = None;
        let mut info = self.report();
        info.confirmation = None;
        info.request = None;
        if expired {
            info.message = message(&BAD);
            info.phase = Phase::Blocked;
        } else if info.phase != Phase::Blocked {
            info.phase = Phase::Stopped
        }
    }
}

pub(in crate::repository::automatic) struct Lane {
    state: Arc<State>,
    watcher: Option<JoinHandle<()>>,
}
impl Lane {
    fn new(info: Status) -> Result<Self> {
        let state = Arc::new(State {
            signal: Shared {
                status: Mutex::default(),
                notify: Default::default(),
                cancel: Arc::new(AtomicBool::new(false)),
            },
            engine: Mutex::default(),
            status: Mutex::new(info),
            undo: Mutex::default(),
        });
        state.expire(UNTIL);
        let runner = state.clone();
        let watcher = std::thread::Builder::new()
            .name("paired-lease".into())
            .spawn(move || runner.watch())?;
        Ok(Self {
            state,
            watcher: Some(watcher),
        })
    }
    pub(in crate::repository::automatic) fn active(&self) -> bool {
        self.watcher
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }
}
impl Drop for Lane {
    fn drop(&mut self) {
        self.state.stop();
        if let Some(timer) = self.watcher.take() {
            let _ = timer.join();
        }
    }
}

impl Service {
    fn pair_state(&self, session: &str) -> Result<Arc<State>> {
        let slot = self.slot();
        let state = slot.pair.as_ref().ok_or(BAD)?.state.clone();
        if slot.closed || state.report().session != session {
            return Err(BAD);
        }
        Ok(state)
    }
    pub fn pair_status(&self) -> Status {
        self.slot()
            .pair
            .as_ref()
            .map(|p| p.state.report().clone())
            .unwrap_or_default()
    }
    pub fn pair_history(&self) -> Result<Vec<Recovery>> {
        journal::recent(&self.profile)
    }

    /// Start with a full authenticated equality check, independent of any
    /// earlier permission, anchor file or one-way backup.
    pub fn pair_preview(
        &self,
        book: i64,
        minutes: u64,
        remote: Remote,
        secret: Zeroizing<String>,
    ) -> Result<Status> {
        if !matches!(minutes, 1 | 5 | 15) || book <= 0 || secret.is_empty() || secret.len() > 8192 {
            return Err(BAD);
        }
        let state = {
            let mut slot = self.slot();
            if slot.closed
                || slot.pair.as_ref().is_some_and(Lane::active)
                || slot.pull.as_ref().is_some_and(super::Lease::active)
                || slot.worker.as_ref().is_some_and(|w| {
                    !matches!(
                        w.shared.lock().phase,
                        super::Phase::Stopped | super::Phase::Blocked
                    )
                })
            {
                return Err(BUSY);
            }
            let info = Status {
                phase: Phase::Preparing,
                session: random_id()?,
                book,
                space: self.space.clone(),
                space_id: self.space_id.clone(),
                interval: minutes,
                ..Status::default()
            };
            let lane = Lane::new(info)?;
            let state = lane.state.clone();
            slot.pair = Some(lane);
            state
        };
        state.operate(Phase::Preparing, Phase::Preparing, |session| {
            *session = Some(Engine::preview(
                &state,
                &self.profile,
                book,
                remote,
                secret,
            )?);
            Ok(Phase::Review)
        })
    }

    pub fn pair_confirm(
        &self,
        session: &str,
        confirmation: &str,
        ready: impl Fn() -> bool,
    ) -> Result<Status> {
        let state = self.pair_state(session)?;
        state.operate(Phase::Review, Phase::Checking, |active| {
            if state.report().confirmation.as_deref() != Some(confirmation) {
                return Err(BAD);
            }
            active.as_mut().ok_or(BAD)?.confirm(&state, &ready)?;
            Ok(Phase::Waiting)
        })
    }
    pub fn pair_probe(&self, session: &str) -> Result<Status> {
        let state = self.pair_state(session)?;
        state.operate(Phase::Waiting, Phase::Checking, |active| {
            if active.as_mut().ok_or(BAD)?.probe(&state)? {
                Ok(Phase::Pending)
            } else {
                Ok(Phase::Waiting)
            }
        })
    }
    pub fn pair_step(
        &self,
        session: &str,
        request: &str,
        store: &Store,
        ready: impl Fn() -> bool,
    ) -> Result<Status> {
        let state = self.pair_state(session)?;
        state.operate(Phase::Pending, Phase::Applying, |active| {
            active
                .as_mut()
                .ok_or(BAD)?
                .run(&state, request, store, &ready)?;
            Ok(Phase::Waiting)
        })
    }

    pub fn pair_stop(&self, session: &str) -> Result<Status> {
        let state = self.pair_state(session)?;
        state.stop();
        Ok(state.report().clone())
    }

    /// Undo always disarms the session. Re-authorizing after an undo requires
    /// manual reconciliation, so a rollback can never become a background push.
    pub fn pair_undo(
        &self,
        session: &str,
        token: &str,
        store: &Store,
        ready: impl Fn() -> bool,
    ) -> Result<Status> {
        let slot = self.slot();
        let state = &slot.pair.as_ref().ok_or(BAD)?.state;
        if slot.closed
            || state.report().session != session
            || slot.pull.as_ref().is_some_and(super::Lease::active)
            || slot.worker.as_ref().is_some_and(|w| {
                !matches!(
                    w.shared.lock().phase,
                    super::Phase::Stopped | super::Phase::Blocked
                )
            })
        {
            return Err(BUSY);
        }
        let mut active = state.engine.try_lock().map_err(|_| BUSY)?;
        if state.report().undo.as_deref() != Some(token) {
            return Err(BAD);
        }
        state.stop();
        *active = None;
        let mut undo = state.undo.lock().map_err(|_| BAD)?;
        undo.as_ref().ok_or(BAD)?.run(token, store, ready)?;
        *undo = None;
        let mut info = state.report();
        info.undo = None;
        info.base = info.undo_base.take();
        info.outgoing = false;
        info.phase = Phase::Stopped;
        info.message = "已撤销最近一批下载，自动同步已停止。远端和加密恢复点保留。".into();
        Ok(info.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    #[test]
    fn active_sessions_reserve_the_slot_until_cancelled() {
        let root = tempdir().unwrap();
        let service = Service::new(
            root.path().to_owned(),
            "name".to_owned(),
            "space".to_owned(),
        );
        let info = Status {
            session: "session".into(),
            phase: Phase::Review,
            ..Status::default()
        };
        service.slot().pair = Some(Lane::new(info).unwrap());
        assert!(service.reserve_update().is_err());
        assert!(service.pair_stop("another").is_err());
        assert!(service.pair_confirm("another", "grant", || true).is_err());
        let state = service.pair_state("session").unwrap();
        state.expire(Duration::ZERO);
        assert!(state.guard(&|| true).is_err());
        service.shutdown();
        assert!(service.pair_state("session").is_err());
    }
    #[test]
    fn recovery_history_skips_unsafe_paths_and_symlinks() {
        use std::os::unix::fs::symlink;
        let root = tempdir().unwrap();
        let local = root.path().join(".obobsang-abcdef");
        std::fs::create_dir_all(local.join("repo")).unwrap();
        std::fs::write(
            local.join("pair-intent-v1.json"),
            br#"{"kind":"pull","at":1,"base":"../escaped","next":"../outside"}"#,
        )
        .unwrap();
        symlink(&local, root.path().join(".obobsang-123456")).unwrap();
        assert!(journal::recent(root.path()).unwrap().is_empty());
    }
}
