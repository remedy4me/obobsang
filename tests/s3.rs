//! No credentials or endpoints from the environment.
use obobsang::repository::s3::Remote;
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    thread,
};

fn remote(endpoint: &str, bucket: &str, path_style: bool) -> obobsang::Result<Remote> {
    Remote::new(
        endpoint,
        "region-1",
        bucket,
        path_style,
        "synthetic-key",
        "synthetic-secret",
        None,
    )
}

#[test]
fn endpoint_bucket_region_and_credentials_are_restricted() {
    let dns = "https://s3.example.invalid";
    assert!(remote(dns, "test-bucket", false).is_ok());
    assert!(remote(dns, "test.bucket", true).is_ok());
    assert!(remote("http://127.0.0.1:9999/store/", "test-bucket", true).is_ok());
    assert!(remote("http://[::1]:9999", "test-bucket", true).is_ok());
    assert!(remote("http://127.0.0.1:5000", "test-bucket", false).is_err());
    assert!(remote(dns, "test.bucket", false).is_err());
    for bad in [
        "http://localhost",
        "http://192.0.2.1",
        "http://s3.example.invalid",
        "file:///tmp",
        "https://a@host",
        "https://bucket/../bad",
        "https://bucket/%2e",
        "https://bucket/\\foo",
        "https://bucket/?query",
        "https://bucket/dir#fragment",
        "https://bucket//path",
        "https://bucket/path with space",
    ] {
        assert!(remote(bad, "test-bucket", true).is_err());
    }
    for bad in [
        "ab",
        "bucket/dir",
        "bucket..invalid",
        "-bucket",
        "bucket-",
        "UPPER",
        "192.0.2.1",
        "a b",
    ] {
        assert!(remote(dns, bad, true).is_err());
    }
    for (region, access, secret, token) in [
        ("", "id", "key", None),
        ("reg/1", "id", "key", None),
        ("region", "", "key", None),
        ("region", "id", "", None),
        ("region", "id", "key", Some("unsafe\nheader")),
    ] {
        assert!(Remote::new(dns, region, "test-bucket", true, access, secret, token).is_err());
    }
}

fn request(stream: &TcpStream) -> String {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut signed = false;
    loop {
        let mut header = String::new();
        assert!(reader.read_line(&mut header).unwrap() > 0);
        if header == "\r\n" {
            break;
        }
        signed |= header
            .to_lowercase()
            .starts_with("authorization: aws4-hmac-sha256 ");
    }
    assert!(signed);
    line
}

#[test]
fn missing_bucket_is_not_an_empty_snapshot() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/store", server.local_addr().unwrap());
    let worker = thread::spawn(move || {
        for path in [
            "repo/refs/latest",
            "?max-keys=1000&prefix=repo%2Frefs%2Flatest",
        ] {
            let (mut stream, _) = server.accept().unwrap();
            assert_eq!(
                request(&stream),
                format!("GET /store/test-bucket/{path} HTTP/1.1\r\n")
            );
            stream
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
        }
    });
    let error = remote(&endpoint, "test-bucket", true)
        .unwrap()
        .head()
        .unwrap_err()
        .to_string();
    assert!(!error.contains(&endpoint) && !error.contains("synthetic"));
    worker.join().unwrap();
}
