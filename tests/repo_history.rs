use base64::{Engine, engine::general_purpose::STANDARD};
use obobsang::repository::{create, create_from, list, restore, restore_at};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use tempfile::tempdir;

fn secret() -> String {
    STANDARD.encode([11; 32])
}

fn contents(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut result = BTreeMap::new();
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                result.insert(
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    result
}

#[test]
fn independent_generations_reuse_ciphertext_and_restore_by_id() {
    let root = tempdir().unwrap();
    let data = root.path().join("data");
    let first = root.path().join("first");
    let second = root.path().join("second");
    let third = root.path().join("third");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("笔记"), "before").unwrap();
    fs::write(data.join("empty"), []).unwrap();
    let v1 = create(&data, &first, &secret()).unwrap();
    fs::create_dir(first.join("refs/tags")).unwrap();
    fs::write(first.join("refs/tags/初始"), &v1.id).unwrap();
    fs::write(first.join("full-latest.json"), b"local cache").unwrap();
    let original = contents(&first);
    fs::write(data.join("笔记"), "after").unwrap();
    let v2 = create_from(&data, &second, &secret(), &first).unwrap();
    assert_eq!(contents(&first), original);
    assert!(!second.join("full-latest.json").exists());
    assert_eq!(
        fs::read_to_string(second.join("refs/tags/初始")).unwrap(),
        v1.id
    );
    let old = contents(&first.join("objects"));
    let new = contents(&second.join("objects"));
    assert_eq!(old.len(), 4);
    assert_eq!(new.len(), 6);
    for (path, bytes) in old {
        assert_eq!(new[&path], bytes);
        // A write to the old repository must not affect the new one.
        fs::write(first.join("objects").join(path), b"damaged original").unwrap();
    }
    fs::remove_file(data.join("empty")).unwrap();
    let v3 = create_from(&data, &third, &secret(), &second).unwrap();
    let history = list(&third, &secret()).unwrap();
    assert_eq!(history.len(), 3);
    assert!(
        history
            .windows(2)
            .all(|pair| pair[0].created >= pair[1].created)
    );
    assert_eq!(history.iter().filter(|item| item.latest).count(), 1);
    let head = history.iter().find(|item| item.latest).unwrap();
    assert_eq!(head.id, v3.id);
    assert_eq!(head.files, 1);
    assert_eq!(head.bytes, 5);
    assert_eq!(head.memo, "obobsang");
    for (id, content, empty) in [
        (&v1.id, "before", true),
        (&v2.id, "after", true),
        (&v3.id, "after", false),
    ] {
        let out = root.path().join(id);
        let snapshot = restore_at(&third, &out, &secret(), id).unwrap();
        assert_eq!(&snapshot.id, id);
        assert_eq!(fs::read_to_string(out.join("笔记")).unwrap(), content);
        assert_eq!(out.join("empty").exists(), empty);
        assert!(restore_at(&third, &out, &secret(), id).is_err());
    }
    assert_eq!(
        restore(&third, &root.path().join("latest"), &secret())
            .unwrap()
            .id,
        v3.id
    );
}

#[test]
fn historical_selection_checks_keys_ids_and_uses_no_latest_fallback() {
    let root = tempdir().unwrap();
    let data = root.path().join("data");
    let repo = root.path().join("repo");
    let out = root.path().join("out");
    let wrong = STANDARD.encode([12; 32]);
    fs::create_dir(&data).unwrap();
    fs::write(data.join("file"), "text").unwrap();
    let first = create(&data, &repo, &secret()).unwrap();
    assert!(list(&repo, &wrong).is_err());
    assert!(restore_at(&repo, &out, &wrong, &first.id).is_err());
    assert!(create_from(&data, &out, &wrong, &repo).is_err());
    assert!(!out.exists());
    for id in ["../outside", "latest", &"a".repeat(40)] {
        assert!(restore_at(&repo, &out, &secret(), id).is_err());
        assert!(!out.exists());
    }
    fs::remove_file(repo.join("refs/latest")).unwrap();
    assert!(restore(&repo, &out, &secret()).is_err());
    restore_at(&repo, &out, &secret(), &first.id).unwrap();
    assert_eq!(fs::read_to_string(out.join("file")).unwrap(), "text");
}

#[test]
fn incomplete_or_damaged_history_cannot_be_published() {
    let root = tempdir().unwrap();
    let data = root.path().join("data");
    let repo = root.path().join("repo");
    let out = root.path().join("out");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("original"), "history only").unwrap();
    create(&data, &repo, &secret()).unwrap();
    fs::remove_file(data.join("original")).unwrap();
    fs::write(data.join("new"), "not in previous repo").unwrap();
    let mut objects = contents(&repo.join("objects"));
    let (relative, original) = objects.pop_first().unwrap();
    let target = repo.join("objects").join(relative);
    fs::remove_file(&target).unwrap();
    assert!(create_from(&data, &out, &secret(), &repo).is_err());
    assert!(!out.exists());
    let mut damaged = original;
    damaged[12] ^= 1;
    fs::write(target, damaged).unwrap();
    assert!(create_from(&data, &out, &secret(), &repo).is_err());
    assert!(!out.exists());
}

#[test]
fn refuses_source_overlap_and_existing_destinations() {
    let root = tempdir().unwrap();
    let data = root.path().join("data");
    let repo = root.path().join("repo");
    let out = root.path().join("out");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("file"), "text").unwrap();
    create(&data, &repo, &secret()).unwrap();
    let before = contents(&repo);
    assert!(create_from(&data, &repo.join("new"), &secret(), &repo).is_err());
    assert!(create_from(&data, &data.join("new"), &secret(), &repo).is_err());
    assert!(create_from(&repo.join("objects"), &out, &secret(), &repo).is_err());
    assert!(create_from(&data, &repo, &secret(), &repo).is_err());
    assert_eq!(contents(&repo), before);
    assert!(!out.exists());
}

#[test]
fn malformed_index_and_dangling_tag_abort_new_generation() {
    let root = tempdir().unwrap();
    let data = root.path().join("data");
    let repo = root.path().join("repo");
    let out = root.path().join("out");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("file"), "text").unwrap();
    let first = create(&data, &repo, &secret()).unwrap();
    fs::create_dir(repo.join("refs/tags")).unwrap();
    fs::write(repo.join("refs/tags/missing"), "a".repeat(40)).unwrap();
    assert!(create_from(&data, &out, &secret(), &repo).is_err());
    assert!(!out.exists());
    fs::write(repo.join("refs/tags/missing"), &first.id).unwrap();
    fs::copy(
        repo.join("indexes").join(&first.id),
        repo.join("indexes").join("b".repeat(40)),
    )
    .unwrap();
    assert!(list(&repo, &secret()).is_err());
    assert!(create_from(&data, &out, &secret(), &repo).is_err());
    assert!(!out.exists());
    // Damage to an unrelated index must not prevent recovery by a known good ID.
    restore_at(&repo, &out, &secret(), &first.id).unwrap();
}
