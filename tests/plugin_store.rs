use obobsang::{Store, plugins::Package};
use rusqlite::{Connection, params};
use serde_json::json;
use sha2_10::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
};
use tempfile::tempdir;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

const NAME: &str = "demo";
const JS: &str = "throw Error('installation must not execute scripts')";
const MANIFEST: &str = r#"{"name":"demo","version":"1","author":"A","frontends":["desktop"]}"#;
fn archive(prefix: &str, manifest: &str, extras: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    if !prefix.is_empty() {
        zip.add_directory(prefix, opts).unwrap();
    }
    for (name, text) in [("plugin.json", manifest), ("index.js", JS)]
        .into_iter()
        .chain(extras.iter().copied())
    {
        let path = format!("{prefix}{name}");
        if text == "symlink" {
            zip.add_symlink(path, "index.js", opts).unwrap();
        } else {
            zip.start_file(path, opts).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
    }
    zip.finish().unwrap().into_inner()
}
fn open(path: &Path) -> Package {
    Package::open(path).unwrap()
}
fn folder(path: &Path, version: &str) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("plugin.json"),json!({"name":NAME,"version":version,"author":"B","backends":["all"],"kernel":{"path":"ignored"}}).to_string()).unwrap();
    fs::write(path.join("index.js"), "// edition B").unwrap();
}
#[test]
fn archive_manifests_select_exact_root_and_locale() {
    let tmp = tempdir().unwrap();
    let source = tmp.path().join("demo.ZIP");
    let dbpath = tmp.path().join("notes.sqlite");
    let db = Store::open(&dbpath).unwrap();
    for prefix in ["", "demo-x/", "中文/"] {
        let bytes = archive(
            prefix,
            MANIFEST,
            &[
                ("i18n/zh_CN.json", "{\"msg\":1}"),
                ("i18n/en.json", "{}"),
                ("assets/untrusted.html", "<script>"),
                ("outside.exe", "inert"),
            ],
        );
        fs::write(&source, &bytes).unwrap();
        let preview = db.inspect_plugin_package(open(&source)).unwrap();
        assert!(preview.archive && !preview.same && preview.current.is_none());
        assert_eq!(preview.digest, format!("{:x}", Sha256::digest(&bytes)));
        assert_eq!(preview.package.name, NAME);
        assert!(db.plugins().unwrap().is_empty());
        let info = db
            .apply_plugin_package(open(&source), NAME, &preview.digest, None)
            .unwrap();
        assert!(!info.enabled);
        let inspect = Connection::open(&dbpath).unwrap();
        let raw: (String, String) = inspect
            .query_row("SELECT js,i18n FROM plugins", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        assert_eq!(raw, (JS.to_owned(), "{\"msg\":1}".to_owned()));
        assert!(db.inspect_plugin_package(open(&source)).unwrap().same);
        assert!(
            db.apply_plugin_package(
                open(&source),
                NAME,
                &preview.digest,
                Some(&info.storage.token)
            )
            .is_err()
        );
        assert!(db.install_plugin(&source).is_err());
        db.remove_plugin(NAME).unwrap();
        assert_eq!(fs::read(&source).unwrap(), bytes);
    }
}

#[test]
fn replace_code_preserves_data_revokes_grants_and_is_reversible() {
    let tmp = tempdir().unwrap();
    let source = tmp.path().join("demo.zip");
    let dir = tmp.path().join("update");
    let dbpath = tmp.path().join("notes.sqlite");
    fs::write(&source, archive("demo/", MANIFEST, &[])).unwrap();
    folder(&dir, "2");
    let db = Store::open(&dbpath).unwrap();
    let first = db.install_plugin(&source).unwrap();
    db.set_plugin_at(NAME, true, &first.storage.token).unwrap();
    let inspect = Connection::open(&dbpath).unwrap();
    let data = r#"{"b":12,"1":3,"a":"汉字"}"#;
    let raw = json!({"data.json":data}).to_string();
    inspect
        .execute(
            "UPDATE plugin_storage SET files=?,keys=1,bytes=?",
            params![raw, 9 + data.len()],
        )
        .unwrap();
    let stored = || {
        inspect
            .query_row("SELECT files FROM plugin_storage", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap()
    };
    let preview = db.inspect_plugin_package(open(&dir)).unwrap();
    assert!(!preview.archive && preview.kernel && !preview.same);
    let old = preview.current.unwrap();
    assert!(old.enabled);
    let token = &old.storage.token;
    let apply = || db.apply_plugin_package(open(&dir), NAME, &preview.digest, Some(token));
    assert!(
        db.apply_plugin_package(open(&dir), "other", &preview.digest, Some(token))
            .is_err()
    );
    assert!(
        db.apply_plugin_package(
            open(&dir),
            NAME,
            &preview.digest,
            Some(&first.storage.token)
        )
        .is_err()
    );
    folder(&dir, "3");
    assert!(apply().is_err());
    folder(&dir, "2");
    // A failure late in the swap must bring back the original storage and
    // enabled state along with its original generation.
    inspect.execute_batch("CREATE TRIGGER fail_swap BEFORE INSERT ON plugin_previous BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    assert!(apply().is_err());
    let after = db.plugins().unwrap().pop().unwrap();
    assert_eq!(after.storage.token, *token);
    assert!(after.enabled && after.previous.is_none());
    assert_eq!(stored(), raw);
    inspect.execute_batch("DROP TRIGGER fail_swap").unwrap();
    let new = apply().unwrap();
    assert_eq!(new.version, "2");
    assert!(!new.enabled);
    assert_eq!(new.previous.unwrap().version, "1");
    assert_ne!(new.storage.token, *token);
    assert_eq!(stored(), raw);
    assert!(apply().is_err());
    assert!(db.rollback_plugin_at(NAME, token).is_err());
    assert!(db.remove_plugin_at(NAME, token).is_err());
    assert!(db.set_plugin_at(NAME, true, token).is_err());
    assert!(db.clear_plugin_data(NAME, token).is_err());
    drop(db);
    let db = Store::open(&dbpath).unwrap();
    let current = db.plugins().unwrap().pop().unwrap();
    assert_eq!(current.previous.unwrap().author, "A");
    let back = db.rollback_plugin_at(NAME, &current.storage.token).unwrap();
    assert!(!back.enabled);
    assert_eq!(back.version, "1");
    assert_eq!(back.previous.unwrap().version, "2");
    assert_eq!(stored(), raw);
    db.clear_plugin_data(NAME, &back.storage.token).unwrap();
    let token = db.plugins().unwrap().pop().unwrap().storage.token;
    let next = db.rollback_plugin_at(NAME, &token).unwrap();
    assert_eq!(next.version, "2");
    assert_eq!(stored(), "{}");
    db.remove_plugin_at(NAME, &next.storage.token).unwrap();
    for table in ["plugins", "plugin_previous", "plugin_storage"] {
        assert_eq!(
            inspect
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, usize>(0))
                .unwrap(),
            0
        );
    }
    assert!(db.install_plugin(&source).unwrap().previous.is_none());
}
#[test]
fn malformed_or_incompatible_files_leave_no_partial_install() {
    let tmp = tempdir().unwrap();
    let source = tmp.path().join("demo.zip");
    let db = Store::open(":memory:").unwrap();
    let reject = |raw: &[u8]| {
        fs::write(&source, raw).unwrap();
        assert!(db.install_plugin(&source).is_err());
        assert!(db.plugins().unwrap().is_empty());
    };
    for (key, body) in [
        ("../a", "x"),
        ("/abs", "x"),
        ("x\\a", "x"),
        ("x//y", "x"),
        ("x/./y", "x"),
        ("ignored", "symlink"),
        ("INDEX.js", "x"),
        ("widget.json", "{}"),
        ("i18n/en.json", "[]"),
        ("i18n/zh-CN.json", "symlink"),
    ] {
        reject(&archive("", MANIFEST, &[(key, body)]));
    }
    reject(&archive("", MANIFEST, &[("A", "a"), ("a/b", "b")]));
    reject(&archive("", MANIFEST, &[("x/y", "y"), ("x", "x")]));
    reject(&archive("", "null", &[]));
    reject(&archive(
        "",
        "{\"name\":\"demo\",\"version\":\"2\",\"frontends\":[\"mobile\"]}",
        &[],
    ));
    reject(&archive(
        "",
        "{\"name\":\"demo\",\"version\":\"2\",\"backends\":[\"docker\"]}",
        &[],
    ));
    reject(&archive(
        "",
        MANIFEST,
        &[("i18n/en.json", &"x".repeat(1024 * 1024 + 1))],
    ));
    let mut raw = archive("", MANIFEST, &[("discard.txt", "corrupt-me")]);
    let at = raw.windows(10).position(|s| s == b"corrupt-me").unwrap();
    raw[at] ^= 1;
    reject(&raw);
    reject(&raw[..raw.len() - 1]);
    reject(&[]);
    let mut bomb = ZipWriter::new(Cursor::new(vec![]));
    for (key, value) in [
        ("plugin.json", MANIFEST),
        ("index.js", JS),
        ("ignored", &"0".repeat(3 * 1024 * 1024)),
    ] {
        bomb.start_file(
            key,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
        bomb.write_all(value.as_bytes()).unwrap();
    }
    reject(&bomb.finish().unwrap().into_inner());
    #[cfg(unix)]
    {
        fs::write(&source, archive("", MANIFEST, &[])).unwrap();
        let link = tmp.path().join("link.zip");
        std::os::unix::fs::symlink(&source, &link).unwrap();
        assert!(db.install_plugin(&link).is_err());
    }
}

#[test]
fn corrupted_backup_is_never_activated() {
    let tmp = tempdir().unwrap();
    let dbpath = tmp.path().join("notes.sqlite");
    let db = Store::open(&dbpath).unwrap();
    folder(tmp.path(), "1");
    let first = db.install_plugin(tmp.path()).unwrap();
    folder(tmp.path(), "2");
    let digest = db.inspect_plugin_package(open(tmp.path())).unwrap().digest;
    let second = db
        .apply_plugin_package(open(tmp.path()), NAME, &digest, Some(&first.storage.token))
        .unwrap();
    let conn = Connection::open(&dbpath).unwrap();
    conn.execute("UPDATE plugin_previous SET js='// corruption'", [])
        .unwrap();
    assert!(db.rollback_plugin_at(NAME, &second.storage.token).is_err());
    let current = db.plugins().unwrap().pop().unwrap();
    assert_eq!(current.storage.token, second.storage.token);
    assert_eq!(current.version, "2");
}
