//! File association is review-only until the caller confirms the exact source.
use obobsang::{Draft, Result, Store, launch::Launch};
use serde_json::{Value, json};
use std::{ffi::OsString, fs, path::Path};
use tempfile::tempdir;

const LINK: &str = "siyuan://blocks/20261212012345-abcdef0?focus=1#x";
const DOC: &str = "20261212012345-abcdef0";
const BLOCK: &str = "20261212012345-abcdef1";

fn args(values: &[&str]) -> Result<Launch> {
    Launch::from_args(values.iter().map(OsString::from))
}

fn file(path: &Path) -> Launch {
    Launch::from_args([path.as_os_str().to_owned()]).unwrap()
}

fn review(launch: &mut Launch, db: &Store) -> Value {
    let view = serde_json::to_value(launch.preview(db).unwrap().unwrap()).unwrap();
    assert!(!token(&view).is_empty());
    view
}

fn token(view: &Value) -> &str {
    view["token"].as_str().unwrap()
}

fn sy(body: &str) -> String {
    let root = json!({"Type":"NodeDocument","Spec":"2","ID":DOC,
        "Properties":{"id":DOC,"title":"原件 &amp; 测试","custom-original":"keep"},
        "Children":[{"Type":"NodeParagraph","ID":BLOCK,"Children":[{"Type":"NodeText","Data":body}]}]});
    format!(
        "\u{feff}{}\r\n",
        serde_json::to_string_pretty(&root).unwrap()
    )
}

#[test]
fn startup_distinguishes_empty_open_block_links_and_ambiguous_targets() {
    let db = Store::open(":memory:").unwrap();
    for values in [&[][..], &["--open"]] {
        let launch = args(values).unwrap();
        assert_eq!(launch.link(), None);
        assert!(launch.preview(&db).unwrap().is_none());
    }
    for values in [&[LINK][..], &["--open", LINK]] {
        let launch = args(values).unwrap();
        assert_eq!(launch.link(), Some(LINK));
        assert!(launch.preview(&db).unwrap().is_none());
    }
    let dir = tempdir().unwrap();
    let path = dir.path().join("real.md");
    fs::write(&path, "content").unwrap();
    let name = path.to_str().unwrap();
    for bad in [
        vec!["relative.md"],
        vec!["--open", "./file.sy"],
        vec!["--open", "--open"],
        vec!["https://example.org/a.txt"],
        vec!["--open", "data:text/plain,a"],
        vec!["--other", name],
        vec![name, name],
        vec![LINK, name],
        vec!["--open", LINK, name],
        vec!["file://server/share/file.md"],
        vec!["file:relative.txt"],
        vec!["file:///tmp/example.md?q=1"],
        vec!["file:///tmp/example.md#section"],
        vec!["file:///tmp/incomplete%2.md"],
        vec!["file:///tmp/zero%00.txt"],
        vec!["file:///tmp/line%0Afeed.txt"],
        vec!["file:///tmp/invalid%FF.sy"],
    ] {
        assert!(args(&bad).is_err(), "{bad:?}");
    }
    assert!(db.tree(1).unwrap().is_empty());
}

#[test]
fn canceling_a_review_never_creates_a_note_or_changes_the_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("中文 笔记.markdown");
    let raw = "\u{feff}# 标题\r\n\r\n**尚未导入**\r\n";
    fs::write(&path, raw).unwrap();
    let db = Store::open(":memory:").unwrap();
    {
        let mut launch = args(&["--open", path.to_str().unwrap()]).unwrap();
        assert!(launch.link().is_none());
        let v = review(&mut launch, &db);
        assert_eq!(v["path"], path.to_str().unwrap());
        assert_eq!(v["name"], "中文 笔记.markdown");
        assert_eq!(v["title"], "中文 笔记");
        assert_eq!(v["kind"], "markdown");
        assert_eq!(v["bytes"], raw.len());
        assert_eq!(v["truncated"], false);
        assert!(v["preview"].as_str().unwrap().contains("尚未导入"));
        assert_eq!(v.get("existing"), Some(&Value::Null));
    }
    assert!(db.tree(1).unwrap().is_empty());
    assert_eq!(fs::read_to_string(&path).unwrap(), raw);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn local_uri_decodes_utf8_once_and_keeps_literal_plus_and_percent() {
    let dir = tempdir().unwrap();
    let name = "测试 +#%20.MD";
    let path = dir.path().join(name);
    let raw = "\u{feff}# 新标题\r\n\r\n**本地导入**";
    fs::write(&path, raw).unwrap();
    let uri = format!(
        "file://{}/%E6%B5%8B%E8%AF%95%20+%23%2520.MD",
        dir.path().display()
    );
    let mut launch = args(&["--open", &uri]).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.add_book("目的地").unwrap();
    let v = review(&mut launch, &db);
    assert_eq!(v["name"], name);
    assert_eq!(v["kind"], "markdown");
    let id = launch.import(&mut db, book, token(&v)).unwrap();
    let note = db.get(id).unwrap();
    assert_eq!(note.book, book);
    assert_eq!(note.title, "测试 +#%20");
    assert_eq!(
        db.document(id, note.revision).unwrap()["Children"][0]["Type"],
        "NodeHeading"
    );
    assert!(db.tree(1).unwrap().is_empty());
    assert!(launch.import(&mut db, book, token(&v)).is_err());
    assert_eq!(db.tree(book).unwrap().len(), 1);
    assert_eq!(fs::read_to_string(&path).unwrap(), raw);
}

#[test]
fn stale_same_length_content_wrong_tokens_and_replay_are_rejected() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("input.txt");
    let mut db = Store::open(":memory:").unwrap();
    fs::write(&path, "# before").unwrap();
    let mut launch = file(&path);
    let v = review(&mut launch, &db);
    assert_eq!(v["kind"], "text");
    let other = dir.path().join("same-content.txt");
    fs::write(&other, "# before").unwrap();
    assert!(file(&other).import(&mut db, 1, token(&v)).is_err());
    assert!(launch.import(&mut db, 1, "not-a-token").is_err());
    assert!(db.tree(1).unwrap().is_empty());
    let mut launch = file(&path);
    let v = review(&mut launch, &db);
    fs::write(&path, "# second").unwrap();
    assert!(launch.import(&mut db, 1, token(&v)).is_err());
    assert!(db.tree(1).unwrap().is_empty());
    assert_eq!(fs::read_to_string(&path).unwrap(), "# second");
    let mut launch = file(&path);
    let current = review(&mut launch, &db);
    let id = launch.import(&mut db, 1, token(&current)).unwrap();
    let note = db.get(id).unwrap();
    assert_eq!(note.body, "# second");
    assert_eq!(
        db.document(id, note.revision).unwrap()["Children"][0]["Type"],
        "NodeParagraph"
    );
    assert!(launch.preview(&db).unwrap().is_none());
    assert!(launch.import(&mut db, 1, token(&current)).is_err());
    assert_eq!(db.tree(1).unwrap().len(), 1);
}

#[test]
fn native_identity_detects_source_and_local_changes_without_overwriting() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(format!("{DOC}.sy"));
    let raw = sy("同步前");
    fs::write(&path, &raw).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let mut launch = file(&path);
    let v = review(&mut launch, &db);
    assert_eq!(v["kind"], "sy");
    assert_eq!(v["title"], "原件 & 测试");
    assert!(v["preview"].as_str().unwrap().contains("同步前"));
    assert!(v["existing"].is_null());
    let id = launch.import(&mut db, 1, token(&v)).unwrap();
    assert_eq!(db.original(id).unwrap(), raw);
    assert_eq!(db.resolve_block(id, BLOCK).unwrap(), Some(id));
    assert_eq!(db.launch_target(LINK).unwrap().id, id);
    let mut duplicate = file(&path);
    let same = review(&mut duplicate, &db);
    assert_eq!(same["existing"]["id"], id);
    assert_eq!(same["existing"]["title"], "原件 & 测试");
    assert_eq!(same["existing"]["same"], true);
    assert_eq!(same["existing"]["trash"], false);
    assert!(duplicate.import(&mut db, 1, token(&same)).is_err());
    // Identical visible text is insufficient: a changed source property
    // must be reported even when title and body are still equal.
    fs::write(&path, raw.replace("keep", "changed")).unwrap();
    assert_eq!(review(&mut file(&path), &db)["existing"]["same"], false);
    fs::write(&path, sy("源已变化")).unwrap();
    let changed = review(&mut file(&path), &db);
    assert_eq!(changed["existing"]["same"], false);
    assert_eq!(db.get(id).unwrap().body, "同步前");
    fs::write(&path, &raw).unwrap();
    let revision = db
        .save(
            id,
            1,
            Draft {
                title: "本地校对".into(),
                body: "本地内容".into(),
            },
        )
        .unwrap();
    let local = review(&mut file(&path), &db);
    assert_eq!(local["existing"]["same"], false);
    assert_eq!(local["existing"]["title"], "本地校对");
    db.trash(id, revision, true).unwrap();
    let mut launch = file(&path);
    let trash = review(&mut launch, &db);
    assert_eq!(trash["existing"]["id"], id);
    assert_eq!(trash["existing"]["trash"], true);
    assert!(launch.import(&mut db, 1, token(&trash)).is_err());
    assert!(db.get(id).unwrap().trash);
    assert_eq!(db.get(id).unwrap().body, "本地内容");
    assert_eq!(db.original(id).unwrap(), raw);
    assert_eq!(fs::read_to_string(path).unwrap(), raw);
}

#[test]
fn utf8_preview_is_bounded_but_import_preserves_the_complete_text() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("长笔记.txt");
    let raw = format!("开头{}结尾", "数据😀".repeat(32000));
    fs::write(&path, &raw).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let mut launch = file(&path);
    let v = review(&mut launch, &db);
    assert_eq!(v["truncated"], true);
    let preview = v["preview"].as_str().unwrap();
    assert!(preview.starts_with("开头") && preview.len() < raw.len());
    assert_eq!(v["bytes"], raw.len());
    let id = launch.import(&mut db, 1, token(&v)).unwrap();
    assert_eq!(db.get(id).unwrap().body, raw);
}

fn reject(path: &Path, db: &Store) {
    if let Ok(launch) = Launch::from_args([path.as_os_str().to_owned()]) {
        assert!(launch.preview(db).is_err(), "unexpected review: {path:?}");
    }
}

#[test]
fn invalid_files_are_never_importable() {
    let dir = tempdir().unwrap();
    let db = Store::open(":memory:").unwrap();
    for (name, bytes) in [
        ("binary.txt", &[0xff, 0xfe][..]),
        ("nul.md", b"bad\0text"),
        ("corrupt.sy", b"{oops"),
        (
            "wrong.sy",
            br#"{"Type":"NodeDocument","ID":"x","Spec":"99","Children":[]}"#,
        ),
        ("double.md.exe", b"not markdown"),
        ("unknown", b"no extension"),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, bytes).unwrap();
        reject(&path, &db);
    }
    reject(&dir.path().join("missing.md"), &db);
    let folder = dir.path().join("folder.md");
    fs::create_dir(&folder).unwrap();
    reject(&folder, &db);
    for (name, mib) in [("large.txt", 8), ("large.md", 8), ("large.sy", 32)] {
        let path = dir.path().join(name);
        fs::File::create(&path)
            .unwrap()
            .set_len(mib * 1024 * 1024 + 1)
            .unwrap();
        reject(&path, &db);
    }
    assert!(db.tree(1).unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn nonregular_sources_and_symlinks_including_replacement_after_review_are_rejected() {
    use std::os::unix::{fs::symlink, net::UnixListener};
    let dir = tempdir().unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let socket = dir.path().join("socket.md");
    let _listener = UnixListener::bind(&socket).unwrap();
    reject(&socket, &db);
    let original = dir.path().join("a.md");
    let alias = dir.path().join("alias.md");
    fs::write(&original, "plain").unwrap();
    symlink(&original, &alias).unwrap();
    reject(&alias, &db);
    let mut launch = file(&original);
    let v = review(&mut launch, &db);
    let moved = dir.path().join("moved.md");
    fs::rename(&original, &moved).unwrap();
    symlink(&moved, &original).unwrap();
    assert!(launch.import(&mut db, 1, token(&v)).is_err());
    assert!(db.tree(1).unwrap().is_empty());
    assert_eq!(fs::read_to_string(moved).unwrap(), "plain");
}

#[test]
fn reopening_a_locally_created_export_does_not_duplicate_a_native_id() {
    let dir = tempdir().unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let id = db
        .create(
            1,
            Draft {
                title: "本地文档".into(),
                body: "内容".into(),
            },
        )
        .unwrap();
    let root = db.document(id, 1).unwrap();
    let native = root["ID"].as_str().unwrap();
    let out = dir.path().join("current");
    db.export_current(1, &out).unwrap();
    let folder = fs::read_dir(&out).unwrap().next().unwrap().unwrap().path();
    let path = folder.join(format!("{native}.sy"));
    let raw = fs::read(&path).unwrap();
    let mut launch = file(&path);
    let v = review(&mut launch, &db);
    assert_eq!(v["existing"]["id"], id);
    assert_eq!(v["existing"]["title"], "本地文档");
    assert_eq!(v["existing"]["trash"], false);
    let second = db.add_book("另一个笔记本").unwrap();
    assert!(launch.import(&mut db, second, token(&v)).is_err());
    assert_eq!(db.tree(1).unwrap().len(), 1);
    assert!(db.tree(second).unwrap().is_empty());
    assert_eq!(db.document(id, 1).unwrap(), root);
    assert_eq!(fs::read(path).unwrap(), raw);
}

#[test]
fn a_native_id_claimed_after_review_is_not_imported_twice() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(format!("{DOC}.sy"));
    fs::write(&path, sy("incoming")).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let mut launch = file(&path);
    let v = review(&mut launch, &db);
    assert!(v["existing"].is_null());
    let other = db.add_book("other").unwrap();
    let id = db
        .import(other, vec![sy("claimed by another window")])
        .unwrap()[0];
    assert!(launch.import(&mut db, 1, token(&v)).is_err());
    assert_eq!(db.get(id).unwrap().body, "claimed by another window");
    assert!(db.tree(1).unwrap().is_empty());
    assert_eq!(fs::read_to_string(path).unwrap(), sy("incoming"));
}

#[test]
fn ambiguous_native_ids_in_a_legacy_database_cannot_pick_a_target() {
    let dir = tempdir().unwrap();
    let profile = dir.path().join("profile.sqlite");
    let mut db = Store::open(&profile).unwrap();
    let id = db
        .create(
            1,
            Draft {
                title: "draft".into(),
                body: "body".into(),
            },
        )
        .unwrap();
    let doc = db.document(id, 1).unwrap();
    let native = doc["ID"].as_str().unwrap();
    let path = dir.path().join(format!("{native}.sy"));
    fs::write(&path, doc.to_string()).unwrap();
    // Earlier versions permitted a second copy of a local export because
    // the original draft has no source_id. Recreate that persisted state.
    rusqlite::Connection::open(&profile)
        .unwrap()
        .execute(
            "INSERT INTO notes(book,title,body,source_id,source) VALUES(1,'draft','body',?,?)",
            (native, doc.to_string()),
        )
        .unwrap();
    let mut launch = file(&path);
    assert!(launch.preview(&db).is_err());
    let external = Store::open(":memory:").unwrap();
    let view = review(&mut launch, &external);
    assert!(launch.import(&mut db, 1, token(&view)).is_err());
    assert_eq!(db.tree(1).unwrap().len(), 2);
}
