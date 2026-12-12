use obobsang::{Store, local_sync::Choice};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};

const TARGET: &str = "20261025000000-target1";

fn workspace() -> TempDir {
    let root = tempdir().unwrap();
    let conf = root.path().join("box/.siyuan");
    fs::create_dir_all(&conf).unwrap();
    fs::write(conf.join("conf.json"), r#"{"name":"Sync"}"#).unwrap();
    root
}

fn reference(target: &str) -> Value {
    json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefSubtype":"d","TextMarkBlockRefID":target,"TextMarkTextContent":"link"})
}

fn doc(root: &Path, id: &str, block: &str, content: Value) {
    let data = json!({"Type":"NodeDocument","Spec":"2","ID":id,
        "Properties":{"title":id},
        "Children":[{"Type":"NodeParagraph","ID":block,"Children":[content]}]
    });
    fs::write(
        root.join("box").join(format!("{id}.sy")),
        format!("\u{feff}{data}"),
    )
    .unwrap();
}

fn text(s: &str) -> Value {
    json!({"Type":"NodeText","Data":s})
}

fn choice(name: &str, action: &str) -> Choice {
    serde_json::from_value(json!({"path":format!("box/{name}.sy"),"action":action})).unwrap()
}

#[test]
fn only_selected_changes_can_unlink_a_block_and_failed_pulls_roll_back() {
    let root = workspace();
    let path = root.path();
    doc(path, "a", TARGET, text("initial"));
    doc(path, "b", "ref", reference(TARGET));
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let notes = db.tree(book).unwrap();
    let (a, b) = (notes[0].id, notes[1].id);
    doc(path, "a", "replacement", text("changed"));
    doc(path, "b", "ref", text("unlinked"));
    let preview = db.preview_local_sync(book, path).unwrap();
    let err = db
        .apply_sync_selection(book, path, &preview.token, vec![choice("a", "update")])
        .unwrap_err();
    assert!(err.to_string().contains(TARGET), "{err}");
    assert_eq!(db.get(a).unwrap().revision, 1);
    assert!(db.history(a).unwrap().is_empty());
    assert!(db.list(Some(book), false, "changed", 0).unwrap().is_empty());
    assert_eq!(db.resolve_block(b, TARGET).unwrap(), Some(a));
    assert_eq!(db.links(a).unwrap().len(), 1);
    assert_eq!(
        db.preview_local_sync(book, path).unwrap().token,
        preview.token
    );
    db.apply_sync_selection(
        book,
        path,
        &preview.token,
        vec![choice("a", "update"), choice("b", "update")],
    )
    .unwrap();
    assert_eq!(db.get(a).unwrap().body, "changed");
    assert_eq!(db.resolve_block(b, TARGET).unwrap(), None);
    assert!(db.links(a).unwrap().is_empty());
    assert_eq!(db.preview_local_sync(book, path).unwrap().unchanged, 2);
}

#[test]
fn legacy_pull_checks_rich_title_references_across_notebooks() {
    let root = workspace();
    let path = root.path();
    doc(path, "a", TARGET, text("initial"));
    let other = path.join("other");
    fs::create_dir_all(other.join(".siyuan")).unwrap();
    fs::write(other.join(".siyuan/conf.json"), r#"{"name":"Other"}"#).unwrap();
    let title = json!({"Type":"NodeDocument","Spec":"7","ID":"b","Children":[],
      "Properties":{"title":"link"},
      "DocumentTitle":{"spec":1,"format":"inline-ast","content":json!([reference(TARGET)]).to_string()}});
    fs::write(other.join("b.sy"), title.to_string()).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let books = db.import_workspace(path).unwrap().books;
    let b = db.tree(books[1]).unwrap()[0].id;
    doc(path, "a", TARGET, text("retained"));
    let p = db.preview_local_sync(books[0], path).unwrap();
    db.apply_local_sync(books[0], path, &p.token).unwrap();
    doc(path, "a", "replacement", text("changed"));
    let p = db.preview_local_sync(books[0], path).unwrap();
    let err = db.apply_local_sync(books[0], path, &p.token).unwrap_err();
    assert!(err.to_string().contains(TARGET), "{err}");
    db.trash(b, 1, true).unwrap();
    let p = db.preview_local_sync(books[0], path).unwrap();
    assert_eq!(
        db.apply_local_sync(books[0], path, &p.token).unwrap().len(),
        1
    );
}

#[test]
fn references_in_other_workspaces_and_preexisting_missing_links_are_unrelated() {
    let root = workspace();
    let path = root.path();
    doc(path, "a", TARGET, text("initial"));
    doc(path, "b", "ref", reference("unresolved"));
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let other = workspace();
    doc(other.path(), "outside", "other-ref", reference(TARGET));
    db.import_workspace(other.path()).unwrap();
    doc(path, "a", "replacement", text("changed"));
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(db.apply_local_sync(book, path, &p.token).unwrap().len(), 1);
}

#[test]
fn another_incoming_note_can_introduce_the_first_reference() {
    let root = workspace();
    let path = root.path();
    doc(path, "a", TARGET, text("initial"));
    doc(path, "b", "ref", text("plain"));
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let notes = db.tree(book).unwrap();
    doc(path, "a", "replacement", text("changed"));
    doc(path, "b", "ref", reference(TARGET));
    let p = db.preview_local_sync(book, path).unwrap();
    assert!(db.apply_local_sync(book, path, &p.token).is_err());
    for note in notes {
        assert_eq!(db.get(note.id).unwrap().revision, 1);
    }
}
#[test]
fn added_document_does_not_commit_a_link_to_a_removed_target() {
    let root = workspace();
    let path = root.path();
    doc(path, "a", TARGET, text("initial"));
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let a = db.tree(book).unwrap()[0].id;
    doc(path, "a", "replacement", text("changed"));
    doc(path, "new", "new-ref", reference(TARGET));
    let p = db.preview_local_sync(book, path).unwrap();
    let err = db
        .apply_sync_selection(
            book,
            path,
            &p.token,
            vec![choice("new", "add"), choice("a", "update")],
        )
        .unwrap_err();
    assert!(err.to_string().contains(TARGET), "{err}");
    assert_eq!(db.tree(book).unwrap().len(), 1);
    assert_eq!(db.get(a).unwrap().revision, 1);
    assert!(db.history(a).unwrap().is_empty());
    assert_eq!(db.preview_local_sync(book, path).unwrap().token, p.token);
}
#[test]
fn choosing_the_source_for_a_conflict_cannot_bypass_link_checks() {
    let root = workspace();
    let path = root.path();
    doc(path, "a", TARGET, text("initial"));
    doc(path, "b", "ref", reference(TARGET));
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let a = db.tree(book).unwrap()[0].id;
    db.save(
        a,
        1,
        obobsang::Draft {
            title: "local".into(),
            body: db.get(a).unwrap().body,
        },
    )
    .unwrap();
    doc(path, "a", "replacement", text("changed"));
    let p = db.preview_local_sync(book, path).unwrap();
    let err = db
        .apply_sync_selection(book, path, &p.token, vec![choice("a", "use_source")])
        .unwrap_err();
    assert!(err.to_string().contains(TARGET), "{err}");
    assert_eq!(db.get(a).unwrap().title, "local");
    assert_eq!(db.history(a).unwrap().len(), 1);
    db.apply_sync_selection(book, path, &p.token, vec![choice("a", "keep_local")])
        .unwrap();
    assert_eq!(db.get(a).unwrap().revision, 2);
    assert_eq!(db.links(a).unwrap().len(), 1);
}

#[test]
fn selecting_only_one_of_two_new_documents_with_mutual_links_rolls_back() {
    let root = workspace();
    let path = root.path();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    doc(path, "a", "block-a", reference(TARGET));
    doc(path, "b", TARGET, reference("a"));
    let p = db.preview_local_sync(book, path).unwrap();
    for (name, missing) in [("a", TARGET), ("b", "a")] {
        let err = db
            .apply_sync_selection(book, path, &p.token, vec![choice(name, "add")])
            .unwrap_err()
            .to_string();
        assert!(err.contains("同时勾选") && err.contains(missing), "{err}");
        assert!(db.tree(book).unwrap().is_empty());
        assert_eq!(db.preview_local_sync(book, path).unwrap().token, p.token);
    }
    db.apply_sync_selection(
        book,
        path,
        &p.token,
        vec![choice("b", "add"), choice("a", "add")],
    )
    .unwrap();
    let notes = db.tree(book).unwrap();
    assert_eq!(notes.len(), 2);
    assert_eq!(
        db.resolve_block(notes[0].id, TARGET).unwrap(),
        Some(notes[1].id)
    );
    assert_eq!(
        db.resolve_block(notes[1].id, "a").unwrap(),
        Some(notes[0].id)
    );
}

#[test]
fn an_update_needs_the_new_block_even_if_another_workspace_contains_it() {
    let root = workspace();
    let path = root.path();
    doc(path, "a", "block-a", text("initial"));
    doc(path, "b", "block-b", text("initial"));
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let a = db.tree(book).unwrap()[0].id;
    let other = workspace();
    doc(other.path(), "outside", TARGET, text("different workspace"));
    db.import_workspace(other.path()).unwrap();
    let title = json!({"Type":"NodeDocument","Spec":"7","ID":"a","Children":[],
      "Properties":{"title":"link"},
      "DocumentTitle":{"spec":1,"format":"inline-ast","content":json!([reference(TARGET)]).to_string()}});
    fs::write(path.join("box/a.sy"), title.to_string()).unwrap();
    doc(path, "b", TARGET, text("incoming"));
    let p = db.preview_local_sync(book, path).unwrap();
    let err = db
        .apply_sync_selection(book, path, &p.token, vec![choice("a", "update")])
        .unwrap_err();
    assert!(err.to_string().contains(TARGET), "{err}");
    assert_eq!(db.get(a).unwrap().revision, 1);
    assert!(db.history(a).unwrap().is_empty());
    assert_eq!(db.apply_local_sync(book, path, &p.token).unwrap().len(), 2);
    assert_eq!(db.links(a).unwrap().len(), 1);
}

#[test]
fn active_targets_and_unrelated_missing_links_do_not_require_more_selections() {
    let root = workspace();
    let path = root.path();
    doc(path, "a", "block-a", reference("missing"));
    doc(path, "b", TARGET, text("initial"));
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    doc(path, "a", "new-block-a", reference("missing"));
    doc(path, "b", TARGET, text("unselected change"));
    doc(path, "c", "block-c", reference(TARGET));
    let p = db.preview_local_sync(book, path).unwrap();
    db.apply_sync_selection(
        book,
        path,
        &p.token,
        vec![choice("a", "update"), choice("c", "add")],
    )
    .unwrap();
    let notes = db.tree(book).unwrap();
    assert_eq!(notes.len(), 3);
    assert_eq!(db.get(notes[1].id).unwrap().revision, 1);
    assert_eq!(
        db.resolve_block(notes[2].id, TARGET).unwrap(),
        Some(notes[1].id)
    );
}

#[test]
fn keeping_local_content_does_not_require_its_old_missing_target() {
    let root = workspace();
    let path = root.path();
    doc(path, "a", "block-a", reference(TARGET));
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let a = db.tree(book).unwrap()[0].id;
    db.save(
        a,
        1,
        obobsang::Draft {
            title: "local".into(),
            body: db.get(a).unwrap().body,
        },
    )
    .unwrap();
    doc(path, "a", "block-a", text("source"));
    doc(path, "b", TARGET, text("unselected"));
    let p = db.preview_local_sync(book, path).unwrap();
    db.apply_sync_selection(book, path, &p.token, vec![choice("a", "keep_local")])
        .unwrap();
    assert_eq!(db.get(a).unwrap().title, "local");
    assert_eq!(db.tree(book).unwrap().len(), 1);
}
