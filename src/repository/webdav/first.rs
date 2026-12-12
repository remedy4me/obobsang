//! A single use, WebDAV-only review. The host retains this opaque value
//! through its native confirmation; no secret or confirmation token crosses IPC.
use super::{INVALID, Origin, Published, Remote, Result, UploadReview};
use crate::repository::offline::Folder;
use zeroize::Zeroizing;

pub struct FirstUpload {
    remote: Remote,
    source: Folder,
    key: Zeroizing<String>,
    review: UploadReview,
}

impl FirstUpload {
    /// Verify the local encrypted graph before issuing any request. The only
    /// remote reads are GETs of the two repository markers and lock.
    pub fn review(remote: Remote, source: Folder, key: Zeroizing<String>) -> Result<Self> {
        if remote.signer().is_some() || key.trim().is_empty() || key.len() > 8192 {
            return Err(INVALID);
        }
        let review = remote.review_inner(Origin::First(&source), &key, "empty")?;
        source.validate()?;
        Ok(Self {
            remote,
            source,
            key,
            review,
        })
    }

    /// Canonical URL including the relative directory and siyuan/repo.
    /// Display only in the native dialog, not in logs or WebView responses.
    pub fn target(&self) -> &str {
        &self.remote.base
    }

    pub fn snapshot(&self) -> (&str, usize, u64) {
        (&self.review.local, self.review.files, self.review.bytes)
    }

    /// Share the checked push and lease protocol. The source, secret, target
    /// and content confirmation are owned by this review and cannot be swapped.
    pub fn publish(self) -> Result<Published> {
        self.remote.push_inner(
            Origin::First(&self.source),
            &self.key,
            "empty",
            Some(&self.review.confirmation),
            &|| self.source.validate(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::{
        compress, create, hash,
        webdav::{CATALOG, FIRST_OCCUPIED, LATEST},
    };
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::{
        collections::HashMap,
        fs,
        io::{BufRead, BufReader, ErrorKind, Read, Write},
        net::{TcpListener, TcpStream},
        thread,
        time::Duration,
    };

    // Synthetic, in-memory DAV namespace. Each raced marker uses bytes that
    // this repository cannot have generated itself. Never touch a real origin.
    const LOCK: &str = "lock-sync";
    const COMPETING: &[u8] = b"cccccccccccccccccccccccccccccccccccccccc";
    fn empty_catalog() -> Vec<u8> {
        compress(br#"{"indexes":[]}"#).unwrap()
    }
    #[derive(Default)]
    struct Peer {
        files: HashMap<String, Vec<u8>>,
        reads: Vec<String>,
        writes: usize,
        catalogs: usize,
    }

    impl Peer {
        fn handle(&mut self, socket: TcpStream, case: &str, key: &str) {
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(socket);
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            let mut words = request.split_whitespace();
            let method = words.next().unwrap();
            let path = words.next().unwrap();
            let mut headers = HashMap::new();
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                assert!(!line.contains(key));
                let (name, value) = line.split_once(':').unwrap();
                headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
            }
            assert!(headers.contains_key("authorization"));
            let n = headers
                .get("content-length")
                .map_or(0, |v| v.parse().unwrap());
            assert!(n < 65536);
            let mut body = vec![0; n];
            reader.read_exact(&mut body).unwrap();
            assert!(!body.windows(key.len()).any(|v| v == key.as_bytes()));
            let mut socket = reader.into_inner();
            if method != "GET" {
                self.writes += 1;
            }
            if method == "MKCOL" {
                assert!(path == "/dedicated" || path.starts_with("/dedicated/"));
                write!(
                    socket,
                    "HTTP/1.1 201 Created\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
                return;
            }
            let name = path.strip_prefix("/dedicated/siyuan/repo/").unwrap();
            let probe = name.starts_with("obobsang-check-");
            if method == "GET" {
                self.reads.push(name.to_owned());
                if name == CATALOG {
                    self.catalogs += 1;
                    if matches!(
                        (case, self.catalogs),
                        ("existing", 1) | ("after-review", 2) | ("before-commit", 4)
                    ) {
                        self.files.insert(name.into(), empty_catalog());
                    }
                }
                if case == "stale-lock" && name == LOCK {
                    self.files
                        .insert(name.into(), br#"{"deviceID":"test","time":1}"#.to_vec());
                }
            }
            if method == "PUT" && case == "latest-race" && name == LATEST {
                self.files.insert(name.into(), COMPETING.to_vec());
            }
            if method == "PUT" && case == "catalog-race" && name == CATALOG {
                self.files.insert(name.into(), empty_catalog());
            }

            let prior = self.files.get(name);
            let mut tag = prior.map(|data| format!("\"{}\"", hash(data)));
            if probe && case == "weak" {
                tag = tag.map(|v| format!("W/{v}"));
            }
            let mut payload = Vec::new();
            let status = if method == "GET" {
                if let Some(data) = prior {
                    payload = data.clone();
                    "200 OK"
                } else {
                    "404 Not Found"
                }
            } else {
                let absent = headers.get("if-none-match").map(String::as_str) == Some("*");
                let matched = headers.get("if-match");
                // No snapshot object, index, catalog or primary reference
                // may be replaced, even if a competitor appears after review.
                if !probe && name != LOCK {
                    assert!(method == "PUT" && absent && matched.is_none());
                }
                if (absent && prior.is_some())
                    || (!absent && (matched.is_none() || matched != tag.as_ref()))
                {
                    "412 Precondition Failed"
                } else if method == "DELETE" {
                    assert!(probe || name == LOCK);
                    if name == LOCK && case == "release-failed" {
                        "412 Precondition Failed"
                    } else {
                        self.files.remove(name);
                        "204 No Content"
                    }
                } else {
                    assert_eq!(method, "PUT");
                    self.files.insert(name.to_string(), body);
                    "201 Created"
                }
            };
            write!(
                socket,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
                payload.len()
            )
            .unwrap();
            if let Some(value) = tag {
                write!(socket, "ETag: {value}\r\n").unwrap();
            }
            socket.write_all(b"\r\n").unwrap();
            socket.write_all(&payload).unwrap();
        }
    }

    fn exercise(case: &str) {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("source");
        let repo = root.path().join("encrypted");
        fs::create_dir(&data).unwrap();
        fs::write(data.join("file"), b"test").unwrap();
        let key = STANDARD.encode([42; 32]);
        let snap = create(&data, &repo, &key).unwrap();
        let sock = TcpListener::bind("127.0.0.1:0").unwrap();
        sock.set_nonblocking(true).unwrap();
        let base = format!("http://{}", sock.local_addr().unwrap());
        let remote = Remote::new(&base, "dedicated", "test", "example").unwrap();
        let mut peer = Peer::default();
        let result = thread::scope(|scope| {
            let task = scope.spawn(|| -> Result<Option<Published>> {
                let review =
                    FirstUpload::review(remote, Folder::open(&repo)?, Zeroizing::new(key.clone()))?;
                assert_eq!(review.target(), format!("{base}/dedicated/siyuan/repo"));
                assert_eq!(review.snapshot(), (snap.id.as_str(), 1, 4));
                match case {
                    "cancel" => return Ok(None),
                    "moved" => fs::rename(&repo, root.path().join("other"))?,
                    "changed" => fs::write(repo.join("refs/latest"), COMPETING)?,
                    _ => (),
                }
                review.publish().map(Some)
            });
            while !task.is_finished() {
                match sock.accept() {
                    Ok((socket, _)) => peer.handle(socket, case, &key),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1))
                    }
                    Err(_) => panic!("loopback unavailable"),
                }
            }
            task.join().unwrap()
        });
        match case {
            "existing" | "after-review" | "stale-lock" | "before-commit" => {
                assert!(matches!(result, Err(crate::Error::Invalid(FIRST_OCCUPIED))));
                assert!(!peer.files.contains_key(LATEST));
                if case != "before-commit" {
                    assert_eq!(peer.writes, 0);
                }
                if case == "stale-lock" {
                    assert!(peer.files.contains_key(LOCK));
                } else {
                    assert_eq!(peer.files[CATALOG], empty_catalog());
                    assert!(!peer.files.contains_key(LOCK));
                }
            }
            "cancel" | "moved" | "changed" => {
                assert_eq!(peer.reads, [LATEST, CATALOG, LOCK]);
                assert_eq!(peer.writes, 0);
                assert!(if case == "cancel" {
                    result.unwrap().is_none()
                } else {
                    result.is_err()
                });
            }
            "weak" | "latest-race" => {
                assert!(result.is_err());
                assert!(!peer.files.contains_key(LOCK) && !peer.files.contains_key(CATALOG));
                if case == "latest-race" {
                    assert_eq!(peer.files[LATEST], COMPETING);
                } else {
                    assert!(!peer.files.contains_key(LATEST));
                }
            }
            _ => {
                let report = result.unwrap().unwrap();
                assert_eq!(report.latest, snap.id);
                assert_eq!(peer.files[LATEST], snap.id.as_bytes());
                assert_eq!(report.catalog_current, case != "catalog-race");
                assert_eq!(report.lease_released, case != "release-failed");
                if case == "catalog-race" {
                    assert_eq!(peer.files[CATALOG], empty_catalog());
                }
                let index = format!("indexes/{}", snap.id);
                assert_eq!(peer.files[&index], fs::read(repo.join(&index)).unwrap());
                assert_eq!(
                    peer.files
                        .keys()
                        .filter(|k| k.starts_with("objects/"))
                        .count(),
                    2
                );
            }
        }
    }

    #[test]
    fn first_upload_preview_and_conflict_checks_do_not_write() {
        for case in [
            "cancel",
            "existing",
            "after-review",
            "stale-lock",
            "changed",
            "moved",
        ] {
            exercise(case);
        }
    }

    #[test]
    fn first_upload_does_not_overwrite_raced_resources_or_trust_weak_etags() {
        for case in ["before-commit", "weak", "latest-race"] {
            exercise(case);
        }
    }

    #[test]
    fn first_upload_reports_partial_commits_without_retrying_or_removing_the_tip() {
        for case in ["success", "catalog-race", "release-failed"] {
            exercise(case);
        }
    }
}
