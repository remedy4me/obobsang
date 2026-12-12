//! SiYuan's S3 layout uses a fixed repo/ prefix in a dedicated bucket.
//! Retain the verified object, lease and conditional publication code paths.
mod list;
mod sign;

use super::{
    CONFLICT, Error, Guard, INDEX_MAX, Index, LATEST, Lease, Resource, Result, Session, decompress,
    digest, parse, valid_id,
};
use sha2::{Digest, Sha256};
pub(super) use sign::Signer;
use std::ops::Deref;

const BAD: Error = Error::Invalid("S3 服务地址、区域、桶名称或凭据无效");
const BAD_LIST: Error = Error::Invalid("S3 引用列表不完整、格式错误或超过上限");
const DIVERGED: Error = Error::Invalid("S3 主引用缺失或序号指向较新快照，请核对远端，已阻止发布");

/// Same read and publication API as the WebDAV client. Only the explicit
/// credentials supplied here are used. No profile, environment or IMDS.
pub struct Remote(super::Remote);

impl Remote {
    pub fn new(
        endpoint: &str,
        region: &str,
        bucket: &str,
        path_style: bool,
        access_key: &str,
        secret_key: &str,
        session_token: Option<&str>,
    ) -> Result<Self> {
        let signer = Signer::new(
            endpoint,
            region,
            bucket,
            path_style,
            access_key,
            secret_key,
            session_token,
        )?;
        Ok(Self(super::Remote::s3(signer)))
    }
}

impl From<Remote> for super::Remote {
    fn from(remote: Remote) -> Self {
        remote.0
    }
}

impl Deref for Remote {
    type Target = super::Remote;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Default)]
pub(super) struct Sequence {
    number: u64,
    id: Option<String>,
    pub hash: [u8; 32],
    pub current: bool,
    read_only: bool,
}

fn created(session: &Session<'_>, id: &str) -> Result<i64> {
    let obj = session.required(&format!("indexes/{id}"), INDEX_MAX)?;
    let index: Index = parse(&decompress(&obj.data, INDEX_MAX)?)?;
    if index.id != id || index.files.len() != index.count || index.count == 0 {
        return Err(BAD_LIST);
    }
    Ok(index.created)
}

impl Signer {
    fn list(&self, session: &Session<'_>, primary: Option<&Resource>) -> Result<Sequence> {
        let mut seq = Sequence::default();
        let mut seen_primary = false;
        let mut marker = String::new();
        let mut hash = Sha256::new();
        hash.update(digest(self.region.as_bytes()));
        let mut count = 0usize;
        let mut numbers = std::collections::HashSet::new();
        let mut pages = 0;
        let mut newest_tag = String::new();
        loop {
            pages += 1;
            if pages > 64 {
                return Err(BAD_LIST);
            }
            let url = list::url(&self.root, &marker);
            let body = session.get_url(&url, 2 << 20)?.ok_or(BAD_LIST)?;
            let page = list::parse(&body.data, &self.bucket, &marker)?;
            for (key, tag) in page.entries {
                count += 1;
                if key <= marker || count > 10_000 || tag.len() > 512 || tag.is_empty() {
                    return Err(BAD_LIST);
                }
                if key == list::PREFIX {
                    if primary.ok_or(CONFLICT)?.tag()? != tag {
                        return Err(CONFLICT);
                    }
                    seen_primary = true;
                } else {
                    let (number, id) = key
                        .strip_prefix(list::PREFIX)
                        .and_then(|s| s.strip_prefix('-'))
                        .and_then(|s| s.split_once('-'))
                        .ok_or(BAD_LIST)?;
                    valid_id(id)?;
                    let n = number.parse::<u64>().map_err(|_| BAD_LIST)?;
                    if n == 0
                        || n >= i64::MAX as u64
                        || number != n.to_string()
                        || !numbers.insert(n)
                    {
                        return Err(BAD_LIST);
                    }
                    hash.update(digest(key.as_bytes()));
                    hash.update(digest(tag.as_bytes()));
                    if n > seq.number {
                        newest_tag = tag;
                        seq.number = n;
                        seq.id = Some(id.to_owned());
                    }
                }
                marker = key;
            }
            if page.next.is_none() {
                break;
            }
        }
        if seen_primary != primary.is_some() {
            return Err(CONFLICT);
        }
        if let Some(id) = &seq.id {
            let actual = session.required(&format!("refs/latest-{}-{id}", seq.number), 40)?;
            if actual.data != id.as_bytes() || actual.tag()? != newest_tag {
                return Err(CONFLICT);
            }
        }
        seq.read_only = count >= 10_000 || pages >= 64 || seq.number >= i64::MAX as u64 - 1;
        seq.hash = hash.finalize().into();
        Ok(seq)
    }
}

impl Session<'_> {
    pub(super) fn sequence(
        &self,
        reference: Option<&Resource>,
        latest: &mut Option<String>,
    ) -> Result<Option<Sequence>> {
        let Some(signer) = self.remote.signer() else {
            return Ok(None);
        };
        let mut seq = signer.list(self, reference)?;
        seq.current = *latest == seq.id;
        if !seq.current
            && let Some(id) = &seq.id
        {
            let prefer = match latest.as_deref() {
                None => true,
                Some(primary) => created(self, id)? > created(self, primary)?,
            };
            if prefer {
                // Match native read behavior, but never write through a stale
                // or missing primary pointer without a reliable base.
                *latest = Some(id.clone());
                seq.read_only = true;
            }
        }
        Ok(Some(seq))
    }
}

impl Sequence {
    pub fn allow(&self, source: &str, latest: Option<&str>) -> Result<()> {
        if self.read_only {
            return Err(DIVERGED);
        }
        if !self.current && Some(source) != latest {
            return Err(Error::Invalid("请先使用当前快照修复 S3 序号引用"));
        }
        Ok(())
    }

    pub fn publish(&self, session: &Session<'_>, lease: &mut Lease, id: &str) -> Result<()> {
        let signer = session.remote.signer().ok_or(BAD)?;
        let primary = session.required(LATEST, 40)?;
        if primary.data != id.as_bytes() || signer.list(session, Some(&primary))?.hash != self.hash
        {
            return Err(CONFLICT);
        }
        if self.id.as_deref() == Some(id) {
            return Ok(());
        }
        lease.tick(session, true)?;
        let n = self.number + 1;
        let key = format!("refs/latest-{n}-{id}");
        session.put(&key, id.as_bytes(), Guard::Absent)?;
        if session.required(LATEST, 40)? != primary {
            return Err(CONFLICT);
        }
        let after = signer.list(session, Some(&primary))?;
        if after.number != n || after.id.as_deref() != Some(id) {
            return Err(CONFLICT);
        }
        Ok(())
    }
}
