#![cfg(target_os = "linux")]

#[path = "../src/renderer/workspace_backup.rs"]
mod backup;
#[path = "../src/renderer/workspace_export.rs"]
mod export;

use obobsang::{Draft, Store, book_state::Change};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};
use uuid::Uuid;

const OPEN: &str = "20261210101010-abook01";
const CLOSED: &str = "20261210101010-bbook02";
const DOC: &str = "20261210101010-adocu01";

fn store(profile: &Path) -> Store {
    fs::create_dir_all(profile).unwrap();
    let db = Store::open(profile.join("notes.sqlite")).unwrap();
    db.renderer_prepare().unwrap();
    db
}

fn notebook(root: &Path, id: &str, closed: bool) {
    let meta = root.join("data").join(id).join(".siyuan");
    fs::create_dir_all(&meta).unwrap();
    let conf = serde_json::json!({"name":id,"closed":closed});
    fs::write(meta.join("conf.json"), conf.to_string()).unwrap();
}

fn draft(title: &str) -> Draft {
    Draft {
        title: title.into(),
        body: "最后一次保存的正文".into(),
    }
}

fn count(dir: &Path) -> usize {
    fs::read_dir(dir).unwrap().count()
}

#[test]
fn local_draft_roundtrips_without_materializing_or_copying_private_state() {
    let base = tempfile::tempdir().unwrap();
    let profile = base.path().join("profile");
    let out = base.path().join("导出");
    fs::create_dir(&out).unwrap();
    let db = store(&profile);
    fs::write(profile.join("renderer-recovery.sqlite"), b"private").unwrap();
    let note = db.create(1, draft("已提交")).unwrap();
    let trash = db.create(1, draft("已删除")).unwrap();
    db.trash(trash, 1, true).unwrap();
    let raw = || {
        (
            fs::read(profile.join("notes.sqlite")).unwrap(),
            fs::read(profile.join("notes.sqlite-wal")).unwrap(),
            count(&profile),
        )
    };
    let before = raw();
    let name = export::save(&db, &profile, &out).unwrap();
    assert!(name.starts_with("obobsang-export-"));
    assert_eq!(Path::new(&name).components().count(), 1);
    assert_eq!(count(&out), 1);
    assert_eq!(before, raw());
    assert!(!db.get(note).unwrap().structured);
    let copy = out.join(name);
    assert_eq!(copy.metadata().unwrap().permissions().mode() & 0o077, 0);
    assert_eq!(count(&copy), 1);
    assert_eq!(count(&copy.join("data")), 1);
    let mut reopened = Store::open(":memory:").unwrap();
    let report = reopened.import_workspace(&copy).unwrap();
    assert_eq!((report.books.len(), report.notes), (1, 1));
    let item = reopened.tree(report.books[0]).unwrap()[0].id;
    assert_eq!(reopened.get(item).unwrap().title, "已提交");
    assert_eq!(reopened.get(item).unwrap().body, "最后一次保存的正文");
}

#[test]
fn imported_group_includes_closed_book_and_assets_not_bootstrap_or_trash() {
    let base = tempfile::tempdir().unwrap();
    let profile = base.path().join("profile");
    let source = base.path().join("source");
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    notebook(&source, OPEN, false);
    notebook(&source, CLOSED, true);
    let doc = source.join("data").join(OPEN).join(format!("{DOC}.sy"));
    let raw =
        serde_json::json!({"ID":DOC,"Spec":"2","Type":"NodeDocument","Children":[]}).to_string();
    fs::write(&doc, &raw).unwrap();
    let assets = source.join("data/assets");
    fs::create_dir(&assets).unwrap();
    fs::write(assets.join("demo.bin"), [0, 1, 255]).unwrap();

    let mut db = store(&profile);
    let report = db.import_workspace(&source).unwrap();
    let trash = db
        .add_workspace_book(report.workspace, "已删除笔记本")
        .unwrap();
    db.change_book(trash, &db.book_catalog().unwrap().stamp, Change::Trash)
        .unwrap();
    let catalog = db.book_catalog().unwrap();
    let open = catalog
        .books
        .iter()
        .find(|b| b.folder.as_deref() == Some(OPEN))
        .unwrap()
        .id;
    let note = db.tree(open).unwrap()[0].id;
    db.save(note, 1, draft("副本中编辑")).unwrap();
    let copy = out.join(export::save(&db, &profile, &out).unwrap());
    assert_eq!(fs::read_to_string(&doc).unwrap(), raw);
    let data = copy.join("data");
    assert_eq!(count(&data), 3);
    for book in [OPEN, CLOSED] {
        assert!(data.join(book).join(".siyuan/conf.json").is_file());
    }
    assert_eq!(fs::read(data.join("assets/demo.bin")).unwrap(), [0, 1, 255]);
    let mut reopened = Store::open(":memory:").unwrap();
    let restored = reopened.import_workspace(&copy).unwrap();
    assert_eq!((restored.books.len(), restored.notes), (2, 1));
    let entries = reopened.book_catalog().unwrap().books;
    assert!(
        entries
            .iter()
            .any(|b| b.folder.as_deref() == Some(CLOSED) && b.closed)
    );
    let open = entries
        .iter()
        .find(|b| b.folder.as_deref() == Some(OPEN))
        .unwrap()
        .id;
    let item = reopened.tree(open).unwrap()[0].id;
    assert_eq!(reopened.get(item).unwrap().title, "副本中编辑");
    assert_eq!(reopened.get(item).unwrap().body, "最后一次保存的正文");
}

#[test]
fn independent_local_imported_or_mixed_groups_never_silently_export_one() {
    let base = tempfile::tempdir().unwrap();
    let first = base.path().join("first");
    let second = base.path().join("second");
    notebook(&first, OPEN, false);
    notebook(&second, CLOSED, false);
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    for kind in ["local", "imported", "mixed", "closed"] {
        let profile = base.path().join(kind);
        let mut db = store(&profile);
        match kind {
            "local" => {
                db.add_book("另一本").unwrap();
            }
            "imported" => {
                db.import_workspace(&first).unwrap();
                db.import_workspace(&second).unwrap();
            }
            "mixed" => {
                db.create(1, draft("不是占位本")).unwrap();
                db.import_workspace(&first).unwrap();
            }
            _ => {
                let id = db.import_workspace(&first).unwrap().books[0];
                db.change_book(id, &db.book_catalog().unwrap().stamp, Change::Close)
                    .unwrap();
            }
        }
        let err = export::save(&db, &profile, &out).unwrap_err();
        assert!(err.contains("多个"), "{kind}: {err}");
        assert_eq!(count(&out), 0);
        // A full SQLite backup is still available for multi-group profiles.
        let backup_dir = base.path().join(format!("{kind}-backup"));
        fs::create_dir(&backup_dir).unwrap();
        let name = backup::save(&db, &profile, &backup_dir).unwrap();
        let saved = Store::read_only(backup_dir.join(name)).unwrap();
        assert_eq!(
            saved.book_catalog().unwrap().stamp,
            db.book_catalog().unwrap().stamp
        );
    }
}

#[test]
fn no_clobber_rejects_links_and_managed_destination_and_cleans_staging() {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("managed");
    let profile = root.join(".renderer-profiles/child");
    let db = store(&profile);
    let out = base.path().join("target");
    fs::create_dir(&out).unwrap();
    let alias = base.path().join("alias");
    symlink(&out, &alias).unwrap();
    for blocked in [
        &profile,
        &root,
        &alias,
        &out.join("../target"),
        Path::new("."),
    ] {
        assert!(export::save(&db, &profile, blocked).is_err());
    }
    let uuid = Uuid::new_v4();
    let old = out.join(format!("obobsang-export-{}", uuid.simple()));
    fs::create_dir(&old).unwrap();
    // An ordinary rename would replace an existing *empty* directory.
    assert!(export::save_with_id(&db, &profile, &out, uuid).is_err());
    assert_eq!(count(&old), 0);
    fs::write(old.join("keep"), "existing").unwrap();
    let before = count(&profile);
    let err = export::save_with_id(&db, &profile, &out, uuid).unwrap_err();
    assert!(!err.contains("target"));
    assert_eq!(fs::read_to_string(old.join("keep")).unwrap(), "existing");
    assert_eq!(count(&profile), before);
    assert_eq!((count(&out), count(&old)), (1, 1));
    let linked = base.path().join("linked.sqlite");
    fs::hard_link(profile.join("notes.sqlite"), &linked).unwrap();
    assert!(export::save(&db, &profile, &out).is_err());
    assert_eq!(count(&out), 1);
}

#[test]
fn missing_configuration_cannot_publish_a_partial_group() {
    let base = tempfile::tempdir().unwrap();
    let source = base.path().join("source");
    notebook(&source, OPEN, false);
    notebook(&source, CLOSED, true);
    let profile = base.path().join("profile");
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    let mut db = store(&profile);
    db.import_workspace(&source).unwrap();
    let conn = rusqlite::Connection::open(profile.join("notes.sqlite")).unwrap();
    assert_eq!(
        conn.execute(
            "DELETE FROM resources WHERE path=?",
            [format!("{CLOSED}/.siyuan/conf.json")]
        )
        .unwrap(),
        1
    );
    let before = count(&profile);
    assert!(export::save(&db, &profile, &out).is_err());
    assert_eq!(count(&out), 0);
    assert_eq!(count(&profile), before);
}

#[test]
fn a_legacy_default_and_an_ambiguous_duplicate_id_do_not_get_hidden() {
    let base = tempfile::tempdir().unwrap();
    let source = base.path().join("source");
    notebook(&source, OPEN, false);
    let profile = base.path().join("profile");
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    let mut db = store(&profile);
    db.import_workspace(&source).unwrap();
    let conn = rusqlite::Connection::open(profile.join("notes.sqlite")).unwrap();
    conn.execute(
        "DELETE FROM migrations WHERE name LIKE 'bootstrap-book-v1:%'",
        [],
    )
    .unwrap();
    assert!(
        export::save(&db, &profile, &out)
            .unwrap_err()
            .contains("多个")
    );
    conn.execute("UPDATE books SET source_path=? WHERE id=1", [OPEN])
        .unwrap();
    assert!(
        export::save(&db, &profile, &out)
            .unwrap_err()
            .contains("列表")
    );
    assert_eq!(count(&out), 0);
}

#[test]
fn a_failed_export_never_exposes_part_of_the_tree_or_snapshot() {
    let base = tempfile::tempdir().unwrap();
    let source = base.path().join("source");
    notebook(&source, OPEN, false);
    let profile = base.path().join("profile");
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    let mut db = store(&profile);
    let report = db.import_workspace(&source).unwrap();
    db.create(report.books[0], draft("草稿")).unwrap();
    // A malformed resource can only fail after the first .sy has been staged.
    let conn = rusqlite::Connection::open(profile.join("notes.sqlite")).unwrap();
    conn.execute(
        "INSERT INTO resources(workspace,path,data) VALUES(?,'assets/../bad',x'01')",
        [report.workspace],
    )
    .unwrap();
    let before = count(&profile);
    assert!(
        export::save(&db, &profile, &out)
            .unwrap_err()
            .contains("导出失败")
    );
    assert_eq!(count(&profile), before);
    assert_eq!(count(&out), 0);
}

#[test]
fn legacy_folders_are_importable_but_would_disappear_in_siyuan() {
    for bad in [
        "book",
        "20261210101010-Abook01",
        "2026121010101x-abook01",
        "20261210101010_abook01",
        "20261210101010-abook-1",
        "20261210101010-abook00x",
    ] {
        let base = tempfile::tempdir().unwrap();
        let source = base.path().join("source");
        // Even when a valid sibling would reopen, never silently lose a closed book.
        notebook(&source, OPEN, false);
        notebook(&source, bad, true);
        let profile = base.path().join("profile");
        let out = base.path().join("out");
        fs::create_dir(&out).unwrap();
        let mut db = store(&profile);
        assert_eq!(db.import_workspace(&source).unwrap().books.len(), 2);
        let before = count(&profile);
        let err = export::save(&db, &profile, &out).unwrap_err();
        assert!(err.contains("目录 ID"), "{bad}: {err}");
        assert!(!err.contains(bad));
        assert_eq!(count(&out), 0);
        assert_eq!(count(&profile), before);
    }
}

#[test]
fn legacy_document_id_is_rejected_but_an_attachment_ending_in_sy_is_not_a_document() {
    let base = tempfile::tempdir().unwrap();
    let source = base.path().join("source");
    notebook(&source, OPEN, false);
    let book = source.join("data").join(OPEN);
    fs::create_dir(book.join("assets")).unwrap();
    fs::write(book.join("assets/example.sy"), b"resource").unwrap();
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    let profile = base.path().join("profile");
    let mut db = store(&profile);
    db.import_workspace(&source).unwrap();
    let copy = out.join(export::save(&db, &profile, &out).unwrap());
    assert_eq!(
        fs::read(copy.join("data").join(OPEN).join("assets/example.sy")).unwrap(),
        b"resource"
    );

    let doc = serde_json::json!({"ID":"assets","Spec":"2","Type":"NodeDocument","Children":[]});
    fs::write(book.join("assets.sy"), doc.to_string()).unwrap();
    let legacy = base.path().join("legacy");
    let mut db = store(&legacy);
    assert_eq!(db.import_workspace(&source).unwrap().notes, 1);
    let err = export::save(&db, &legacy, &out).unwrap_err();
    assert!(err.contains("文档"), "{err}");
    assert_eq!(count(&out), 1);
    assert!(copy.exists());
}

#[test]
fn stage_sync_validates_nested_documents_and_rejects_links_special_files_and_sync_errors() {
    use rustix::fs::{CWD, Mode, OFlags, mkfifoat, openat};
    use std::collections::BTreeSet;
    let base = tempfile::tempdir().unwrap();
    let stage = base.path().join("stage");
    notebook(&stage, OPEN, false);
    let root = fs::File::open(&stage).unwrap();
    let expected = BTreeSet::from([OPEN.to_owned()]);
    let book = stage.join("data").join(OPEN);
    let branch = book.join(DOC);
    fs::create_dir(&branch).unwrap();
    fs::write(book.join(format!("{DOC}.sy")), b"parent").unwrap();
    // Upstream checks the pattern only, not calendar validity.
    fs::write(branch.join("00000000000000-a0z9a0z.sy"), b"child").unwrap();
    export::sync_stage(&root, &expected).unwrap();
    let bad = book.join("legacy");
    fs::create_dir(&bad).unwrap();
    let bad_doc = bad.join("20261210101010-nested1.sy");
    fs::write(&bad_doc, b"child").unwrap();
    assert!(
        export::sync_stage(&root, &expected)
            .unwrap_err()
            .contains("文档")
    );
    fs::remove_file(&bad_doc).unwrap();

    let external = base.path().join("keep");
    fs::write(&external, b"existing").unwrap();
    let entry = branch.join("sample");
    symlink(&external, &entry).unwrap();
    assert!(export::sync_stage(&root, &expected).is_err());
    fs::remove_file(&entry).unwrap();
    fs::hard_link(&external, &entry).unwrap();
    assert!(export::sync_stage(&root, &expected).is_err());
    fs::remove_file(&entry).unwrap();
    mkfifoat(CWD, &entry, Mode::RUSR | Mode::WUSR).unwrap();
    assert!(export::sync_stage(&root, &expected).is_err());
    fs::remove_file(&entry).unwrap();
    assert_eq!(fs::read(&external).unwrap(), b"existing");

    // O_PATH still lets a walker enumerate /proc/self/fd/N but rejects fsync.
    let unsyncable = openat(CWD, &stage, OFlags::PATH | OFlags::DIRECTORY, Mode::empty())
        .unwrap()
        .into();
    export::sync_stage(&root, &expected).unwrap();
    assert!(export::sync_stage(&unsyncable, &expected).is_err());
}
