#![cfg(target_os = "linux")]

use base64::{Engine, engine::general_purpose::STANDARD};
use obobsang::repository::{
    self,
    merge::{self, Choice, Delta, Preview, Side},
};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};
use tempfile::TempDir;
use uuid::Uuid;

const BOX: &str = "20250101000000-aaaaaaa";
const DOC: &str = "20250101000001-bbbbbbb";
const CHILD: &str = "20250101000002-ccccccc";
const AV: &str = "20250101000003-ddddddd";

struct Test {
    dir: TempDir,
    key: String,
    repos: [PathBuf; 3],
}

type Files<'a> = &'a [(&'a str, &'a str, u64)];

impl Test {
    fn new(base: Files, local: Files, cloud: Files) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let key =
            STANDARD.encode([Uuid::new_v4().into_bytes(), Uuid::new_v4().into_bytes()].concat());
        let repos = std::array::from_fn(|i| {
            let data = dir.path().join(format!("data-{i}"));
            let repo = dir.path().join(format!("repo-{i}"));
            let files = [base, local, cloud][i];
            for (path, text, mtime) in files.iter().chain([("anchor", "fixed", 0)].iter()) {
                let path = data.join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, text).unwrap();
                fs::File::open(path)
                    .unwrap()
                    .set_modified(UNIX_EPOCH + Duration::from_millis(1_735_689_600_000 + mtime))
                    .unwrap();
            }
            repository::create(&data, &repo, &key).unwrap();
            repo
        });
        Self { dir, key, repos }
    }
    fn preview(&self) -> Preview {
        let [b, l, c] = &self.repos;
        merge::preview(b, l, c, &self.key).unwrap()
    }
    fn out(&self) -> PathBuf {
        self.dir.path().join("merged")
    }
    fn apply(&self, token: &str, choices: Vec<Choice>) -> obobsang::Result<repository::Snapshot> {
        let [b, l, c] = &self.repos;
        merge::apply(b, l, c, &self.out(), &self.key, token, choices)
    }
    fn fail(&self, token: &str, choices: Vec<Choice>) {
        assert!(self.apply(token, choices).is_err());
        assert!(!self.out().exists());
        assert!(fs::read_dir(self.dir.path()).unwrap().all(|p| {
            !p.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".obobsang-")
        }));
    }
    fn restore(&self) -> PathBuf {
        let data = self.dir.path().join("restored");
        repository::restore(&self.out(), &data, &self.key).unwrap();
        data
    }
}
fn choice(path: &str, side: Side) -> Choice {
    Choice {
        path: path.into(),
        side,
    }
}
fn all(preview: &Preview, side: Side) -> Vec<Choice> {
    preview
        .changes
        .iter()
        .filter(|c| c.conflict.is_some())
        .map(|c| choice(&c.path, side))
        .collect()
}

#[test]
fn choices_must_be_explicit_complete_and_unique() {
    let t = Test::new(
        &[
            ("edit", "base", 0),
            ("remove", "former", 0),
            ("other", "initial", 0),
        ],
        &[
            ("edit", "aaaa", 1),
            ("local", "new", 0),
            ("other", "modified", 1),
        ],
        &[
            ("edit", "bbbb", 1),
            ("remove", "updated", 2),
            ("remote", "new", 1),
        ],
    );
    let p = t.preview();
    assert_eq!(p.token, t.preview().token);
    assert_eq!(p.conflicts, 3);
    t.fail(&p.token, vec![]);
    let mut dup = all(&p, Side::Local);
    dup.push(choice("/edit", Side::Cloud));
    t.fail(&p.token, dup);
    let mut extra = all(&p, Side::Cloud);
    extra.push(choice("/local", Side::Local));
    t.fail(&p.token, extra);
    t.apply(
        &p.token,
        vec![
            choice("/edit", Side::Local),
            choice("/remove", Side::Cloud),
            choice("/other", Side::Cloud),
        ],
    )
    .unwrap();
    let restored = t.restore();
    for (name, body) in [
        ("edit", "aaaa"),
        ("remove", "updated"),
        ("local", "new"),
        ("remote", "new"),
    ] {
        assert_eq!(fs::read_to_string(restored.join(name)).unwrap(), body);
    }
    assert!(!restored.join("other").exists());
    assert_eq!(
        fs::metadata(t.out()).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(repository::list(&t.out(), &t.key).unwrap().len(), 4);
    for (id, text) in [(&p.base, "base"), (&p.local, "aaaa"), (&p.cloud, "bbbb")] {
        let target = t.dir.path().join(id);
        repository::restore_at(&t.out(), &target, &t.key, id).unwrap();
        assert_eq!(fs::read_to_string(target.join("edit")).unwrap(), text);
    }
}

#[test]
fn metadata_seven_minutes_and_temporary_files() {
    let data = [
        ("m", "same", 0),
        ("s", "same", 0),
        ("x", "old", 0),
        ("y", "old", 0),
    ];
    let t = Test::new(
        &data,
        &[
            ("m", "same", 5),
            ("s", "same", 30),
            ("x", "aa", 1),
            ("y", "aa", 1),
        ],
        &[
            ("m", "same", 1500),
            ("s", "same", 14),
            ("x", "bb", 420001),
            ("y", "bb", 420002),
            ("skip.tmp", "cache", 80),
        ],
    );
    let p = t.preview();
    assert_eq!(p.conflicts, 2);
    let find = |path: &str| p.changes.iter().find(|c| c.path == path).unwrap();
    assert_eq!(find("/m").cloud_delta, Delta::Metadata);
    assert_eq!(find("/m").suggested, Side::Cloud);
    assert!(!p.changes.iter().any(|c| c.path == "/s"));
    assert_eq!(find("/x").suggested, Side::Local);
    assert_eq!(find("/y").suggested, Side::Cloud);
    assert_eq!(find("/skip.tmp").suggested, Side::Local);
    t.apply(&p.token, all(&p, Side::Cloud)).unwrap();
    let restored = t.restore();
    assert!(!restored.join("skip.tmp").exists());
    assert_eq!(
        fs::metadata(restored.join("m"))
            .unwrap()
            .modified()
            .unwrap(),
        UNIX_EPOCH + Duration::from_millis(1_735_689_601_500)
    );
}

#[test]
fn moved_document_and_child_require_a_coherent_choice() {
    let parent = format!("{BOX}/{DOC}.sy");
    let child = format!("{BOX}/{DOC}/{CHILD}.sy");
    let moved = format!("{BOX}/{AV}/{DOC}.sy");
    let moved_child = format!("{BOX}/{AV}/{DOC}/{CHILD}.sy");
    let t = Test::new(
        &[(&parent, "parent", 0), (&child, "child", 0)],
        &[(&moved, "parent", 0), (&moved_child, "child", 0)],
        &[(&parent, "parent", 0), (&child, "new child", 3)],
    );
    let p = t.preview();
    assert_eq!(p.conflicts, 2);
    let parent_key = format!("/{parent}");
    let child_key = format!("/{child}");
    let item = p.changes.iter().find(|c| c.path == parent_key).unwrap();
    assert_eq!(item.local_delta, Delta::Move);
    assert_eq!(item.related, std::slice::from_ref(&child_key));
    t.fail(
        &p.token,
        vec![
            choice(&parent_key, Side::Local),
            choice(&child_key, Side::Cloud),
        ],
    );
    t.apply(&p.token, all(&p, Side::Cloud)).unwrap();
    let data = t.restore();
    assert_eq!(fs::read_to_string(data.join(child)).unwrap(), "new child");
    assert!(data.join(parent).exists() && !data.join(moved).exists());
}

#[test]
fn two_different_destinations_never_duplicate_an_active_document() {
    let a = format!("{BOX}/{DOC}.sy");
    let b = format!("{BOX}/{CHILD}/{DOC}.sy");
    let c = format!("{BOX}/{AV}/{DOC}.sy");
    let t = Test::new(&[(&a, "base", 0)], &[(&b, "edited", 1)], &[(&c, "base", 2)]);
    let p = t.preview();
    assert_eq!(p.conflicts, 1);
    assert_eq!(p.changes[0].conflict, Some("divergent-move"));
    assert_eq!(p.changes[0].local_delta, Delta::MoveModify);
    t.apply(&p.token, all(&p, Side::Local)).unwrap();
    let data = t.restore();
    assert!(data.join(b).exists() && !data.join(c).exists() && !data.join(a).exists());
}

#[test]
fn dependencies_protect_blocks_scoped_assets_and_attribute_views() {
    let doc = format!("{BOX}/{DOC}.sy");
    let target = format!("{BOX}/{CHILD}.sy");
    let av = format!("storage/av/{AV}.json");
    let reference=serde_json::json!({"Type":"NodeDocument","ID":DOC,"Children":[
        {"TextMarkBlockRefID":CHILD},{"AttributeViewID":AV},{"TextMarkAHref":"assets/a%20b.txt?x=1"}]}).to_string();
    let title = serde_json::json!({"ID":CHILD,"Type":"NodeDocument"}).to_string();
    let shared = [
        (&av[..], "{}", 1),
        (&target[..], &title[..], 1),
        ("assets/a b.txt", "body", 1),
    ];
    let mut local = shared.to_vec();
    local.push((&doc, &reference, 10));
    let t = Test::new(&shared, &local, &[]);
    let p = t.preview();
    assert_eq!(p.unscanned, 0);
    assert_eq!(p.conflicts, 4);
    let key = format!("/{doc}");
    assert_eq!(
        p.changes
            .iter()
            .find(|c| c.path == key)
            .unwrap()
            .related
            .len(),
        3
    );
    let mut choices = all(&p, Side::Cloud);
    choices.iter_mut().find(|c| c.path == key).unwrap().side = Side::Local;
    t.fail(&p.token, choices);
    t.apply(&p.token, all(&p, Side::Local)).unwrap();
    assert!(t.restore().join(&av).exists());

    let scoped = format!("{BOX}/assets/a b.txt");
    let global = ("assets/a b.txt", "body", 0);
    let t = Test::new(
        &[global],
        &[global, (&doc, &reference, 10)],
        &[global, (&scoped, "different", 10)],
    );
    assert_eq!(t.preview().conflicts, 2);
}

#[test]
fn no_file_directory_confusion_or_conflicting_case_aliases() {
    let t = Test::new(
        &[],
        &[("file", "one", 0), ("Case", "one", 0)],
        &[("file/inside", "two", 0), ("case", "two", 0)],
    );
    let p = t.preview();
    assert_eq!(p.conflicts, 4);
    let mut both = all(&p, Side::Local);
    both.iter_mut()
        .find(|v| v.path == "/file/inside")
        .unwrap()
        .side = Side::Cloud;
    t.fail(&p.token, both);
    t.apply(&p.token, all(&p, Side::Cloud)).unwrap();
    let data = t.restore();
    assert!(data.join("file/inside").exists() && data.join("case").exists());
}

#[test]
fn keep_key_changes_together_with_their_notebook_and_protect_ignored_removes() {
    let doc = format!("{BOX}/{DOC}.sy");
    let key = format!("{BOX}/.siyuan/notebook-crypto-backup.json");
    let t = Test::new(
        &[
            (&key, "previous", 0),
            (&doc, "previous", 0),
            ("file", "keep", 0),
        ],
        &[(&key, "new", 1), (&doc, "previous", 0), ("file", "keep", 0)],
        &[
            (&key, "previous", 0),
            (&doc, "edited", 1),
            (".siyuan/syncignore", "file", 0),
        ],
    );
    let p = t.preview();
    assert_eq!(p.conflicts, 3);
    assert_eq!(
        p.changes
            .iter()
            .find(|v| v.path == "/file")
            .unwrap()
            .conflict,
        Some("syncignore-remove")
    );
    let mut choices = all(&p, Side::Local);
    choices
        .iter_mut()
        .find(|v| v.path.ends_with(".sy"))
        .unwrap()
        .side = Side::Cloud;
    t.fail(&p.token, choices);
}

#[test]
fn reject_stale_inputs_wrong_key_and_unsafe_destinations() {
    let t = Test::new(&[], &[("x", "content", 0)], &[]);
    let p = t.preview();
    let [b, l, c] = &t.repos;
    assert!(merge::preview(b, l, c, &STANDARD.encode([9u8; 32])).is_err());
    let alias = t.dir.path().join("alias");
    symlink(l, &alias).unwrap();
    assert!(merge::preview(b, &alias, c, &t.key).is_err());
    for path in [
        l.join("nested"),
        alias.join("nested"),
        b.clone(),
        t.dir.path().to_owned(),
    ] {
        assert!(merge::apply(b, l, c, &path, &t.key, &p.token, vec![]).is_err());
    }
    assert!(!l.join("nested").exists());
    t.fail("wrong", vec![]);
    assert!(merge::apply(b, c, l, &t.out(), &t.key, &p.token, vec![]).is_err());
    let path = first_file(&l.join("objects"));
    let mut raw = fs::read(&path).unwrap();
    raw[8] ^= 1;
    fs::write(&path, raw).unwrap();
    t.fail(&p.token, vec![]);
}

fn first_file(root: &Path) -> PathBuf {
    let path = fs::read_dir(root).unwrap().next().unwrap().unwrap().path();
    if path.is_dir() {
        first_file(&path)
    } else {
        path
    }
}

#[test]
fn concurrent_applies_cannot_replace_each_other() {
    let t = Test::new(
        &[("file", "base", 0)],
        &[("file", "local", 1)],
        &[("file", "cloud", 2)],
    );
    let p = t.preview();
    let results = std::thread::scope(|scope| {
        let a = scope.spawn(|| t.apply(&p.token, all(&p, Side::Local)));
        let b = scope.spawn(|| t.apply(&p.token, all(&p, Side::Cloud)));
        [a.join().unwrap(), b.join().unwrap()]
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    let text = fs::read_to_string(t.restore().join("file")).unwrap();
    assert_eq!(text, if results[0].is_ok() { "local" } else { "cloud" });
}
