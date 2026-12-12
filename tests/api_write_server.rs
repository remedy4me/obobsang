#![cfg(feature = "server")]

use obobsang::Store;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};
const CLI: &str = env!("CARGO_BIN_EXE_obobsang-cli");
const SET: &str = "/api/attr/setBlockAttrs";
const DOC: &str = "20261129000000-samples";

struct Server {
    child: Child,
    addr: String,
    auth: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    fn start(path: &Path, mode: &str) -> Self {
        let token = uuid::Uuid::new_v4().to_string();
        let mut child = Command::new(CLI)
            .arg(mode)
            .arg(path)
            .arg("0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "{token}").unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let addr = line.trim().strip_prefix("http://").unwrap().to_string();
        assert!(addr.starts_with("127.0.0.1:"));
        Self {
            child,
            addr,
            auth: format!("Authorization: Token {token}\r\n"),
        }
    }
    fn post(&self, path: &str, host: &str, headers: &str, body: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(&self.addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        write!(stream,"POST {path} HTTP/1.1\r\nHost: {host}\r\n{headers}Connection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        let (head, data) = reply.split_once("\r\n\r\n").unwrap();
        let status = head
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u16>()
            .unwrap();
        if status == 200 {
            assert!(head.contains("no-store"))
        }
        (status, data.to_owned())
    }
    fn call(&self, path: &str, body: Value) -> Value {
        let (status, data) = self.post(path, &self.addr, &self.auth, &body.to_string());
        assert_eq!(status, 200);
        serde_json::from_str(&data).unwrap()
    }
}

fn setup(path: &Path) -> Store {
    let mut db = Store::open(path).unwrap();
    db.import(1,vec![json!({"ID":DOC,"Type":"NodeDocument","Spec":"2","Properties":{"id":DOC,"title":"Test"},"Children":[]}).to_string()]).unwrap();
    db
}

#[test]
fn default_is_read_only_and_explicit_writes_require_one_token_and_exact_host() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("profile.sqlite");
    let store = setup(&path);
    let body = json!({"id":DOC,"attrs":{"memo":"new"}}).to_string();
    let ro = Server::start(&path, "serve");
    for path in obobsang::api::write::ROUTES {
        assert_eq!(ro.post(path, &ro.addr, &ro.auth, &body).0, 403, "{path}");
    }
    assert_eq!(
        ro.call("/api/attr/batchGetBlockAttrs", json!({"ids":[DOC]}))["data"][DOC]["title"],
        "Test"
    );
    let service = Server::start(&path, "serve-write");
    let h = &service.addr;
    let a = &service.auth;
    for (host, headers, data, expected) in [
        (h.as_str(), "".to_owned(), body.clone(), 401),
        (
            h,
            "Authorization: Token invalid\r\n".to_owned(),
            body.clone(),
            401,
        ),
        (h, a.repeat(2), body.clone(), 401),
        (
            h,
            format!("{a}Origin: https://example.org\r\n"),
            body.clone(),
            403,
        ),
        ("localhost", a.clone(), body.clone(), 403),
        (
            h,
            format!("{a}Content-Encoding: gzip\r\n"),
            body.clone(),
            400,
        ),
        (h, a.clone(), r#"{"id":"bad","id":"second"}"#.into(), 400),
        (h, a.clone(), " ".repeat(65537), 413),
    ] {
        let (status, error) = service.post(SET, host, &headers, &data);
        assert_eq!(status, expected, "{error}");
        assert!(!error.contains(a));
    }
    assert_eq!(service.post(&format!("{SET}?extra=1"), h, a, &body).0, 400);
    assert_eq!(
        service.call("/api/file/putFile", json!({"path":"test"}))["code"],
        -1
    );
    assert_eq!(store.get(1).unwrap().revision, 1);
    assert_eq!(
        service.call(SET, json!({"id":DOC,"attrs":{"memo":"ok"}}))["code"],
        0
    );
    for server in [&service, &ro] {
        assert_eq!(
            server.call("/api/attr/getBlockAttrs", json!({"id":DOC}))["data"]["memo"],
            "ok"
        );
    }
}

#[test]
fn two_writers_allow_exactly_one_revision_guarded_update() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.sqlite");
    let db = setup(&path);
    let servers = [
        Server::start(&path, "serve-write"),
        Server::start(&path, "serve-write"),
    ];
    let barrier = std::sync::Barrier::new(2);
    let results = std::thread::scope(|scope| {
        let tasks = servers
            .iter()
            .enumerate()
            .map(|(i, server)| {
                let wait = &barrier;
                scope.spawn(move || {
                    wait.wait();
                    server.call(
                        SET,
                        json!({"id":DOC,"attrs":{"memo":format!("writer {i}")},"ifRevision":1}),
                    )
                })
            })
            .collect::<Vec<_>>();
        tasks
            .into_iter()
            .map(|task| task.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(
        results.iter().filter(|result| result["code"] == 0).count(),
        1,
        "{results:?}"
    );
    assert_eq!(db.history(1).unwrap().len(), 1);
    assert_eq!(db.get(1).unwrap().revision, 2);
    let winner = results.iter().position(|r| r["code"] == 0).unwrap();
    assert_eq!(
        servers[0].call("/api/attr/getBlockAttrs", json!({"id":DOC}))["data"]["memo"],
        format!("writer {winner}")
    );
}

#[test]
fn short_token_refused_before_opening_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("missing.sqlite");
    let mut process = Command::new(CLI)
        .arg("serve-write")
        .arg(&db)
        .arg("0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(process.stdin.take().unwrap(), "short-token").unwrap();
    let result = process.wait_with_output().unwrap();
    assert!(!result.status.success() && result.stdout.is_empty() && !db.exists());
    let error = String::from_utf8(result.stderr).unwrap();
    assert!(error.contains("令牌") && !error.contains("short-token"));
}

#[test]
fn block_api_requires_write_mode_and_serializes_revision_guarded_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.sqlite");
    let db = setup(&path);
    let reader = Server::start(&path, "serve");
    let servers = [
        Server::start(&path, "serve-write"),
        Server::start(&path, "serve-write"),
    ];
    let append = "/api/block/appendBlock";
    let create = json!({"parentID":DOC,"dataType":"markdown","data":"初始","ifRevision":1});
    assert_eq!(
        reader
            .post(append, &reader.addr, &reader.auth, &create.to_string())
            .0,
        403
    );
    assert_eq!(
        servers[0]
            .post(append, &servers[0].addr, "", &create.to_string())
            .0,
        401
    );
    assert_eq!(db.get(1).unwrap().revision, 1);
    let created = servers[0].call(append, create);
    let id = created["data"][0]["doOperations"][0]["id"]
        .as_str()
        .unwrap();
    let barrier = std::sync::Barrier::new(2);
    let responses = std::thread::scope(|scope| {
        let tasks=servers.iter().enumerate().map(|(i,s)|{
            let wait=&barrier;
            scope.spawn(move || {
                wait.wait();
                s.call("/api/block/updateBlock",json!({"id":id,"dataType":"markdown","data":format!("提交{i}"),"ifRevision":2}))
            })
        }).collect::<Vec<_>>();
        tasks
            .into_iter()
            .map(|task| task.join().unwrap())
            .collect::<Vec<_>>()
    });
    let winner = responses.iter().position(|r| r["code"] == 0).unwrap();
    assert_eq!(responses[1 - winner]["code"], -1);
    assert_eq!(db.history(1).unwrap().len(), 2);
    assert_eq!(db.get(1).unwrap().revision, 3);
    let html = reader.call("/api/block/getBlockDOM", json!({"id":id}));
    assert!(
        html["data"]["dom"]
            .as_str()
            .unwrap()
            .contains(&format!("提交{winner}"))
    );
}
