//! A desktop search dialog has its own read-only connection. It never holds
//! the main editor lock, including while building the first index. Removing
//! a session invalidates even work already queued on the blocking pool.
use crate::{Error, Result, Store};
use rusqlite::{Connection, InterruptHandle};
use serde_json::Value;
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default)]
pub(in crate::api) struct Signal {
    cancelled: AtomicBool,
    interrupt: Mutex<Option<InterruptHandle>>,
}
impl Signal {
    pub(super) fn bind(&self, db: &Connection) -> Result<()> {
        let mut slot = self
            .interrupt
            .lock()
            .map_err(|_| Error::Invalid("搜索状态无效"))?;
        self.check()?;
        *slot = Some(db.get_interrupt_handle());
        Ok(())
    }
    pub(super) fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(Error::Invalid("搜索已取消"));
        }
        Ok(())
    }
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Ok(mut slot) = self.interrupt.lock()
            && let Some(handle) = slot.take()
        {
            handle.interrupt();
        }
    }
}

#[derive(Default)]
pub struct Session {
    reader: Mutex<Option<Store>>,
    signal: Signal,
}
impl Session {
    pub fn query(&self, path: &Path, request: &Value) -> Result<Value> {
        let mut locked = self
            .reader
            .lock()
            .map_err(|_| Error::Invalid("搜索读取失败"))?;
        self.signal.check()?;
        if locked.is_none() {
            *locked = Some(Store::read_only(path)?);
        }
        let reader = locked.as_ref().unwrap();
        let tx = reader.0.unchecked_transaction()?;
        let result = if request["navigation"] == true {
            reader.2.navigation(&tx, request, &self.signal)
        } else {
            reader.2.query(
                &tx,
                request,
                Some(request["book"].as_i64().unwrap_or(0)),
                &self.signal,
            )
        };
        drop(tx);
        if self.signal.check().is_err() {
            locked.take();
            return Err(Error::Invalid("搜索已取消"));
        }
        result
    }
}

#[derive(Default)]
pub struct Sessions(Mutex<HashMap<String, Arc<Session>>>);
impl Sessions {
    pub fn open(&self, window: &str) -> Result<Arc<Session>> {
        let mut sessions = self.0.lock().map_err(|_| Error::Invalid("搜索状态无效"))?;
        Ok(sessions.entry(window.to_owned()).or_default().clone())
    }
    pub fn close(&self, window: &str) {
        if let Ok(mut sessions) = self.0.lock()
            && let Some(session) = sessions.remove(window)
        {
            session.signal.cancel();
            if let Ok(mut reader) = session.reader.try_lock() {
                reader.take();
            }
        }
    }
}
