use super::*;
use crate::{Draft, Store, repository};
use serde_json::json;
use std::{fs, os::unix::fs::symlink};
use tempfile::tempdir;

const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
fn shared() -> Shared {
    Shared {
        status: Mutex::default(),
        notify: Condvar::new(),
        cancel: Arc::new(AtomicBool::new(false)),
    }
}

#[test]
fn cancellation_and_pause_are_acknowledged_before_resuming() {
    let shared = shared();
    shared.lock().phase = Phase::Checking;
    assert_eq!(
        shared.command(Control::Pause).unwrap().phase,
        Phase::Pausing
    );
    assert!(shared.checkpoint().is_err());
    assert!(shared.command(Control::Resume).is_err());
    shared.lock().phase = Phase::Paused;
    assert_eq!(
        shared.command(Control::Resume).unwrap().phase,
        Phase::Checking
    );
    shared.checkpoint().unwrap();
    assert_eq!(
        shared.command(Control::Stop).unwrap().phase,
        Phase::Stopping
    );
    assert!(shared.checkpoint().is_err());
    assert!(shared.wait().is_err());
}

#[test]
fn stable_unmaterialized_notes_and_verified_increment() {
    let t = tempdir().unwrap();
    let profile = t.path();
    let db = Store::open(profile.join("notes.sqlite")).unwrap();
    let body = "头\n\n第二段";
    let draft = |text: &str| Draft {
        title: "A < B & C".into(),
        body: text.into(),
    };
    let id = db.create(1, draft(body)).unwrap();
    let other = db.add_book("outsider").unwrap();
    db.create(other, draft("UNRELATED")).unwrap();
    let database = Database::open(profile, 1).unwrap();
    let cipher = key(KEY).unwrap();
    let signal = shared();
    let first = database.capture(None, &cipher, &signal).unwrap();
    assert_eq!(first.contents.documents, 1);
    assert_eq!(first.contents.additions, 2);
    let next = database
        .capture(Some(&first.archive), &cipher, &signal)
        .unwrap();
    assert!(next.contents.changes.is_empty());
    assert_eq!(first.contents.digest, next.contents.digest);
    assert!(!db.get(id).unwrap().structured);
    assert_eq!(db.get(id).unwrap().revision, 1);
    assert!(
        Database::open(profile, other)
            .unwrap()
            .capture(Some(&first.archive), &cipher, &signal)
            .is_err()
    );
    let path = first
        .contents
        .changes
        .iter()
        .find(|c| c.path.ends_with(".sy"))
        .unwrap()
        .path
        .trim_start_matches('/');
    let out = profile.join("restore");
    repository::restore(&first.archive.root, &out, KEY).unwrap();
    let (_, copy) = crate::siyuan::parse(&fs::read_to_string(out.join(path)).unwrap()).unwrap();
    assert_eq!(copy.title, "A < B & C");
    assert!(copy.body.contains("第二段"));
    db.save(id, 1, draft("replacement")).unwrap();
    assert_ne!(database.version().unwrap(), first.generation);
    let updated = database
        .capture(Some(&first.archive), &cipher, &signal)
        .unwrap();
    assert_eq!(updated.contents.modified, 1);
    assert_eq!(updated.contents.changes.len(), 1);
    assert_eq!(
        updated.contents.changes[0].path.trim_start_matches('/'),
        path
    );
    let bad = first.archive.root.join("refs/latest");
    fs::write(bad, b"tampered").unwrap();
    assert!(
        database
            .capture(Some(&first.archive), &cipher, &signal)
            .is_err()
    );
    signal.cancel.store(true, Ordering::Relaxed);
    assert!(database.capture(None, &cipher, &signal).is_err());
}

#[test]
fn imported_scope_matches_manual_export_with_closed_book_and_links() {
    let t = tempdir().unwrap();
    let root = t.path();
    let mut db = Store::open(root.join("notes.sqlite")).unwrap();
    let source = root.join("original/data");
    let a = "20260101010203-box0001";
    let b = "20260101010203-box0002";
    let first = "20260101010203-doc0001";
    let second = "20260101010203-doc0002";
    let view = "20260101010203-av00001";
    let raw = |id, children| {
        json!({"ID":id,"Spec":"2","Type":"NodeDocument","Properties":{"title":"Test","id":id},"Children":children}).to_string()
    };
    for (book, id, children) in [
        (
            a,
            first,
            json!([
                {"ID":"20260101010203-par0001","Type":"NodeParagraph","Children":[
                    {"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":second,"TextMarkTextContent":"ref"},
                    {"Type":"NodeImage","Children":[{"Type":"NodeLinkDest","Data":"assets/ok.png"}]},
                    {"Type":"NodeImage","Children":[{"Type":"NodeLinkDest","Data":"assets/lost.png"}]}]},
                {"ID":"20260101010203-blk0001","Type":"NodeAttributeView","AttributeViewID":view}
            ]),
        ),
        (b, second, json!([])),
    ] {
        let dir = source.join(book);
        fs::create_dir_all(dir.join(".siyuan")).unwrap();
        fs::write(
            dir.join(".siyuan/conf.json"),
            json!({"name":book,"closed":book==b}).to_string(),
        )
        .unwrap();
        fs::write(dir.join(format!("{id}.sy")), raw(id, children)).unwrap();
    }
    fs::create_dir_all(source.join("assets")).unwrap();
    fs::write(source.join("assets/ok.png"), b"fixture").unwrap();
    fs::create_dir_all(source.join("storage/av")).unwrap();
    let av = source.join(format!("storage/av/{view}.json"));
    fs::write(
        av,
        json!({"id":view,"name":"table","keyValues":[],"views":[]}).to_string(),
    )
    .unwrap();
    let report = db.import_workspace(&root.join("original")).unwrap();
    let book = report.books[0];
    let image = source.join("assets/ok.png");
    fs::write(&image, b"outside change").unwrap();
    let database = Database::open(root, book).unwrap();
    let first = database
        .capture(None, &key(KEY).unwrap(), &shared())
        .unwrap();
    assert_eq!(first.contents.books.len(), 2);
    assert_eq!(first.contents.documents, 2);
    assert_eq!(first.contents.views, 1);
    assert_eq!(first.contents.assets, 1);
    assert_eq!(first.contents.dependencies, 4);
    assert_eq!(first.contents.unresolved, 1);
    assert_eq!(first.contents.unscanned, 0);
    assert!(first.contents.books.iter().any(|book| book.closed));
    let manual = root.join("manual");
    db.export_current(book, &manual).unwrap();
    let out = root.join("out");
    repository::restore(&first.archive.root, &out, KEY).unwrap();
    for file in first.contents.changes {
        let path = file.path.trim_start_matches('/');
        assert_eq!(
            fs::read(manual.join(path)).unwrap(),
            fs::read(out.join(path)).unwrap()
        );
    }
    assert_eq!(fs::read(out.join("assets/ok.png")).unwrap(), b"fixture");
    assert_eq!(fs::read(&image).unwrap(), b"outside change");
}

#[test]
fn original_database_cannot_be_replaced_or_redirected() {
    let t = tempdir().unwrap();
    let p = t.path().join("notes.sqlite");
    let _store = Store::open(&p).unwrap();
    let db = Database::open(t.path(), 1).unwrap();
    let original = t.path().join("original");
    fs::rename(&p, &original).unwrap();
    symlink(&original, &p).unwrap();
    assert!(db.version().is_err());
    assert!(Database::open(t.path(), 1).is_err());
}

#[test]
fn stale_approval_is_never_consumed_after_deadline() {
    let shared = shared();
    {
        let mut state = shared.lock();
        state.phase = Phase::Review;
        state.confirmation = Some("once".into());
        state.expires = Some(Instant::now());
    }
    assert!(
        shared
            .command(Control::Confirm {
                confirmation: "once".into()
            })
            .is_err()
    );
    assert!(shared.wait().is_err());
}
