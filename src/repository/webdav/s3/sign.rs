//! AWS Signature Version 4 for a fixed S3 origin. Requests are signed after
//! their URI and conditional headers have been finalized, including list
//! pagination. Never put credentials in queries or follow redirects.
use super::{BAD, Result};
use chrono::Utc;
use hmac::{Hmac, Mac};
use sha2_10::{Digest, Sha256};
use std::collections::BTreeMap;
use ureq::http::{HeaderValue, request::Builder};
use url::{Host, Url};
use zeroize::Zeroizing;

pub(in crate::repository::webdav) struct Signer {
    pub root: String,
    pub bucket: String,
    pub region: String,
    access: Zeroizing<String>,
    secret: Zeroizing<String>,
    token: Option<Zeroizing<String>>,
}

fn bucket_label(label: &str) -> bool {
    !label.is_empty()
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn root(endpoint: &str, bucket: &str, path_style: bool) -> Result<String> {
    if !(3..=63).contains(&bucket.len())
        || !bucket.split('.').all(bucket_label)
        || bucket.parse::<std::net::Ipv4Addr>().is_ok()
        || endpoint.len() > 2048
        || !endpoint.bytes().all(|b| b.is_ascii_graphic())
        || endpoint.contains(['?', '#', '@', '%', '\\'])
    {
        return Err(BAD);
    }
    let (_, rest) = endpoint.split_once("://").ok_or(BAD)?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if host.is_empty()
        || path.starts_with('/')
        || (!path.is_empty()
            && !path.strip_suffix('/').unwrap_or(path).split('/').all(|s| {
                !s.is_empty()
                    && s.len() <= 255
                    && !matches!(s, "." | "..")
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.~".contains(&b))
            }))
    {
        return Err(BAD);
    }
    let mut url = Url::parse(endpoint).map_err(|_| BAD)?;
    let loopback = match url.host().ok_or(BAD)? {
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
        Host::Domain(_) => false,
    };
    if !(url.scheme() == "https" || url.scheme() == "http" && loopback)
        || url.port() == Some(0)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(BAD);
    }
    if path_style {
        url.path_segments_mut()
            .map_err(|_| BAD)?
            .pop_if_empty()
            .push(bucket);
    } else {
        let domain = url.domain().ok_or(BAD)?;
        if bucket.contains('.') || domain.ends_with('.') || domain.len() + 1 + bucket.len() > 253 {
            return Err(BAD);
        }
        url.set_host(Some(&format!("{bucket}.{domain}")))
            .map_err(|_| BAD)?;
    }
    Ok(format!("{}/", url.as_str().trim_end_matches('/')))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn hash(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}
fn mac(key: &[u8], value: &str) -> Result<Zeroizing<[u8; 32]>> {
    let mut h = Hmac::<Sha256>::new_from_slice(key).map_err(|_| BAD)?;
    h.update(value.as_bytes());
    Ok(Zeroizing::new(h.finalize().into_bytes().into()))
}
fn sensitive(s: &str) -> Result<HeaderValue> {
    let mut value = HeaderValue::from_str(s).map_err(|_| BAD)?;
    value.set_sensitive(true);
    Ok(value)
}

impl Signer {
    pub(super) fn new(
        endpoint: &str,
        region: &str,
        bucket: &str,
        path_style: bool,
        access: &str,
        secret: &str,
        token: Option<&str>,
    ) -> Result<Self> {
        if region.len() > 63
            || !bucket_label(region)
            || access.is_empty()
            || access.len() > 128
            || !access
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            || secret.is_empty()
            || secret.len() > 1024
            || !secret.bytes().all(|b| b.is_ascii_graphic())
            || token.is_some_and(|t| {
                t.is_empty() || t.len() > 8192 || !t.bytes().all(|b| b.is_ascii_graphic())
            })
        {
            return Err(BAD);
        }
        Ok(Self {
            root: root(endpoint, bucket, path_style)?,
            bucket: bucket.to_owned(),
            region: region.to_owned(),
            access: Zeroizing::new(access.to_owned()),
            secret: Zeroizing::new(secret.to_owned()),
            token: token.map(|t| Zeroizing::new(t.to_owned())),
        })
    }

    pub(in crate::repository::webdav) fn sign(
        &self,
        request: Builder,
        body: &[u8],
    ) -> Result<Builder> {
        self.sign_at(
            request,
            body,
            &Utc::now().format("%Y%m%dT%H%M%SZ").to_string(),
        )
    }

    fn sign_at(&self, mut request: Builder, body: &[u8], timestamp: &str) -> Result<Builder> {
        let uri = request.uri_ref().ok_or(BAD)?;
        let host = uri.authority().ok_or(BAD)?.as_str();
        let method = request.method_ref().ok_or(BAD)?.as_str();
        let digest = hash(body);
        let mut fields = BTreeMap::from([
            ("host", host),
            ("x-amz-content-sha256", &*digest),
            ("x-amz-date", timestamp),
        ]);
        for name in ["if-match", "if-none-match"] {
            if let Some(header) = request.headers_ref().ok_or(BAD)?.get(name) {
                fields.insert(name, header.to_str().map_err(|_| BAD)?);
            }
        }
        if let Some(token) = &self.token {
            fields.insert("x-amz-security-token", token);
        }
        let names = fields.keys().copied().collect::<Vec<_>>().join(";");
        let mut canonical = Zeroizing::new(format!(
            "{method}\n{}\n{}\n",
            uri.path(),
            uri.query().unwrap_or("")
        ));
        canonical.reserve(
            fields
                .iter()
                .map(|(k, v)| k.len() + v.len() + 2)
                .sum::<usize>()
                + names.len()
                + digest.len()
                + 2,
        );
        for (key, value) in fields {
            canonical.push_str(key);
            canonical.push(':');
            canonical.push_str(value);
            canonical.push('\n');
        }
        canonical.push_str(&format!("\n{names}\n{digest}"));
        let day = &timestamp[..8];
        let scope = format!("{day}/{}/s3/aws4_request", self.region);
        let to_sign = format!(
            "AWS4-HMAC-SHA256\n{timestamp}\n{scope}\n{}",
            hash(canonical.as_bytes())
        );
        let start = Zeroizing::new(format!("AWS4{}", self.secret.as_str()));
        let date = mac(start.as_bytes(), day)?;
        let region = mac(&*date, &self.region)?;
        let service = mac(&*region, "s3")?;
        let key = mac(&*service, "aws4_request")?;
        let signature = mac(&*key, &to_sign)?;
        let auth = Zeroizing::new(format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={names}, Signature={}",
            self.access.as_str(),
            hex(&*signature)
        ));
        let host = HeaderValue::from_str(host).map_err(|_| BAD)?;
        if let Some(token) = &self.token {
            request = request.header("x-amz-security-token", sensitive(token)?);
        }
        Ok(request
            .header("host", host)
            .header("x-amz-content-sha256", digest)
            .header("x-amz-date", timestamp)
            .header("authorization", sensitive(&auth)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ureq::http::Request;

    #[test]
    fn fixed_sigv4_includes_conditional_headers_and_session_token() {
        // Fixed offline vector, cross-checked with Python hmac/hashlib.
        let signer = Signer::new(
            "https://s3.example.invalid:9443/store",
            "region-1",
            "test-bucket",
            false,
            "synthetic-key",
            "synthetic-secret",
            Some("synthetic-session"),
        )
        .unwrap();
        assert_eq!(
            signer.root,
            "https://test-bucket.s3.example.invalid:9443/store/"
        );
        let request = Request::builder()
            .method("PUT")
            .uri(format!("{}repo/refs/latest", signer.root))
            .header("if-match", r#""previous""#);
        let req = signer
            .sign_at(request, b"fixture body", "20250203T123400Z")
            .unwrap()
            .body(())
            .unwrap();
        let header = &req.headers()["authorization"];
        assert!(header.is_sensitive() && req.headers()["x-amz-security-token"].is_sensitive());
        assert_eq!(
            header.to_str().unwrap(),
            concat!(
                "AWS4-HMAC-SHA256 Credential=synthetic-key/20250203/region-1/s3/aws4_request, ",
                "SignedHeaders=host;if-match;x-amz-content-sha256;x-amz-date;x-amz-security-token, ",
                "Signature=14e62c732b19207d244ddc48658bf952c0a513ed6cc576d6dba96163df6ea030"
            )
        );
    }
}
