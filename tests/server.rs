#![cfg(feature = "server")]

use obobsang::Store;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn request(addr: &str, host: &str, headers: &str, body: &str) -> String {
    let mut socket = TcpStream::connect(addr).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(socket,"POST /api/notebook/lsNotebooks HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n{body}",body.len()).unwrap();
    let mut answer = String::new();
    socket.read_to_string(&mut answer).unwrap();
    answer
}

#[test]
fn authenticated_loopback_matches_cli_and_tracks_live_notes() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("notes.sqlite");
    let writer = Store::open(&db).unwrap();
    let cli = env!("CARGO_BIN_EXE_obobsang-cli");
    let token = uuid::Uuid::new_v4().to_string();
    let mut server = Server(
        Command::new(cli)
            .arg("serve")
            .arg(&db)
            .arg("0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    writeln!(server.0.stdin.take().unwrap(), "{token}").unwrap();
    let mut line = String::new();
    BufReader::new(server.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let addr = line.trim().strip_prefix("http://").unwrap();
    assert!(addr.starts_with("127.0.0.1:"));
    let auth = format!("Authorization: Token {token}\r\n");
    for (host, headers, status) in [
        (addr, String::new(), "401"),
        (addr, "Authorization: Token wrong\r\n".into(), "401"),
        ("invalid.example", auth.clone(), "403"),
        (
            addr,
            format!("{auth}Origin: https://example.org\r\n"),
            "403",
        ),
        (addr, auth.repeat(2), "401"),
    ] {
        let reply = request(addr, host, &headers, "{}");
        assert!(reply.starts_with(&format!("HTTP/1.1 {status}")));
        assert!(!reply.contains("notebooks") && !reply.contains(&token));
    }
    assert!(request(addr, addr, &auth, "[").starts_with("HTTP/1.1 400"));
    writer.add_book("新建的本").unwrap();
    let response = request(addr, addr, &auth, "{}");
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("HTTP/1.1 200") && head.contains("no-store"));
    assert!(body.contains("新建的本"));
    let payload: Value = serde_json::from_str(body).unwrap();
    let result = Command::new(cli)
        .arg("query")
        .arg(&db)
        .arg("/api/notebook/lsNotebooks")
        .output()
        .unwrap();
    assert!(result.status.success());
    assert_eq!(
        payload,
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    );
}
