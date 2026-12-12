use obobsang::{Draft, Error, Store};
use serde_json::json;
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};

fn create(db: &Store, book: i64, title: &str) -> i64 {
    db.create(
        book,
        Draft {
            title: title.into(),
            body: String::new(),
        },
    )
    .unwrap()
}
fn file(root: &Path, path: &str, data: impl AsRef<[u8]>) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}
fn fixture() -> TempDir {
    let dir = tempdir().unwrap();
    let root = dir.path();
    for name in ["a", "b"] {
        file(
            root,
            &format!("{name}/.siyuan/conf.json"),
            json!({"name":name}).to_string(),
        );
    }
    file(root, "assets/shared.png", b"shared");
    for (path, id, link) in [
        ("a/root.sy", "root", "assets/doc.png"),
        ("a/root/sub.sy", "sub", "assets/shared.png"),
        ("b/other.sy", "other", ""),
    ] {
        file(root,path,json!({"Type":"NodeDocument","Spec":"2","ID":id,"Properties":{"title":id},
            "Children":[{"Type":"NodeParagraph","ID":format!("{id}-body"),"Children":[
                {"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":link,"TextMarkTextContent":"image"}
            ]}]}).to_string());
    }
    file(root, "a/root/assets/doc.png", b"doc");
    dir
}

#[test]
fn native_subtree_includes_trashed_descendants_and_user_files() {
    let mut db = Store::open(":memory:").unwrap();
    let book = db.add_book("乙").unwrap();
    let root = create(&db, 1, "root");
    let sub = create(&db, 1, "sub");
    let leaf = create(&db, 1, "leaf");
    let parent = create(&db, book, "parent");
    db.move_note(sub, 1, Some(root), 1).unwrap();
    db.move_note(leaf, 1, Some(sub), 1).unwrap();
    db.attach(leaf, 2, "logo.png", b"png").unwrap();
    let doc = db.document(leaf, 3).unwrap();
    db.trash(sub, 2, true).unwrap();
    assert!(db.move_note(root, 1, Some(leaf), book).is_err());
    assert!(matches!(
        db.move_note(root, 2, None, book),
        Err(Error::Conflict)
    ));
    assert_eq!(db.get(leaf).unwrap().revision, 3);
    db.move_note(root, 1, Some(parent), book).unwrap();
    assert!(db.tree(1).unwrap().is_empty());
    assert!(db.get(sub).unwrap().trash);
    assert_eq!(db.get(sub).unwrap().book, book);
    db.trash(sub, 4, false).unwrap();
    let rows = db.tree(book).unwrap();
    for (id, p) in [(root, parent), (sub, root), (leaf, sub)] {
        assert_eq!(rows.iter().find(|e| e.id == id).unwrap().parent, Some(p));
    }
    assert_eq!(db.document(leaf, 4).unwrap(), doc);
    let output = tempdir().unwrap();
    db.export_current(book, &output.path().join("export"))
        .unwrap();
    let mut reopened = Store::open(":memory:").unwrap();
    let imported = reopened
        .import_workspace(&output.path().join("export"))
        .unwrap();
    let leaf = reopened
        .tree(imported.books[0])
        .unwrap()
        .into_iter()
        .find(|e| e.title == "leaf")
        .unwrap()
        .id;
    assert_eq!(reopened.document(leaf, 1).unwrap(), doc);
    assert_eq!(
        reopened
            .asset_bytes(reopened.assets(leaf).unwrap()[0].id)
            .unwrap(),
        b"png"
    );
}

#[test]
fn current_export_moves_documents_and_assets_while_snapshot_keeps_original_paths() {
    let dir = fixture();
    file(dir.path(), "b/assets/doc.png", b"shadow");
    let mut db = Store::open(":memory:").unwrap();
    let books = db.import_workspace(dir.path()).unwrap().books;
    let root = db.tree(books[0]).unwrap()[0].id;
    let sub = db.resolve_block(root, "sub").unwrap().unwrap();
    let other = db.tree(books[1]).unwrap()[0].id;
    assert!(db.move_note(root, 1, None, 1).is_err());
    db.move_note(root, 1, Some(other), books[1]).unwrap();
    assert_eq!(db.resolve_block(other, "sub-body").unwrap(), Some(sub));
    let asset = db.assets(root).unwrap().remove(0);
    assert_eq!(db.asset_bytes(asset.id).unwrap(), b"doc");
    assert!(
        !db.resources(books[0])
            .unwrap()
            .iter()
            .any(|r| r.id == asset.id)
    );
    assert!(
        db.resources(books[1])
            .unwrap()
            .iter()
            .any(|r| r.id == asset.id)
    );
    let snapshot = dir.path().join("snapshot");
    db.export_snapshot(books[0], &snapshot).unwrap();
    assert_eq!(
        fs::read(snapshot.join("a/root.sy")).unwrap(),
        fs::read(dir.path().join("a/root.sy")).unwrap()
    );
    assert_eq!(
        fs::read(snapshot.join("a/root/assets/doc.png")).unwrap(),
        b"doc"
    );
    let current = dir.path().join("current");
    db.export_current(books[1], &current).unwrap();
    assert!(current.join("b/other/root/sub.sy").exists());
    assert!(!current.join("a/root.sy").exists());
    assert_eq!(
        fs::read(current.join("b/other/root/assets/doc.png")).unwrap(),
        b"doc"
    );
    let mut reopened = Store::open(":memory:").unwrap();
    let books = reopened.import_workspace(&current).unwrap().books;
    assert!(reopened.tree(books[0]).unwrap().is_empty());
    assert_eq!(reopened.tree(books[1]).unwrap().len(), 3);
}

#[test]
fn workspace_scoped_dependency_changes_roll_back_even_for_old_revisions() {
    for folder in ["a", "b"] {
        let dir = fixture();
        file(
            dir.path(),
            &format!("{folder}/assets/shared.png"),
            b"shadow",
        );
        let mut db = Store::open(":memory:").unwrap();
        let books = db.import_workspace(dir.path()).unwrap().books;
        let root = db.tree(books[0]).unwrap()[0].id;
        let sub = db.resolve_block(root, "sub").unwrap().unwrap();
        db.save(
            sub,
            1,
            Draft {
                title: "new".into(),
                body: "changed".into(),
            },
        )
        .unwrap();
        assert!(
            db.move_note(root, 1, None, books[1])
                .unwrap_err()
                .to_string()
                .contains("附件")
        );
        assert_eq!(db.get(root).unwrap().revision, 1);
        assert_eq!(db.get(sub).unwrap().book, books[0]);
        assert_eq!(db.get(sub).unwrap().revision, 2);
    }
}

#[test]
fn scoped_database_links_do_not_break() {
    let dir = fixture();
    file(dir.path(), "a/storage/av/av1.json", "{}");
    file(dir.path(),"a/root/sub.sy",json!({"Type":"NodeDocument","ID":"sub","Spec":"2","Children":[{"Type":"NodeAttributeView","AttributeViewID":"av1"}]}).to_string());
    let mut db = Store::open(":memory:").unwrap();
    let books = db.import_workspace(dir.path()).unwrap().books;
    let root = db
        .tree(books[0])
        .unwrap()
        .iter()
        .find(|entry| entry.parent.is_none())
        .unwrap()
        .id;
    assert!(
        db.move_note(root, 1, None, books[1])
            .unwrap_err()
            .to_string()
            .contains("数据库")
    );
    assert_eq!(db.tree(books[0]).unwrap().len(), 2);
}
