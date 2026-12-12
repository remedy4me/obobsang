#![cfg(target_os = "linux")]

use obobsang::encrypted_notebook::{decrypt, encrypt};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};
use tempfile::{TempDir, tempdir};
use uuid::Uuid;

const BOOK: &str = "20261210083000-book001";
const DOC: &str = "20261210083100-doc0001";
const CHILD: &str = "20261210083200-doc0002";
const AV: &str = "20261210083300-aview01";
const GLOBAL: &str = ".siyuan/data-crypto-backup.json";
const LOCAL: &str = ".siyuan/notebook-crypto-backup.json";
const CONF: &str = ".siyuan/conf.json";
const MESSAGE: &str = "测试内容只在临时目录中生成";

fn write(path: impl AsRef<Path>, data: impl AsRef<[u8]>) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

fn json_file(p: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}

struct Fixture {
    tmp: TempDir,
    input: PathBuf,
    locked: PathBuf,
    password: String,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempdir().unwrap();
        let input = tmp.path().join("input");
        let locked = tmp.path().join("locked");
        let book = input.join(BOOK);
        write(book.join(CONF),json!({"name":"测试笔记本","icon":"1f4da","encrypted":false,"boxCrypt":null,
            "sort":3,"sortMode":15,"docCreateTarget":{"type":"root"},"docCreateTemplatePath":"/not-copied"}).to_string());
        write(
            book.join(".siyuan/sort.json"),
            json!({DOC:1,CHILD:2}).to_string(),
        );
        for (doc, folder) in [(DOC, book.clone()), (CHILD, book.join(DOC))] {
            write(folder.join(format!("{doc}.sy")),json!({"Type":"NodeDocument","ID":doc,"Spec":"2",
            "Properties":{"id":doc,"type":"doc","title":MESSAGE},"Children":[{"Type":"NodeParagraph",
            "Children":[{"Type":"NodeText","Data":MESSAGE}]}]}).to_string());
        }
        write(
            input.join(format!("storage/av/{AV}.json")),
            json!({"id":AV,"name":MESSAGE,
            "spec":3,"views":[],"keyValues":[]})
            .to_string(),
        );
        write(input.join("storage/av/relations.msgpack"), [0x80]);
        write(input.join("storage/av/blocks.msgpack"), [0x80]);
        write(book.join("assets/opaque.bin"), vec![42u8; (1 << 20) + 27]);
        write(book.join("assets/empty.bin"), []);
        Self {
            tmp,
            input,
            locked,
            password: Uuid::new_v4().to_string(),
        }
    }
    fn lock(&self) {
        let report = encrypt(&self.input, &self.locked, &self.password).unwrap();
        assert_eq!(
            (report.documents, report.assets, report.av_files),
            (2, 2, 3)
        );
        assert!(report.encrypted);
        assert!(!report.authenticated_inventory);
    }

    fn rejected(&self, password: &str) {
        let out = self.tmp.path().join("no-output");
        assert!(decrypt(&self.locked.join(BOOK), &out, password, None).is_err());
        assert!(!out.exists());
        assert!(fs::read_dir(self.tmp.path()).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".obobsang-")
        }));
    }
}

#[test]
fn authenticated_copy_preserves_nested_documents_av_and_chunks() {
    let f = Fixture::new();
    f.lock();
    let book = f.locked.join(BOOK);
    let conf = json_file(book.join(CONF));
    assert_eq!(conf["encrypted"], true);
    assert_eq!(conf["boxCrypt"], json_file(book.join(LOCAL)));
    assert_eq!(conf["icon"], "");
    assert!(conf.get("docCreateTarget").is_none());
    assert!(!conf.to_string().contains(&f.password));
    let out = f.tmp.path().join("clear");
    let report = decrypt(&book, &out, &f.password, None).unwrap();
    assert_eq!(
        (report.documents, report.assets, report.av_files),
        (2, 2, 3)
    );
    assert!(!report.encrypted);
    let clear = out.join(BOOK);
    let conf = json_file(clear.join(CONF));
    assert_eq!(conf["encrypted"], false);
    assert!(conf["boxCrypt"].is_null());
    assert!(!out.join(GLOBAL).exists() && !clear.join(LOCAL).exists());
    assert_eq!(conf["icon"], "1f4da");
    assert_eq!(conf["sort"], 3);
    assert_eq!(conf["docCreateTarget"]["type"], "root");
    assert_eq!(conf["docCreateTemplatePath"], "");
    for path in [
        format!("{DOC}.sy"),
        format!("{DOC}/{CHILD}.sy"),
        "assets/opaque.bin".into(),
        "assets/empty.bin".into(),
        format!("storage/av/{AV}.json"),
        "storage/av/blocks.msgpack".into(),
        "storage/av/relations.msgpack".into(),
    ] {
        let cipher = fs::read(book.join(&path)).unwrap();
        assert!(cipher.starts_with(if path.starts_with("assets/") {
            b"SYAE"
        } else {
            b"SENC"
        }));
        assert!(
            !cipher
                .windows(MESSAGE.len())
                .any(|w| w == MESSAGE.as_bytes())
        );
        let relative = if path.starts_with("storage/") {
            PathBuf::from(path)
        } else {
            Path::new(BOOK).join(path)
        };
        let file = out.join(&relative);
        assert_eq!(
            fs::read(&file).unwrap(),
            fs::read(f.input.join(&relative)).unwrap()
        );
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
    assert_eq!(out.metadata().unwrap().permissions().mode() & 0o077, 0);
    assert!(decrypt(&book, &out, &f.password, None).is_err());
    assert!(encrypt(&f.input, &f.locked, &f.password).is_err());
}

#[test]
fn wrong_password_changed_payloads_and_incomplete_frames_never_publish() {
    let f = Fixture::new();
    f.lock();
    f.rejected(&Uuid::new_v4().to_string());
    let book = f.locked.join(BOOK);
    let doc = book.join(format!("{DOC}.sy"));
    let asset = book.join("assets/opaque.bin");
    for (path, offset) in [
        (&doc, 19usize),
        (&asset, 10),
        (&asset, 1 << 20),
        (&book.join(format!("storage/av/{AV}.json")), 23),
    ] {
        let mut data = fs::read(path).unwrap();
        data[offset] ^= 1;
        write(path, &data);
        f.rejected(&f.password);
        data[offset] ^= 1;
        write(path, &data);
    }
    let frames = fs::read(&asset).unwrap();
    write(&asset, &frames[..frames.len() - 1]);
    f.rejected(&f.password);
    write(&asset, &frames);
    let other = book.join(format!("{DOC}/{CHILD}.sy"));
    fs::copy(&doc, other).unwrap();
    f.rejected(&f.password);
}

#[test]
fn refuse_malformed_backups_keys_and_staging_inside_source() {
    let f = Fixture::new();
    f.lock();
    let book = f.locked.join(BOOK);
    let key = f.locked.join(GLOBAL);
    let mut native = json_file(&key);
    let legit = fs::read(&key).unwrap();
    native["kdfParams"]["memory"] = json!(u32::MAX);
    write(&key, native.to_string());
    f.rejected(&f.password);
    let text = std::str::from_utf8(&legit).unwrap();
    write(&key, text.replacen('{', "{\"enabled\":false,", 1));
    f.rejected(&f.password);
    write(&key, &legit);
    assert!(decrypt(&book, &book.join("unsafe"), &f.password, None).is_err());
    assert!(decrypt(&book, &f.locked.join("unsafe"), &f.password, None).is_err());
    let original = json_file(book.join(CONF));
    let mut damaged = original.clone();
    let payload = damaged["boxCrypt"]["metadata"].as_str().unwrap();
    let mut modified = payload.to_owned();
    modified.replace_range(28..29, if &payload[28..29] == "A" { "B" } else { "A" });
    damaged["boxCrypt"]["metadata"] = json!(modified);
    write(book.join(CONF), damaged.to_string());
    write(book.join(LOCAL), damaged["boxCrypt"].to_string());
    f.rejected(&f.password);
    write(book.join(CONF), original.to_string());
    let mut second = original["boxCrypt"].clone();
    second["wrapNonce"] = json!("AA==");
    write(book.join(LOCAL), second.to_string());
    f.rejected(&f.password);
}

#[test]
fn reject_symbolic_and_hard_links_ambiguous_roots_and_files() {
    let f = Fixture::new();
    let link = f.input.join(BOOK).join("assets/link");
    let outside = f.tmp.path().join("outside");
    write(&outside, "outside");
    let reject = || {
        assert!(encrypt(&f.input, &f.locked, &f.password).is_err());
        assert!(!f.locked.exists());
        assert_eq!(fs::read_to_string(&outside).unwrap(), "outside");
    };
    symlink(&outside, &link).unwrap();
    reject();
    fs::remove_file(&link).unwrap();
    fs::hard_link(&outside, &link).unwrap();
    reject();
    fs::remove_file(&link).unwrap();
    let link = f.tmp.path().join("alias");
    symlink(&f.input, &link).unwrap();
    assert!(encrypt(&link, &f.locked, &f.password).is_err());
    assert!(encrypt(&f.input, &link.join("unsafe"), &f.password).is_err());
    write(
        f.input.join("20261210083102-book002/.siyuan/conf.json"),
        "{}",
    );
    reject();
}

#[test]
fn old_plain_notebook_uses_native_defaults_without_accepting_malformed_flags() {
    let f = Fixture::new();
    let path = f.input.join(BOOK).join(CONF);
    for invalid in [
        json!({"encrypted": null}),
        json!({"encrypted": true}),
        json!({"encrypted": 0}),
        json!({"Encrypted": false}),
        json!({"boxCrypt": {}}),
        json!({"sortMode":"15"}),
        json!({"icon":null}),
    ] {
        let mut data = invalid;
        data["name"] = json!("Legacy");
        write(&path, data.to_string());
        assert!(encrypt(&f.input, &f.locked, &f.password).is_err());
        assert!(!f.locked.exists());
    }
    let original = json!({"name":"Legacy","closed":false});
    write(&path, original.to_string());
    f.lock();
    assert_eq!(json_file(&path), original);
    let output = f.tmp.path().join("visible");
    decrypt(&f.locked.join(BOOK), &output, &f.password, None).unwrap();
    let saved = json_file(output.join(BOOK).join(CONF));
    assert_eq!(saved["sort"], 0);
    assert_eq!(saved["sortMode"], 15);
    assert_eq!(saved["icon"], "");
    assert_eq!(saved["encrypted"], false);
    assert_eq!(saved["name"], "Legacy");
}
