use obobsang::{
    Draft, Store,
    book_state::Change::{self, *},
};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;

fn draft(title: &str) -> Draft {
    Draft {
        title: title.into(),
        body: "searchable text".into(),
    }
}
fn act(db: &Store, book: i64, change: Change) {
    db.change_book(book, &db.book_catalog().unwrap().stamp, change)
        .unwrap();
}
fn read(path: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
fn scope(db: &Store) -> Vec<String> {
    db.book_catalog()
        .unwrap()
        .books
        .into_iter()
        .filter(|b| b.workspace.is_some() && !b.trashed)
        .map(|b| b.name)
        .collect()
}
fn id(db: &Store, name: &str) -> i64 {
    db.book_catalog()
        .unwrap()
        .books
        .into_iter()
        .find(|b| b.name == name)
        .unwrap()
        .id
}

#[test]
#[ignore = "Requires a local SiYuan development kernel and application files"]
fn native_close_open_and_reorder() {
    let tmp = tempdir().unwrap();
    let native = |mode: &str| {
        let dir = tmp.path().join(mode);
        fs::create_dir_all(&dir).unwrap();
        assert!(
            std::process::Command::new("python3")
                .arg("tests/book_state_native.py")
                .arg(&dir)
                .arg(mode)
                .status()
                .unwrap()
                .success()
        );
    };
    native("seed");
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(&tmp.path().join("seed/workspace/data"))
        .unwrap();
    assert_eq!(scope(&db), ["Seed", "Study", "Archive"]);
    let study = id(&db, "Study");
    let seed = id(&db, "Seed");
    assert!(db.tree(study).unwrap().is_empty());
    act(&db, study, Open);
    assert!(db.tree(study).unwrap().iter().any(|n| n.title == "Sun"));
    act(&db, seed, Close);
    act(&db, study, Up);
    act(&db, study, Pin);
    let target = tmp.path().join("verify/workspace");
    fs::create_dir_all(&target).unwrap();
    db.export_current(seed, &target.join("data")).unwrap();
    native("verify");
    let mut reread = Store::open(":memory:").unwrap();
    reread.import_workspace(&target.join("data")).unwrap();
    assert_eq!(scope(&reread), ["Seed", "Study", "Archive"]);
    assert!(
        reread
            .book_catalog()
            .unwrap()
            .books
            .iter()
            .all(|b| !b.closed && !b.pinned)
    );
}

fn write(root: &Path, path: &str, data: impl AsRef<[u8]>) {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, data).unwrap();
}
fn doc(name: &str, link: &str) -> String {
    let children = if link.is_empty() {
        json!([])
    } else {
        json!([{"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":link,"TextMarkTextContent":"ref"}])
    };
    json!({"Type":"NodeDocument","Spec":"2","ID":name,"Properties":{"title":name},"Children":[{"Type":"NodeParagraph","ID":format!("{name}-block"),"Children":children}]}).to_string()
}
const FIRST: &str =
    r#"{ "closed":true, "name":"A","sort":2,"custom":[1.234567890123456789,{"n":1000}] }"#;
const SECOND: &str = r#"{"name":"B","sort":1}"#;
fn fixture(root: &Path) {
    write(root, "a/.siyuan/conf.json", FIRST);
    write(root, "b/.siyuan/conf.json", SECOND);
    write(root, "a/Alpha.sy", doc("Alpha", ""));
    write(root, "b/Beta.sy", doc("Beta", "Alpha-block"));
    write(root, "a/assets/image.png", b"png");
    write(root, "assets/shared.png", b"shared");
}

#[test]
fn closed_keeps_history_attachments_and_doc_trash_and_blocks_stale_window() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("notes.sqlite");
    let db = Store::open(&path).unwrap();
    let mut other = Store::open(&path).unwrap();
    let note = db.create(1, draft("first")).unwrap();
    db.save(note, 1, draft("second")).unwrap();
    let revision = db.attach(note, 2, "test.txt", b"payload").unwrap();
    let asset = db.assets(note).unwrap()[0].id;
    let old = db.create(1, draft("old")).unwrap();
    db.trash(old, 1, true).unwrap();
    let active = db.add_book("Open").unwrap();
    let receiver = db.create(active, draft("another")).unwrap();
    let hist = db.history(note).unwrap().len();
    let stale = other.book_catalog().unwrap().stamp;
    let native = db.book_catalog().unwrap().books[0].folder.clone().unwrap();
    act(&db, 1, Close);
    assert!(other.change_book(1, &stale, Trash).is_err());
    assert!(other.get(note).is_err());
    assert!(other.history(note).unwrap().is_empty());
    assert!(other.save(note, revision, draft("lost")).is_err());
    assert!(other.restore(note, revision, 1).is_err());
    assert!(other.trash(note, revision, true).is_err());
    assert!(other.move_note(receiver, 1, None, 1).is_err());
    assert!(other.create(1, draft("lost")).is_err());
    assert!(other.import(1, vec![doc("extra", "")]).is_err());
    assert!(other.daily(1, "2026-01-03").is_err());
    assert!(other.ensure_notebook_document(1).is_err());
    assert!(other.assets(note).unwrap().is_empty());
    assert!(other.attachment(asset).is_err());
    assert!(other.asset_bytes(asset).is_err());
    assert!(other.rename_book(1, "我的笔记", "changed").is_err());
    let req = json!({"notebook":native});
    assert_eq!(
        other.api("/api/notebook/getNotebookConf", &req)["data"]["conf"]["closed"],
        true
    );
    assert_ne!(other.api("/api/notebook/getNotebookInfo", &req)["code"], 0);
    assert!(other.list(None, true, "", 0).unwrap().is_empty());
    let out = dir.path().join("closed");
    db.export_current(1, &out).unwrap();
    assert_eq!(
        read(out.join(&native).join(".siyuan/conf.json"))["closed"],
        true
    );
    act(&db, 1, Trash);
    assert_ne!(other.api("/api/notebook/getNotebookConf", &req)["code"], 0);
    assert!(db.export_current(1, &dir.path().join("denied")).is_err());
    let backup = dir.path().join("backup.sqlite");
    db.backup(&backup).unwrap();
    let restored = Store::open(&backup).unwrap();
    act(&restored, 1, Restore);
    assert!(restored.get(note).is_err());
    act(&restored, 1, Open);
    assert_eq!(restored.history(note).unwrap().len(), hist);
    assert_eq!(restored.get(note).unwrap().revision, revision);
    assert!(restored.get(old).unwrap().trash);
    assert_eq!(restored.asset_bytes(asset).unwrap(), b"payload");
    assert!(other.get(note).is_err());
    act(&db, 1, Restore);
    act(&db, 1, Open);
    assert_eq!(other.get(note).unwrap().title, "second");
}

#[test]
fn activity_scopes_indexes_links_and_reader_without_reindexing() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("data.sqlite");
    let root = tmp.path().join("src");
    fixture(&root);
    let mut db = Store::open(&path).unwrap();
    db.import_workspace(&root).unwrap();
    let reader = Store::read_only(&path).unwrap();
    let a = id(&db, "A");
    let b = id(&db, "B");
    let beta = db.tree(b).unwrap()[0].id;
    for event in [Open, Trash, Restore, Close] {
        act(&db, a, event);
        let visible = matches!(event, Open | Restore);
        for store in [&db, &reader] {
            assert_eq!(
                store.resolve_block(beta, "Alpha-block").unwrap().is_some(),
                visible
            );
            assert_eq!(
                store.list(None, false, "Alpha", 0).unwrap().len(),
                visible as usize
            );
            assert_eq!(
                !store
                    .search(None, "Alpha", "", "", None)
                    .unwrap()
                    .hits
                    .is_empty(),
                visible
            );
            assert_eq!(
                store.global_graph(b, true).unwrap().nodes.len(),
                1 + visible as usize
            );
            assert_eq!(store.graph(beta).unwrap().total, visible as usize);
            assert_eq!(store.links(beta).unwrap().len(), visible as usize);
            assert_eq!(store.tree(a).unwrap().len(), visible as usize);
        }
    }
    assert!(db.import(b, vec![doc("Alpha", "")]).is_err());
    let conf = root.join("a/.siyuan/conf.json");
    assert_eq!(fs::read_to_string(conf).unwrap(), FIRST);
}

#[test]
fn raw_configs_order_current_and_snapshot_are_distinct() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("src");
    fixture(&root);
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(&root).unwrap();
    let a = id(&db, "A");
    let b = id(&db, "B");
    assert_eq!(scope(&db), ["B", "A"]);
    act(&db, a, Up);
    act(&db, a, Open);
    act(&db, b, Pin);
    assert_eq!(db.books().unwrap()[0].id, b);
    let asset = db
        .resources(a)
        .unwrap()
        .into_iter()
        .find(|r| r.path == "a/assets/image.png")
        .unwrap()
        .id;
    act(&db, a, Close);
    assert!(db.asset_bytes(asset).is_err());
    let out = tmp.path().join("closed");
    db.export_current(b, &out).unwrap();
    assert_eq!(
        fs::read_to_string(out.join("a/.siyuan/conf.json")).unwrap(),
        FIRST.replace("\"sort\":2", "\"sort\":1")
    );
    assert_eq!(
        read(out.join("b/.siyuan/conf.json")),
        json!({"name":"B","sort":2})
    );
    assert!(out.join("a/Alpha.sy").is_file());
    assert!(out.join("a/assets/image.png").is_file());
    let mut reread = Store::open(":memory:").unwrap();
    reread.import_workspace(&out).unwrap();
    assert_eq!(scope(&reread), ["A", "B"]);
    assert!(
        reread
            .book_catalog()
            .unwrap()
            .books
            .iter()
            .all(|entry| !entry.pinned)
    );
    act(&db, a, Trash);
    let out = tmp.path().join("active");
    db.export_current(b, &out).unwrap();
    assert!(!out.join("a").exists());
    assert!(out.join("b/Beta.sy").is_file());
    assert!(out.join("assets/shared.png").is_file());
    let src = tmp.path().join("snapshot");
    db.export_snapshot(b, &src).unwrap();
    for file in [
        "a/.siyuan/conf.json",
        "b/.siyuan/conf.json",
        "a/Alpha.sy",
        "b/Beta.sy",
        "a/assets/image.png",
    ] {
        assert_eq!(
            fs::read(root.join(file)).unwrap(),
            fs::read(src.join(file)).unwrap()
        );
    }
}

#[test]
fn legacy_v6_reader_uses_temporary_flags_and_upgrades_once() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("src");
    fixture(&root);
    let path = tmp.path().join("legacy.sqlite");
    let mut db = Store::open(&path).unwrap();
    db.import_workspace(&root).unwrap();
    let a = id(&db, "A");
    drop(db);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("DROP TABLE book_flags").unwrap();
    let read = Store::read_only(&path).unwrap();
    assert!(read.tree(a).unwrap().is_empty());
    assert!(!conn.table_exists(None, "book_flags").unwrap());
    let writable = Store::open(&path).unwrap();
    act(&writable, a, Open);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.tree(a).unwrap().len(), 1);
    assert_eq!(
        reopened.book_catalog().unwrap().stamp,
        writable.book_catalog().unwrap().stamp
    );
}

#[test]
fn malformed_conf_rolls_back_the_entire_sort() {
    let tmp = tempdir().unwrap();
    fixture(tmp.path());
    write(
        tmp.path(),
        "b/.siyuan/conf.json",
        r#"{"name":"B","sort":1,"Sort":1}"#,
    );
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(tmp.path()).unwrap();
    let a = id(&db, "A");
    let before = db.book_catalog().unwrap().stamp;
    assert!(db.change_book(a, &before, Up).is_err());
    assert_eq!(db.book_catalog().unwrap().stamp, before);
    let out = tmp.path().join("out");
    db.export_current(a, &out).unwrap();
    assert_eq!(
        fs::read_to_string(out.join("a/.siyuan/conf.json")).unwrap(),
        FIRST
    );
}

#[test]
fn moved_assets_follow_the_document_when_the_source_book_is_trashed() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("src");
    fixture(&root);
    write(&root, "a/Alpha/assets/scope.png", b"moved");
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(&root).unwrap();
    let a = id(&db, "A");
    let b = id(&db, "B");
    act(&db, a, Open);
    let alpha = db.tree(a).unwrap()[0].id;
    db.move_note(alpha, 1, None, b).unwrap();
    act(&db, a, Trash);
    let asset = db
        .assets(alpha)
        .unwrap()
        .into_iter()
        .find(|r| r.path == "assets/scope.png")
        .unwrap();
    assert_eq!(db.asset_bytes(asset.id).unwrap(), b"moved");
    let out = tmp.path().join("current");
    db.export_current(b, &out).unwrap();
    assert_eq!(
        fs::read(out.join("b/Alpha/assets/scope.png")).unwrap(),
        b"moved"
    );
    assert!(!out.join("a").exists());
}

#[test]
fn hidden_books_invalidate_sync_selections_and_keep_their_original_source() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("src");
    fixture(&root);
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(&root).unwrap();
    let a = id(&db, "A");
    let b = id(&db, "B");
    act(&db, a, Open);
    let alpha = db.tree(a).unwrap()[0].id;
    let beta = db.tree(b).unwrap()[0].id;
    for (folder, name, target) in [("a", "Alpha", ""), ("b", "Beta", "Alpha-block")] {
        let mut new: Value = serde_json::from_str(&doc(name, target)).unwrap();
        new["Properties"]["title"] = json!(format!("New {name}"));
        write(&root, &format!("{folder}/{name}.sy"), new.to_string());
    }
    let old = db.preview_local_sync(b, &root).unwrap();
    assert_eq!(old.ready, 2);
    act(&db, a, Close);
    assert!(db.apply_local_sync(b, &root, &old.token).is_err());
    let selection = db.preview_local_sync(b, &root).unwrap();
    assert_eq!(selection.ready, 1);
    assert_eq!(
        db.apply_local_sync(b, &root, &selection.token).unwrap(),
        [beta]
    );
    act(&db, a, Open);
    assert_eq!(db.get(alpha).unwrap().revision, 1);
    assert_eq!(db.get(beta).unwrap().title, "New Beta");
    let selection = db.preview_local_sync(b, &root).unwrap();
    assert_eq!(
        db.apply_local_sync(b, &root, &selection.token).unwrap(),
        [alpha]
    );
}

#[test]
fn exporting_closed_plain_drafts_preserves_their_unstructured_state() {
    let tmp = tempdir().unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let parent = db.create(1, draft("parent")).unwrap();
    let child = db.create(1, draft("child")).unwrap();
    db.move_note(child, 1, Some(parent), 1).unwrap();
    let book = db.book_catalog().unwrap().books.remove(0).folder.unwrap();
    act(&db, 1, Close);
    let out = tmp.path().join("output");
    db.export_current(1, &out).unwrap();
    let folder = out.join(book);
    let doc = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|p| p.is_file())
        .unwrap();
    let root = read(&doc);
    assert_eq!(root["ID"], doc.file_stem().unwrap().to_str().unwrap());
    let nested = fs::read_dir(doc.with_extension(""))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(
        read(&nested)["ID"],
        nested.file_stem().unwrap().to_str().unwrap()
    );
    act(&db, 1, Open);
    for note in [parent, child] {
        assert!(!db.get(note).unwrap().structured);
        assert!(db.history(note).unwrap().is_empty());
    }
}

#[test]
fn pinned_order_is_local_and_manual_moves_stay_in_the_same_partition() {
    let db = Store::open(":memory:").unwrap();
    let b = db.add_book("B").unwrap();
    let c = db.add_book("C").unwrap();
    let d = db.add_book("D").unwrap();
    let order = || db.books().unwrap().iter().map(|b| b.id).collect::<Vec<_>>();
    act(&db, d, Pin);
    act(&db, b, Pin);
    assert_eq!(order(), [b, d, 1, c]);
    act(&db, d, Up);
    assert_eq!(order(), [d, b, 1, c]);
    let stamp = db.book_catalog().unwrap().stamp;
    assert!(db.change_book(d, &stamp, Up).is_err());
    assert!(db.change_book(b, &stamp, Down).is_err());
    act(&db, d, Unpin);
    act(&db, b, Unpin);
    assert_eq!(order(), [1, d, c, b]);
    let stamp = db.book_catalog().unwrap().stamp;
    act(&db, c, Close);
    act(&db, c, Open);
    assert!(db.change_book(b, &stamp, Trash).is_err());
    act(&db, b, Trash);
    let stamp = db.book_catalog().unwrap().stamp;
    for event in [Up, Open, Close, Pin, Unpin, Trash] {
        assert!(db.change_book(b, &stamp, event).is_err());
    }
    act(&db, b, Restore);
    assert_eq!(order(), [1, d, c, b]);
}
