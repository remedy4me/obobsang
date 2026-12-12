use super::{files::Incoming, *};
use crate::{Draft, blocks::Edit, siyuan};
use serde_json::json;
use std::{fs, thread};
use tempfile::tempdir;

const FOLDER: &str = "20261001120000-box0001";
const DOC: &str = "20261001120001-doc0001";
const PAR: &str = "20261001120002-par0001";
const NEXT: &str = "20261001120003-doc0002";
const NEXT_PAR: &str = "20261001120004-par0002";
const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

fn document(id: &str, paragraph: &str, body: &str, reference: Option<&str>) -> String {
    let mut children = vec![json!({"Type":"NodeText","Data":body})];
    if let Some(target) = reference {
        children.push(json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":target,"TextMarkTextContent":"ref"}));
    }
    json!({"ID":id,"Type":"NodeDocument","Spec":"2","Properties":{"id":id,"title":id},
        "Children":[{"ID":paragraph,"Type":"NodeParagraph","Children":children}]})
    .to_string()
}

fn fixture(root: &Path) -> (Store, i64, i64) {
    let mut db = Store::open(root.join("notes.sqlite")).unwrap();
    let dir = root.join("source/data").join(FOLDER);
    fs::create_dir_all(dir.join(".siyuan")).unwrap();
    fs::write(dir.join(".siyuan/conf.json"), br#"{"name":"pull"}"#).unwrap();
    fs::write(
        dir.join(format!("{DOC}.sy")),
        document(DOC, PAR, "origin", None),
    )
    .unwrap();
    let book = db.import_workspace(&root.join("source")).unwrap().books[0];
    let id = db.tree(book).unwrap()[0].id;
    (db, book, id)
}

fn incoming(id: &str, paragraph: &str, reference: Option<&str>) -> Incoming {
    let raw = Zeroizing::new(document(id, paragraph, "incoming", reference));
    let (_, draft) = siyuan::parse(&raw).unwrap();
    Incoming {
        path: format!("{FOLDER}/{id}.sy"),
        id: id.into(),
        add: id != DOC,
        modified: id == DOC,
        from: None,
        raw,
        draft,
    }
}

#[test]
fn receipt_rejects_wrong_service_space_book_slot_and_database() {
    let t = tempdir().unwrap();
    let profile = t.path();
    let (_store, book, _) = fixture(profile);
    let database = Database::open(profile, book).unwrap();
    let cipher = key(KEY).unwrap();
    let signal = Shared {
        status: Mutex::default(),
        notify: Default::default(),
        cancel: Arc::new(AtomicBool::new(false)),
    };
    let base = database.capture(None, &cipher, &signal).unwrap().archive;
    let verify = |path: &Path, space: &str, book: i64, target: &str| {
        anchored(profile, path, &cipher, space, book, target)
    };
    assert!(verify(&base.root, "space", book, "server").is_err());
    bind(&base, &cipher, "space", book, "server").unwrap();
    verify(&base.root, "space", book, "server").unwrap();
    assert!(verify(&base.root, "space", book, "other").is_err());
    assert!(verify(&base.root, "other", book, "server").is_err());
    assert!(verify(&base.root, "space", book + 1, "server").is_err());
    let second = database.capture(None, &cipher, &signal).unwrap().archive;
    fs::copy(
        base.root.parent().unwrap().join(RECEIPT),
        second.root.parent().unwrap().join(RECEIPT),
    )
    .unwrap();
    assert!(verify(&second.root, "space", book, "server").is_err());
    let db = profile.join("notes.sqlite");
    let replaced = profile.join("replacement");
    fs::copy(&db, &replaced).unwrap();
    fs::rename(replaced, &db).unwrap();
    assert!(verify(&base.root, "space", book, "server").is_err());
}

#[test]
fn undo_rejects_a_different_writer_and_later_changes() {
    let t = tempdir().unwrap();
    let (store, book, id) = fixture(t.path());
    let database = Database::open(t.path(), book).unwrap();
    let batch = files::fixture(&store, book, vec![incoming(DOC, PAR, None)]);
    let stale = database.version().unwrap();
    let other = Store::open(t.path().join("other.sqlite")).unwrap();
    assert!(write::apply(&other, &database, &batch, stale, || Ok(())).is_err());
    let result = write::apply(&store, &database, &batch, stale, || Ok(())).unwrap();
    let undo = result.into_undo("approval".into(), database);
    assert!(undo.run("approval", &other, || true).is_err());
    store
        .edit(
            id,
            2,
            vec![Edit::Text {
                path: vec![0, 0],
                text: "later".into(),
            }],
        )
        .unwrap();
    assert!(undo.run("approval", &store, || true).is_err());
    assert_eq!(store.get(id).unwrap().body, "later");
}

#[test]
fn whole_batch_rolls_back_if_incoming_reference_is_broken() {
    let t = tempdir().unwrap();
    let (store, book, id) = fixture(t.path());
    let database = Database::open(t.path(), book).unwrap();
    let batch = files::fixture(
        &store,
        book,
        vec![
            incoming(DOC, PAR, None),
            incoming(NEXT, NEXT_PAR, Some("20261001120000-unknown")),
        ],
    );
    let stamp = database.version().unwrap();
    assert!(write::apply(&store, &database, &batch, stamp, || Ok(())).is_err());
    assert_eq!(store.get(id).unwrap().body, "origin");
    assert_eq!(store.tree(book).unwrap().len(), 1);
    assert_eq!(store.get(id).unwrap().revision, 1);
    assert!(store.history(id).unwrap().is_empty());
    let batch = files::fixture(
        &store,
        book,
        vec![
            incoming(DOC, PAR, Some(NEXT_PAR)),
            incoming(NEXT, NEXT_PAR, Some(PAR)),
        ],
    );
    let result = write::apply(
        &store,
        &database,
        &batch,
        database.version().unwrap(),
        || Ok(()),
    )
    .unwrap();
    assert_eq!(result.ids().len(), 2);
}

#[test]
fn duplicate_ids_new_box_document_and_missing_parent_are_never_written() {
    let t = tempdir().unwrap();
    let (store, book, _) = fixture(t.path());
    for file in [incoming(NEXT, PAR, None), incoming(FOLDER, NEXT_PAR, None)] {
        assert!(write::validate(&store, book, &files::fixture(&store, book, vec![file])).is_err());
    }
    let mut file = incoming(NEXT, NEXT_PAR, None);
    file.path = format!("{FOLDER}/20261001120000-unknown/{NEXT}.sy");
    assert!(write::validate(&store, book, &files::fixture(&store, book, vec![file])).is_err());
    store
        .create(
            1,
            Draft {
                title: "unrelated".into(),
                body: "outside".into(),
            },
        )
        .unwrap();
    assert!(
        write::validate(
            &store,
            1,
            &files::fixture(&store, book, vec![incoming(NEXT, NEXT_PAR, None)])
        )
        .is_err()
    );
    assert_eq!(store.tree(book).unwrap().len(), 1);
}

#[test]
fn timeout_and_cancellation_release_the_session_slot() {
    let lease = Lease::with_limit(Duration::from_millis(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while lease.active() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(2));
    }
    assert!(!lease.active());
    assert!(lease.state.check().is_err());
    let t = tempdir().unwrap();
    let service = Service::new(t.path().into(), "test".into(), "isolated".into());
    let state = service.reserve_update().unwrap();
    assert!(service.reserve_update().is_err());
    service.close_updates();
    assert!(state.check().is_err());
    let new = service.reserve_update().unwrap();
    service.shutdown();
    assert!(new.check().is_err());
    assert!(service.reserve_update().is_err());
}

#[test]
fn move_to_new_parent_rolls_back_on_mismatch_or_interrupted_commit() {
    let t = tempdir().unwrap();
    let (store, book, id) = fixture(t.path());
    let database = Database::open(t.path(), book).unwrap();
    let mut moving = incoming(DOC, PAR, None);
    moving.from = Some(moving.path.clone());
    moving.path = format!("{FOLDER}/{NEXT}/{DOC}.sy");
    let mut batch = files::fixture(&store, book, vec![incoming(NEXT, NEXT_PAR, None), moving]);
    let generation = database.version().unwrap();
    let clean = || {
        assert_eq!(store.tree(book).unwrap().len(), 1);
        assert!(store.tree(book).unwrap()[0].parent.is_none());
        assert_eq!(store.get(id).unwrap().revision, 1);
        assert!(store.history(id).unwrap().is_empty());
    };
    batch.after[0] ^= 1;
    assert!(write::apply(&store, &database, &batch, generation, || Ok(())).is_err());
    clean();
    batch.after[0] ^= 1;
    batch.before[0] ^= 1;
    assert!(write::apply(&store, &database, &batch, generation, || Ok(())).is_err());
    clean();
    batch.before[0] ^= 1;
    assert!(write::apply(&store, &database, &batch, generation, || Err(write::DRAFT)).is_err());
    clean();
    let applied = write::apply(&store, &database, &batch, generation, || Ok(())).unwrap();
    let parent = applied.ids()[0];
    assert_eq!(store.get(id).unwrap().revision, 3);
    assert_eq!(
        store
            .tree(book)
            .unwrap()
            .iter()
            .find(|row| row.id == id)
            .unwrap()
            .parent,
        Some(parent)
    );
    // The second pull must resolve the live ancestry, not source_path.
    let mut update = incoming(DOC, PAR, None);
    update.path = format!("{FOLDER}/{NEXT}/{DOC}.sy");
    write::validate(&store, book, &files::fixture(&store, book, vec![update])).unwrap();
    assert!(
        write::validate(
            &store,
            book,
            &files::fixture(&store, book, vec![incoming(DOC, PAR, None)])
        )
        .is_err()
    );
    let undo = applied.into_undo("undo".to_owned(), database);
    undo.run("undo", &store, || true).unwrap();
    assert_eq!(store.get(id).unwrap().body, "origin");
    assert!(store.get(parent).unwrap().trash);
    assert!(store.tree(book).unwrap()[0].parent.is_none());
}

#[test]
fn cross_book_or_closed_move_is_not_a_write_target() {
    let t = tempdir().unwrap();
    let (store, book, _) = fixture(t.path());
    let workspace = store
        .book_catalog()
        .unwrap()
        .books
        .into_iter()
        .find(|b| b.id == book)
        .unwrap()
        .workspace
        .unwrap();
    let other = store.add_workspace_book(workspace, "other").unwrap();
    let catalog = store.book_catalog().unwrap();
    let dir = catalog
        .books
        .iter()
        .find(|b| b.id == other)
        .unwrap()
        .folder
        .as_ref()
        .unwrap();
    let mut file = incoming(DOC, PAR, None);
    file.from = Some(file.path.clone());
    file.path = format!("{dir}/{DOC}.sy");
    let batch = files::fixture(&store, book, vec![file]);
    assert!(write::validate(&store, book, &batch).is_err());
    let batch = files::fixture(&store, book, vec![incoming(DOC, PAR, None)]);
    store
        .change_book(book, &catalog.stamp, crate::book_state::Change::Close)
        .unwrap();
    assert!(write::validate(&store, other, &batch).is_err());
}

#[test]
fn structural_effects_reject_ambiguous_or_unknown_fields() {
    for bad in [
        r#"{"action":"move","from":"f","from":"x","to":"t"}"#,
        r#"{"action":"trash","path":"f","to":"q"}"#,
        r#"{"action":"remove","path":"f"}"#,
        r#"{"action":"move_asset","from":"f"}"#,
    ] {
        assert!(serde_json::from_str::<Effect>(bad).is_err());
    }
}

#[test]
fn identity_is_rechecked_at_the_commit_boundary() {
    let t = tempdir().unwrap();
    let (store, book, id) = fixture(t.path());
    let database = Database::open(t.path(), book).unwrap();
    let batch = files::fixture(&store, book, vec![incoming(DOC, PAR, None)]);
    let result = write::apply(
        &store,
        &database,
        &batch,
        database.version().unwrap(),
        || {
            fs::hard_link(
                t.path().join("notes.sqlite"),
                t.path().join("unexpected-alias"),
            )?;
            Ok(())
        },
    );
    assert!(result.is_err());
    assert_eq!(store.get(id).unwrap().body, "origin");
    assert!(store.history(id).unwrap().is_empty());
}

#[test]
fn cancellation_during_rehash_aborts_the_entire_move() {
    let t = tempdir().unwrap();
    let (store, book, id) = fixture(t.path());
    store
        .0
        .execute(
            "WITH RECURSIVE data(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM data WHERE n<70)
        INSERT INTO resources(workspace,path,data)
        SELECT workspace,'assets/item-'||n||'.bin',zeroblob(n) FROM books JOIN data WHERE id=?",
            [book],
        )
        .unwrap();
    let database = Database::open(t.path(), book).unwrap();
    let mut moving = incoming(DOC, PAR, None);
    moving.from = Some(moving.path.clone());
    moving.path = format!("{FOLDER}/{NEXT}/{DOC}.sy");
    let batch = files::fixture(&store, book, vec![incoming(NEXT, NEXT_PAR, None), moving]);
    let checks = std::cell::Cell::new(0);
    let apply = write::apply(
        &store,
        &database,
        &batch,
        database.version().unwrap(),
        || {
            checks.set(checks.get() + 1);
            if checks.get() == 2 {
                return Err(write::DRAFT);
            }
            Ok(())
        },
    );
    assert!(apply.is_err());
    assert_eq!(checks.get(), 2);
    assert_eq!(store.get(id).unwrap().body, "origin");
    assert_eq!(store.get(id).unwrap().revision, 1);
    assert!(store.history(id).unwrap().is_empty());
    assert_eq!(store.tree(book).unwrap().len(), 1);
    assert_eq!(store.assets(id).unwrap().len(), 70);
}
