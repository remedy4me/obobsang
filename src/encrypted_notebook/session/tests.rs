use super::*;
use crate::encrypted_notebook::{keys, notebook, parse};
use std::{cell::Cell, fs, os::unix::fs::symlink};
use tempfile::TempDir;

const BOOK: &str = "20261203120000-book001";
const DOC: &str = "20261203120001-note001";
const CHILD: &str = "20261203120002-note002";
const TEXT: &str = "临时会话合成正文";
const CHANGE: &str = "仅在内存中进行文字替换";

// Test-only lifetime probe. Production fields already wipe on Drop via
// Zeroizing. The counters never record key bytes or passwords.
thread_local! {
    static DROPPED: Cell<usize> = const { Cell::new(0) };
}
impl Drop for keys::Keys {
    fn drop(&mut self) {
        DROPPED.set(DROPPED.get() + 1);
    }
}

struct Fixture {
    root: TempDir,
    path: PathBuf,
    password: Zeroizing<String>,
}

fn password() -> Zeroizing<String> {
    Zeroizing::new(keys::hex(&keys::random::<24>().unwrap()))
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("input");
        let path = source.join(BOOK);
        let password = password();
        let conf = parse(&notebook::new_config("合成样本", 1)).unwrap();
        let keys = seal_config(&source, BOOK, &password, conf).unwrap();
        for (id, parent) in [(DOC, String::new()), (CHILD, format!("{DOC}/"))] {
            let body = serde_json::json!({"ID":id,"Spec":"2","Type":"NodeDocument",
            "Properties":{"id":id,"title":"合成标题","updated":"20261203120100"},
            "Children":[{"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":TEXT}]}]});
            let raw = Zeroizing::new(format!("\u{feff}{body}\n"));
            let bytes = keys::seal(
                &keys.file,
                &format!("siyuan:file:{BOOK}:{id}.sy"),
                raw.as_bytes(),
            )
            .unwrap();
            paths::write(&path, &format!("{parent}{id}.sy"), &bytes).unwrap();
        }
        drop(keys);
        DROPPED.set(0);
        Self {
            root,
            path,
            password,
        }
    }
    fn open(&self) -> Session {
        Session::unlock(&self.path, &self.password, None).unwrap()
    }
    fn output(&self) -> PathBuf {
        self.root.path().join("new")
    }
    fn doc(&self) -> PathBuf {
        self.path.join(format!("{DOC}.sy"))
    }
}

fn edit() -> Vec<Edit> {
    vec![Edit::Text {
        path: vec![0, 0],
        text: CHANGE.into(),
    }]
}

#[test]
fn memory_only_lifecycle_no_derived_keys_between_calls() {
    fn wipes_on_drop<T: zeroize::ZeroizeOnDrop>() {}
    wipes_on_drop::<keys::Key>();
    wipes_on_drop::<aes::Aes256>();
    let f = Fixture::new();
    let mut s = f.open();
    assert_eq!(DROPPED.get(), 1);
    check_memory(&s.editor().unwrap().db.0).unwrap();
    assert!(!s.is_dirty() && !s.is_locked());
    let tree = s.tree().unwrap();
    assert_eq!(tree.len(), 2);
    assert_eq!(tree[1].parent, Some(tree[0].id));
    let id = tree[0].id;
    let rev = s.edit(id, 1, edit()).unwrap();
    assert!(s.is_dirty());
    assert!(s.get(id).unwrap().body.contains(CHANGE));
    assert!(matches!(s.edit(id, 1, edit()), Err(Error::Conflict)));
    assert!(s.edit(id, rev, vec![Edit::Delete { index: 0 }]).is_err());
    assert_eq!(s.history(id).unwrap().len(), 1);
    let restored = s.restore(id, rev, 1).unwrap();
    assert!(s.get(id).unwrap().body.contains(TEXT));
    s.edit(id, restored, edit()).unwrap();
    s.lock();
    s.lock();
    assert!(s.is_locked() && !s.is_dirty());
    assert!(s.get(id).is_err() && s.tree().is_err() && s.history(id).is_err());
    assert!(s.display_document(id, 1).is_err() && s.edit(id, 1, edit()).is_err());
    assert!(
        s.restore(id, 1, 1).is_err() && s.save_as(&f.output(), &f.password, &password()).is_err()
    );
    let mut discarded = f.open();
    assert!(discarded.get(id).unwrap().body.contains(TEXT));
    discarded.edit(id, 1, edit()).unwrap();
    drop(discarded);
    assert_eq!(DROPPED.get(), 2);
    assert!(!f.output().exists());
    assert!(f.open().get(id).unwrap().body.contains(TEXT));
}

#[test]
fn save_rekeys_atomically_checks_credentials_and_closes_only_on_success() {
    let f = Fixture::new();
    let raw = fs::read(f.doc()).unwrap();
    let mut s = f.open();
    let next = password();
    let out = f.output();
    let id = s.tree().unwrap()[0].id;
    s.edit(id, 1, edit()).unwrap();
    assert!(s.save_as(&out, &password(), &next).is_err());
    assert!(s.save_as(&out, &f.password, " ").is_err());
    assert!(
        s.save_as(&f.path.join("unsafe"), &f.password, &next)
            .is_err()
    );
    assert!(s.save_as(f.root.path(), &f.password, &next).is_err());
    assert!(!out.exists() && s.is_dirty());
    let old = DROPPED.get();
    let report = s.save_as(&out, &f.password, &next).unwrap();
    assert_eq!(DROPPED.get(), old + 2);
    assert!(s.is_locked());
    assert_eq!(report.documents, 2);
    let copy = out.join(BOOK);
    assert!(Session::unlock(&copy, &f.password, None).is_err());
    let updated = Session::unlock(&copy, &next, None).unwrap();
    assert!(updated.get(id).unwrap().body.contains(CHANGE));
    assert!(updated.get(id + 1).unwrap().body.contains(TEXT));
    let original = f.open();
    assert!(
        current(
            &original.editor().unwrap().db.0,
            &format!("{DOC}/{CHILD}.sy"),
            CHILD
        )
        .unwrap()
        .as_slice()
            == current(
                &updated.editor().unwrap().db.0,
                &format!("{DOC}/{CHILD}.sy"),
                CHILD
            )
            .unwrap()
            .as_slice()
    );
    assert!(fs::read(f.doc()).unwrap() == raw);
    let new = fs::read(copy.join(format!("{DOC}.sy"))).unwrap();
    assert!(new.starts_with(b"SENC") && new != raw);
    assert!(!new.windows(CHANGE.len()).any(|v| v == CHANGE.as_bytes()));
}

#[test]
fn rejects_stale_symlink_corruption_and_releases_keys_after_failure() {
    let f = Fixture::new();
    let doc = f.doc();
    let raw = fs::read(&doc).unwrap();
    let mut session = f.open();
    let replacement = f.root.path().join("replacement");
    fs::write(&replacement, &raw).unwrap();
    fs::rename(&replacement, &doc).unwrap(); // same bytes, different inode
    assert!(
        session
            .save_as(&f.output(), &f.password, &password())
            .is_err()
    );
    let mut damaged = raw.clone();
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(&doc, &damaged).unwrap();
    let old = DROPPED.get();
    assert!(Session::unlock(&f.path, &f.password, None).is_err());
    assert_eq!(DROPPED.get(), old + 1);
    fs::write(&doc, &raw).unwrap();
    let mut s = f.open();
    let external = f.root.path().join("link");
    symlink(&f.path, &external).unwrap();
    assert!(
        s.save_as(&external.join("reject"), &f.password, &password())
            .is_err()
    );
    // Inject a post-key-derivation failure during writing and assert that
    // both old and new keys and the partially populated stage are gone.
    let old = DROPPED.get();
    s.editor()
        .unwrap()
        .db
        .0
        .execute(
            "UPDATE main.notes SET source_path='broken' WHERE source_id=?",
            [CHILD],
        )
        .unwrap();
    assert!(s.save_as(&f.output(), &f.password, &password()).is_err());
    assert_eq!(DROPPED.get(), old + 2);
    assert_eq!(fs::read_dir(f.root.path()).unwrap().count(), 2);
    assert!(!f.output().exists());
}

#[test]
fn exact_undo_and_external_backup_change_abort() {
    let f = Fixture::new();
    let backup = f.root.path().join("external.json");
    let original = f.path.parent().unwrap().join(BACKUP);
    fs::copy(&original, &backup).unwrap();
    let mut s = Session::unlock(&f.path, &f.password, Some(&backup)).unwrap();
    let id = s.tree().unwrap()[0].id;
    let before = current(&s.editor().unwrap().db.0, &format!("{DOC}.sy"), DOC).unwrap();
    let changed = s.edit(id, 1, edit()).unwrap();
    assert!(s.restore(id, 1, 1).is_err());
    s.restore(id, changed, 1).unwrap();
    let after = current(&s.editor().unwrap().db.0, &format!("{DOC}.sy"), DOC).unwrap();
    assert!(before.as_slice() == after.as_slice());
    let mut bytes = fs::read(&backup).unwrap();
    bytes.push(b'\n'); // still valid JSON, but no longer the same backup
    fs::write(&backup, bytes).unwrap();
    let old = DROPPED.get();
    assert!(
        matches!(s.save_as(&f.output(),&f.password,&password()),Err(Error::Invalid(msg)) if msg.contains("已变化"))
    );
    assert_eq!(DROPPED.get(), old);
    assert!(!s.is_locked() && !f.output().exists());
}

#[test]
fn cancellation_never_publishes_or_discards_the_live_editor() {
    let f = Fixture::new();
    let cancel = AtomicBool::new(true);
    assert!(Session::unlock_cancellable(&f.path, &f.password, None, &cancel).is_err());
    let mut session = f.open();
    let id = session.tree().unwrap()[0].id;
    session.edit(id, 1, edit()).unwrap();
    let target = f.output();
    assert!(
        session
            .save_as_cancellable(&target, &f.password, &password(), &cancel)
            .is_err()
    );
    assert!(!target.exists() && session.is_dirty() && !session.is_locked());
    assert!(session.get(id).unwrap().body.contains(CHANGE));
    cancel.store(false, std::sync::atomic::Ordering::Relaxed);
    session
        .save_as_cancellable(&target, &f.password, &password(), &cancel)
        .unwrap();
    assert!(session.is_locked() && target.is_dir());
}
