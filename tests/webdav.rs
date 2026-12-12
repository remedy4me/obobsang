//! No external network, system credentials or persistent data.
use base64::{Engine, engine::general_purpose::STANDARD};
use obobsang::repository::{create, webdav::Remote};
use std::{fs, io::ErrorKind, net::TcpListener};
use tempfile::tempdir;
use uuid::Uuid;

fn key() -> String {
    STANDARD.encode([Uuid::new_v4().into_bytes(), Uuid::new_v4().into_bytes()].concat())
}

#[test]
fn origin_and_auth_are_explicit() {
    for ok in [
        "https://dav.example.invalid/用户/示例",
        "http://127.0.0.1:9980/dav/",
        "http://[::1]:9980",
    ] {
        assert!(Remote::new(ok, "备份/笔记 本", "user", "example:only").is_ok());
    }
    for bad in [
        "http://localhost",
        "http://dav.example.invalid",
        "http://192.0.2.1",
        "http://127.0.0.1:0",
        "https://user:pass@dav.example.invalid",
        "https://dav.example.invalid/dav/../",
        "https://dav.example.invalid/dav/%2e",
        "https://dav.example.invalid/dav?query",
        "https://dav.example.invalid/dav#fragment",
        "https://dav.example.invalid/dav\\data",
        "https://dav.example.invalid/dav\n",
        "file:///tmp",
    ] {
        assert!(Remote::new(bad, "allowed", "user", "test").is_err());
    }
    for bad in [
        "",
        ".",
        "..",
        "/absolute",
        "trailing/",
        "a//b",
        "a/../b",
        "a%2fb",
        "a\\b",
        "a?#b",
        "a\n",
        "name.",
        "a/b/c/d/e/f/g/h/i/j/k/l/m",
    ] {
        assert!(Remote::new("http://127.0.0.1", bad, "user", "test").is_err());
    }
    for (name, pass) in [
        ("", "test"),
        ("name", ""),
        ("a:b", "pass"),
        ("name", "p\r\nx:y"),
    ] {
        assert!(Remote::new("http://127.0.0.1", "copy", name, pass).is_err());
    }
}

fn observer() -> (TcpListener, Remote) {
    let sock = TcpListener::bind("127.0.0.1:0").unwrap();
    sock.set_nonblocking(true).unwrap();
    let url = format!("http://{}", sock.local_addr().unwrap());
    let remote = Remote::new(&url, "同步", "test", "example").unwrap();
    (sock, remote)
}

#[test]
fn reject_corrupt_source_and_existing_destination_before_connecting() {
    let root = tempdir().unwrap();
    let data = root.path().join("input");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("keep"), "example").unwrap();
    let repo = root.path().join("repo");
    let secret = key();
    create(&data, &repo, &secret).unwrap();
    let (sock, remote) = observer();
    assert!(remote.pull(&data, &secret).is_err());
    assert_eq!(fs::read(data.join("keep")).unwrap(), b"example");
    assert!(remote.push(&repo, &key(), "empty").is_err());
    let prefix = fs::read_dir(repo.join("objects"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let object = fs::read_dir(prefix)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut bytes = fs::read(&object).unwrap();
    bytes[0] ^= 1;
    fs::write(object, bytes).unwrap();
    assert!(remote.push(&repo, &secret, "empty").is_err());
    assert_eq!(sock.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[cfg(target_os = "linux")]
#[test]
fn reject_indirect_symlinks_for_source_and_destination() {
    use std::os::unix::fs::symlink;
    let root = tempdir().unwrap();
    let real = root.path().join("real");
    let alias = root.path().join("alias");
    let data = real.join("data");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("example"), "example").unwrap();
    let secret = key();
    create(&data, &real.join("repo"), &secret).unwrap();
    symlink(&real, &alias).unwrap();
    let (sock, remote) = observer();
    assert!(remote.push(&alias.join("repo"), &secret, "empty").is_err());
    assert!(remote.pull(&alias.join("data/target"), &secret).is_err());
    assert!(!data.join("target").exists());
    assert_eq!(sock.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn upload_review_reads_only_and_expires_on_source_destination_or_revision_change() {
    use std::io::{BufRead, BufReader, Write};
    let tmp = tempdir().unwrap();
    let data = tmp.path().join("src");
    let origin = tmp.path().join("first");
    let second = tmp.path().join("second");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("memo"), "alpha").unwrap();
    let secret = key();
    let first = create(&data, &origin, &secret).unwrap();
    fs::write(data.join("memo"), "bravo").unwrap();
    create(&data, &second, &secret).unwrap();

    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    let remote = Remote::new(&address, "notes", "test", "example").unwrap();
    let peer = std::thread::spawn(move || {
        for path in ["refs/latest", "indexes-v2.json", "lock-sync"] {
            let (mut socket, _) = server.accept().unwrap();
            let mut reader = BufReader::new(&socket);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with(&format!("GET /notes/siyuan/repo/{path} ")));
            while line != "\r\n" {
                line.clear();
                assert!(reader.read_line(&mut line).unwrap() != 0);
            }
            socket
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
        }
        server
    });
    let review = remote.review_upload(&origin, &secret, "empty").unwrap();
    assert_eq!((review.local, review.files, review.bytes), (first.id, 1, 5));
    assert!(review.remote.latest.is_none());
    let server = peer.join().unwrap();
    server.set_nonblocking(true).unwrap();

    let other = Remote::new(&address, "other", "test", "example").unwrap();
    for (site, source, token) in [
        (&other, &origin, "empty"),
        (&remote, &second, "empty"),
        (&remote, &origin, "replaced"),
    ] {
        let result = site.push_checked(source, &secret, token, &review.confirmation);
        assert!(result.unwrap_err().to_string().contains("预览"));
    }
    assert_eq!(server.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}
