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
