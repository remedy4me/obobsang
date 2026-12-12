//! All repositories here are disposable test data. Keys use the Go raw-key path.
use aes_gcm::{
    Aes256Gcm, KeyInit,
    aead::{Aead, AeadCore, OsRng},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use obobsang::repository::{create, restore};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};
use tempfile::tempdir;

fn digest(data: impl AsRef<[u8]>) -> String {
    use std::fmt::Write;
    let mut id = String::with_capacity(40);
    for b in Sha1::digest(data) {
        write!(&mut id, "{b:02x}").unwrap();
    }
    id
}

fn secret() -> String {
    STANDARD.encode([42; 32])
}

fn object(repo: &Path, id: &str) -> PathBuf {
    repo.join("objects").join(&id[..2]).join(&id[2..])
}

fn read_index(repo: &Path) -> (PathBuf, Value) {
    let id = fs::read_to_string(repo.join("refs/latest")).unwrap();
    let path = repo.join("indexes").join(id);
    let index = zstd::decode_all(fs::File::open(&path).unwrap()).unwrap();
    (path, serde_json::from_slice(&index).unwrap())
}

fn write_index(path: &Path, value: &Value) {
    let packed = zstd::encode_all(value.to_string().as_bytes(), 3).unwrap();
    fs::write(path, packed).unwrap();
}

fn sample(root: &Path) -> PathBuf {
    let data = root.join("data");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("a"), b"first").unwrap();
    fs::write(data.join("b"), b"second").unwrap();
    let repo = root.join("repo");
    create(&data, &repo, &secret()).unwrap();
    repo
}

fn assert_rejected(repo: &Path, output: &Path, password: &str) {
    assert!(restore(repo, output, password).is_err());
    assert!(!output.try_exists().unwrap());
    assert!(
        !fs::read_dir(output.parent().unwrap())
            .unwrap()
            .any(|entry| {
                entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".obobsang-")
            })
    );
}

#[test]
fn round_trip_preserves_milliseconds_and_shares_duplicate_chunks_including_empty() {
    let root = tempdir().unwrap();
    let data = root.path().join("data");
    let repo = root.path().join("repo");
    let out = root.path().join("out");
    fs::create_dir_all(data.join("资料")).unwrap();
    let files = [
        ("资料/空文件", b"".as_slice()),
        ("empty", b""),
        ("资料/a", b"content"),
        ("b", b"content"),
    ];
    let mtime = UNIX_EPOCH + Duration::from_millis(1_700_000_000_123);
    for (name, bytes) in files {
        fs::write(data.join(name), bytes).unwrap();
        fs::File::options()
            .write(true)
            .open(data.join(name))
            .unwrap()
            .set_modified(mtime)
            .unwrap();
    }
    let created = create(&data, &repo, &secret()).unwrap();
    assert_eq!((created.files, created.bytes), (4, 14));
    let count: usize = fs::read_dir(repo.join("objects"))
        .unwrap()
        .map(|dir| fs::read_dir(dir.unwrap().path()).unwrap().count())
        .sum();
    assert_eq!(count, 6); // Four file descriptors, two distinct chunks.
    let empty = object(&repo, "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    assert_eq!(fs::metadata(empty).unwrap().len(), 28);
    let restored = restore(&repo, &out, &format!(" \u{200B}{}\u{feff}\n", secret())).unwrap();
    assert_eq!(restored.id, created.id);
    assert_eq!((restored.files, restored.bytes), (4, 14));
    for (name, bytes) in files {
        assert_eq!(fs::read(out.join(name)).unwrap(), bytes);
        assert_eq!(
            fs::metadata(out.join(name)).unwrap().modified().unwrap(),
            mtime
        );
    }
}

#[test]
fn wrong_key_and_damaged_objects_never_publish_even_partial_data() {
    let root = tempdir().unwrap();
    let repo = sample(root.path());
    let out = root.path().join("out");
    assert_rejected(&repo, &out, &STANDARD.encode([43; 32]));
    assert_rejected(&repo, &out, " \u{a0}\u{200b} ");
    let (_, index) = read_index(&repo);
    let descriptor = object(&repo, index["files"][1].as_str().unwrap());
    let chunk = object(&repo, &digest(b"second"));
    for path in [descriptor, chunk] {
        let original = fs::read(&path).unwrap();
        let mut damaged = original.clone();
        *damaged.last_mut().unwrap() ^= 1;
        fs::write(&path, damaged).unwrap();
        assert_rejected(&repo, &out, &secret());
        fs::write(&path, &original[..27]).unwrap();
        assert_rejected(&repo, &out, &secret());
        fs::write(&path, original).unwrap();
    }
    // An otherwise valid encrypted chunk must also match its content hash.
    let first = object(&repo, &digest(b"first"));
    let second = object(&repo, &digest(b"second"));
    fs::copy(first, second).unwrap();
    assert_rejected(&repo, &out, &secret());
}

#[test]
fn malformed_refs_and_inconsistent_indexes_are_rejected() {
    let root = tempdir().unwrap();
    let repo = sample(root.path());
    let out = root.path().join("out");
    let (path, index) = read_index(&repo);
    for (key, value) in [
        ("id", json!("0".repeat(40))),
        ("count", json!(1)),
        ("size", json!(3)),
        ("size", json!(100)),
        ("aesKeyVerifyVal", json!("invalid")),
        ("files", json!([index["files"][0], index["files"][0]])),
        ("files", json!(["../other", index["files"][0]])),
    ] {
        let mut changed = index.clone();
        changed[key] = value;
        write_index(&path, &changed);
        assert_rejected(&repo, &out, &secret());
    }
    write_index(&path, &index);
    let latest = repo.join("refs/latest");
    for id in ["../outside".to_owned(), "0".repeat(41), "z".repeat(40)] {
        fs::write(&latest, id).unwrap();
        assert_rejected(&repo, &out, &secret());
    }
}

#[test]
fn never_write_into_the_source_or_replace_existing_entries() {
    let root = tempdir().unwrap();
    let repo = sample(root.path());
    let data = root.path().join("data");
    let existing = root.path().join("existing");
    fs::create_dir(&existing).unwrap();
    let destination = root.path().join("file");
    fs::write(&destination, b"keep").unwrap();
    for target in [&destination, &existing, &data, &repo] {
        assert!(create(&data, target, &secret()).is_err());
        assert!(restore(&repo, target, &secret()).is_err());
    }
    assert!(create(&data, &data.join("nested"), &secret()).is_err());
    assert!(restore(&repo, &repo.join("objects/out"), &secret()).is_err());
    assert_eq!(fs::read(destination).unwrap(), b"keep");
    assert_eq!(fs::read_dir(existing).unwrap().count(), 0);
    assert_eq!(fs::read_dir(data).unwrap().count(), 2);
    assert!(!repo.join("objects/out").exists());
}

// Make an authenticated descriptor in the legacy path+seconds format so tests
// exercise restore-time path validation independently of create-time checks.
fn legacy_path(repo: &Path, path: &str) {
    let (index_path, mut index) = read_index(repo);
    let updated = 1_700_000_000_123_i64;
    let id = digest(format!("{path}{}", updated / 1000));
    let entry = json!({
        "id":id,"path":path,"updated":updated,"size":5,
        "chunks":[digest(b"first")]
    });
    let cipher = Aes256Gcm::new_from_slice(&[42; 32]).unwrap();
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let plain = zstd::encode_all(entry.to_string().as_bytes(), 3).unwrap();
    let mut bytes = nonce.to_vec();
    bytes.extend(cipher.encrypt(&nonce, plain.as_slice()).unwrap());
    let descriptor = object(repo, &id);
    fs::create_dir_all(descriptor.parent().unwrap()).unwrap();
    fs::write(descriptor, bytes).unwrap();
    index["files"] = json!([id]);
    index["count"] = json!(1);
    index["size"] = json!(5);
    index.as_object_mut().unwrap().remove("aesKeyVerifyVal");
    write_index(&index_path, &index);
}

#[test]
fn legacy_entries_require_a_confined_workspace_relative_path() {
    let root = tempdir().unwrap();
    let repo = sample(root.path());
    let out = root.path().join("out");
    for name in [
        "no-leading-slash",
        "/../outside",
        "/dir/../bad",
        "/a//b",
        "/./bad",
        "/bad\\path",
        "/bad:name",
        "/",
    ] {
        legacy_path(&repo, name);
        assert_rejected(&repo, &out, &secret());
        assert!(!root.path().join("outside").exists());
    }
    legacy_path(&repo, "/assets/test.txt");
    assert_rejected(&repo, &out, &STANDARD.encode([43; 32]));
    restore(&repo, &out, &secret()).unwrap();
    assert_eq!(fs::read(out.join("assets/test.txt")).unwrap(), b"first");
}

#[cfg(unix)]
#[test]
fn linked_source_entries_and_relocated_repository_objects_are_rejected() {
    use std::os::unix::fs::symlink;
    let root = tempdir().unwrap();
    let repo = sample(root.path());
    let out = root.path().join("out");
    let data = root.path().join("data");
    symlink(data.join("a"), data.join("alias")).unwrap();
    assert!(create(&data, &out, &secret()).is_err());
    assert!(!out.exists());
    let alias = root.path().join("alias");
    symlink(&repo, &alias).unwrap();
    assert_rejected(&alias, &out, &secret());
    assert!(restore(&repo, &alias.join("inside"), &secret()).is_err());
    let object = object(&repo, &digest(b"second"));
    let relocated = root.path().join("relocated");
    fs::rename(&object, &relocated).unwrap();
    symlink(&relocated, &object).unwrap();
    assert_rejected(&repo, &out, &secret());
    fs::remove_file(&object).unwrap();
    fs::rename(&relocated, &object).unwrap();
    let bucket = object.parent().unwrap();
    fs::rename(bucket, &relocated).unwrap();
    symlink(&relocated, bucket).unwrap();
    assert_rejected(&repo, &out, &secret());
}

#[cfg(unix)]
#[test]
fn encrypted_and_restored_directories_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempdir().unwrap();
    let repo = sample(root.path());
    let out = root.path().join("out");
    restore(&repo, &out, &secret()).unwrap();
    for path in [&repo, &out] {
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn pre_epoch_timestamps_round_down_like_go_unix_milli() {
    let root = tempdir().unwrap();
    let data = root.path().join("data");
    let repo = root.path().join("repo");
    let out = root.path().join("out");
    fs::create_dir(&data).unwrap();
    let time = UNIX_EPOCH - Duration::from_micros(123_456);
    fs::File::create(data.join("early"))
        .unwrap()
        .set_modified(time)
        .unwrap();
    assert_eq!(
        fs::metadata(data.join("early"))
            .unwrap()
            .modified()
            .unwrap(),
        time
    );
    create(&data, &repo, &secret()).unwrap();
    restore(&repo, &out, &secret()).unwrap();
    assert_eq!(
        fs::metadata(out.join("early")).unwrap().modified().unwrap(),
        UNIX_EPOCH - Duration::from_millis(124)
    );
}
