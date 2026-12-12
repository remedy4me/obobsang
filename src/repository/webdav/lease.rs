//! Match DejaVu's lock-sync record, with additional ETag preconditions.
//! Renewal is checked between bounded requests. A stall beyond the lease
//! always aborts rather than continuing under an expired lock.
use super::{
    CONFLICT, INVALID, Result,
    http::{CONDITIONS, Guard, Resource, Session},
    json, parse, random_id,
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const LOCK: &str = "lock-sync";
const TTL: i64 = 65_000;
const RENEW: Duration = Duration::from_secs(20);

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Record {
    #[serde(rename = "deviceID")]
    device: String,
    time: i64,
    #[serde(default, rename = "leaseID")]
    lease: String,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(super) struct Lease {
    record: Record,
    resource: Resource,
    started: Instant,
}

impl Session<'_> {
    pub fn available(&self) -> Result<Option<Resource>> {
        self.available_for_upload(false)
    }

    pub fn available_for_upload(&self, first_only: bool) -> Result<Option<Resource>> {
        let Some(resource) = self.get(LOCK, 4096)? else {
            return Ok(None);
        };
        // First publication must not take over even a stale lock.
        if first_only {
            return Err(crate::Error::Invalid(super::FIRST_OCCUPIED));
        }
        let record: Record = parse(&resource.data)?;
        if record.device.is_empty() || record.time <= 0 {
            return Err(INVALID);
        }
        if now().saturating_sub(record.time) < TTL {
            return Err(CONFLICT);
        }
        resource.tag()?;
        Ok(Some(resource))
    }

    /// Probe a random, disposable resource before a write. Some DAV servers
    /// silently ignore If-Match and If-None-Match, even while returning ETags.
    pub fn probe(&self) -> Result<()> {
        let path = format!("obobsang-check-{}", random_id()?);
        let body = random_id()?;
        self.put(&path, body.as_bytes(), Guard::Absent)?;
        let original = self.required(&path, 64)?;
        if original.data != body.as_bytes() {
            return Err(CONDITIONS);
        }
        let wrong = format!("\"{}\"", random_id()?);
        let result = (|| {
            original.tag()?;
            self.denied(&path, Guard::Absent, Some(body.as_bytes()))?;
            self.denied(&path, Guard::Match(&wrong), Some(body.as_bytes()))?;
            self.denied(&path, Guard::Match(&wrong), None)?;
            if self.required(&path, 64)? != original {
                return Err(CONDITIONS);
            }
            Ok(())
        })();
        // Only remove a resource that still contains our random marker.
        if let Some(current) = self.get(&path, 64)? {
            if current.data != original.data {
                return Err(CONDITIONS);
            }
            self.delete(&path, current.tag()?)?;
        }
        result
    }

    pub fn acquire(&self, first_only: bool) -> Result<Lease> {
        let stale = self.available_for_upload(first_only)?;
        let guard = match stale.as_ref() {
            Some(res) => Guard::Match(res.tag()?),
            None => Guard::Absent,
        };
        let record = Record {
            device: random_id()?,
            lease: random_id()?,
            time: now(),
        };
        let started = Instant::now();
        let data = json(&record)?;
        self.put(LOCK, &data, guard)?;
        let resource = self.required(LOCK, 4096)?;
        if resource.data != data {
            return Err(CONFLICT);
        }
        resource.tag()?;
        Ok(Lease {
            record,
            resource,
            started,
        })
    }
}

impl Lease {
    fn expired(&self) -> bool {
        self.started.elapsed() >= Duration::from_millis(TTL as u64)
            || !(0..TTL).contains(&now().saturating_sub(self.record.time))
    }
    fn check(&self, dav: &Session<'_>) -> Result<()> {
        if self.expired() || dav.get(LOCK, 4096)?.as_ref() != Some(&self.resource) || self.expired()
        {
            return Err(CONFLICT);
        }
        Ok(())
    }
    pub fn tick(&mut self, dav: &Session<'_>, force: bool) -> Result<()> {
        if !force && self.started.elapsed() < RENEW && !self.expired() {
            return Ok(());
        }
        self.check(dav)?;
        if self.started.elapsed() >= RENEW {
            let started = Instant::now();
            let time = now();
            let data = json(&Record {
                time,
                lease: self.record.lease.clone(),
                device: self.record.device.clone(),
            })?;
            dav.put(LOCK, &data, Guard::Match(self.resource.tag()?))?;
            let fresh = dav.required(LOCK, 4096)?;
            if fresh.data != data {
                return Err(CONFLICT);
            }
            fresh.tag()?;
            self.started = started;
            self.resource = fresh;
            self.record.time = time;
            if self.expired() {
                return Err(CONFLICT);
            }
        }
        Ok(())
    }
    pub fn release(self, dav: &Session<'_>) -> Result<()> {
        self.check(dav)?;
        dav.delete(LOCK, self.resource.tag()?)
    }
}
