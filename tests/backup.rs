use obobsang::{Store, backup};

#[test]
fn backup_includes_committed_wal_and_is_independent() {
    let root = tempfile::tempdir().unwrap();
    let original = root.path().join("live.sqlite");
    let archive = root.path().join("backup.sqlite");
    let copy = root.path().join("copy.sqlite");
    let db = Store::open(&original).unwrap();
    let id = db.daily(1, "2024-01-01").unwrap();
    let revision = db
        .attach(id, db.get(id).unwrap().revision, "file.txt", b"abc")
        .unwrap();
    db.trash(id, revision, true).unwrap();
    db.backup(&archive).unwrap();
    assert!(db.backup(&archive).is_err());
    db.daily(1, "2024-01-02").unwrap();
    backup::check_file(&archive).unwrap();
    backup::copy_from(&archive, &copy).unwrap();
    let restored = Store::open(copy).unwrap();
    assert!(restored.get(id).unwrap().trash);
    assert_eq!(
        restored.history(id).unwrap().len(),
        db.history(id).unwrap().len()
    );
    let asset = restored.assets(id).unwrap().remove(0);
    assert_eq!(restored.asset_bytes(asset.id).unwrap(), b"abc");
    assert_eq!(
        db.tree(1).unwrap().len(),
        restored.tree(1).unwrap().len() + 1
    );
}
#[test]
fn rejects_unrelated_or_corrupt_files_without_publishing_output() {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("bad.sqlite");
    let output = root.path().join("out.sqlite");
    for data in [b"".as_slice(), b"not sqlite"] {
        std::fs::write(&input, data).unwrap();
        assert!(backup::copy_from(&input, &output).is_err());
        assert!(!output.exists());
    }
}

#[test]
fn cli_round_trip_does_not_replace_existing_files() {
    let root = tempfile::tempdir().unwrap();
    let db = Store::open(root.path().join("source.sqlite")).unwrap();
    let id = db.daily(1, "2024-12-31").unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_obobsang-cli"))
            .current_dir(root.path())
            .args(args)
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(run(&["backup", "source.sqlite", "backup.sqlite"]));
    assert!(run(&["check", "backup.sqlite"]));
    assert!(!run(&["restore", "backup.sqlite", "source.sqlite"]));
    assert!(run(&["restore", "backup.sqlite", "restored.sqlite"]));
    let restored = Store::open(root.path().join("restored.sqlite")).unwrap();
    assert_eq!(restored.get(id).unwrap().title, "2024-12-31");
}
