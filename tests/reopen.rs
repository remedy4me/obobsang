use obobsang::{
    Draft, Store,
    book_state::Change,
    spaces::{Position, Space, Target, automatic},
};
use std::{
    fs,
    path::Path,
    sync::{Arc, Barrier},
    thread,
};
use tempfile::tempdir;

fn note(db: &Store) -> Position {
    let id = db
        .create(
            1,
            Draft {
                title: "sensitive-title".into(),
                body: "sensitive draft".into(),
            },
        )
        .unwrap();
    Position {
        book: Some(1),
        tree: true,
        note: Some(id),
        owner: Some(1),
        revision: Some(1),
        top: 235,
    }
}
fn open(base: &Path) -> Space {
    Space::startup(base, Target::Default, true).unwrap()
}
fn switch(space: &Space, db: &Store, last: bool, position: Option<Position>) -> String {
    let session = space.session(db, false, false).unwrap();
    space
        .configure(db, &session.version, last, true, position)
        .unwrap()
        .lease
        .unwrap()
}
#[test]
fn explicit_requests_win_and_offline_source_is_never_reopened() {
    assert!(automatic(&[]));
    assert!(automatic(&["--open".into()]));
    for arg in [
        "--space-id=default",
        "--workspace=/test",
        "siyuan://blocks/x",
        "/tmp/demo",
    ] {
        assert!(!automatic(&[arg.into()]));
    }
    let dir = tempdir().unwrap();
    let base = dir.path().join("profile");
    let source = dir.path().join("sensitive-name");
    fs::create_dir(&source).unwrap();
    let a = open(&base);
    let db = a.open_store().unwrap();
    let pos = note(&db);
    assert!(!a.session(&db, true, false).unwrap().enabled);
    assert!(!base.join("startup.json").exists());
    let first = switch(&a, &db, true, Some(pos));
    let b = a.open(Target::Source(source.clone())).unwrap();
    let local = b.open_store().unwrap();
    let pos2 = Position {
        top: 61,
        ..note(&local)
    };
    switch(&b, &local, true, Some(pos2));
    assert!(b.save_position(&db, &first, Some(pos)).is_err());
    let raw = fs::read_to_string(base.join("startup.json")).unwrap();
    for secret in [
        "sensitive-name",
        "sensitive-title",
        "sensitive draft",
        source.to_str().unwrap(),
    ] {
        assert!(!raw.contains(secret));
    }
    drop(local);
    fs::rename(&source, dir.path().join("gone")).unwrap();
    let reopened = open(&base);
    assert_eq!(reopened.current, b.current);
    let reopened_db = reopened.open_store().unwrap();
    assert!(reopened.context(&reopened_db).unwrap().offer.is_none());
    let s = reopened.session(&reopened_db, true, false).unwrap();
    assert_eq!(s.position, Some(pos2));
    reopened_db.add_book("writer still works").unwrap();
    let explicit = Space::startup(&base, Target::Default, false).unwrap();
    assert_eq!(explicit.current, a.current);
    assert!(
        explicit
            .session(&db, true, true)
            .unwrap()
            .position
            .is_none()
    );
    assert_eq!(open(&base).current, b.current);
    explicit.activate(&db).unwrap();
    assert_eq!(open(&base).current, a.current);
    assert_eq!(
        explicit.session(&db, true, false).unwrap().position,
        Some(pos)
    );
    assert!(explicit.save_position(&db, &first, None).is_err());
}
#[test]
fn concurrent_sessions_keep_their_positions_and_stale_windows_cannot_reenable() {
    let root = tempdir().unwrap();
    let a = open(root.path());
    let db = a.open_store().unwrap();
    let b = a
        .open(Target::Existing(a.create("second").unwrap().id))
        .unwrap();
    let other = b.open_store().unwrap();
    let p1 = note(&db);
    let p2 = note(&other);
    let one = switch(&a, &db, true, Some(p1));
    let stale = a.session(&db, false, false).unwrap().version;
    let two = switch(&b, &other, true, Some(p2));
    assert!(a.configure(&db, &stale, false, false, None).is_err());
    let barrier = Arc::new(Barrier::new(2));
    thread::scope(|scope| {
        for (space, store, lease, pos, offset) in
            [(&a, db, &one, p1, 0), (&b, other, &two, p2, 100)]
        {
            let barrier = barrier.clone();
            scope.spawn(move || {
                barrier.wait();
                for n in 1..=6 {
                    space
                        .save_position(
                            &store,
                            lease,
                            Some(Position {
                                top: n + offset,
                                ..pos
                            }),
                        )
                        .unwrap();
                }
            });
        }
    });
    assert_eq!(open(root.path()).current, b.current);
    let db = a.open_store().unwrap();
    let other = b.open_store().unwrap();
    let current = a.session(&db, true, false).unwrap();
    assert_eq!(current.position.unwrap().top, 6);
    assert_eq!(
        b.session(&other, true, false)
            .unwrap()
            .position
            .unwrap()
            .top,
        106
    );
    let disabled = a
        .configure(&db, &current.version, false, false, None)
        .unwrap();
    assert!(!disabled.remember && !disabled.enabled);
    assert!(
        a.save_position(&db, current.lease.as_ref().unwrap(), Some(p1))
            .is_err()
    );
    assert_eq!(open(root.path()).current, a.current);
    assert!(a.session(&db, true, false).unwrap().position.is_none());
    assert_eq!(
        b.session(&other, true, false)
            .unwrap()
            .position
            .unwrap()
            .top,
        106
    );
}
#[test]
fn stale_revision_closure_trash_and_scope_never_reopen_a_wrong_document() {
    let root = tempdir().unwrap();
    let a = open(root.path());
    let mut db = a.open_store().unwrap();
    let id = db.add_book("another").unwrap();
    let p = note(&db);
    switch(&a, &db, false, Some(p));
    let next = || a.session(&db, true, false).unwrap().position;
    db.save(
        p.note.unwrap(),
        1,
        Draft {
            title: "v2".into(),
            body: "x".into(),
        },
    )
    .unwrap();
    assert_eq!(
        next(),
        Some(Position {
            revision: Some(2),
            top: 0,
            ..p
        })
    );
    db.trash(p.note.unwrap(), 2, true).unwrap();
    assert_eq!(
        next(),
        Some(Position {
            book: Some(1),
            tree: true,
            ..Position::default()
        })
    );
    db.change_book(1, &db.book_catalog().unwrap().stamp, Change::Close)
        .unwrap();
    assert_eq!(next(), None);
    db.change_book(1, &db.book_catalog().unwrap().stamp, Change::Open)
        .unwrap();
    db.trash(p.note.unwrap(), 3, false).unwrap();
    db.move_note(p.note.unwrap(), 4, None, id).unwrap();
    assert_eq!(
        a.session(&db, true, false).unwrap().position.unwrap().note,
        None
    );
    let lease = switch(&a, &db, false, None);
    assert!(
        a.save_position(&db, &lease, Some(Position { top: u32::MAX, ..p }))
            .is_err()
    );
}
#[test]
fn lost_space_replaced_database_and_missing_default_are_not_created() {
    let tmp = tempdir().unwrap();
    let base = tmp.path();
    let a = open(base);
    let b = a
        .open(Target::Existing(a.create("lost").unwrap().id))
        .unwrap();
    let other = b.open_store().unwrap();
    switch(&b, &other, true, None);
    let selected = open(base);
    drop(other);
    let path = b.directory().join("notes.sqlite");
    fs::rename(&path, base.join("old.sqlite")).unwrap();
    assert!(selected.open_store().is_err());
    assert!(Space::startup(base, Target::Default, true).is_err());
    assert!(Space::startup(base, Target::Existing(b.current.id.clone()), false).is_err());
    assert!(!path.exists() && !base.join("notes.sqlite").exists());
    let db = Space::startup(base, Target::Default, false)
        .unwrap()
        .open_store()
        .unwrap();
    let fallback = open(base);
    assert_eq!(fallback.current, a.current);
    assert!(a.forwarded_notice().is_some());
    assert!(fallback.session(&db, true, false).unwrap().notice.is_some());
    assert!(!path.exists());
    let impostor = Store::open(&path).unwrap();
    note(&impostor);
    assert_eq!(open(base).current, a.current);
    assert_eq!(open(base).session(&db, true, false).unwrap().position, None);
    drop(impostor);
    fs::rename(b.directory(), base.join("removed")).unwrap();
    assert_eq!(open(base).current, a.current);
    assert!(!b.directory().exists());
}
#[test]
fn corrupted_or_copied_config_and_links_are_not_trusted() {
    let tmp = tempdir().unwrap();
    let first = tmp.path().join("profile1");
    let second = tmp.path().join("profile2");
    let a = open(&first);
    let db = a.open_store().unwrap();
    switch(&a, &db, true, Some(note(&db)));
    let b = open(&second);
    let other = b.open_store().unwrap();
    let cfg = second.join("startup.json");
    fs::copy(first.join("startup.json"), &cfg).unwrap();
    let session = open(&second).session(&other, true, false).unwrap();
    assert!(!session.enabled && session.notice.is_some() && session.position.is_none());
    fs::write(&cfg, b"{bad").unwrap();
    assert_eq!(
        open(&second).session(&other, true, false).unwrap().version,
        "invalid"
    );
    b.configure(&other, "invalid", false, false, None).unwrap();
    assert_eq!(
        a.session(&db, true, false).unwrap().position.unwrap().top,
        235
    );
    #[cfg(unix)]
    {
        fs::remove_file(&cfg).unwrap();
        std::os::unix::fs::symlink(first.join("startup.json"), &cfg).unwrap();
        assert!(b.configure(&other, "invalid", true, false, None).is_err());
        assert!(
            open(&second)
                .session(&other, true, false)
                .unwrap()
                .notice
                .is_some()
        );
    }
}

#[test]
fn repeat_main_claim_rotates_writer_and_never_opens_a_replaced_default() {
    let tmp = tempdir().unwrap();
    let base = tmp.path();
    let a = open(base);
    let db = a.open_store().unwrap();
    let cursor = note(&db);
    let lease = switch(&a, &db, true, Some(cursor));
    let again = open(base);
    let second = again.open_store().unwrap();
    let resumed = again.session(&second, true, false).unwrap();
    assert_eq!(resumed.position, Some(cursor));
    assert!(a.save_position(&db, &lease, None).is_err());
    assert!(a.forwarded_notice().is_none());
    assert!(
        again
            .save_position(&second, resumed.lease.as_ref().unwrap(), Some(cursor))
            .is_ok()
    );
    drop(second);
    drop(db);
    let selected = open(base);
    fs::rename(base.join("notes.sqlite"), base.join("saved.sqlite")).unwrap();
    drop(Store::open(base.join("notes.sqlite")).unwrap());
    assert!(Space::startup(base, Target::Default, true).is_err());
    assert!(selected.open_store().is_err());
}

#[cfg(unix)]
#[test]
fn a_symlinked_last_database_cannot_redirect_the_profile() {
    let tmp = tempdir().unwrap();
    let base = tmp.path();
    let a = open(base);
    let db = a.open_store().unwrap();
    let linked = a
        .open(Target::Existing(a.create("recorded").unwrap().id))
        .unwrap();
    let db2 = linked.open_store().unwrap();
    switch(&linked, &db2, true, Some(note(&db2)));
    drop(db2);
    let path = linked.directory().join("notes.sqlite");
    fs::rename(&path, base.join("saved.sqlite")).unwrap();
    std::os::unix::fs::symlink(base.join("notes.sqlite"), &path).unwrap();
    let fallback = open(base);
    assert_eq!(fallback.current, a.current);
    assert!(fallback.session(&db, true, false).unwrap().notice.is_some());
    assert!(db.tree(1).unwrap().is_empty());
    assert!(path.is_symlink());
}
