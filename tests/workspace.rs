use obobsang::{Draft, Store};
use std::fs;
use tempfile::tempdir;

fn fixture() -> tempfile::TempDir {
    let root = tempdir().unwrap();
    let dir = root.path().join("data/book");
    fs::create_dir_all(dir.join(".siyuan")).unwrap();
    fs::create_dir_all(dir.join("parent/assets")).unwrap();
    fs::write(
        dir.join(".siyuan/conf.json"),
        r#"{"name":"工作笔记","encrypted":false}"#,
    )
    .unwrap();
    fs::write(dir.join(".siyuan/sort.json"), r#"{"parent":1}"#).unwrap();
    for (path, id) in [("parent.sy", "parent"), ("parent/child.sy", "child")] {
        fs::write(
            dir.join(path),
            serde_json::json!({"ID":id,"Spec":"2","Type":"NodeDocument","Children":[]}).to_string(),
        )
        .unwrap();
    }
    fs::write(dir.join("parent/assets/demo.bin"), [0, 1, 255]).unwrap();
    root
}
#[test]
fn hierarchy_moves_and_snapshot() {
    let root = fixture();
    let mut db = Store::open(":memory:").unwrap();
    let r = db.import_workspace(root.path()).unwrap();
    let book = r.books[0];
    let tree = db.tree(book).unwrap();
    let parent = tree[0].id;
    let child = tree[1].id;
    assert_eq!(tree[1].parent, Some(parent));
    assert!(db.move_note(parent, 1, Some(child), book).is_err());
    db.move_note(child, 1, None, book).unwrap();
    assert!(db.move_note(child, 1, Some(parent), book).is_err());
    db.save(
        child,
        2,
        Draft {
            title: "changed".into(),
            body: "changed".into(),
        },
    )
    .unwrap();
    assert!(db.tree(book).unwrap().iter().all(|r| r.parent.is_none()));
    assert_eq!(db.resources(book).unwrap().len(), 3);
    let output = root.path().join("export");
    db.export_snapshot(book, &output).unwrap();
    assert!(db.export_snapshot(book, &output).is_err());
    assert_eq!(
        fs::read(output.join("book/parent/assets/demo.bin")).unwrap(),
        [0, 1, 255]
    );
    assert_eq!(
        fs::read(output.join("book/parent/child.sy")).unwrap(),
        fs::read(root.path().join("data/book/parent/child.sy")).unwrap()
    );
    assert!(db.import_workspace(root.path()).is_err());
    assert_eq!(db.books().unwrap().len(), 2);
}
#[test]
fn rollback_and_private_notebooks() {
    let root = fixture();
    let mut db = Store::open(":memory:").unwrap();
    let b = root.path().join("data/book");
    fs::write(b.join("parent/child.sy"), "bad").unwrap();
    assert!(db.import_workspace(&b).is_err());
    assert_eq!(db.books().unwrap().len(), 1);
    fs::write(b.join(".siyuan/conf.json"), r#"{"encrypted":true}"#).unwrap();
    assert!(
        db.import_workspace(&b)
            .unwrap_err()
            .to_string()
            .contains("加密")
    );
    assert_eq!(db.books().unwrap().len(), 1);
}
#[test]
#[cfg(unix)]
fn symlinks_are_rejected() {
    let root = fixture();
    std::os::unix::fs::symlink(
        root.path(),
        root.path().join("data/book/parent/assets/escape"),
    )
    .unwrap();
    let mut db = Store::open(":memory:").unwrap();
    assert!(db.import_workspace(root.path()).is_err());
    assert_eq!(db.books().unwrap().len(), 1);
}

#[test]
fn edited_export_moves_assets_and_reopens() {
    let root = fixture();
    let mut s = Store::open(":memory:").unwrap();
    let book = s.import_workspace(root.path()).unwrap().books[0];
    let parent = s.tree(book).unwrap()[0].id;
    let child = s.tree(book).unwrap()[1].id;
    s.move_note(child, 1, None, book).unwrap();
    s.move_note(parent, 1, Some(child), book).unwrap();
    s.save(
        parent,
        2,
        Draft {
            title: "edited".into(),
            body: "moved".into(),
        },
    )
    .unwrap();
    let deleted = s
        .create(
            book,
            Draft {
                title: "trashed".into(),
                body: String::new(),
            },
        )
        .unwrap();
    s.trash(deleted, 1, true).unwrap();
    let dest = root.path().join("changed");
    s.export_current(book, &dest).unwrap();
    assert!(dest.join("book/child/parent.sy").is_file());
    assert_eq!(
        fs::read(dest.join("book/child/parent/assets/demo.bin")).unwrap(),
        [0, 1, 255]
    );
    let mut reopened = Store::open(":memory:").unwrap();
    let r = reopened.import_workspace(&dest).unwrap();
    assert_eq!(r.notes, 2);
    let tree = reopened.tree(r.books[0]).unwrap();
    let entry = tree.iter().find(|n| n.title == "edited").unwrap();
    assert!(entry.parent.is_some());
    assert_eq!(reopened.get(entry.id).unwrap().body, "moved");
}
#[test]
fn native_book_export_reuses_ids() {
    let root = tempdir().unwrap();
    let s = Store::open(":memory:").unwrap();
    s.create(
        1,
        Draft {
            title: "new".into(),
            body: "a\n\nb".into(),
        },
    )
    .unwrap();
    s.export_current(1, &root.path().join("first")).unwrap();
    s.export_current(1, &root.path().join("second")).unwrap();
    let mut other = Store::open(":memory:").unwrap();
    let r = other.import_workspace(&root.path().join("first")).unwrap();
    assert_eq!(r.notes, 1);
    assert!(other.import_workspace(&root.path().join("second")).is_err());
}

#[test]
fn assets_stay_in_scope_and_prefer_the_document_copy() {
    let root = fixture();
    let data = root.path().join("data");
    for (folder, bytes) in [("assets", "global"), ("book/assets", "book")] {
        fs::create_dir_all(data.join(folder)).unwrap();
        fs::write(data.join(folder).join("demo.bin"), bytes).unwrap();
    }
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(root.path()).unwrap().books[0];
    let tree = db.tree(book).unwrap();
    let items = db.assets(tree[0].id).unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].path, "assets/demo.bin");
    assert_eq!(db.asset_bytes(items[0].id).unwrap(), [0, 1, 255]);
    assert_eq!(
        db.asset_bytes(db.assets(tree[1].id).unwrap()[0].id)
            .unwrap(),
        b"book"
    );
    let conf = db
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|item| item.path.ends_with("conf.json"))
        .unwrap();
    assert!(db.asset_bytes(conf.id).is_err());
    assert_eq!(
        db.resolve_block(tree[1].id, "parent").unwrap(),
        Some(tree[0].id)
    );
    db.trash(tree[0].id, 1, true).unwrap();
    assert_eq!(db.resolve_block(tree[1].id, "parent").unwrap(), None);
}

#[test]
fn attaching_rolls_back_on_conflict_and_survives_export() {
    let dir = tempdir().unwrap();
    let s = Store::open(":memory:").unwrap();
    let id = s
        .create(
            1,
            Draft {
                title: "doc".into(),
                body: "first".into(),
            },
        )
        .unwrap();
    assert!(s.attach(id, 1, "../path.png", b"unsafe").is_err());
    assert!(s.attach(id, 1, "test.png", b"").is_err());
    s.attach(id, 1, "图像.png", b"original").unwrap();
    assert!(s.attach(id, 1, "wrong.mp3", b"stale").is_err());
    let files = s.assets(id).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(s.asset_bytes(files[0].id).unwrap(), b"original");
    assert_eq!(s.attachment(files[0].id).unwrap().1, b"original");
    s.attach(id, 2, "文件.pdf", b"document").unwrap();
    let out = dir.path().join("data");
    s.export_current(1, &out).unwrap();
    let mut new = Store::open(":memory:").unwrap();
    let book = new.import_workspace(&out).unwrap().books[0];
    let imported = new.tree(book).unwrap()[0].id;
    let loaded = new.assets(imported).unwrap();
    assert_eq!(loaded.len(), 2);
    assert!(
        loaded
            .iter()
            .any(|f| new.asset_bytes(f.id).unwrap() == b"document")
    );
    assert_eq!(
        new.document(imported, 1).unwrap(),
        s.document(id, 3).unwrap()
    );
    s.restore(id, 3, 1).unwrap();
    let reverted = dir.path().join("restored");
    s.export_current(1, &reverted).unwrap();
    let mut other = Store::open(":memory:").unwrap();
    let b = other.import_workspace(&reverted).unwrap().books[0];
    assert!(
        other
            .assets(other.tree(b).unwrap()[0].id)
            .unwrap()
            .is_empty()
    );
}
