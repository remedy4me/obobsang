use obobsang::{Draft, Error, Store, book_state::Change};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;

const CHILD: &str = "20260928000000-abcd123";
const BLOCK: &str = "20260928000001-abcd124";
fn file(root: &Path, path: &str, data: impl AsRef<[u8]>) {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, data).unwrap()
}
fn duplicate(db: &Store, id: i64, revision: i64, tree: bool) -> i64 {
    let p = db.preview_duplicate(id, revision, tree).unwrap();
    db.duplicate(id, revision, tree, &p.token).unwrap()
}
fn create(db: &Store, title: &str) -> i64 {
    db.create(
        1,
        Draft {
            title: title.to_owned(),
            body: "**hello**".into(),
        },
    )
    .unwrap()
}
#[test]
fn tree_reconnects_internal_links_and_keeps_original_and_order() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    let mut root: Value = serde_json::from_str(include_str!("fixtures/rich-title.sy")).unwrap();
    let source = root["ID"].as_str().unwrap().to_owned();
    let old = root["Children"][0]["ID"].clone();
    let mark = json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":BLOCK,"TextMarkBlockRefSubtype":"s","TextMarkTextContent":"child"});
    root["Properties"]["scroll"] = json!("old");
    root["Properties"]["tabs-active-id"] = old.clone();
    root["Properties"]["custom-avs"] = json!("remove");
    root["Properties"]["custom-field"] = json!("keep");
    root["Children"][0]["Children"] = json!([mark,
        {"Type":"NodeTextMark","TextMarkType":"a strong","TextMarkAHref":format!("siyuan://blocks/{CHILD}?a#b"),"TextMarkTextContent":"x"},
        {"Type":"NodeText","Data":BLOCK},
        {"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":"external","TextMarkBlockRefSubtype":"s","TextMarkTextContent":"other"}]);
    root["Children"].as_array_mut().unwrap().push(json!({"Type":"NodeBlockQueryEmbed","ID":"20260928000002-abcd125","Children":[
        {"Type":"NodeBlockQueryEmbedScript","Data":format!("select * from blocks where id='{BLOCK}'")}]}));
    let original = root.to_string();
    let sort = json!({source.clone():7,"extra":9}).to_string();
    file(path, "a/.siyuan/conf.json", r#"{"name":"Notebook"}"#);
    file(path, "a/.siyuan/sort.json", &sort);
    file(path, &format!("a/{source}.sy"), &original);
    let mut child = json!({"ID":CHILD,"Type":"NodeDocument","Spec":"6","Properties":{"title":"child"},"Children":[
        {"ID":BLOCK,"Type":"NodeParagraph","Children":[{"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":old,"TextMarkBlockRefSubtype":"s","TextMarkTextContent":"parent"}]}]});
    file(path, &format!("a/{source}/{CHILD}.sy"), child.to_string());
    child["ID"] = json!("extra");
    child["Children"] = json!([]);
    child["Properties"]["title"] = json!("last");
    file(path, "a/extra.sy", child.to_string());
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let id = db.tree(book).unwrap()[0].id;
    let before = db.document(id, 1).unwrap();
    let one = duplicate(&db, id, 1, false);
    let single = db.document(one, 1).unwrap();
    assert_eq!(
        single["Children"][0]["Children"][0]["TextMarkBlockRefID"],
        BLOCK
    );
    assert_eq!(
        single["Properties"]["updated"],
        before["Properties"]["updated"]
    );
    let copy = duplicate(&db, id, 1, true);
    let doc = db.document(copy, 1).unwrap();
    assert_ne!(before["ID"], doc["ID"]);
    assert_eq!(doc["Properties"]["id"], doc["ID"]);
    assert!(doc["Properties"]["scroll"].is_null());
    assert!(doc["Properties"]["custom-avs"].is_null());
    assert_eq!(doc["Properties"]["custom-field"], "keep");
    let paragraph = &doc["Children"][0];
    assert_eq!(doc["Properties"]["tabs-active-id"], paragraph["ID"]);
    assert_ne!(paragraph["ID"], old);
    let rich: Value =
        serde_json::from_str(doc["DocumentTitle"]["content"].as_str().unwrap()).unwrap();
    assert_eq!(rich[4]["TextMarkBlockRefID"], paragraph["ID"]);
    let list = db.tree(book).unwrap();
    let order: Vec<_> = list
        .iter()
        .filter(|n| n.parent.is_none())
        .map(|n| n.id)
        .collect();
    assert_eq!(&order[..3], &[id, copy, one]);
    let c = list.iter().find(|n| n.parent == Some(copy)).unwrap();
    assert_eq!(c.title, "child");
    let sub = db.document(c.id, 1).unwrap();
    let target = sub["Children"][0]["ID"].as_str().unwrap();
    assert_ne!(target, BLOCK);
    assert_eq!(db.resolve_block(copy, target).unwrap(), Some(c.id));
    assert_eq!(paragraph["Children"][0]["TextMarkBlockRefID"], target);
    assert_eq!(
        paragraph["Children"][1]["TextMarkAHref"],
        format!("siyuan://blocks/{}?a#b", sub["ID"].as_str().unwrap())
    );
    assert_eq!(paragraph["Children"][2]["Data"], BLOCK);
    assert_eq!(paragraph["Children"][3]["TextMarkBlockRefID"], "external");
    assert!(
        doc["Children"][1]["Children"][0]["Data"]
            .as_str()
            .unwrap()
            .contains(target)
    );
    assert_eq!(
        sub["Children"][0]["Children"][0]["TextMarkBlockRefID"],
        paragraph["ID"]
    );
    assert!(
        doc["DocumentTitle"]["content"]
            .as_str()
            .unwrap()
            .contains(" (Duplicated ")
    );
    assert_eq!(db.document(id, 1).unwrap(), before);
    assert!(db.history(id).unwrap().is_empty());
    assert!(!db.get(copy).unwrap().imported);
    let out = tempdir().unwrap();
    db.export_snapshot(book, &out.path().join("snapshot"))
        .unwrap();
    assert_eq!(
        fs::read_to_string(out.path().join("snapshot/a/.siyuan/sort.json")).unwrap(),
        sort
    );
    assert_eq!(
        fs::read_to_string(out.path().join(format!("snapshot/a/{source}.sy"))).unwrap(),
        original
    );
    assert_eq!(
        fs::read_dir(out.path().join("snapshot/a")).unwrap().count(),
        4
    );
    db.export_current(book, &out.path().join("current"))
        .unwrap();
    let mut other = Store::open(":memory:").unwrap();
    let book = other
        .import_workspace(&out.path().join("current"))
        .unwrap()
        .books[0];
    let after = other.tree(book).unwrap();
    assert_eq!(
        after
            .iter()
            .filter(|n| n.parent.is_none())
            .map(|n| &n.title)
            .collect::<Vec<_>>(),
        list.iter()
            .filter(|n| n.parent.is_none())
            .map(|n| &n.title)
            .collect::<Vec<_>>()
    );
}
#[test]
fn stale_preview_and_closed_book_cannot_be_copied() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("db");
    let db = Store::open(&path).unwrap();
    let id = create(&db, "draft");
    let child = create(&db, "new");
    let p = db.preview_duplicate(id, 1, true).unwrap();
    let mut other = Store::open(&path).unwrap();
    other.move_note(child, 1, Some(id), 1).unwrap();
    assert!(matches!(
        db.duplicate(id, 1, true, &p.token),
        Err(Error::Conflict)
    ));
    let p = db.preview_duplicate(id, 1, true).unwrap();
    assert_eq!(p.count, 2);
    other.trash(child, 2, true).unwrap();
    assert!(db.duplicate(id, 1, true, &p.token).is_err());
    assert!(db.preview_duplicate(child, 3, false).is_err());
    let copy = duplicate(&db, id, 1, true);
    assert!(!db.get(copy).unwrap().structured);
    assert!(!db.get(id).unwrap().structured);
    assert_eq!(db.get(copy).unwrap().body, "**hello**");
    let p = db.preview_duplicate(id, 1, false).unwrap();
    other.add_book("another").unwrap();
    other
        .change_book(1, &other.book_catalog().unwrap().stamp, Change::Close)
        .unwrap();
    assert!(db.duplicate(id, 1, false, &p.token).is_err());
    other
        .change_book(1, &other.book_catalog().unwrap().stamp, Change::Open)
        .unwrap();
    assert!(db.duplicate(id, 1, false, &p.token).is_err());
}
#[test]
fn private_and_attached_files_are_independent_and_shared_files_stay_shared() {
    let root = tempdir().unwrap();
    let dir = root.path();
    file(dir, "a/.siyuan/conf.json", r#"{"name":"assets"}"#);
    file(dir,"a/root.sy",json!({"Type":"NodeDocument","ID":"root","Properties":{"title":"root"},"Spec":"2","Children":[{"Type":"NodeParagraph","ID":"para","Children":[{"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":"assets/doc%20file.pdf#page=3"},{"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":"assets/share.png"},{"Type":"NodeTextMark","TextMarkType":"file-annotation-ref","TextMarkFileAnnotationRefID":"assets/doc%20file.pdf/20261028121413-abcd123"}]}]}).to_string());
    file(dir, "a/root/assets/doc file.pdf", "pdf");
    file(dir, "a/root/assets/doc file.pdf.sya", "{}");
    file(dir, "a/assets/doc file.pdf", "shadow");
    file(dir, "assets/share.png", "shared");
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(dir).unwrap().books[0];
    let id = db.tree(book).unwrap()[0].id;
    db.attach(id, 1, "image.png", b"local").unwrap();
    let copy = duplicate(&db, id, 2, false);
    let doc = db.document(copy, 1).unwrap();
    let path = doc["Children"][0]["Children"][0]["TextMarkAHref"]
        .as_str()
        .unwrap()
        .strip_suffix("#page=3")
        .unwrap();
    assert!(path.starts_with("assets/file-"));
    assert_eq!(
        doc["Children"][0]["Children"][2]["TextMarkFileAnnotationRefID"],
        format!("{path}/20261028121413-abcd123")
    );
    assert_eq!(
        doc["Children"][0]["Children"][1]["TextMarkAHref"],
        "assets/share.png"
    );
    let assets = db.assets(copy).unwrap();
    let files: Vec<_> = assets
        .iter()
        .filter(|a| a.id < 0)
        .map(|a| db.asset_bytes(a.id).unwrap())
        .collect();
    assert_eq!(files.len(), 2);
    assert!(files.contains(&b"local".to_vec()));
    assert!(files.contains(&b"pdf".to_vec()));
    let out = tempdir().unwrap();
    db.export_current(book, &out.path().join("data")).unwrap();
    assert_eq!(
        fs::read(out.path().join(format!("data/a/{path}.sya"))).unwrap(),
        b"{}"
    );
}
#[test]
fn unsupported_child_rolls_back_entire_tree() {
    let mut db = Store::open(":memory:").unwrap();
    let root = create(&db, "root");
    let child=db.import(1,vec![json!({"Type":"NodeDocument","ID":"avdoc","Properties":{"title":"av"},"Spec":"2","Children":[{"Type":"NodeAttributeView","ID":"avblock","AttributeViewID":"database"}]}).to_string()]).unwrap()[0];
    db.move_note(child, 1, Some(root), 1).unwrap();
    let p = db.preview_duplicate(root, 1, true).unwrap();
    let before = db.tree(1).unwrap();
    assert!(db.duplicate(root, 1, true, &p.token).is_err());
    assert_eq!(db.tree(1).unwrap().len(), before.len());
    assert_eq!(db.tree(1).unwrap()[0].position, before[0].position);
    assert!(db.history(root).unwrap().is_empty());
}
#[test]
fn preserves_rich_table_sources_and_rejects_rewriting_opaque_links() {
    let mut db = Store::open(":memory:").unwrap();
    let raw = include_str!("fixtures/rich-table.sy");
    let id = db.import(1, vec![raw.into()]).unwrap()[0];
    let doc = db.document(id, 1).unwrap();
    let new = db.document(duplicate(&db, id, 1, true), 1).unwrap();
    assert_ne!(new["Children"][1]["ID"], doc["Children"][1]["ID"]);
    assert_eq!(
        new["Children"][1]["Children"],
        doc["Children"][1]["Children"]
    );
    let mut db = Store::open(":memory:").unwrap();
    let broken = raw.replace("第一项", "((20261025000001-table02))");
    let id = db.import(1, vec![broken]).unwrap()[0];
    let p = db.preview_duplicate(id, 1, false).unwrap();
    assert!(db.duplicate(id, 1, false, &p.token).is_err());
    assert_eq!(db.tree(1).unwrap().len(), 1);
}
#[test]
fn notebook_document_is_copied_as_a_visible_ordinary_note() {
    let db = Store::open(":memory:").unwrap();
    let id = db.ensure_notebook_document(1).unwrap();
    assert!(db.preview_duplicate(id, 1, true).is_err());
    let copy = duplicate(&db, id, 1, false);
    assert!(!db.get(copy).unwrap().notebook_document);
    assert!(db.document(copy, 1).unwrap()["Properties"]["custom-hidden"].is_null());
    assert_eq!(db.ensure_notebook_document(1).unwrap(), id);
    assert!(db.get(id).unwrap().notebook_document);
}
#[test]
fn empty_title_and_conflicting_block_ids() {
    let mut db = Store::open(":memory:").unwrap();
    let id = create(&db, "");
    let copy = duplicate(&db, id, 1, false);
    assert!(db.get(copy).unwrap().title.is_empty());
    let doc = |id: &str| {
        json!({"Type":"NodeDocument","Spec":"2","ID":id,"Properties":{"title":""},"Children":[{"Type":"NodeParagraph","ID":"shared"}]}).to_string()
    };
    let ids = db.import(1, vec![doc("one"), doc("two")]).unwrap();
    let p = db.preview_duplicate(ids[0], 1, false).unwrap();
    assert!(db.duplicate(ids[0], 1, false, &p.token).is_err());
    assert_eq!(db.tree(1).unwrap().len(), 4);
}
#[test]
fn malformed_source_order_does_not_break_future_exports() {
    let root = tempdir().unwrap();
    let dir = root.path();
    file(dir, "a/.siyuan/conf.json", r#"{"name":"sort"}"#);
    file(dir, "a/.siyuan/sort.json", r#"{"root":1,"root":2}"#);
    file(dir,"a/root.sy",json!({"Type":"NodeDocument","ID":"root","Properties":{"title":"root"},"Spec":"2","Children":[]}).to_string());
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(dir).unwrap().books[0];
    let id = db.tree(book).unwrap()[0].id;
    assert!(db.preview_duplicate(id, 1, false).is_err());
    let out = tempdir().unwrap();
    db.export_current(book, &out.path().join("current"))
        .unwrap();
    assert_eq!(
        fs::read_to_string(out.path().join("current/a/.siyuan/sort.json")).unwrap(),
        r#"{"root":1,"root":2}"#
    );
}
