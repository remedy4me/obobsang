//! Local sync must not implicitly rename a notebook, or treat its generated
//! document and metadata as files removed from the original directory.
use obobsang::{
    Draft, Store,
    local_sync::{Action, Choice},
};
use serde_json::json;
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};

const BOX: &str = "20251017081234-abc1234";
const OTHER: &str = "20251017081235-abc1235";
const BLOCK: &str = "20251017081236-abc1236";
const OTHER_BLOCK: &str = "20251017081237-abc1237";

fn write_doc(path: &Path, id: &str, title: &str, block: &str, body: &str) {
    let mut root = json!({"ID":id,"Type":"NodeDocument","Spec":"7","Properties":{"title":title,"id":id},
        "Children":[{"Type":"NodeParagraph","ID":block,"Children":[{"Type":"NodeText","Data":body}]}]});
    if id == BOX {
        root["Properties"]["custom-hidden"] = json!("true");
        root["Properties"]["custom-sy-notebook-title-source"] = json!("document");
    }
    fs::write(path.join(BOX).join(format!("{id}.sy")), root.to_string()).unwrap();
}

fn config(path: &Path, name: &str) {
    fs::write(
        path.join(BOX).join(".siyuan/conf.json"),
        json!({"name":name}).to_string(),
    )
    .unwrap();
}

fn meta(path: &Path) {
    fs::write(
        path.join(BOX).join(".siyuan/boxDoc.json"),
        json!({"spec":1,"boxDocID":BOX}).to_string(),
    )
    .unwrap();
}

fn source(imported_root: bool) -> TempDir {
    let root = tempdir().unwrap();
    let path = root.path();
    fs::create_dir_all(path.join(BOX).join(".siyuan")).unwrap();
    config(path, "原本");
    if imported_root {
        meta(path);
        write_doc(path, BOX, "原本", BLOCK, "初始正文");
    }
    write_doc(path, OTHER, "普通", OTHER_BLOCK, "旧");
    root
}

fn choice(id: &str, action: Action) -> Choice {
    Choice {
        action,
        path: format!("{BOX}/{id}.sy"),
    }
}

#[test]
fn generated_root_is_local_only_and_its_title_invalidates_earlier_previews() {
    let root = source(false);
    let path = root.path();
    let file = path.join("local.sqlite");
    let mut db = Store::open(&file).unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let other = db.tree(book).unwrap()[0].id;
    let before = db.preview_local_sync(book, path).unwrap();
    let id = db.ensure_notebook_document(book).unwrap();
    assert!(db.apply_local_sync(book, path, &before.token).is_err());
    let after = db.preview_local_sync(book, path).unwrap();
    assert_eq!(after.unchanged, 1);
    assert!(after.changes.is_empty());
    write_doc(path, OTHER, "普通", OTHER_BLOCK, "新");
    let pending = db.preview_local_sync(book, path).unwrap();
    let note = db.get(id).unwrap();
    db.save(
        id,
        note.revision,
        Draft {
            title: "新名称".into(),
            body: note.body,
        },
    )
    .unwrap();
    assert!(db.apply_local_sync(book, path, &pending.token).is_err());
    assert_eq!(db.get(other).unwrap().body, "旧");
    drop(db);
    let mut db = Store::open(file).unwrap();
    let pending = db.preview_local_sync(book, path).unwrap();
    assert_eq!(pending.ready, 1);
    assert!(
        !pending
            .changes
            .iter()
            .any(|c| c.kind == "missing" || c.path.ends_with("boxDoc.json"))
    );
    assert_eq!(
        db.apply_local_sync(book, path, &pending.token).unwrap(),
        [other]
    );
    assert_eq!(db.get(id).unwrap().title, "新名称");
    assert_eq!(
        db.books()
            .unwrap()
            .into_iter()
            .find(|b| b.id == book)
            .unwrap()
            .name,
        "新名称"
    );
    for rel in [format!("{BOX}.sy"), ".siyuan/boxDoc.json".into()] {
        assert!(!path.join(BOX).join(rel).exists());
    }
}

#[test]
fn external_document_or_nested_block_cannot_reuse_a_generated_root_id() {
    let root = source(false);
    let path = root.path();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let other = db.tree(book).unwrap()[0].id;
    let id = db.ensure_notebook_document(book).unwrap();
    let old = db.get(id).unwrap();
    write_doc(path, OTHER, "普通", BOX, "冲突");
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(p.ready, 0);
    assert!(
        p.changes
            .iter()
            .any(|c| c.kind == "conflict" && !c.selectable && c.detail.contains("ID"))
    );
    assert!(
        db.apply_sync_selection(book, path, &p.token, vec![choice(OTHER, Action::Update)])
            .is_err()
    );
    assert_eq!(db.get(other).unwrap().body, "旧");

    write_doc(path, OTHER, "普通", OTHER_BLOCK, "允许");
    write_doc(path, BOX, "原本", BLOCK, "外部文档");
    meta(path);
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(p.ready, 1);
    assert!(
        p.changes
            .iter()
            .any(|c| c.kind == "added" && !c.selectable && c.path == format!("{BOX}/{BOX}.sy"))
    );
    assert!(
        p.changes
            .iter()
            .any(|c| c.kind == "resource" && !c.selectable && c.path.ends_with("boxDoc.json"))
    );
    assert!(
        db.apply_sync_selection(
            book,
            path,
            &p.token,
            vec![choice(OTHER, Action::Update), choice(BOX, Action::Add)]
        )
        .is_err()
    );
    assert_eq!(db.get(other).unwrap().body, "旧");
    assert_eq!(db.apply_local_sync(book, path, &p.token).unwrap(), [other]);
    assert_eq!(db.get(id).unwrap().revision, old.revision);
    assert_eq!(db.get(id).unwrap().body, old.body);
}

#[test]
fn external_rename_is_blocked_but_a_body_only_update_still_works() {
    let root = source(true);
    let path = root.path();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let id = db.ensure_notebook_document(book).unwrap();
    config(path, "外部名");
    write_doc(path, BOX, "外部名", BLOCK, "外部正文");
    write_doc(path, OTHER, "普通", OTHER_BLOCK, "允许");
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(p.ready, 1);
    assert!(
        p.changes
            .iter()
            .any(|c| c.kind == "conflict" && !c.selectable && c.detail.contains("笔记本"))
    );
    for action in [Action::Update, Action::UseSource] {
        assert!(
            db.apply_sync_selection(book, path, &p.token, vec![choice(BOX, action)])
                .is_err()
        );
    }
    assert_eq!(db.apply_local_sync(book, path, &p.token).unwrap().len(), 1);
    assert_eq!(db.get(id).unwrap().title, "原本");
    assert_eq!(db.get(id).unwrap().body, "初始正文");
    assert_eq!(
        db.books()
            .unwrap()
            .into_iter()
            .find(|b| b.id == book)
            .unwrap()
            .name,
        "原本"
    );
    config(path, "原本");
    write_doc(path, BOX, "原本", BLOCK, "外部正文");
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(db.apply_local_sync(book, path, &p.token).unwrap(), [id]);
    assert_eq!(db.get(id).unwrap().body, "外部正文");
    assert!(
        db.preview_local_sync(book, path)
            .unwrap()
            .changes
            .is_empty()
    );
}

#[test]
fn import_name_disambiguation_does_not_block_an_unchanged_root_title() {
    let root = source(true);
    let path = root.path();
    let mut db = Store::open(":memory:").unwrap();
    db.add_book("原本").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    assert!(
        db.preview_local_sync(book, path)
            .unwrap()
            .changes
            .is_empty()
    );
    write_doc(path, BOX, "原本", BLOCK, "编辑正文");
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(p.ready, 1);
    let ids = db.apply_local_sync(book, path, &p.token).unwrap();
    assert_eq!(db.get(ids[0]).unwrap().body, "编辑正文");
    assert_eq!(
        db.books()
            .unwrap()
            .into_iter()
            .find(|b| b.id == book)
            .unwrap()
            .name,
        "原本 (2)"
    );
}

#[test]
fn existing_box_metadata_does_not_hide_creation_from_an_open_preview() {
    let root = source(false);
    let path = root.path();
    meta(path);
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let pending = db.preview_local_sync(book, path).unwrap();
    db.ensure_notebook_document(book).unwrap();
    assert!(db.apply_local_sync(book, path, &pending.token).is_err());
    let refreshed = db.preview_local_sync(book, path).unwrap();
    assert_eq!(refreshed.unchanged, 1);
    assert!(refreshed.changes.is_empty());
}

#[test]
fn adding_a_root_requires_a_matching_projected_title() {
    let root = source(false);
    let path = root.path();
    config(path, "未命名文档");
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    write_doc(path, BOX, "另一个标题", BLOCK, "正文");
    let pending = db.preview_local_sync(book, path).unwrap();
    assert!(
        pending
            .changes
            .iter()
            .any(|c| c.kind == "added" && !c.selectable && c.detail.contains("笔记本"))
    );
    assert!(
        db.apply_sync_selection(book, path, &pending.token, vec![choice(BOX, Action::Add)])
            .is_err()
    );
    write_doc(path, BOX, "", BLOCK, "正文");
    let pending = db.preview_local_sync(book, path).unwrap();
    let ids = db
        .apply_sync_selection(book, path, &pending.token, vec![choice(BOX, Action::Add)])
        .unwrap();
    assert_eq!(db.get(ids[0]).unwrap().title, "");
}

#[test]
fn a_source_edit_cannot_silently_detach_an_existing_hidden_notebook_document() {
    let root = source(true);
    let path = root.path();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let id = db.ensure_notebook_document(book).unwrap();
    let file = path.join(BOX).join(format!("{BOX}.sy"));
    let mut raw: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    raw["Properties"]
        .as_object_mut()
        .unwrap()
        .remove("custom-hidden");
    fs::write(&file, raw.to_string()).unwrap();
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(p.ready, 0);
    assert!(
        p.changes
            .iter()
            .any(|c| c.kind == "conflict" && !c.selectable && c.detail.contains("隐藏"))
    );
    assert!(
        db.apply_sync_selection(book, path, &p.token, vec![choice(BOX, Action::UseSource)])
            .is_err()
    );
    assert_eq!(db.ensure_notebook_document(book).unwrap(), id);
}
