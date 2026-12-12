use obobsang::{Draft, Store};
use serde_json::json;
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};

fn doc(root: &Path, id: &str, text: &str) {
    let data = json!({"Type":"NodeDocument","Spec":"2","ID":id,
        "Properties":{"title":format!("title {id}")},
        "Children":[{"Type":"NodeParagraph","ID":format!("block-{id}"),"Children":[{"Type":"NodeText","Data":text}]}]
    });
    fs::write(
        root.join("data/box").join(format!("{id}.sy")),
        data.to_string(),
    )
    .unwrap();
}
fn source() -> TempDir {
    let root = tempdir().unwrap();
    let path = root.path();
    fs::create_dir_all(path.join("data/box/.siyuan")).unwrap();
    fs::create_dir_all(path.join("data/assets")).unwrap();
    fs::write(path.join("data/box/.siyuan/conf.json"), r#"{"name":"Box"}"#).unwrap();
    fs::write(path.join("data/assets/image.txt"), "source asset").unwrap();
    doc(path, "first", "initial");
    doc(path, "second", "other");
    doc(path, "third", "keep");
    root
}

#[test]
fn repeat_pull_survives_restart_preserves_initial_snapshot_and_only_updates_changed_notes() {
    let root = source();
    let path = root.path();
    let file = path.join("local.sqlite");
    let mut db = Store::open(&file).unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let first = db.tree(book).unwrap()[0].id;
    let initial = db.original(first).unwrap();
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!((p.unchanged, p.ready, p.changes.len()), (3, 0, 0));
    assert!(!p.binding);
    doc(path, "first", "updated text");
    let p = db.preview_local_sync(book, &path.join("data")).unwrap();
    assert_eq!((p.ready, p.unchanged), (1, 2));
    assert_eq!(db.get(first).unwrap().body, "initial");
    assert_eq!(
        db.apply_local_sync(book, path, &p.token).unwrap(),
        vec![first]
    );
    assert!(db.apply_local_sync(book, path, &p.token).is_err());
    assert_eq!(
        db.list(Some(book), false, "updated", 0).unwrap()[0].id,
        first
    );
    assert_eq!(db.resolve_block(first, "block-first").unwrap(), Some(first));
    assert_eq!(db.preview_local_sync(book, path).unwrap().unchanged, 3);
    drop(db);
    let mut db = Store::open(file).unwrap();
    doc(path, "first", "newest");
    let bytes = fs::read(path.join("data/box/first.sy")).unwrap();
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(db.apply_local_sync(book, path, &p.token).unwrap(), [first]);
    assert_eq!(db.history(first).unwrap().len(), 2);
    assert_eq!(db.get(first).unwrap().revision, 3);
    assert_eq!(db.get(first).unwrap().body, "newest");
    for other in db.tree(book).unwrap().iter().filter(|e| e.id != first) {
        assert_eq!(db.get(other.id).unwrap().revision, 1);
        assert!(db.history(other.id).unwrap().is_empty());
    }
    let output = path.join("snapshot");
    db.export_snapshot(book, &output).unwrap();
    assert_eq!(
        fs::read_to_string(output.join("box/first.sy")).unwrap(),
        initial
    );
    assert_eq!(fs::read(path.join("data/box/first.sy")).unwrap(), bytes);
    db.restore(first, 3, 1).unwrap();
    assert_eq!(db.get(first).unwrap().body, "initial");
    doc(path, "first", "source again");
    assert_eq!(
        db.preview_local_sync(book, path).unwrap().changes[0].kind,
        "conflict"
    );
}

#[test]
fn stale_previews_never_partially_apply_source_or_local_changes() {
    let root = source();
    let path = root.path();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let tree = db.tree(book).unwrap();
    let (a, b) = (tree[0].id, tree[1].id);
    doc(path, "first", "changed");
    doc(path, "second", "changed");
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(p.ready, 2);
    doc(path, "second", "newer");
    assert!(db.apply_local_sync(book, path, &p.token).is_err());
    let p = db.preview_local_sync(book, path).unwrap();
    fs::write(path.join("data/assets/image.txt"), "new object").unwrap();
    assert!(db.apply_local_sync(book, path, &p.token).is_err());
    let p = db.preview_local_sync(book, path).unwrap();
    db.save(
        b,
        1,
        Draft {
            title: "local".into(),
            body: "keep local".into(),
        },
    )
    .unwrap();
    assert!(db.apply_local_sync(book, path, &p.token).is_err());
    assert_eq!(db.get(a).unwrap().body, "initial");
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(p.ready, 1);
    assert!(
        p.changes
            .iter()
            .any(|c| c.kind == "conflict" && c.path == "box/second.sy")
    );
    assert_eq!(db.apply_local_sync(book, path, &p.token).unwrap(), [a]);
    assert_eq!(db.get(b).unwrap().body, "keep local");
}

#[test]
fn previews_moves_deletions_additions_and_changed_media_without_overwriting() {
    let root = source();
    let path = root.path();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let id = db.tree(book).unwrap()[0].id;
    let folder = path.join("data/box");
    fs::create_dir(folder.join("first")).unwrap();
    fs::rename(folder.join("second.sy"), folder.join("first/second.sy")).unwrap();
    fs::rename(folder.join("third.sy"), path.join("missing.sy")).unwrap();
    fs::write(path.join("data/assets/image.txt"), "external").unwrap();
    doc(path, "new", "new file");
    doc(path, "first", "assets/image.txt");
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(p.ready, 0);
    for status in ["conflict", "moved", "missing", "added", "resource"] {
        assert!(p.changes.iter().any(|c| c.kind == status));
    }
    assert!(
        db.apply_local_sync(book, path, &p.token)
            .unwrap()
            .is_empty()
    );
    assert_eq!(db.tree(book).unwrap().len(), 3);
    assert_eq!(db.get(id).unwrap().body, "initial");
    assert_eq!(
        db.asset_bytes(db.assets(id).unwrap()[0].id).unwrap(),
        b"source asset"
    );
}

#[test]
fn rejects_unrelated_sources_unsafe_files_and_invalid_document_ids() {
    let root = source();
    let other = source();
    let path = root.path();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    assert!(db.preview_local_sync(book, other.path()).is_err());
    assert!(db.preview_local_sync(1, path).is_err());
    fs::copy(
        path.join("data/box/first.sy"),
        path.join("data/box/second.sy"),
    )
    .unwrap();
    assert!(db.preview_local_sync(book, path).is_err());
    doc(path, "second", "valid");
    fs::write(
        path.join("data/box/.siyuan/conf.json"),
        r#"{"encrypted":true}"#,
    )
    .unwrap();
    assert!(db.preview_local_sync(book, path).is_err());
    #[cfg(unix)]
    {
        fs::write(path.join("data/box/.siyuan/conf.json"), r#"{"name":"Box"}"#).unwrap();
        std::os::unix::fs::symlink(other.path(), path.join("data/assets/unsafe")).unwrap();
        assert!(db.preview_local_sync(book, path).is_err());
    }
}

#[test]
fn legacy_import_requires_explicit_binding_against_an_identical_source() {
    let root = source();
    let path = root.path();
    let file = path.join("existing.sqlite");
    let mut db = Store::open(&file).unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    drop(db);
    rusqlite::Connection::open(&file)
        .unwrap()
        .execute("DELETE FROM sync_roots", [])
        .unwrap();
    let mut db = Store::open(file).unwrap();
    doc(path, "first", "unverified");
    assert!(db.preview_local_sync(book, path).is_err());
    doc(path, "first", "initial");
    let p = db.preview_local_sync(book, path).unwrap();
    assert!(p.binding);
    assert!(db.preview_local_sync(book, path).unwrap().binding);
    db.apply_local_sync(book, path, &p.token).unwrap();
    assert!(!db.preview_local_sync(book, path).unwrap().binding);
    doc(path, "first", "next");
    assert_eq!(db.preview_local_sync(book, path).unwrap().ready, 1);
}

#[test]
#[ignore = "requires the original SiYuan guide directory"]
fn unchanged_guide_requires_no_writes() {
    let root = Path::new("../siyuanVIP/app/guide").canonicalize().unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let report = db.import_workspace(&root).unwrap();
    assert_eq!(report.notes, 434);
    let preview = db.preview_local_sync(report.books[0], &root).unwrap();
    assert_eq!(preview.unchanged, report.notes);
    assert!(preview.changes.is_empty());
    assert_eq!(preview.ready, 0);
}
