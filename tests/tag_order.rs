use obobsang::{Store, blocks::Edit};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};

const SORT: &str = ".siyuan/tag-sort.json";
const SAVED: &str = r#"{
    "version": 1,
    "groups": {
        "": ["project","archive","R&D"],
        "project/": ["project/10","project/offline","project/1"],
        "other/": ["other/inactive"]
    }
}
"#;

fn raw(key: &str, labels: &str) -> String {
    json!({"Type":"NodeDocument","ID":key,"Spec":"2","Properties":{"title":key,"tags":labels},
        "Children":[{"Type":"NodeParagraph","ID":format!("{key}-p"),"Children":[
            {"Type":"NodeText","Data":"正文"}]}]})
    .to_string()
}
fn notebook(root: &Path, key: &str, labels: &str) {
    let dir = root.join("data").join(key);
    fs::create_dir_all(dir.join(".siyuan")).unwrap();
    fs::write(
        dir.join(".siyuan/conf.json"),
        json!({"name":key}).to_string(),
    )
    .unwrap();
    fs::write(dir.join(format!("{key}.sy")), raw(key, labels)).unwrap();
}
fn workspace(key: &str, labels: &str, order: Option<&[u8]>) -> TempDir {
    let dir = tempdir().unwrap();
    notebook(dir.path(), key, labels);
    if let Some(data) = order {
        fs::create_dir(dir.path().join("data/.siyuan")).unwrap();
        fs::write(dir.path().join("data").join(SORT), data).unwrap();
    }
    dir
}
fn current(db: &Store, book: i64) -> Option<Vec<u8>> {
    let temp = tempdir().unwrap();
    let out = temp.path().join("data");
    db.export_current(book, &out).unwrap();
    let file = out.join(SORT);
    file.try_exists().unwrap().then(|| fs::read(file).unwrap())
}
fn snapshot(db: &Store, book: i64) -> Option<Vec<u8>> {
    let temp = tempdir().unwrap();
    let out = temp.path().join("snapshot");
    db.export_snapshot(book, &out).unwrap();
    let file = out.join(SORT);
    file.try_exists().unwrap().then(|| fs::read(file).unwrap())
}
fn groups(db: &Store, book: i64) -> Value {
    let saved: Value = serde_json::from_slice(&current(db, book).unwrap()).unwrap();
    assert_eq!(saved["version"], 1);
    saved["groups"].clone()
}

#[test]
fn custom_order_is_depth_first_and_sibling_moves_keep_invisible_slots_and_original_bytes() {
    let dir = workspace(
        "one",
        "project/2,archive,project/10,project/1/nested,R&amp;D",
        Some(SAVED.as_bytes()),
    );
    let path = dir.path().join("local.sqlite");
    let mut db = Store::open(&path).unwrap();
    let book = db.import_workspace(dir.path()).unwrap().books[0];
    let note = db.tree(book).unwrap()[0].id;
    let source = db.original(note).unwrap();
    let before = db.tag_order(Some(book)).unwrap();
    assert!(before.editable, "{}", before.reason);
    assert_eq!(
        before.labels,
        [
            "project",
            "project/10",
            "project/1",
            "project/1/nested",
            "project/2",
            "archive",
            "R&D"
        ]
    );
    assert_eq!(current(&db, book).unwrap(), SAVED.as_bytes());
    assert!(
        db.reorder_tag(
            Some(book),
            "project/2",
            "project/1",
            "before",
            &before.token
        )
        .unwrap()
    );
    let moved = db.tag_order(Some(book)).unwrap();
    assert_ne!(before.token, moved.token);
    assert_eq!(
        moved.labels,
        [
            "project",
            "project/10",
            "project/2",
            "project/1",
            "project/1/nested",
            "archive",
            "R&D"
        ]
    );
    assert_eq!(
        groups(&db, book)["project/"],
        json!(["project/10", "project/offline", "project/2", "project/1"])
    );
    assert!(
        !db.reorder_tag(Some(book), "project/2", "project/10", "after", &moved.token)
            .unwrap()
    );
    assert!(
        db.reorder_tag(Some(book), "archive", "project", "before", &before.token)
            .is_err()
    );
    assert!(
        db.reorder_tag(Some(book), "project", "R&D", "after", &moved.token)
            .unwrap()
    );
    drop(db);
    let db = Store::open(&path).unwrap();
    let global = db.tag_order(None).unwrap();
    assert!(global.editable);
    assert_eq!(
        global.labels,
        [
            "archive",
            "R&D",
            "project",
            "project/10",
            "project/2",
            "project/1",
            "project/1/nested"
        ]
    );
    assert_eq!(
        groups(&db, book),
        json!({"":["archive","R&D","project"],
        "project/":["project/10","project/offline","project/2","project/1"],"other/":["other/inactive"]})
    );
    assert_eq!(snapshot(&db, book).unwrap(), SAVED.as_bytes());
    assert_eq!(
        fs::read(dir.path().join("data").join(SORT)).unwrap(),
        SAVED.as_bytes()
    );
    assert_eq!(db.original(note).unwrap(), source);
    assert_eq!(db.get(note).unwrap().revision, 1);
    assert!(db.history(note).unwrap().is_empty());
    let output = dir.path().join("output");
    db.export_current(book, &output).unwrap();
    let mut copy = Store::open(":memory:").unwrap();
    copy.import_workspace(&output).unwrap();
    assert_eq!(copy.tag_order(None).unwrap().labels, global.labels);
}

#[test]
fn sibling_validation_noops_and_stale_membership_do_not_create_a_sort_file() {
    let dir = workspace("one", "a/10,a/2,a/1/deep,b", None);
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(dir.path()).unwrap().books[0];
    let p = db.tag_order(Some(book)).unwrap();
    assert_eq!(p.labels, ["a", "a/1", "a/1/deep", "a/2", "a/10", "b"]);
    for (label, target, pos) in [
        ("", "b", "after"),
        ("a", "", "before"),
        ("a", "a", "after"),
        ("a", "b", "inside"),
        ("a/1", "b", "before"),
        ("a", "a/2", "after"),
        ("missing", "b", "after"),
        ("a", "missing", "before"),
        ("a/2", "a/3", "after"),
    ] {
        assert!(
            db.reorder_tag(Some(book), label, target, pos, &p.token)
                .is_err(),
            "{label} {pos} {target}"
        );
    }
    assert!(
        db.reorder_tag(Some(book), "b", "a", "before", "invalid")
            .is_err()
    );
    assert!(
        !db.reorder_tag(Some(book), "a", "b", "before", &p.token)
            .unwrap()
    );
    assert!(
        !db.reorder_tag(Some(book), "a/2", "a/1", "after", &p.token)
            .unwrap()
    );
    assert_eq!(db.tag_order(Some(book)).unwrap().token, p.token);
    assert!(current(&db, book).is_none());
    let note = db.tree(book).unwrap()[0].id;
    db.edit(
        note,
        1,
        vec![Edit::Tag {
            index: 0,
            label: "a/3".into(),
        }],
    )
    .unwrap();
    assert!(
        db.reorder_tag(Some(book), "b", "a", "before", &p.token)
            .is_err()
    );
    let next = db.tag_order(Some(book)).unwrap();
    assert_eq!(
        next.labels,
        ["a", "a/1", "a/1/deep", "a/2", "a/3", "a/10", "b"]
    );
    assert!(current(&db, book).is_none());
    assert!(
        db.reorder_tag(Some(book), "a/1", "a/10", "after", &next.token)
            .unwrap()
    );
    assert_eq!(
        groups(&db, book)["a/"],
        json!(["a/2", "a/3", "a/10", "a/1"])
    );
    assert!(snapshot(&db, book).is_none());
    assert!(!dir.path().join("data").join(SORT).exists());
    assert_eq!(db.get(note).unwrap().revision, 2);
    assert_eq!(db.history(note).unwrap().len(), 1);
}

#[test]
fn damaged_future_or_misgrouped_order_files_are_preserved_but_never_rewritten() {
    for bytes in [
        b"{".as_slice(),
        b"\xff\xfe",
        br#"{"version":2,"groups":{"":["b","a"]}}"#,
        br#"{"version":1,"groups":{"":["b","a"]},"future":true}"#,
        br#"{"version":1,"groups":{"":["a"],"":["b"]}}"#,
        br#"{"version":1,"groups":null}"#,
        br#"{"version":1,"groups":{"a/":["b/1"]}}"#,
        br#"{"version":1,"groups":{"":["a","a"]}}"#,
    ] {
        let dir = workspace("one", "a,b", Some(bytes));
        let mut db = Store::open(":memory:").unwrap();
        let book = db.import_workspace(dir.path()).unwrap().books[0];
        let p = db.tag_order(Some(book)).unwrap();
        assert!(!p.editable && !p.reason.is_empty(), "{bytes:?}");
        assert_eq!(p.labels, ["a", "b"]);
        assert!(
            db.reorder_tag(Some(book), "b", "a", "before", &p.token)
                .is_err()
        );
        assert_eq!(snapshot(&db, book).unwrap(), bytes);
        assert_eq!(current(&db, book).unwrap(), bytes);
        assert_eq!(fs::read(dir.path().join("data").join(SORT)).unwrap(), bytes);
    }
}

#[test]
fn moving_back_to_the_original_order_does_not_revalidate_another_windows_token() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.sqlite");
    let mut first = Store::open(&path).unwrap();
    first.import(1, vec![raw("doc", "a,b")]).unwrap();
    let initial = first.tag_order(Some(1)).unwrap();
    let other = Store::open(&path).unwrap();
    assert!(
        other
            .reorder_tag(Some(1), "b", "a", "before", &initial.token)
            .unwrap()
    );
    let moved = other.tag_order(Some(1)).unwrap();
    assert!(
        other
            .reorder_tag(Some(1), "b", "a", "after", &moved.token)
            .unwrap()
    );
    let now = first.tag_order(Some(1)).unwrap();
    assert_eq!(now.labels, initial.labels);
    assert_ne!(now.token, initial.token);
    assert!(
        first
            .reorder_tag(Some(1), "b", "a", "before", &initial.token)
            .is_err()
    );
    assert_eq!(
        Store::read_only(path)
            .unwrap()
            .tag_order(Some(1))
            .unwrap()
            .labels,
        now.labels
    );
}

#[test]
fn notebooks_share_workspace_order_but_moving_visible_tags_keeps_other_book_slots() {
    let initial = br#"{"version":1,"groups":{"":["a","hidden","b"]}}"#;
    let dir = workspace("first", "a,b", Some(initial));
    notebook(dir.path(), "second", "hidden,a,b");
    let mut db = Store::open(":memory:").unwrap();
    let books = db.import_workspace(dir.path()).unwrap().books;
    let first = books[0];
    let second = books[1];
    let global = db.tag_order(None).unwrap();
    assert!(global.editable, "{}", global.reason);
    assert_eq!(global.labels, ["a", "hidden", "b"]);
    let view = db.tag_order(Some(first)).unwrap();
    assert_eq!(view.labels, ["a", "b"]);
    assert!(
        db.reorder_tag(Some(first), "a", "hidden", "after", &view.token)
            .is_err()
    );
    assert!(
        db.reorder_tag(Some(first), "b", "a", "before", &view.token)
            .unwrap()
    );
    assert_eq!(
        db.tag_order(Some(second)).unwrap().labels,
        ["b", "hidden", "a"]
    );
    assert_eq!(groups(&db, second)[""], json!(["b", "hidden", "a"]));
    assert!(
        db.reorder_tag(None, "hidden", "a", "after", &global.token)
            .is_err()
    );
    let refreshed = db.tag_order(None).unwrap();
    assert!(
        db.reorder_tag(None, "hidden", "a", "after", &refreshed.token)
            .unwrap()
    );
    assert_eq!(groups(&db, first)[""], json!(["b", "a", "hidden"]));
    assert_eq!(snapshot(&db, second).unwrap(), initial);
}

#[test]
fn identical_labels_in_two_workspaces_cannot_be_reordered_as_one_group() {
    let a = workspace("one", "a,b", None);
    let b = workspace("two", "a,b", None);
    let mut db = Store::open(":memory:").unwrap();
    let first = db.import_workspace(a.path()).unwrap().books[0];
    let second = db.import_workspace(b.path()).unwrap().books[0];
    let all = db.tag_order(None).unwrap();
    assert!(!all.editable && !all.reason.is_empty());
    assert!(
        db.reorder_tag(None, "b", "a", "before", &all.token)
            .is_err()
    );
    let one = db.tag_order(Some(first)).unwrap();
    let two = db.tag_order(Some(second)).unwrap();
    assert!(one.editable && two.editable);
    assert!(
        db.reorder_tag(Some(second), "b", "a", "before", &one.token)
            .is_err()
    );
    assert!(
        db.reorder_tag(Some(first), "b", "a", "before", &one.token)
            .unwrap()
    );
    assert_eq!(db.tag_order(Some(first)).unwrap().labels, ["b", "a"]);
    assert_eq!(db.tag_order(Some(second)).unwrap().labels, ["a", "b"]);
    assert!(current(&db, second).is_none());
    let note = db.tree(second).unwrap()[0].id;
    db.trash(note, 1, true).unwrap();
    let remaining = db.tag_order(None).unwrap();
    assert!(remaining.editable, "{}", remaining.reason);
    assert_eq!(remaining.labels, ["b", "a"]);
}

#[test]
fn single_notebook_import_ignores_the_parent_workspace_file_and_exports_its_own_order() {
    let saved = br#"{"version":1,"groups":{"":["c","a","b"]}}"#;
    let dir = workspace("solo", "a,b,c", Some(saved));
    let mut db = Store::open(":memory:").unwrap();
    let book = db
        .import_workspace(&dir.path().join("data/solo"))
        .unwrap()
        .books[0];
    let view = db.tag_order(Some(book)).unwrap();
    assert!(view.editable, "{}", view.reason);
    assert_eq!(view.labels, ["a", "b", "c"]);
    assert!(current(&db, book).is_none());
    assert!(snapshot(&db, book).is_none());
    assert!(
        db.reorder_tag(Some(book), "b", "a", "before", &view.token)
            .unwrap()
    );
    assert_eq!(groups(&db, book)[""], json!(["b", "a", "c"]));
    assert!(snapshot(&db, book).is_none());
    assert_eq!(fs::read(dir.path().join("data").join(SORT)).unwrap(), saved);
}

#[test]
fn standalone_local_books_keep_separate_orders_without_touching_note_history() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("local.sqlite");
    let mut db = Store::open(&path).unwrap();
    let other = db.add_book("第二本").unwrap();
    let left = db.import(1, vec![raw("first", "b,a,c")]).unwrap()[0];
    let right = db.import(other, vec![raw("second", "b,a,c")]).unwrap()[0];
    let first = db.tag_order(Some(1)).unwrap();
    assert_eq!(first.labels, ["a", "b", "c"]);
    assert!(
        db.reorder_tag(Some(1), "b", "a", "before", &first.token)
            .unwrap()
    );
    assert!(current(&db, other).is_none());
    let second = db.tag_order(Some(other)).unwrap();
    assert_eq!(second.labels, ["a", "b", "c"]);
    assert!(
        db.reorder_tag(Some(other), "a", "c", "after", &second.token)
            .unwrap()
    );
    drop(db);
    let db = Store::open(path).unwrap();
    assert_eq!(db.tag_order(Some(1)).unwrap().labels, ["b", "a", "c"]);
    assert_eq!(db.tag_order(Some(other)).unwrap().labels, ["b", "c", "a"]);
    assert_eq!(groups(&db, 1)[""], json!(["b", "a", "c"]));
    assert_eq!(groups(&db, other)[""], json!(["b", "c", "a"]));
    for note in [left, right] {
        assert_eq!(db.get(note).unwrap().revision, 1);
        assert!(db.history(note).unwrap().is_empty());
    }
}

fn rename_project() -> obobsang::tags::TagChange {
    obobsang::tags::TagChange::Rename {
        old: "project".into(),
        new: "work".into(),
    }
}

#[test]
fn scoped_batches_preserve_other_books_slots_and_undo_recovers_prior_bytes() {
    let dir = workspace("one", "project/10,archive,project", Some(SAVED.as_bytes()));
    notebook(dir.path(), "two", "project/1,archive");
    let mut db = Store::open(":memory:").unwrap();
    let books = db.import_workspace(dir.path()).unwrap().books;
    let (first, second) = (books[0], books[1]);
    let mut action = rename_project();
    for _ in 0..2 {
        let preview = db.preview_tags(Some(first), &action).unwrap();
        let batch = db.apply_tags(Some(first), &action, &preview.token).unwrap();
        assert_eq!(current(&db, second).unwrap(), SAVED.as_bytes());
        assert_eq!(db.undo_tags(&batch.undo).unwrap(), 1);
        assert_eq!(current(&db, first).unwrap(), SAVED.as_bytes());
        action = obobsang::tags::TagChange::Remove {
            labels: vec!["archive".into()],
        };
    }
    let change = rename_project();
    let preview = db.preview_tags(None, &change).unwrap();
    let applied = db.apply_tags(None, &change, &preview.token).unwrap();
    assert_eq!(
        groups(&db, first)["work/"],
        json!(["work/10", "work/offline", "work/1"])
    );
    assert_eq!(db.undo_tags(&applied.undo).unwrap(), 2);
    assert_eq!(current(&db, second).unwrap(), SAVED.as_bytes());
    assert_eq!(snapshot(&db, second).unwrap(), SAVED.as_bytes());
}

#[test]
fn a_later_move_invalidates_both_old_previews_and_prior_batch_undo() {
    let dir = workspace("one", "project,archive,project/1", Some(SAVED.as_bytes()));
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(dir.path()).unwrap().books[0];
    let change = rename_project();
    let stale = db.preview_tags(None, &change).unwrap().token;
    assert!(
        db.reorder_tag(
            None,
            "archive",
            "project",
            "before",
            &db.tag_order(None).unwrap().token
        )
        .unwrap()
    );
    assert!(db.apply_tags(None, &change, &stale).is_err());
    let reordered = current(&db, book);
    let apply = || {
        db.apply_tags(
            None,
            &change,
            &db.preview_tags(None, &change).unwrap().token,
        )
        .unwrap()
    };
    let batch = apply();
    db.undo_tags(&batch.undo).unwrap();
    assert_eq!(current(&db, book), reordered);
    let batch = apply();
    let note = db.tree(book).unwrap()[0].id;
    let revision = db.get(note).unwrap().revision;
    assert!(
        db.reorder_tag(
            None,
            "archive",
            "work",
            "after",
            &db.tag_order(None).unwrap().token
        )
        .unwrap()
    );
    let latest = current(&db, book);
    assert!(db.undo_tags(&batch.undo).is_err());
    assert_eq!(db.get(note).unwrap().revision, revision);
    assert_eq!(current(&db, book), latest);
    assert_eq!(groups(&db, book)[""], json!(["work", "archive", "R&D"]));
}

#[test]
fn failing_the_order_write_rolls_back_the_entire_document_batch() {
    let dir = workspace("one", "project,archive", Some(SAVED.as_bytes()));
    let path = dir.path().join("test.sqlite");
    let mut db = Store::open(&path).unwrap();
    let book = db.import_workspace(dir.path()).unwrap().books[0];
    let note = db.tree(book).unwrap()[0].id;
    let conn = rusqlite::Connection::open(path).unwrap();
    let change = rename_project();
    let preview = db.preview_tags(None, &change).unwrap();
    conn.execute_batch("CREATE TRIGGER fail_sort BEFORE INSERT ON tag_order_state BEGIN SELECT RAISE(ABORT,'order failure'); END;").unwrap();
    assert!(db.apply_tags(None, &change, &preview.token).is_err());
    assert_eq!(db.get(note).unwrap().revision, 1);
    assert!(db.history(note).unwrap().is_empty());
    assert_eq!(current(&db, book).unwrap(), SAVED.as_bytes());
    conn.execute_batch("DROP TRIGGER fail_sort").unwrap();
    let batch = db.apply_tags(None, &change, &preview.token).unwrap();
    // Fail a later document write after the order has been restored.
    conn.execute_batch("CREATE TRIGGER fail_restore BEFORE UPDATE OF body ON notes BEGIN SELECT RAISE(ABORT,'restore failure'); END;").unwrap();
    let before = current(&db, book);
    assert!(db.undo_tags(&batch.undo).is_err());
    assert_eq!(current(&db, book), before);
    assert_eq!(db.get(note).unwrap().revision, 2);
    conn.execute_batch("DROP TRIGGER fail_restore").unwrap();
    assert_eq!(db.undo_tags(&batch.undo).unwrap(), 1);
    assert_eq!(current(&db, book).unwrap(), SAVED.as_bytes());
}

#[test]
fn sync_reports_changed_order_without_replacing_it_or_blocking_document_changes() {
    let dir = workspace("one", "project,archive", Some(SAVED.as_bytes()));
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(dir.path()).unwrap().books[0];
    assert!(
        db.preview_local_sync(book, dir.path())
            .unwrap()
            .changes
            .is_empty()
    );
    let path = dir.path().join("data/one/one.sy");
    fs::write(&path, raw("one", "project,archive,new")).unwrap();
    let preview = db.preview_local_sync(book, dir.path()).unwrap();
    assert!(
        db.reorder_tag(
            None,
            "archive",
            "project",
            "before",
            &db.tag_order(None).unwrap().token
        )
        .unwrap()
    );
    let modified = current(&db, book);
    assert!(
        db.apply_local_sync(book, dir.path(), &preview.token)
            .is_err()
    );
    fs::write(
        dir.path().join("data").join(SORT),
        r#"{"version":1,"groups":{}}"#,
    )
    .unwrap();
    let preview = db.preview_local_sync(book, dir.path()).unwrap();
    assert!(
        preview
            .changes
            .iter()
            .any(|c| c.path == SORT && !c.selectable && c.detail.contains("冲突"))
    );
    assert_eq!(preview.ready, 1);
    assert_eq!(
        db.apply_local_sync(book, dir.path(), &preview.token)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(current(&db, book), modified);
    assert_eq!(snapshot(&db, book).unwrap(), SAVED.as_bytes());
}

#[cfg(unix)]
#[test]
fn import_does_not_follow_a_link_in_global_tag_settings() {
    let dir = workspace("one", "a,b", None);
    fs::create_dir(dir.path().join("data/.siyuan")).unwrap();
    fs::write(dir.path().join("elsewhere"), SAVED).unwrap();
    std::os::unix::fs::symlink(
        dir.path().join("elsewhere"),
        dir.path().join("data").join(SORT),
    )
    .unwrap();
    let mut db = Store::open(":memory:").unwrap();
    assert!(db.import_workspace(dir.path()).is_err());
    assert_eq!(db.books().unwrap().len(), 1);
}
