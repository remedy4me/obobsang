#![cfg(target_os = "linux")]

#[path = "../src/renderer/workspace_backup.rs"]
mod backup;
use obobsang::Store;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};
use uuid::Uuid;

fn create(profile: &Path) -> Store {
    fs::create_dir_all(profile).unwrap();
    let store = Store::open(profile.join("notes.sqlite")).unwrap();
    store.renderer_prepare().unwrap();
    store
}

#[test]
fn snapshots_committed_edits_only_and_leaves_source_and_other_files_alone() {
    let base = tempfile::tempdir().unwrap();
    let profile = base.path().join("private");
    let store = create(&profile);
    let destination = base.path().join("备份");
    fs::create_dir(&destination).unwrap();
    let first = store.daily(1, "2026-12-01").unwrap();
    let original = profile.join("notes.sqlite");
    let wal = profile.join("notes.sqlite-wal");
    let before = (fs::read(&original).unwrap(), fs::read(&wal).unwrap());
    for file in [
        "renderer-recovery.sqlite",
        "renderer-storage.sqlite",
        "outside.txt",
    ] {
        fs::write(profile.join(file), b"separate profile data").unwrap();
    }
    let name = backup::save(&store, &profile, &destination).unwrap();
    assert!(name.starts_with("obobsang-notes-") && name.ends_with(".sqlite"));
    assert_eq!(Path::new(&name).components().count(), 1);
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 1);
    assert_eq!(
        (fs::read(&original).unwrap(), fs::read(&wal).unwrap()),
        before
    );
    let archive = destination.join(&name);
    assert_eq!(archive.metadata().unwrap().permissions().mode() & 0o077, 0);
    let second = store.daily(1, "2026-12-02").unwrap();
    let next = backup::save(&store, &profile, &destination).unwrap();
    assert_ne!(name, next);
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 2);
    let old = Store::read_only(&archive).unwrap();
    assert_eq!(old.get(first).unwrap().title, "2026-12-01");
    assert!(old.get(second).is_err());
    let new = Store::read_only(destination.join(next)).unwrap();
    assert_eq!(new.get(second).unwrap().title, "2026-12-02");
}

#[test]
fn no_clobber_and_failed_snapshot_cleanup() {
    let base = tempfile::tempdir().unwrap();
    let profile = base.path().join("profile");
    let store = create(&profile);
    let out = base.path().join("private-backups");
    fs::create_dir(&out).unwrap();
    let id = Uuid::new_v4();
    let output = out.join(format!("obobsang-notes-{}.sqlite", id.simple()));
    fs::write(&output, b"existing").unwrap();
    let err = backup::save_with_id(&store, &profile, &out, id).unwrap_err();
    assert!(!err.contains("private-backups"));
    assert_eq!(fs::read(&output).unwrap(), b"existing");
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
    let alt = rusqlite::Connection::open(profile.join("notes.sqlite")).unwrap();
    alt.execute_batch("PRAGMA user_version=999").unwrap();
    assert!(backup::save(&store, &profile, &out).is_err());
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
    assert_eq!(fs::read(&output).unwrap(), b"existing");
}

#[test]
fn rejects_unsafe_directories_and_managed_profile_destinations() {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("profile");
    let profile = root.join(".renderer-profiles/child");
    let store = create(&profile);
    let real = base.path().join("real");
    let out = real.join("backups");
    fs::create_dir_all(&out).unwrap();
    let alias = base.path().join("alias");
    symlink(&real, &alias).unwrap();
    let sibling = root.join("subdirectory");
    fs::create_dir(&sibling).unwrap();
    let missing = base.path().join("missing");
    let file = base.path().join("plain-file");
    fs::write(&file, b"keep").unwrap();
    for dest in [
        &profile,
        &root,
        &sibling,
        &alias,
        &alias.join("backups"),
        &real.join("../real"),
        &file,
        &missing,
        Path::new("."),
    ] {
        assert!(backup::save(&store, &profile, dest).is_err(), "{dest:?}");
    }
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    assert!(!missing.exists());
    assert_eq!(fs::read(&file).unwrap(), b"keep");
    assert!(backup::save(&store, &profile, &out).is_ok());
}

#[test]
fn missing_or_linked_source_is_never_recreated_or_followed() {
    let base = tempfile::tempdir().unwrap();
    let profile = base.path().join("profile");
    let store = create(&profile);
    let out = base.path().join("backups");
    fs::create_dir(&out).unwrap();
    let live = profile.join("notes.sqlite");
    let alias = base.path().join("alias");
    symlink(&profile, &alias).unwrap();
    assert!(backup::save(&store, &alias, &out).is_err());
    let journal = profile.join("notes.sqlite-journal");
    symlink(base.path().join("nonexistent"), &journal).unwrap();
    assert!(backup::save(&store, &profile, &out).is_err());
    fs::remove_file(journal).unwrap();
    let extra = base.path().join("linked.sqlite");
    fs::hard_link(&live, &extra).unwrap();
    assert!(backup::save(&store, &profile, &out).is_err());
    fs::remove_file(&live).unwrap();
    assert!(backup::save(&store, &profile, &out).is_err());
    assert!(!live.exists());
    symlink(&extra, &live).unwrap();
    assert!(backup::save(&store, &profile, &out).is_err());
    assert!(live.is_symlink());
    fs::remove_file(&live).unwrap();
    fs::write(&live, b"damaged").unwrap();
    assert!(backup::save(&store, &profile, &out).is_err());
    assert_eq!(fs::read(&live).unwrap(), b"damaged");
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
}
