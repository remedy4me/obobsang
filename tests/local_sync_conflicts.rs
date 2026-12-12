use obobsang::{Draft, Store, local_sync::Choice};
use serde_json::json;
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};

fn source(root: &Path, id: &str, body: &str) {
    let raw = json!({
        "Type":"NodeDocument","Spec":"2","ID":id,"Properties":{"title":format!("源 {id}")},
        "Children":[{"Type":"NodeParagraph","ID":format!("block-{id}"),
            "Children":[{"Type":"NodeText","Data":body}]}]
    });
    fs::write(root.join(format!("data/box/{id}.sy")), raw.to_string()).unwrap();
}

fn fixture() -> (TempDir, Store, i64, i64, i64) {
    let dir = tempdir().unwrap();
    let path = dir.path();
    fs::create_dir_all(path.join("data/box/.siyuan")).unwrap();
    fs::write(path.join("data/box/.siyuan/conf.json"), r#"{"name":"Box"}"#).unwrap();
    fs::create_dir(path.join("data/assets")).unwrap();
    fs::write(path.join("data/assets/link.txt"), "initial asset").unwrap();
    source(path, "a", "initial a");
    source(path, "b", "initial b");
    let mut db = Store::open(path.join("local.sqlite")).unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let tree = db.tree(book).unwrap();
    let id = |title| tree.iter().find(|e| e.title == title).unwrap().id;
    (dir, db, book, id("源 a"), id("源 b"))
}

fn edit(db: &Store, id: i64, text: &str) {
    db.save(
        id,
        db.get(id).unwrap().revision,
        Draft {
            title: "本地标题".into(),
            body: text.into(),
        },
    )
    .unwrap();
}

fn choice(path: &str, action: &str) -> Choice {
    serde_json::from_value(json!({"path":path,"action":action})).unwrap()
}

const A: &str = "box/a.sy";
const B: &str = "box/b.sy";

#[test]
fn keep_local_acknowledges_only_the_seen_source_revision_and_survives_restart() {
    let (dir, mut db, book, a, b) = fixture();
    let path = dir.path();
    edit(&db, a, "本地修订");
    edit(&db, b, "待决定");
    source(path, "a", "源修订");
    source(path, "b", "另一处修改");
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(p.changes.len(), 2);
    assert!(
        p.changes
            .iter()
            .all(|c| c.kind == "conflict" && c.selectable)
    );
    let diff = db.local_sync_compare(book, path, &p.token, A).unwrap();
    assert!(!diff.truncated);
    assert_eq!(diff.local.title, "本地标题");
    assert_eq!(diff.local.body, "本地修订");
    assert_eq!(diff.incoming.title, "源 a");
    assert_eq!(diff.incoming.body, "源修订");
    assert!(
        db.apply_local_sync(book, path, &p.token)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        db.apply_sync_selection(book, path, &p.token, vec![choice(A, "keep_local")])
            .unwrap(),
        [a]
    );
    assert!(
        db.apply_sync_selection(book, path, &p.token, vec![choice(B, "use_source")])
            .is_err()
    );
    drop(db);

    let mut db = Store::open(path.join("local.sqlite")).unwrap();
    let next = db.preview_local_sync(book, path).unwrap();
    assert!(
        next.changes
            .iter()
            .any(|c| c.path == A && c.kind == "local" && !c.selectable)
    );
    assert!(
        next.changes
            .iter()
            .any(|c| c.path == B && c.kind == "conflict" && c.selectable)
    );
    assert_eq!(db.get(a).unwrap().revision, 2);
    assert_eq!(db.history(a).unwrap().len(), 1);
    assert_eq!(db.get(b).unwrap().body, "待决定");
    source(path, "a", "源再次更新");
    let next = db.preview_local_sync(book, path).unwrap();
    assert!(
        next.changes
            .iter()
            .any(|c| c.path == A && c.kind == "conflict" && c.selectable)
    );
    assert!(
        db.apply_local_sync(book, path, &next.token)
            .unwrap()
            .is_empty()
    );
    assert_eq!(db.get(a).unwrap().body, "本地修订");
    let diff = db.local_sync_compare(book, path, &next.token, A).unwrap();
    assert_eq!(diff.incoming.body, "源再次更新");
}

#[test]
fn use_source_restores_normal_sync_but_keeps_the_local_revision_and_original_snapshot() {
    let (dir, mut db, book, a, _) = fixture();
    let path = dir.path();
    let initial = fs::read(path.join("data/box/a.sy")).unwrap();
    edit(&db, a, "local draft");
    let local = db.document(a, 2).unwrap();
    source(path, "a", "adopted source");
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(
        db.apply_sync_selection(book, path, &p.token, vec![choice(A, "use_source")])
            .unwrap(),
        [a]
    );
    assert_eq!(db.resolve_block(a, "block-a").unwrap(), Some(a));
    assert_eq!(db.list(Some(book), false, "adopted", 0).unwrap()[0].id, a);
    assert_eq!(db.get(a).unwrap().revision, 3);
    assert_eq!(db.get(a).unwrap().body, "adopted source");
    assert_eq!(db.history(a).unwrap()[0].revision, 2);
    assert!(
        db.preview_local_sync(book, path)
            .unwrap()
            .changes
            .is_empty()
    );
    drop(db);

    let mut db = Store::open(path.join("local.sqlite")).unwrap();
    source(path, "a", "later source");
    let latest = fs::read(path.join("data/box/a.sy")).unwrap();
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(p.ready, 1);
    assert_eq!(db.apply_local_sync(book, path, &p.token).unwrap(), [a]);
    db.restore(a, 4, 2).unwrap();
    assert_eq!(db.document(a, 5).unwrap(), local);
    assert_eq!(db.get(a).unwrap().body, "local draft");
    let snapshot = path.join("snapshot");
    db.export_snapshot(book, &snapshot).unwrap();
    assert_eq!(fs::read(snapshot.join(A)).unwrap(), initial);
    assert_eq!(fs::read(path.join("data/box/a.sy")).unwrap(), latest);
}

#[test]
fn comparison_clips_utf8_at_character_boundaries_but_resolution_uses_full_text() {
    let (dir, mut db, book, a, _) = fixture();
    let path = dir.path();
    let local = "本".repeat(23000);
    let incoming = "源".repeat(23000);
    edit(&db, a, &local);
    source(path, "a", &incoming);
    let p = db.preview_local_sync(book, path).unwrap();
    let diff = db.local_sync_compare(book, path, &p.token, A).unwrap();
    assert!(diff.truncated);
    assert_eq!(diff.local.body, &local[..65535]);
    assert_eq!(diff.incoming.body, &incoming[..65535]);
    db.apply_sync_selection(book, path, &p.token, vec![choice(A, "use_source")])
        .unwrap();
    assert_eq!(db.get(a).unwrap().body, incoming);
    db.restore(a, 3, 2).unwrap();
    assert_eq!(db.get(a).unwrap().body, local);
}

#[test]
fn stale_or_forged_decisions_cannot_apply_or_compare_a_different_revision() {
    let (dir, mut db, book, a, b) = fixture();
    let path = dir.path();
    edit(&db, a, "draft");
    source(path, "a", "first source revision");
    source(path, "b", "ordinary update");
    let batch = || vec![choice(B, "update"), choice(A, "use_source")];
    let p = db.preview_local_sync(book, path).unwrap();
    source(path, "a", "second source revision");
    assert!(db.local_sync_compare(book, path, &p.token, A).is_err());
    assert!(
        db.apply_sync_selection(book, path, &p.token, batch())
            .is_err()
    );
    let p = db.preview_local_sync(book, path).unwrap();
    edit(&db, a, "revised draft");
    assert!(db.local_sync_compare(book, path, &p.token, A).is_err());
    assert!(
        db.apply_sync_selection(book, path, &p.token, batch())
            .is_err()
    );
    let p = db.preview_local_sync(book, path).unwrap();
    assert!(
        db.local_sync_compare(book, path, &p.token, "box/../box/a.sy")
            .is_err()
    );
    assert!(db.local_sync_compare(book, path, &p.token, B).is_err());
    for choices in [
        vec![],
        vec![choice(B, "use_source")],
        vec![choice(B, "update"), choice(A, "update")],
        vec![choice(A, "keep_local"), choice(A, "use_source")],
        vec![
            choice(A, "keep_local"),
            choice("box/missing.sy", "use_source"),
        ],
    ] {
        assert!(
            db.apply_sync_selection(book, path, &p.token, choices)
                .is_err()
        );
        assert_eq!(db.preview_local_sync(book, path).unwrap().token, p.token);
    }
    assert_eq!(db.get(a).unwrap().body, "revised draft");
    assert_eq!(db.get(b).unwrap().revision, 1);
}

#[test]
fn local_trash_movement_and_changed_asset_dependencies_block_conflict_resolution() {
    for reason in ["trash", "move", "asset"] {
        let (dir, mut db, book, a, b) = fixture();
        let path = dir.path();
        edit(&db, a, "protected draft");
        source(path, "a", "assets/link.txt");
        let before = db.preview_local_sync(book, path).unwrap();
        assert!(before.changes.iter().any(|c| c.path == A && c.selectable));
        match reason {
            "trash" => db.trash(a, 2, true).unwrap(),
            "move" => db.move_note(a, 2, Some(b), book).unwrap(),
            _ => {
                fs::write(path.join("data/assets/link.txt"), "changed").unwrap();
            }
        }
        let p = db.preview_local_sync(book, path).unwrap();
        assert_ne!(p.token, before.token);
        assert!(
            p.changes.iter().any(|c| c.path == A && !c.selectable),
            "{reason}: {p:?}"
        );
        assert!(db.local_sync_compare(book, path, &p.token, A).is_err());
        for action in ["keep_local", "use_source"] {
            assert!(
                db.apply_sync_selection(book, path, &p.token, vec![choice(A, action)])
                    .is_err(),
                "{reason} {action}"
            );
        }
        assert!(
            db.apply_local_sync(book, path, &p.token)
                .unwrap()
                .is_empty()
        );
        assert_eq!(db.get(a).unwrap().body, "protected draft");
        assert_eq!(db.get(a).unwrap().trash, reason == "trash");
        if reason == "move" {
            assert_eq!(
                db.tree(book)
                    .unwrap()
                    .iter()
                    .find(|n| n.id == a)
                    .unwrap()
                    .parent,
                Some(b)
            );
        }
    }
}

#[test]
fn error_on_second_write_rolls_back_mixed_sync_including_history_search_and_sync_heads() {
    let (dir, mut db, book, a, b) = fixture();
    let path = dir.path();
    edit(&db, a, "local draft");
    source(path, "a", "incoming conflict");
    source(path, "b", "incoming update");
    let p = db.preview_local_sync(book, path).unwrap();
    let batch = || vec![choice(A, "use_source"), choice(B, "update")];
    // Fail after one actual write, independent of the planner's ordering.
    let conn = rusqlite::Connection::open(path.join("local.sqlite")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fail_second BEFORE UPDATE OF body ON notes
        WHEN EXISTS(SELECT 1 FROM notes WHERE body LIKE 'incoming %')
        BEGIN SELECT RAISE(ABORT,'second sync write'); END;",
    )
    .unwrap();
    let failure = db
        .apply_sync_selection(book, path, &p.token, batch())
        .unwrap_err();
    assert!(
        failure.to_string().contains("second sync write"),
        "{failure}"
    );
    assert_eq!(db.preview_local_sync(book, path).unwrap().token, p.token);
    assert_eq!(db.get(a).unwrap().body, "local draft");
    assert_eq!(db.get(b).unwrap().revision, 1);
    assert_eq!(db.history(a).unwrap().len(), 1);
    assert!(db.history(b).unwrap().is_empty());
    assert!(
        db.list(Some(book), false, "incoming", 0)
            .unwrap()
            .is_empty()
    );
    conn.execute_batch("DROP TRIGGER fail_second").unwrap();
    let ids = db
        .apply_sync_selection(book, path, &p.token, batch())
        .unwrap();
    assert!(ids.len() == 2 && ids.contains(&a) && ids.contains(&b));
    assert!(
        db.preview_local_sync(book, path)
            .unwrap()
            .changes
            .is_empty()
    );
}
