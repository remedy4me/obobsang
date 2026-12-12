#![cfg(target_os = "linux")]
use obobsang::{
    Draft, Store,
    book_state::Change,
    native_history::{Query, Report},
};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};
use tempfile::TempDir;
const BOOK: &str = "20261027110000-box0001";
const OTHER: &str = "20261027110000-box0002";
const DOC: &str = "20261027110000-doc0001";
const ORPHAN: &str = "20261027110000-doc0002";
const SIBLING: &str = "20261027110000-doc0003";
const BLOCK: &str = "20261027110000-par0001";
const FOREIGN: &str = "20261027110000-par0002";
const UPDATE: &str = "2025-02-03-102030-update";
const DELETE: &str = "2025-02-04-111213-delete";

fn write(path: impl AsRef<Path>, data: impl AsRef<[u8]>) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}
fn doc(id: &str, block: &str, body: &str) -> Value {
    json!({"ID":id,"Type":"NodeDocument","Spec":"2","Properties":{"id":id,"title":"同名文档"},
        "Children":[{"ID":block,"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":body}]}]})
}
struct Setup {
    tmp: TempDir,
    db: Store,
    book: i64,
    id: i64,
    other: i64,
    root: PathBuf,
}
impl Setup {
    fn new(single: bool) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("workspace");
        for folder in [BOOK, OTHER] {
            write(
                root.join(format!("data/{folder}/.siyuan/conf.json")),
                json!({"name":folder,"closed":false}).to_string(),
            );
        }
        write(
            root.join(format!("data/{BOOK}/{DOC}.sy")),
            doc(DOC, BLOCK, "本地正文").to_string(),
        );
        write(
            root.join(format!("data/{OTHER}/{SIBLING}.sy")),
            doc(SIBLING, FOREIGN, "不可见").to_string(),
        );
        let mut db = Store::open(tmp.path().join("state.sqlite")).unwrap();
        let report = db
            .import_workspace(&if single {
                root.join("data").join(BOOK)
            } else {
                root.clone()
            })
            .unwrap();
        let book = report.books[0];
        let id = db.tree(book).unwrap()[0].id;
        Self {
            tmp,
            db,
            book,
            id,
            other: *report.books.last().unwrap(),
            root,
        }
    }
    fn seed(&self, stamp: &str, key: &str, content: Value) -> PathBuf {
        let file = self.root.join(format!("history/{stamp}/{BOOK}/{key}.sy"));
        write(&file, content.to_string());
        file
    }
    fn import(&self) -> obobsang::Result<Report> {
        let batch = self
            .db
            .history_source(self.book)?
            .read(&self.root.join("history"), "", "")?;
        self.db.import_native_history(batch)
    }
    fn change(&self, book: i64, action: Change) {
        self.db
            .change_book(book, &self.db.book_catalog().unwrap().stamp, action)
            .unwrap()
    }
}

#[test]
fn import_search_compare_recover_undo_and_unchanged_originals() {
    let s = Setup::new(false);
    let old = doc(DOC, BLOCK, "此前的正文");
    let first = s.seed(UPDATE, DOC, old.clone());
    s.seed(
        DELETE,
        &format!("{DOC}/{ORPHAN}"),
        doc(ORPHAN, "20261027110000-par0099", "被删除"),
    );
    write(
        s.root
            .join(format!("history/{UPDATE}/{OTHER}/{SIBLING}.sy")),
        doc(SIBLING, FOREIGN, "另一本").to_string(),
    );
    let partial =
        s.db.history_source(s.book)
            .unwrap()
            .read(&s.root, "2025-02-04", "2025-02-04")
            .unwrap();
    assert_eq!(s.db.import_native_history(partial).unwrap().added, 1);
    assert_eq!(s.import().unwrap().existing, 1);
    assert_eq!(s.import().unwrap().existing, 2);
    let list = s.db.native_history(s.book, Query::default()).unwrap();
    assert_eq!(list.items.len(), 2);
    assert_eq!(list.items[0].doc, ORPHAN);
    assert_eq!(list.items[0].created, "2025-02-04 11:12:13");
    assert_eq!(
        s.db.native_history(
            s.book,
            Query {
                note: Some(s.id),
                ..Query::default()
            }
        )
        .unwrap()
        .items
        .len(),
        1
    );
    let list2 =
        s.db.native_history(
            s.book,
            Query {
                op: "update".into(),
                keyword: "此前".into(),
                from: "2025-02-03".into(),
                to: "2025-02-03".into(),
                ..Query::default()
            },
        )
        .unwrap();
    assert_eq!(list2.items[0].doc, DOC);
    let key = list.items[1].entry;
    let current = s.db.compare_native_history(s.book, key).unwrap();
    assert_eq!(current.current.unwrap().body, "本地正文");
    assert_eq!(current.historical.body, "此前的正文");
    assert!(s.db.history(s.id).unwrap().is_empty());
    assert!(
        s.db.restore_native_history(s.book, list.items[0].entry, &current.token)
            .is_err()
    );
    assert_eq!(
        s.db.restore_native_history(s.book, key, &current.token)
            .unwrap(),
        s.id
    );
    assert!(
        s.db.restore_native_history(s.book, key, &current.token)
            .is_err()
    );
    assert_eq!(s.db.get(s.id).unwrap().revision, 2);
    assert_eq!(s.db.get(s.id).unwrap().body, "此前的正文");
    s.db.restore(s.id, 2, 1).unwrap();
    assert_eq!(s.db.get(s.id).unwrap().body, "本地正文");
    let orphan = list.items[0].entry;
    let plan = s.db.compare_native_history(s.book, orphan).unwrap();
    assert!(plan.current.is_none());
    let id =
        s.db.restore_native_history(s.book, orphan, &plan.token)
            .unwrap();
    assert_eq!(s.db.get(id).unwrap().body, "被删除");
    assert_eq!(s.db.document(id, 1).unwrap()["ID"], ORPHAN);
    assert!(
        s.db.restore_native_history(s.book, orphan, &plan.token)
            .is_err()
    );
    let out = s.tmp.path().join("original");
    s.db.export_snapshot(s.book, &out).unwrap();
    assert!(!out.join(format!("{BOOK}/{ORPHAN}.sy")).exists());
    assert_eq!(fs::read_to_string(first).unwrap(), old.to_string());
}

#[test]
fn stale_revisions_closed_books_and_cross_book_visibility() {
    let mut s = Setup::new(false);
    s.seed(UPDATE, DOC, doc(DOC, BLOCK, "history"));
    assert_eq!(s.import().unwrap().added, 1);
    let pending =
        s.db.history_source(s.book)
            .unwrap()
            .read(&s.root, "", "")
            .unwrap();
    let key = s.db.native_history(s.book, Query::default()).unwrap().items[0].entry;
    let before = s.db.compare_native_history(s.book, key).unwrap();
    assert!(s.db.compare_native_history(s.other, key).is_err());
    s.change(s.book, Change::Close);
    assert!(s.db.history_source(s.book).is_err());
    assert!(s.db.native_history(s.book, Query::default()).is_err());
    assert!(s.db.compare_native_history(s.book, key).is_err());
    assert!(
        s.db.restore_native_history(s.book, key, &before.token)
            .is_err()
    );
    s.change(s.book, Change::Open);
    assert!(s.db.import_native_history(pending).is_err());
    assert!(
        s.db.restore_native_history(s.book, key, &before.token)
            .is_err()
    );
    let fresh = s.db.compare_native_history(s.book, key).unwrap();
    let other = Store::open(s.tmp.path().join("state.sqlite")).unwrap();
    other
        .save(
            s.id,
            1,
            Draft {
                title: "new".into(),
                body: "fresh edit".into(),
            },
        )
        .unwrap();
    assert!(
        s.db.restore_native_history(s.book, key, &fresh.token)
            .is_err()
    );
    assert_eq!(s.db.get(s.id).unwrap().body, "fresh edit");
    s.db.trash(s.id, 2, true).unwrap();
    assert!(s.db.compare_native_history(s.book, key).is_err());
    s.db.trash(s.id, 3, false).unwrap();
    s.db.move_note(s.id, 4, None, s.other).unwrap();
    s.change(s.other, Change::Close);
    assert!(
        s.db.native_history(s.book, Query::default())
            .unwrap()
            .items
            .is_empty()
    );
    assert!(s.db.compare_native_history(s.book, key).is_err());
}

#[test]
fn unsafe_paths_ambiguous_ids_and_unsupported_snapshots() {
    let s = Setup::new(true);
    let original = s.seed(UPDATE, DOC, doc(DOC, BLOCK, "old"));
    let foreign = Setup::new(false);
    foreign.seed(UPDATE, DOC, doc(DOC, BLOCK, "other"));
    assert!(
        s.db.history_source(s.book)
            .unwrap()
            .read(&foreign.root, "", "")
            .is_err()
    );
    let link = s.tmp.path().join("alias");
    symlink(&s.root, &link).unwrap();
    assert!(
        s.db.history_source(s.book)
            .unwrap()
            .read(&link, "", "")
            .is_err()
    );
    assert!(
        s.db.history_source(s.book)
            .unwrap()
            .read(&s.root, "2025-02-30", "")
            .is_err()
    );
    let another = s.root.join(format!("history/{DELETE}/{BOOK}/{DOC}.sy"));
    fs::create_dir_all(another.parent().unwrap()).unwrap();
    symlink(&original, &another).unwrap();
    assert!(s.import().is_err());
    fs::remove_file(&another).unwrap();
    fs::hard_link(&original, &another).unwrap();
    assert!(s.import().is_err());
    fs::remove_file(&another).unwrap();
    let duplicate = s.seed(
        UPDATE,
        &format!("{ORPHAN}/{DOC}"),
        doc(DOC, BLOCK, "duplicate"),
    );
    assert!(s.import().is_err());
    assert!(
        s.db.native_history(s.book, Query::default())
            .unwrap()
            .items
            .is_empty()
    );
    fs::remove_file(duplicate).unwrap();
    s.seed(UPDATE, ORPHAN, doc(DOC, BLOCK, "wrong file name"));
    let mut invalid = doc(SIBLING, BLOCK, "bad");
    let dup = invalid["Children"][0].clone();
    invalid["Children"].as_array_mut().unwrap().push(dup);
    s.seed(UPDATE, SIBLING, invalid);
    s.seed(DELETE, DOC, doc(DOC, BLOCK, "encrypted"));
    write(
        s.root
            .join(format!("history/{DELETE}/{BOOK}/.siyuan/conf.json")),
        r#"{"encrypted":true}"#,
    );
    s.seed("2025-01-12-123456-unknown", DOC, doc(DOC, BLOCK, "no"));
    let report = s.import().unwrap();
    assert_eq!(
        (report.added, report.unsupported, report.encrypted),
        (1, 2, 1)
    );
    s.seed(UPDATE, DOC, doc(DOC, BLOCK, "changed in same second"));
    assert_eq!(s.import().unwrap().added, 1);
    assert_eq!(
        s.db.native_history(s.book, Query::default())
            .unwrap()
            .items
            .len(),
        2
    );
}

#[test]
fn conflicting_block_ids_and_removed_references_never_commit() {
    let mut s = Setup::new(false);
    s.seed(UPDATE, DOC, doc(DOC, FOREIGN, "owned by another book"));
    s.seed(
        DELETE,
        DOC,
        doc(DOC, "20261027110000-par0011", "removes linked block"),
    );
    s.seed(UPDATE, SIBLING, doc(SIBLING, FOREIGN, "wrong book"));
    let other=json!({"Type":"NodeDocument","Spec":"2","ID":ORPHAN,"Children":[{"Type":"NodeParagraph","ID":"20261027110000-par0012","Children":[
        {"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":BLOCK,"TextMarkTextContent":"引用"}
    ]}]}).to_string();
    s.db.import(s.book, vec![other]).unwrap();
    let report = s.import().unwrap();
    assert_eq!((report.added, report.excluded), (2, 1));
    let list = s.db.native_history(s.book, Query::default()).unwrap();
    assert!(
        s.db.compare_native_history(s.book, list.items[1].entry)
            .is_err()
    );
    let entry = list.items[0].entry;
    let preview = s.db.compare_native_history(s.book, entry).unwrap();
    assert!(
        s.db.restore_native_history(s.book, entry, &preview.token)
            .is_err()
    );
    assert!(s.db.history(s.id).unwrap().is_empty());
    assert_eq!(s.db.get(s.id).unwrap().revision, 1);
}

#[test]
fn archive_paginates_offline_and_rejects_hidden_id_fields() {
    let s = Setup::new(true);
    for i in 0..51 {
        let stamp = format!("2026-04-12-1000{i:02}-sync");
        s.seed(&stamp, DOC, doc(DOC, BLOCK, "原文"));
    }
    let mut bad = doc(DOC, BLOCK, "伪造块");
    bad["extra"] = json!([{"ID":BLOCK}]);
    s.seed(UPDATE, DOC, bad);
    let report = s.import().unwrap();
    assert_eq!((report.added, report.unsupported), (51, 1));
    fs::rename(&s.root, s.tmp.path().join("offline")).unwrap();
    let first = s.db.native_history(s.book, Query::default()).unwrap();
    assert!(first.more);
    assert_eq!(first.items.len(), 50);
    assert_eq!(first.items[0].created, "2026-04-12 10:00:50");
    let last =
        s.db.native_history(
            s.book,
            Query {
                offset: 50,
                ..Query::default()
            },
        )
        .unwrap();
    assert!(!last.more);
    assert_eq!(last.items.len(), 1);
    assert_eq!(last.items[0].created, "2026-04-12 10:00:00");
    let entry = last.items[0].entry;
    let plan = s.db.compare_native_history(s.book, entry).unwrap();
    assert!(
        s.db.restore_native_history(s.book, first.items[0].entry, &plan.token)
            .is_err()
    );
    assert_eq!(
        s.db.restore_native_history(s.book, entry, &plan.token)
            .unwrap(),
        s.id
    );
    assert_eq!(s.db.get(s.id).unwrap().body, "原文");
}
