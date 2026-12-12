use obobsang::{Store, blocks::Edit};
use serde_json::{Value, json};
use std::{fs, path::Path};

const DOC: &str = "20261030000000-target1";
const LEFT: &str = "20261030000001-para001";
const SOURCE: &str = "20261030000002-source1";
const REMOTE: &str = "20261030000003-source2";

fn note(id: &str, block: &str, text: &str) -> Value {
    json!({"Type":"NodeDocument","ID":id,"Spec":"2","Properties":{"id":id,"title":text},
        "Children":[{"Type":"NodeParagraph","ID":block,"Properties":{"id":block},"Children":[{"Type":"NodeText","Data":text}]}]})
}

fn write_book(dir: &Path, book: &str, doc: Value) {
    let folder = dir.join(book);
    fs::create_dir_all(folder.join(".siyuan")).unwrap();
    fs::write(
        folder.join(".siyuan/conf.json"),
        json!({"name":book}).to_string(),
    )
    .unwrap();
    let id = doc["ID"].as_str().unwrap();
    fs::write(folder.join(format!("{id}.sy")), doc.to_string()).unwrap();
}

fn split(db: &Store, target: i64) -> String {
    let rev = db
        .edit(
            target,
            1,
            vec![Edit::SplitBlock {
                path: vec![0, 0],
                offset: 2,
            }],
        )
        .unwrap();
    assert_eq!(rev, 2);
    let doc = db.document(target, rev).unwrap();
    let right = doc["Children"][1]["ID"].as_str().unwrap();
    assert_ne!(right, LEFT);
    right.to_owned()
}

fn cross_book() -> (Store, i64, i64, String) {
    let dir = tempfile::tempdir().unwrap();
    write_book(dir.path(), "a", note(DOC, LEFT, "左右两段"));
    write_book(
        dir.path(),
        "b",
        note(SOURCE, "20261030000004-para002", "引用源"),
    );
    let mut db = Store::open(":memory:").unwrap();
    let books = db.import_workspace(dir.path()).unwrap().books;
    let target = db.tree(books[0]).unwrap()[0].id;
    let source = db.tree(books[1]).unwrap()[0].id;
    let right = split(&db, target);
    (db, target, source, right)
}

fn link(target: &str) -> Edit {
    Edit::Reference {
        index: 0,
        target: target.into(),
        label: "引用".into(),
    }
}

fn snapshot(db: &Store, id: i64) -> Value {
    let note = db.get(id).unwrap();
    json!({"note":note,"tree":db.document(id,note.revision).unwrap(),
        "history":db.history(id).unwrap(),"links":db.links(id).unwrap(),"original":db.original(id).unwrap()})
}

fn assert_protected(db: &Store, target: i64, source: i64, right: &str) {
    assert_eq!(db.resolve_block(source, right).unwrap(), Some(target));
    let before = snapshot(db, target);
    let incoming = snapshot(db, source);
    assert_eq!(before["links"][0]["id"], source);
    assert_eq!(before["links"][0]["incoming"], true);
    assert_eq!(incoming["links"][0]["id"], target);
    assert_eq!(incoming["links"][0]["incoming"], false);
    assert!(db.restore(target, 2, 1).is_err());
    assert_eq!(snapshot(db, target), before);
    assert_eq!(snapshot(db, source), incoming);
    assert_eq!(db.resolve_block(source, right).unwrap(), Some(target));
}

#[test]
fn active_cross_book_reference_blocks_undo_until_the_reference_is_removed() {
    let (db, target, source, right) = cross_book();
    db.edit(source, 1, vec![link(&right)]).unwrap();
    assert_protected(&db, target, source, &right);
    // Restoring the referring document removes the live edge. A reference in
    // its history alone must not block restoring the target.
    db.restore(source, 2, 1).unwrap();
    assert!(db.links(target).unwrap().is_empty());
    assert_eq!(db.restore(target, 2, 1).unwrap(), 3);
    assert_eq!(db.resolve_block(source, &right).unwrap(), None);
    assert_eq!(db.resolve_block(source, LEFT).unwrap(), Some(target));
    assert_eq!(db.history(target).unwrap().len(), 2);
    // Redo both edits and verify that the original generated ID resolves again.
    db.restore(target, 3, 2).unwrap();
    db.restore(source, 3, 2).unwrap();
    assert_eq!(db.resolve_block(source, &right).unwrap(), Some(target));
    assert_eq!(db.links(target).unwrap()[0].id, source);
}

#[test]
fn trashed_source_no_longer_blocks_restore() {
    let (db, target, source, right) = cross_book();
    db.edit(source, 1, vec![link(&right)]).unwrap();
    assert_protected(&db, target, source, &right);
    db.trash(source, 2, true).unwrap();
    assert_eq!(db.restore(target, 2, 1).unwrap(), 3);
    assert_eq!(db.resolve_block(target, &right).unwrap(), None);
    assert!(db.links(target).unwrap().is_empty());
}

#[test]
fn foreign_workspace_edge_and_local_edge_to_surviving_block_are_safe() {
    let (mut db, target, source, right) = cross_book();
    db.edit(source, 1, vec![link(LEFT)]).unwrap();
    let remote = tempfile::tempdir().unwrap();
    let mut other = note(REMOTE, "20261030000005-para003", "外部");
    other["Children"][0]["Children"][0] = json!({"Type":"NodeTextMark","TextMarkType":"block-ref",
        "TextMarkBlockRefID":right,"TextMarkBlockRefSubtype":"s","TextMarkTextContent":"外部引用"});
    write_book(remote.path(), "foreign", other);
    let book = db.import_workspace(remote.path()).unwrap().books[0];
    let foreign = db.tree(book).unwrap()[0].id;
    assert_eq!(db.resolve_block(foreign, &right).unwrap(), None);
    assert_eq!(db.restore(target, 2, 1).unwrap(), 3);
    assert_eq!(db.resolve_block(source, &right).unwrap(), None);
    assert_eq!(db.resolve_block(source, LEFT).unwrap(), Some(target));
    let links = db.links(target).unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].id, source);
}

#[test]
fn local_book_without_workspace_also_protects_rich_title_references() {
    let mut db = Store::open(":memory:").unwrap();
    let target = db
        .import(1, vec![note(DOC, LEFT, "左右两段").to_string()])
        .unwrap()[0];
    let right = split(&db, target);
    let mut other = note(SOURCE, "20261030000004-para002", "引用源");
    other["Spec"] = json!("7");
    let content = json!([{"Type":"NodeTextMark","TextMarkType":"block-ref",
        "TextMarkBlockRefID":right,"TextMarkBlockRefSubtype":"s","TextMarkTextContent":"引用源"}]);
    other["DocumentTitle"] = json!({"format":"inline-ast","spec":1,"content":content.to_string()});
    let source = db.import(1, vec![other.to_string()]).unwrap()[0];
    assert_protected(&db, target, source, &right);
}
