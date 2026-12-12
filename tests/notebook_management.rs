use obobsang::{Draft, Error, Store};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::tempdir;

const CONF: &str = "box/.siyuan/conf.json";
const ORIGINAL: &str = "{\n  \"name\":\"原本\", \"sort\":41, \"closed\":false, \"encrypted\":false, \"custom\":{\"a\":[1.234567890123456789,true]}\n}\n";
const NOTE: &str =
    r#"{"ID":"doc","Type":"NodeDocument","Spec":"2","Properties":{"title":"原文"},"Children":[]}"#;

fn seed(root: &Path, config: &str) {
    fs::create_dir_all(root.join("box/.siyuan")).unwrap();
    fs::write(root.join(CONF), config).unwrap();
    fs::write(root.join("box/doc.sy"), NOTE).unwrap();
}

fn name(db: &Store, id: i64) -> String {
    db.books()
        .unwrap()
        .into_iter()
        .find(|b| b.id == id)
        .unwrap()
        .name
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn folder(root: &Path, label: &str) -> PathBuf {
    fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|dir| {
            let conf = dir.join(".siyuan/conf.json");
            conf.is_file() && read(&conf)["name"] == label
        })
        .unwrap()
}

#[test]
fn workspace_changes_survive_restart_and_round_trip_without_changing_the_snapshot() {
    let tmp = tempdir().unwrap();
    let path = |s: &str| tmp.path().join(s);
    seed(&path("source"), ORIGINAL);
    let mut db = Store::open(path("db")).unwrap();
    let report = db.import_workspace(&path("source")).unwrap();
    let original = report.books[0];
    let added = db.add_workspace_book(report.workspace, "  新本  ").unwrap();
    assert_eq!(name(&db, added), "新本");
    assert!(
        db.books()
            .unwrap()
            .iter()
            .any(|b| b.id == added && b.workspace == Some(report.workspace))
    );
    db.export_current(added, &path("initial")).unwrap();
    let new_dir = folder(&path("initial"), "新本");
    assert_eq!(read(&new_dir.join(".siyuan/conf.json"))["sort"], 42);
    let key = new_dir.file_name().unwrap();
    assert_eq!(key.to_str().unwrap().len(), 22);
    let note = db.tree(original).unwrap()[0].id;
    db.move_note(note, 1, None, added).unwrap();
    let plain = db
        .create(
            added,
            Draft {
                title: "普通笔记".into(),
                body: "新正文".into(),
            },
        )
        .unwrap();
    db.rename_book(original, "原本", "已归档").unwrap();
    db.rename_book(added, "新本", "  新名称  ").unwrap();
    drop(db);

    let db = Store::open(path("db")).unwrap();
    assert_eq!(name(&db, original), "已归档");
    assert_eq!(name(&db, added), "新名称");
    assert_eq!(db.get(note).unwrap().book, added);
    assert_eq!(db.get(plain).unwrap().revision, 1);
    db.export_current(original, &path("current")).unwrap();
    assert_eq!(
        fs::read_to_string(path("current").join(CONF)).unwrap(),
        ORIGINAL.replace("原本", "已归档")
    );
    let current = folder(&path("current"), "新名称");
    assert_eq!(current.file_name().unwrap(), key);
    assert_eq!(read(&current.join("doc.sy"))["ID"], "doc");
    assert!(!path("current/box/doc.sy").exists());
    let mut reopened = Store::open(":memory:").unwrap();
    let roundtrip = reopened.import_workspace(&path("current")).unwrap();
    assert_eq!((roundtrip.books.len(), roundtrip.notes), (2, 2));
    let destination = roundtrip
        .books
        .into_iter()
        .find(|&id| name(&reopened, id) == "新名称")
        .unwrap();
    let entries = reopened.tree(destination).unwrap();
    assert_eq!(entries.len(), 2);
    let plain = entries.iter().find(|e| e.title == "普通笔记").unwrap();
    assert!(reopened.get(plain.id).unwrap().body.contains("新正文"));

    db.export_snapshot(added, &path("snapshot")).unwrap();
    for root in [path("snapshot"), path("source")] {
        assert_eq!(fs::read(root.join(CONF)).unwrap(), ORIGINAL.as_bytes());
        assert_eq!(fs::read(root.join("box/doc.sy")).unwrap(), NOTE.as_bytes());
        assert!(!root.join(key).exists());
    }
}

#[test]
fn single_notebook_copy_and_local_book_are_separate_from_other_imports() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    seed(root, ORIGINAL);
    let mut db = Store::open(":memory:").unwrap();
    fs::create_dir_all(root.join("single/box/.siyuan")).unwrap();
    fs::write(root.join("single").join(CONF), ORIGINAL).unwrap();
    let first = db.import_workspace(&root.join("single/box")).unwrap();
    let second = db.import_workspace(&root.join("box")).unwrap();
    let local = db.add_book("本地").unwrap();
    db.export_current(local, &root.join("local-before"))
        .unwrap();
    let local_dir = folder(&root.join("local-before"), "本地");
    db.rename_book(local, "本地", "本地改名").unwrap();
    db.export_current(local, &root.join("local-after")).unwrap();
    assert_eq!(
        folder(&root.join("local-after"), "本地改名").file_name(),
        local_dir.file_name()
    );
    let added = db
        .add_workspace_book(first.workspace, "单本副本新建")
        .unwrap();
    let doc = db.tree(second.books[0]).unwrap()[0].id;
    assert!(db.move_note(doc, 1, None, added).is_err());
    assert_eq!(db.get(doc).unwrap().book, second.books[0]);
    let alias = name(&db, second.books[0]);
    assert_ne!(alias, "原本");
    db.rename_book(second.books[0], &alias, "另一个副本")
        .unwrap();
    db.export_current(added, &root.join("first")).unwrap();
    db.export_current(second.books[0], &root.join("second"))
        .unwrap();
    assert_eq!(
        fs::read(root.join("first").join(CONF)).unwrap(),
        ORIGINAL.as_bytes()
    );
    assert_eq!(read(&root.join("second").join(CONF))["name"], "另一个副本");
    let new = folder(&root.join("first"), "单本副本新建");
    assert!(!root.join("second").join(new.file_name().unwrap()).exists());
    assert_eq!(fs::read(root.join(CONF)).unwrap(), ORIGINAL.as_bytes());
}

#[test]
fn two_connections_reject_duplicate_names_and_stale_renames() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    seed(root, ORIGINAL);
    let mut db = Store::open(root.join("db")).unwrap();
    let report = db.import_workspace(root).unwrap();
    let book = report.books[0];
    let other = Store::open(root.join("db")).unwrap();
    let expected = name(&other, book);
    db.rename_book(book, "原本", "原本").unwrap();
    db.export_current(book, &root.join("noop")).unwrap();
    assert_eq!(
        fs::read(root.join("noop").join(CONF)).unwrap(),
        ORIGINAL.as_bytes()
    );
    let added = db.add_workspace_book(report.workspace, "占用").unwrap();
    assert!(
        other
            .add_workspace_book(report.workspace, " 占用 ")
            .is_err()
    );
    assert!(other.rename_book(book, &expected, "占用").is_err());
    db.rename_book(book, "原本", "版本二").unwrap();
    for proposed in ["版本二", "版本三"] {
        assert!(matches!(
            other.rename_book(book, &expected, proposed),
            Err(Error::Conflict)
        ));
    }
    assert_eq!(name(&other, book), "版本二");
    other.rename_book(book, "版本二", "版本三").unwrap();
    assert_eq!(name(&db, book), "版本三");
    let count = db.books().unwrap().len();
    for bad in ["  ", "两\n行", "坏\0名", &"文".repeat(513)] {
        assert!(db.add_workspace_book(report.workspace, bad).is_err());
        assert!(db.rename_book(added, "占用", bad).is_err());
    }
    assert!(db.add_workspace_book(-1, "无效工作空间").is_err());
    assert!(db.rename_book(-1, "原本", "无效笔记本").is_err());
    assert_eq!(db.books().unwrap().len(), count);
    assert_eq!(name(&db, added), "占用");
    let limit = "文".repeat(512);
    db.rename_book(added, "占用", &limit).unwrap();
    assert_eq!(name(&other, added), limit);
    db.export_current(added, &root.join("after")).unwrap();
    assert_eq!(read(&root.join("after").join(CONF))["name"], "版本三");
}

#[test]
fn unsafe_config_is_not_rewritten_and_does_not_change_the_display_name() {
    for raw in [
        r#"[]"#,
        r#"{"name":42}"#,
        r#"{"name":"旧","na\u006de":"重复"}"#,
    ] {
        let tmp = tempdir().unwrap();
        seed(tmp.path(), raw);
        let mut db = Store::open(":memory:").unwrap();
        let book = db.import_workspace(tmp.path()).unwrap().books[0];
        let before = name(&db, book);
        assert!(db.rename_book(book, &before, "不要覆盖").is_err(), "{raw}");
        assert_eq!(name(&db, book), before);
        let out = tmp.path().join("current");
        db.export_current(book, &out).unwrap();
        assert_eq!(fs::read(out.join(CONF)).unwrap(), raw.as_bytes());
    }
}

const BOX: &str = "20251017081234-abc1234";
const META: &str = ".siyuan/boxDoc.json";

fn notebook_document(
    title: &str,
    rich: bool,
    hidden: bool,
) -> (tempfile::TempDir, Store, i64, i64) {
    let tmp = tempdir().unwrap();
    let folder = tmp.path().join(BOX);
    fs::create_dir_all(folder.join(".siyuan")).unwrap();
    fs::write(folder.join(".siyuan/conf.json"), ORIGINAL).unwrap();
    let meta = json!({"spec":1,"boxDocID":BOX,"unknown":7});
    fs::write(folder.join(META), meta.to_string()).unwrap();
    let mut doc = json!({"ID":BOX,"Type":"NodeDocument","Spec":"7",
        "Properties":{"title":title,"id":BOX,"custom-keep":"原属性"},
        "Children":[{"ID":"20251017081235-abc1235","Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"完整正文"}]}]});
    if hidden {
        doc["Properties"]["custom-hidden"] = json!("true");
    }
    if rich {
        let nodes =
            json!([{"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":title}]);
        doc["DocumentTitle"] = json!({"spec":1,"format":"inline-ast","content":nodes.to_string()});
    }
    fs::write(folder.join(format!("{BOX}.sy")), doc.to_string()).unwrap();
    let mut db = Store::open(tmp.path().join("profile.sqlite")).unwrap();
    let book = db.import_workspace(tmp.path()).unwrap().books[0];
    let note = db.tree(book).unwrap()[0].id;
    (tmp, db, book, note)
}

#[test]
fn matching_notebook_document_gets_one_title_revision_and_keeps_its_body() {
    let (tmp, db, book, note) = notebook_document("原本", false, true);
    let before = db.get(note).unwrap();
    assert!(before.body.contains("完整正文"));
    assert_eq!(
        db.rename_book(book, "原本", "联动改名").unwrap(),
        Some(note)
    );
    assert_eq!(name(&db, book), "联动改名");
    let after = db.get(note).unwrap();
    assert_eq!(after.title, "联动改名");
    assert_eq!(after.body, before.body);
    assert_eq!(after.revision, before.revision + 1);
    let history = db.history(note).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].revision, before.revision);
    assert_eq!(history[0].title, before.title);
    let current = tmp.path().join("current");
    let snapshot = tmp.path().join("snapshot");
    db.export_current(book, &current).unwrap();
    db.export_snapshot(book, &snapshot).unwrap();
    let saved = current.join(BOX);
    let source = tmp.path().join(BOX);
    let file = format!("{BOX}.sy");
    assert_eq!(read(&saved.join(".siyuan/conf.json"))["name"], "联动改名");
    assert_eq!(
        fs::read(saved.join(META)).unwrap(),
        fs::read(source.join(META)).unwrap()
    );
    let doc = read(&saved.join(&file));
    assert_eq!(doc["ID"], BOX);
    assert_eq!(doc["Properties"]["title"], "联动改名");
    assert_eq!(
        doc["Properties"]["custom-sy-notebook-title-source"],
        "document"
    );
    assert_eq!(doc["Properties"]["custom-keep"], "原属性");
    assert_eq!(doc["Children"], read(&source.join(&file))["Children"]);
    for path in [".siyuan/conf.json", META, &file] {
        assert_eq!(
            fs::read(snapshot.join(BOX).join(path)).unwrap(),
            fs::read(source.join(path)).unwrap()
        );
    }
}

#[test]
fn divergent_trashed_or_rich_notebook_document_blocks_partial_rename() {
    for (title, rich, trash, hidden) in [
        ("不同步", false, false, true),
        ("原本", true, false, true),
        ("原本", false, true, true),
        ("原本", false, false, false),
    ] {
        let (tmp, db, book, note) = notebook_document(title, rich, hidden);
        if trash {
            assert!(db.trash(note, 1, true).is_err());
            // A profile written by an older release may already have a
            // notebook document in the trash.
            rusqlite::Connection::open(tmp.path().join("profile.sqlite"))
                .unwrap()
                .execute("UPDATE notes SET trash=1 WHERE id=?", [note])
                .unwrap();
        }
        let before = db.get(note).unwrap();
        assert!(
            db.rename_book(book, "原本", "不可改名").is_err(),
            "{title}, rich={rich}, trash={trash}"
        );
        assert_eq!(name(&db, book), "原本");
        let after = db.get(note).unwrap();
        assert_eq!(after.revision, before.revision);
        assert_eq!(after.title, before.title);
        assert_eq!(after.body, before.body);
        assert_eq!(after.trash, trash);
        assert!(db.history(note).unwrap().is_empty());
        let out = tmp.path().join("current");
        db.export_current(book, &out).unwrap();
        assert_eq!(
            fs::read(out.join(BOX).join(".siyuan/conf.json")).unwrap(),
            ORIGINAL.as_bytes()
        );
    }
}

#[test]
fn config_write_failure_rolls_back_creation_and_rename() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("local.sqlite");
    let input = tmp.path().join("input");
    seed(&input, ORIGINAL);
    let mut db = Store::open(&path).unwrap();
    let report = db.import_workspace(&input).unwrap();
    let book = report.books[0];
    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch(
        "CREATE TRIGGER fail_insert BEFORE INSERT ON resources BEGIN SELECT RAISE(ABORT,'disk error'); END;
         CREATE TRIGGER fail_update BEFORE UPDATE ON resources BEGIN SELECT RAISE(ABORT,'disk error'); END;"
    ).unwrap();
    assert!(db.add_workspace_book(report.workspace, "新本").is_err());
    assert!(db.rename_book(book, "原本", "新名称").is_err());
    assert_eq!(db.books().unwrap().len(), 2);
    assert_eq!(name(&db, book), "原本");
    let out = tmp.path().join("failed");
    db.export_current(book, &out).unwrap();
    assert_eq!(fs::read(out.join(CONF)).unwrap(), ORIGINAL.as_bytes());
    other
        .execute_batch("DROP TRIGGER fail_insert; DROP TRIGGER fail_update;")
        .unwrap();
    let added = db.add_workspace_book(report.workspace, "新本").unwrap();
    db.rename_book(book, "原本", "新名称").unwrap();
    let out = tmp.path().join("retry");
    db.export_current(added, &out).unwrap();
    assert_eq!(
        fs::read_to_string(out.join(CONF)).unwrap(),
        ORIGINAL.replace("原本", "新名称")
    );
}

#[test]
fn rename_replaces_only_the_top_level_token_or_inserts_a_missing_name() {
    for (conf, expected) in [
        ("{}", r#"{"name":"new\"name"}"#),
        (r#"{"extra":1234}"#, r#"{"extra":1234,"name":"new\"name"}"#),
        (
            r#"{"extra":{"name":"旧"},"na\u006de":"旧" }"#,
            r#"{"extra":{"name":"旧"},"na\u006de":"new\"name" }"#,
        ),
    ] {
        let tmp = tempdir().unwrap();
        seed(tmp.path(), conf);
        let mut db = Store::open(":memory:").unwrap();
        let book = db.import_workspace(tmp.path()).unwrap().books[0];
        db.rename_book(book, &name(&db, book), "new\"name").unwrap();
        let out = tmp.path().join("current");
        db.export_current(book, &out).unwrap();
        assert_eq!(fs::read_to_string(out.join(CONF)).unwrap(), expected);
    }
}
