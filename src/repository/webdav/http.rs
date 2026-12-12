use super::{CONFLICT, INVALID, Result, s3::Signer};
use crate::Error;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    cell::Cell,
    io::Read,
    time::{Duration, Instant},
};
use ureq::{
    Agent,
    http::{HeaderValue, Request, Response},
};
use url::{Host, Url};
use zeroize::Zeroizing;

pub(super) const NETWORK: Error = Error::Invalid("远端连接、证书或传输失败，请检查网络与远端状态");
pub(super) const CONDITIONS: Error =
    Error::Invalid("远端服务不支持可靠的条件写入或强 ETag，已停止发布");
const BAD_URL: Error = Error::Invalid("请输入不含凭据、查询或片段的 HTTPS 地址和相对同步目录");
const LIMIT: Error = Error::Invalid("远端请求数、传输量或耗时超过限制");

/// A fixed origin and directory. Credentials never go in a URL, log or redirect.
pub struct Remote {
    agent: Agent,
    auth: Auth,
    folders: Vec<String>,
    pub(super) base: String,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

enum Auth {
    Basic(Zeroizing<String>),
    Signed(Box<Signer>),
}

pub(super) struct Session<'a> {
    pub remote: &'a Remote,
    requests: Cell<usize>,
    bytes: Cell<u64>,
    started: Instant,
}

#[derive(PartialEq, Eq)]
pub(super) struct Resource {
    pub data: Vec<u8>,
    pub etag: Option<String>,
    pub version: Option<String>,
}

impl Resource {
    pub fn tag(&self) -> Result<&str> {
        self.etag.as_deref().ok_or(CONDITIONS)
    }
}

fn segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !matches!(s, "." | "..")
        && !s.ends_with('.')
        && s.trim() == s
        && !s.chars().any(char::is_control)
        && !s.contains(['\\', '%', ':', '?', '#', '/'])
}

impl Remote {
    /// HTTPS with built-in WebPKI roots. HTTP is allowed only for numeric loopback.
    /// Supply literal UTF-8 path components, without URL-encoding them first.
    pub fn new(endpoint: &str, directory: &str, username: &str, password: &str) -> Result<Self> {
        if endpoint.len() > 2048
            || endpoint.trim() != endpoint
            || endpoint.chars().any(char::is_control)
            || endpoint.contains(['\\', '?', '#', '%'])
            || directory.len() > 1024
        {
            return Err(BAD_URL);
        }
        let (_, rest) = endpoint.split_once("://").ok_or(BAD_URL)?;
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let path = path.strip_suffix('/').unwrap_or(path);
        if authority.is_empty()
            || authority.contains('@')
            || (!path.is_empty() && !path.split('/').all(segment))
            || !directory.split('/').all(segment)
            || directory.split('/').count() > 12
        {
            return Err(BAD_URL);
        }
        let mut url = Url::parse(endpoint).map_err(|_| BAD_URL)?;
        let local = match url.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            Some(Host::Domain(_)) => false,
            None => return Err(BAD_URL),
        };
        if !(url.scheme() == "https" || (url.scheme() == "http" && local))
            || url.port() == Some(0)
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(BAD_URL);
        }
        if username.is_empty()
            || username.contains(':')
            || password.is_empty()
            || username.len() > 1024
            || password.len() > 8192
            || username
                .chars()
                .chain(password.chars())
                .any(char::is_control)
        {
            return Err(Error::Invalid("WebDAV 用户名或密码无效"));
        }
        let mut folders = Vec::new();
        for part in directory.split('/').chain(["siyuan", "repo"]) {
            url.path_segments_mut()
                .map_err(|_| BAD_URL)?
                .pop_if_empty()
                .push(part);
            folders.push(url.to_string());
        }
        let creds = Zeroizing::new(format!("{username}:{password}"));
        let mut auth = Zeroizing::new(String::with_capacity(6 + creds.len().div_ceil(3) * 4));
        auth.push_str("Basic ");
        STANDARD.encode_string(creds.as_bytes(), &mut auth);
        Ok(Self {
            agent: Self::agent(),
            cancel: None,
            auth: Auth::Basic(auth),
            folders,
            base: url.to_string(),
        })
    }

    pub(super) fn s3(signer: Signer) -> Self {
        Self {
            agent: Self::agent(),
            cancel: None,
            folders: Vec::new(),
            base: format!("{}repo", signer.root),
            auth: Auth::Signed(Box::new(signer)),
        }
    }

    pub(super) fn signer(&self) -> Option<&Signer> {
        match &self.auth {
            Auth::Signed(signer) => Some(signer),
            Auth::Basic(_) => None,
        }
    }

    #[cfg(target_os = "linux")]
    pub(in crate::repository) fn track(
        &mut self,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> String {
        self.cancel = Some(cancel);
        match self.signer() {
            Some(s) => format!("S3 {} · {} · {}", self.base, s.bucket, s.region),
            None => format!("WebDAV {}", self.base),
        }
    }

    // Never abort lease cleanup or post-commit catalog and sequence updates.
    // Call only at safe, pre-commit boundaries, not inside request().
    pub(super) fn checkpoint(&self) -> Result<()> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
        {
            return Err(Error::Invalid("备份已取消"));
        }
        Ok(())
    }

    fn agent() -> Agent {
        Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .proxy(None)
            .max_response_header_size(32 << 10)
            .allow_non_standard_methods(true)
            .timeout_global(Some(Duration::from_secs(15)))
            .timeout_connect(Some(Duration::from_secs(6)))
            .user_agent("obobsang-webdav/1")
            .build()
            .new_agent()
    }
    pub(super) fn session(&self) -> Session<'_> {
        Session {
            remote: self,
            requests: Cell::new(0),
            bytes: Cell::new(0),
            started: Instant::now(),
        }
    }
}

fn strong_tag(tag: &str) -> bool {
    (2..=512).contains(&tag.len())
        && tag.starts_with('"')
        && tag.ends_with('"')
        && tag[1..tag.len() - 1]
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != b'"')
}

pub(super) enum Guard<'a> {
    Absent,
    Match(&'a str),
}

impl Session<'_> {
    fn account(&self, size: usize) -> Result<()> {
        let bytes = self.bytes.get().saturating_add(size as u64);
        if bytes > 128 << 30 {
            return Err(LIMIT);
        }
        self.bytes.set(bytes);
        Ok(())
    }
    fn request(
        &self,
        method: &str,
        url: &str,
        guard: Option<Guard<'_>>,
        body: Option<&[u8]>,
    ) -> Result<Response<ureq::Body>> {
        if self.requests.get() >= 500_000 || self.started.elapsed() > Duration::from_secs(6 * 3600)
        {
            return Err(LIMIT);
        }
        self.requests.set(self.requests.get() + 1);
        let mut req = Request::builder()
            .method(method)
            .uri(url)
            .header("Accept-Encoding", "identity")
            .header("Cache-Control", "no-cache, no-store");
        match guard {
            Some(Guard::Absent) => req = req.header("If-None-Match", "*"),
            Some(Guard::Match(tag)) if strong_tag(tag) => req = req.header("If-Match", tag),
            Some(_) => return Err(CONDITIONS),
            _ => {}
        }
        req = match &self.remote.auth {
            Auth::Basic(secret) => {
                let mut auth = HeaderValue::from_str(secret).map_err(|_| INVALID)?;
                auth.set_sensitive(true);
                req.header("Authorization", auth)
            }
            Auth::Signed(signer) => signer.sign(req, body.unwrap_or_default())?,
        };
        let response = if let Some(body) = body {
            self.account(body.len())?;
            self.remote.agent.run(
                req.header("Content-Type", "application/octet-stream")
                    .body(body)
                    .map_err(|_| INVALID)?,
            )
        } else {
            self.remote.agent.run(req.body(()).map_err(|_| INVALID)?)
        }
        .map_err(|_| NETWORK)?;
        match response.status().as_u16() {
            300..=399 => Err(Error::Invalid("远端不跟随重定向，请直接指定最终服务地址")),
            401 | 403 | 407 => Err(Error::Invalid("远端认证失败或权限不足")),
            409 if self.remote.signer().is_some() => Err(CONFLICT),
            423 => Err(CONFLICT),
            429 => Err(Error::Invalid("远端请求过于频繁，请稍后再试")),
            500..=599 => Err(NETWORK),
            _ => Ok(response),
        }
    }
    fn path(&self, key: &str) -> String {
        // All keys are constants, validated lowercase object IDs or random hex.
        format!("{}/{key}", self.remote.base)
    }
    pub fn get(&self, key: &str, limit: u64) -> Result<Option<Resource>> {
        self.get_url(&self.path(key), limit)
    }
    pub(super) fn get_url(&self, url: &str, limit: u64) -> Result<Option<Resource>> {
        let mut response = self.request("GET", url, None, None)?;
        match response.status().as_u16() {
            404 => return Ok(None),
            200 => {}
            _ => return Err(INVALID),
        }
        let h = response.headers();
        if h.contains_key("Content-Range")
            || h.get("Content-Encoding")
                .is_some_and(|v| !v.as_bytes().eq_ignore_ascii_case(b"identity"))
            || h.get("Content-Type").is_some_and(|v| {
                v.to_str()
                    .is_ok_and(|s| s.to_ascii_lowercase().contains("html"))
            })
        {
            return Err(INVALID);
        }
        let length = h
            .get("Content-Length")
            .map(|v| {
                v.to_str()
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or(INVALID)
            })
            .transpose()?;
        if length.is_some_and(|n| n > limit) {
            return Err(LIMIT);
        }
        let etag = h
            .get("ETag")
            .and_then(|v| v.to_str().ok())
            .filter(|s| strong_tag(s))
            .map(str::to_string);
        if h.get_all("ETag").iter().count() > 1 {
            return Err(INVALID);
        }
        let version = if self.remote.signer().is_some() {
            if h.get_all("x-amz-version-id").iter().count() > 1 {
                return Err(INVALID);
            }
            h.get("x-amz-version-id")
                .map(|v| {
                    v.to_str()
                        .ok()
                        .filter(|value| !value.is_empty() && value.len() <= 1024)
                        .map(str::to_owned)
                        .ok_or(INVALID)
                })
                .transpose()?
        } else {
            None
        };
        let mut data = Vec::new();
        response
            .body_mut()
            .as_reader()
            .take(limit + 1)
            .read_to_end(&mut data)
            .map_err(|_| NETWORK)?;
        self.account(data.len())?;
        if data.len() as u64 > limit || length.is_some_and(|n| n != data.len() as u64) {
            return Err(INVALID);
        }
        Ok(Some(Resource {
            data,
            etag,
            version,
        }))
    }
    pub fn required(&self, key: &str, limit: u64) -> Result<Resource> {
        self.get(key, limit)?.ok_or(INVALID)
    }
    pub fn denied(&self, key: &str, guard: Guard<'_>, body: Option<&[u8]>) -> Result<()> {
        let method = if body.is_some() { "PUT" } else { "DELETE" };
        let response = self.request(method, &self.path(key), Some(guard), body)?;
        if response.status().as_u16() != 412 {
            return Err(CONDITIONS);
        }
        Ok(())
    }
    pub fn put(&self, key: &str, data: &[u8], guard: Guard<'_>) -> Result<()> {
        let response = self.request("PUT", &self.path(key), Some(guard), Some(data))?;
        match response.status().as_u16() {
            200 | 201 | 204 => Ok(()),
            412 => Err(CONFLICT),
            _ => Err(INVALID),
        }
    }
    pub fn delete(&self, key: &str, tag: &str) -> Result<()> {
        let response = self.request("DELETE", &self.path(key), Some(Guard::Match(tag)), None)?;
        match response.status().as_u16() {
            200 | 204 => Ok(()),
            412 => Err(CONFLICT),
            _ => Err(INVALID),
        }
    }
    fn collection(&self, url: &str) -> Result<()> {
        match self.request("MKCOL", url, None, None)?.status().as_u16() {
            201 | 405 => Ok(()),
            _ => Err(Error::Invalid("无法创建 WebDAV 仓库目录")),
        }
    }
    pub fn prepare(&self) -> Result<()> {
        for url in &self.remote.folders {
            self.collection(url)?;
        }
        Ok(())
    }
    pub fn mkdir(&self, key: &str) -> Result<()> {
        if self.remote.signer().is_some() {
            return Ok(());
        }
        self.collection(&self.path(key))
    }
}
