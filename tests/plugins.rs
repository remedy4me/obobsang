use obobsang::Store;
use serde_json::json;
use std::{fs, path::Path};
use tempfile::tempdir;

fn fixture(root: &Path) {
    let manifest = json!({
        "name":"时间线-Timeline", "version":"1.2.3", "author":"author",
        "displayName":{"en":"Timeline","zh_CN":"时间线"},
        "description":{"default":"Local demo","en":"demo"},
        "frontends":["desktop"], "backends":["all"], "enabled":true
    });
    fs::write(root.join("plugin.json"), manifest.to_string()).unwrap();
    fs::write(root.join("index.js"), "/* local fixture */").unwrap();
}

#[test]
fn installed_copies_are_disabled_persistent_and_removable() {
    let tmp = tempdir().unwrap();
    let source = tmp.path().join("selected");
    fs::create_dir(&source).unwrap();
    fixture(&source);
    let db_path = tmp.path().join("store.sqlite");
    let db = Store::open(&db_path).unwrap();
    let info = db.install_plugin(&source).unwrap();
    assert_eq!(info.name, "时间线-Timeline");
    assert_eq!(info.title, "时间线");
    assert_eq!(info.description, "Local demo");
    assert_eq!(info.version, "1.2.3");
    assert_eq!(info.author, "author");
    assert!(!info.enabled);
    db.set_plugin(&info.name, true).unwrap();
    assert!(db.install_plugin(&source).is_err());
    drop(db);
    let db = Store::open(&db_path).unwrap();
    let plugins = db.plugins().unwrap();
    assert_eq!(plugins.len(), 1);
    assert!(plugins[0].enabled);
    db.remove_plugin(&info.name).unwrap();
    assert!(db.plugins().unwrap().is_empty());
    assert!(db.remove_plugin(&info.name).is_err());
    assert!(db.set_plugin(&info.name, true).is_err());
    assert_eq!(
        fs::read_to_string(source.join("index.js")).unwrap(),
        "/* local fixture */"
    );
    assert!(!db.install_plugin(&source).unwrap().enabled);
}

#[test]
fn malformed_packages_leave_no_rows() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let db = Store::open(":memory:").unwrap();
    assert!(db.install_plugin(Path::new("relative/path")).is_err());
    assert!(db.install_plugin(&root.join("..")).is_err());
    fixture(root);
    for bad in [
        "",
        "..",
        "/foo",
        "\\foo",
        "foo..bar",
        " foo",
        "foo.",
        "COM1",
        "nul",
        "a\u{200b}b",
        "a?b",
        &"x".repeat(256),
    ] {
        fs::write(
            root.join("plugin.json"),
            json!({"name":bad,"version":"1"}).to_string(),
        )
        .unwrap();
        assert!(db.install_plugin(root).is_err(), "{bad:?}");
    }
    for raw in [
        "[]",
        "{}",
        "not-json",
        r#"{"name":"plugin","version":3}"#,
        r#"{"name":"plugin","version":"1","displayName":{"en":3}}"#,
        r#"{"name":"plugin","version":" "}"#,
    ] {
        fs::write(root.join("plugin.json"), raw).unwrap();
        assert!(db.install_plugin(root).is_err());
    }
    for file in ["plugin.json", "index.js", "i18n/zh_CN.json"] {
        fixture(root);
        fs::create_dir_all(root.join("i18n")).unwrap();
        fs::File::create(root.join(file))
            .unwrap()
            .set_len(17 * 1024 * 1024)
            .unwrap();
        assert!(db.install_plugin(root).is_err());
    }
    fixture(root);
    fs::write(root.join("i18n/zh_CN.json"), "[]").unwrap();
    assert!(db.install_plugin(root).is_err());
    fs::write(root.join("i18n/zh_CN.json"), "{}").unwrap();
    for content in [b"".as_slice(), b" \n", b"a\0b", &[0xff]] {
        fs::write(root.join("index.js"), content).unwrap();
        assert!(db.install_plugin(root).is_err());
    }
    assert!(db.plugins().unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn refuses_links_and_non_files_even_for_optional_locale() {
    use std::os::unix::fs::symlink;
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let db = Store::open(":memory:").unwrap();
    let good = root.join("source");
    fs::create_dir(&good).unwrap();
    fixture(&good);
    fs::create_dir(good.join("i18n")).unwrap();
    fs::write(good.join("i18n/zh_CN.json"), "{}").unwrap();
    symlink(&good, root.join("linked")).unwrap();
    assert!(db.install_plugin(&root.join("linked")).is_err());
    for (i, path) in ["index.js", "plugin.json", "i18n", "i18n/zh_CN.json"]
        .iter()
        .enumerate()
    {
        let selected = root.join(i.to_string());
        fs::create_dir(&selected).unwrap();
        fixture(&selected);
        let link = selected.join(path);
        if link.exists() {
            fs::rename(&link, selected.join("before")).unwrap();
        }
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(good.join(path), &link).unwrap();
        assert!(db.install_plugin(&selected).is_err(), "{path}");
    }
    let broken = root.join("broken");
    fs::create_dir(&broken).unwrap();
    fixture(&broken);
    symlink(root.join("missing"), broken.join("i18n")).unwrap();
    assert!(db.install_plugin(&broken).is_err());
    fs::create_dir(root.join("index.js")).unwrap();
    fs::copy(good.join("plugin.json"), root.join("plugin.json")).unwrap();
    assert!(db.install_plugin(root).is_err());
    assert!(db.plugins().unwrap().is_empty());
}

#[test]
fn existing_installations_get_independent_storage_once() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("upgrade.sqlite");
    {
        let db = Store::open(&path).unwrap();
        fixture(tmp.path());
        db.install_plugin(tmp.path()).unwrap();
        db.set_plugin("时间线-Timeline", true).unwrap();
    }
    // Simulate the exact plugin schema before private data support.
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "DROP TRIGGER create_plugin_storage;
         DROP TRIGGER invalidate_plugin_storage;
         DROP TABLE plugin_storage;",
    )
    .unwrap();
    drop(conn);
    let db = Store::open(&path).unwrap();
    let info = db.plugins().unwrap().pop().unwrap();
    assert!(info.enabled);
    assert_eq!(info.storage.keys, 0);
    drop(db);
    let db = Store::open(&path).unwrap();
    let again = db.plugins().unwrap().pop().unwrap();
    assert_eq!(info.storage.token, again.storage.token);
    assert!(
        db.prepare_plugin_at(&info.name, None, &again.storage.token)
            .is_ok()
    );
}
