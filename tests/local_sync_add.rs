//! Selected local pulls must leave the initial workspace snapshot immutable.
use obobsang::{
    Draft, Store,
    local_sync::{Choice, Preview},
};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};

const BASE: &str = "box/base.sy";
const PARENT: &str = "box/branch.sy";
const CHILD: &str = "box/branch/leaf.sy";
const PEER: &str = "other/peer.sy";

fn document(path: &str, body: &str) -> Value {
    let id = Path::new(path).file_stem().unwrap().to_str().unwrap();
    json!({"Type":"NodeDocument","Spec":"2","ID":id,"Properties":{"id":id,"title":id},
        "Children":[{"Type":"NodeParagraph","ID":format!("block-{id}"),
            "Children":[{"Type":"NodeText","Data":body}]}]})
}

fn write(root: &Path, path: &str, doc: Value) {
    let dest = root.join("data").join(path);
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::write(dest, doc.to_string()).unwrap();
}

fn fixture() -> (TempDir, Store, i64, i64) {
    let root = tempdir().unwrap();
    for name in ["box", "other"] {
        let dir = root.path().join("data").join(name).join(".siyuan");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("conf.json"), json!({"name":name}).to_string()).unwrap();
    }
    fs::create_dir_all(root.path().join("data/assets")).unwrap();
    fs::write(root.path().join("data/assets/scan.png"), b"original").unwrap();
    write(root.path(), BASE, document(BASE, "source text"));
    write(
        root.path(),
        "other/initial.sy",
        document("other/initial.sy", "other text"),
    );
    let mut db = Store::open(root.path().join("local.sqlite")).unwrap();
    db.import_workspace(root.path()).unwrap();
    let books = db.books().unwrap();
    let book = |name: &str| books.iter().find(|b| b.name == name).unwrap().id;
    (root, db, book("box"), book("other"))
}

fn choice(path: &str, action: &str) -> Choice {
    serde_json::from_value(json!({"path":path,"action":action})).unwrap()
}

fn add(path: &str) -> Choice {
    choice(path, "add")
}

fn check_added(p: &Preview, path: &str, selectable: bool, parent: Option<&str>) {
    let mut items = p.changes.iter().filter(|v| v.path == path);
    let item = items
        .next()
        .unwrap_or_else(|| panic!("no change at {path}"));
    assert!(items.next().is_none(), "duplicate preview path {path}");
    assert_eq!(item.kind, "added", "{path}");
    assert_eq!(item.selectable, selectable, "{path}: {}", item.detail);
    if selectable {
        assert_eq!(item.parent.as_deref(), parent, "{path}");
    }
}

#[test]
fn selected_tree_across_notebooks_keeps_links_history_and_snapshot_after_restart() {
    let (root, mut db, book, other) = fixture();
    let path = root.path();
    let initial = fs::read(path.join("data").join(BASE)).unwrap();
    write(path, PARENT, document(PARENT, "parent text"));
    let mut child = document(CHILD, "uniquesearchterm");
    child["Children"][0]["Children"].as_array_mut().unwrap().push(
        json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":"block-peer",
               "TextMarkBlockRefSubtype":"s","TextMarkTextContent":"cross-book reference"}));
    child["Properties"]["custom-state"] = json!("retained");
    write(path, CHILD, child);
    write(path, PEER, document(PEER, "peer text"));
    let p = db.preview_local_sync(book, path).unwrap();
    check_added(&p, PARENT, true, None);
    check_added(&p, CHILD, true, Some(PARENT));
    check_added(&p, PEER, true, None);
    assert!(
        db.apply_local_sync(book, path, &p.token)
            .unwrap()
            .is_empty()
    );
    assert!(
        db.apply_sync_selection(book, path, &p.token, vec![add(PEER), add(CHILD)])
            .is_err()
    );
    assert_eq!(db.tree(other).unwrap().len(), 1);
    assert_eq!(db.tree(book).unwrap().len(), 1);
    let ids = db
        .apply_sync_selection(
            book,
            path,
            &p.token,
            vec![add(CHILD), add(PEER), add(PARENT)],
        )
        .unwrap();
    assert_eq!(ids.len(), 3);
    let entries = db.tree(book).unwrap();
    let parent = entries.iter().find(|n| n.title == "branch").unwrap();
    let leaf = entries.iter().find(|n| n.title == "leaf").unwrap();
    assert_eq!(leaf.parent, Some(parent.id));
    let peer = db
        .tree(other)
        .unwrap()
        .into_iter()
        .find(|n| n.title == "peer")
        .unwrap()
        .id;
    assert!([parent.id, leaf.id, peer].iter().all(|i| ids.contains(i)));
    let leaf = leaf.id;
    assert_eq!(db.resolve_block(leaf, "block-peer").unwrap(), Some(peer));
    assert!(
        db.links(leaf)
            .unwrap()
            .iter()
            .any(|l| l.id == peer && !l.incoming)
    );
    assert!(
        db.links(peer)
            .unwrap()
            .iter()
            .any(|l| l.id == leaf && l.incoming)
    );
    assert_eq!(
        db.list(Some(book), false, "uniquesearchterm", 0).unwrap()[0].id,
        leaf
    );
    assert_eq!(
        db.search(None, "uniquesearchterm", "", "", None)
            .unwrap()
            .hits[0]
            .block,
        "block-leaf"
    );
    assert_eq!(
        db.document(leaf, 1).unwrap()["Properties"]["custom-state"],
        "retained"
    );
    assert!(
        db.preview_local_sync(book, path)
            .unwrap()
            .changes
            .is_empty()
    );
    drop(db);

    let mut db = Store::open(path.join("local.sqlite")).unwrap();
    assert_eq!(db.preview_local_sync(other, path).unwrap().unchanged, 5);
    write(path, CHILD, document(CHILD, "second pull"));
    let p = db.preview_local_sync(other, path).unwrap();
    assert_eq!(p.ready, 1);
    assert_eq!(db.apply_local_sync(other, path, &p.token).unwrap(), [leaf]);
    assert!(db.links(peer).unwrap().is_empty());
    assert!(
        db.list(None, false, "uniquesearchterm", 0)
            .unwrap()
            .is_empty()
    );
    assert_eq!(db.get(leaf).unwrap().body, "second pull");
    assert_eq!(db.history(leaf).unwrap().len(), 1);
    assert!(
        db.preview_local_sync(book, path)
            .unwrap()
            .changes
            .is_empty()
    );

    let snapshot = path.join("snapshot");
    db.export_snapshot(other, &snapshot).unwrap();
    assert_eq!(fs::read(snapshot.join(BASE)).unwrap(), initial);
    let current = path.join("current");
    db.export_current(book, &current).unwrap();
    for file in [PARENT, CHILD, PEER] {
        assert!(!snapshot.join(file).exists());
        assert!(current.join(file).is_file());
    }
    let raw = fs::read_to_string(current.join(CHILD)).unwrap();
    assert!(raw.contains("second pull"));
    let mut copy = Store::open(":memory:").unwrap();
    assert_eq!(copy.import_workspace(&current).unwrap().notes, 5);
    let revision = db.restore(leaf, 2, 1).unwrap();
    assert_eq!(
        db.document(leaf, revision).unwrap()["Properties"]["custom-state"],
        "retained"
    );
    assert!(
        db.links(peer)
            .unwrap()
            .iter()
            .any(|l| l.id == leaf && l.incoming)
    );
}

#[test]
fn invalid_or_stale_choices_rollback_all_actions() {
    let (root, mut db, book, _) = fixture();
    let path = root.path();
    let base = db.tree(book).unwrap()[0].id;
    write(path, BASE, document(BASE, "incoming edit"));
    write(path, PARENT, document(PARENT, "new file"));
    let p = db.preview_local_sync(book, path).unwrap();
    for invalid in [
        choice(BASE, "update"),
        add("box/../box/branch.sy"),
        add("box/missing.sy"),
        add(BASE),
        choice(PARENT, "update"),
        choice(PARENT, "keep_local"),
        choice(PARENT, "use_source"),
    ] {
        assert!(
            db.apply_sync_selection(book, path, &p.token, vec![choice(BASE, "update"), invalid])
                .is_err()
        );
        assert_eq!(db.get(base).unwrap().revision, 1);
        assert_eq!(db.tree(book).unwrap().len(), 1);
    }
    assert!(
        db.apply_sync_selection(book, path, &p.token, vec![add(PARENT), add(PARENT)])
            .is_err()
    );
    let batch = || vec![choice(BASE, "update"), add(PARENT)];
    write(path, PARENT, document(PARENT, "changed since preview"));
    assert!(
        db.apply_sync_selection(book, path, &p.token, batch())
            .is_err()
    );
    assert_eq!(db.get(base).unwrap().revision, 1);
    assert_eq!(db.tree(book).unwrap().len(), 1);
    let p = db.preview_local_sync(book, path).unwrap();
    let ids = db
        .apply_sync_selection(book, path, &p.token, batch())
        .unwrap();
    assert_eq!(ids.len(), 2);
    assert_eq!(db.get(base).unwrap().body, "incoming edit");
    assert_eq!(
        db.list(Some(book), false, "changed since preview", 0)
            .unwrap()
            .len(),
        1
    );
    assert!(
        db.apply_sync_selection(book, path, &p.token, batch())
            .is_err()
    );
    assert_eq!(db.get(base).unwrap().revision, 2);
    assert_eq!(db.tree(book).unwrap().len(), 2);
}

#[test]
fn existing_parent_accepts_local_text_but_not_trash_moves_or_missing_sources() {
    for situation in ["text", "trashed", "moved", "missing", "orphan"] {
        let (root, mut db, book, other) = fixture();
        let path = root.path();
        let base = db.tree(book).unwrap()[0].id;
        let child = if situation == "orphan" {
            "box/unknown/nested.sy"
        } else {
            "box/base/nested.sy"
        };
        write(path, child, document(child, "nested"));
        let before = db.preview_local_sync(book, path).unwrap();
        match situation {
            "text" => {
                db.save(
                    base,
                    1,
                    Draft {
                        title: "edited".into(),
                        body: "local draft".into(),
                    },
                )
                .unwrap();
            }
            "trashed" => db.trash(base, 1, true).unwrap(),
            "moved" => db.move_note(base, 1, None, other).unwrap(),
            "missing" => fs::remove_file(path.join("data").join(BASE)).unwrap(),
            _ => (),
        }
        if situation != "orphan" {
            assert!(
                db.apply_sync_selection(book, path, &before.token, vec![add(child)])
                    .is_err()
            );
        }
        let p = db.preview_local_sync(book, path).unwrap();
        check_added(&p, child, situation == "text", None);
        let result = db.apply_sync_selection(book, path, &p.token, vec![add(child)]);
        if situation == "text" {
            let id = result.unwrap()[0];
            assert_eq!(
                db.tree(book)
                    .unwrap()
                    .iter()
                    .find(|n| n.id == id)
                    .unwrap()
                    .parent,
                Some(base)
            );
            assert_eq!(db.get(base).unwrap().body, "local draft");
        } else {
            assert!(result.is_err(), "{situation}");
            assert!(db.list(None, false, "nested", 0).unwrap().is_empty());
        }
    }
}

#[test]
fn resource_changes_block_dependent_additions_but_not_plain_documents() {
    let (root, mut db, book, _) = fixture();
    let path = root.path();
    let mut image = document(PARENT, "with image");
    image["Children"][0]["Children"] = json!([{"Type":"NodeImage","Children":[
        {"Type":"NodeLinkDest","Data":"assets/scan.png"}]}]);
    write(path, PARENT, image);
    write(path, CHILD, document(CHILD, "nested"));
    write(path, PEER, document(PEER, "independent 50% complete"));
    let encoded = "box/encoded.sy";
    write(path, encoded, document(encoded, "%61ssets%2Fscan.png"));
    let p = db.preview_local_sync(book, path).unwrap();
    check_added(&p, PARENT, true, None);
    check_added(&p, encoded, true, None);
    fs::write(path.join("data/assets/scan.png"), b"changed").unwrap();
    assert!(
        db.apply_sync_selection(book, path, &p.token, vec![add(PARENT)])
            .is_err()
    );
    let p = db.preview_local_sync(book, path).unwrap();
    check_added(&p, PARENT, false, None);
    check_added(&p, CHILD, false, None);
    check_added(&p, encoded, false, None);
    assert!(
        db.apply_sync_selection(book, path, &p.token, vec![add(encoded)])
            .is_err()
    );
    check_added(&p, PEER, true, None);
    assert!(
        db.apply_sync_selection(book, path, &p.token, vec![add(PEER), add(PARENT)])
            .is_err()
    );
    assert!(db.list(None, false, "independent", 0).unwrap().is_empty());
    let ids = db
        .apply_sync_selection(book, path, &p.token, vec![add(PEER)])
        .unwrap();
    assert_eq!(ids.len(), 1);
    assert_eq!(db.get(ids[0]).unwrap().body, "independent 50% complete");
    assert_eq!(
        db.asset_bytes(db.assets(db.tree(book).unwrap()[0].id).unwrap()[0].id)
            .unwrap(),
        b"original"
    );
}

#[test]
fn draft_ids_and_trashed_identities_are_not_new_files() {
    let (root, mut db, book, _) = fixture();
    let path = root.path();
    let draft = db
        .create(
            book,
            Draft {
                title: "draft".into(),
                body: "private".into(),
            },
        )
        .unwrap();
    let tree = db.document(draft, 1).unwrap();
    let collision = format!("box/{}.sy", tree["ID"].as_str().unwrap());
    let block_collision = format!("box/{}.sy", tree["Children"][0]["ID"].as_str().unwrap());
    let trashed = "box/recycled.sy";
    let local = db
        .import(book, vec![document(trashed, "private copy").to_string()])
        .unwrap()[0];
    db.trash(local, 1, true).unwrap();
    for file in [collision.as_str(), block_collision.as_str(), trashed] {
        write(path, file, document(file, "different content"));
    }
    let p = db.preview_local_sync(book, path).unwrap();
    for file in [collision.as_str(), block_collision.as_str(), trashed] {
        check_added(&p, file, false, None);
        assert!(
            db.apply_sync_selection(book, path, &p.token, vec![add(file)])
                .is_err()
        );
    }
    assert_eq!(db.get(draft).unwrap().body, "private");
    assert!(db.get(local).unwrap().trash);
    assert!(
        db.list(None, false, "different content", 0)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn conflicting_block_ids_are_rejected_without_preventing_unrelated_updates() {
    let (root, mut db, book, _) = fixture();
    let path = root.path();
    for file in [PARENT, PEER] {
        let mut doc = document(file, "ambiguous");
        doc["Children"][0]["ID"] = json!("shared-block");
        write(path, file, doc);
    }
    let other = "box/unrelated.sy";
    write(path, other, document(other, "independent"));
    write(path, BASE, document(BASE, "ordinary update"));
    let p = db.preview_local_sync(book, path).unwrap();
    check_added(&p, PARENT, false, None);
    check_added(&p, PEER, false, None);
    check_added(&p, other, true, None);
    assert!(
        db.apply_sync_selection(book, path, &p.token, vec![add(PARENT), add(PEER)])
            .is_err()
    );
    let ids = db
        .apply_sync_selection(
            book,
            path,
            &p.token,
            vec![choice(BASE, "update"), add(other)],
        )
        .unwrap();
    assert_eq!(ids.len(), 2);
    assert!(db.list(None, false, "ambiguous", 0).unwrap().is_empty());
    assert_eq!(db.list(None, false, "ordinary update", 0).unwrap().len(), 1);
    assert_eq!(db.list(None, false, "independent", 0).unwrap().len(), 1);
}

#[test]
fn nested_additions_require_all_ancestors_then_use_the_saved_parent() {
    let (root, mut db, book, _) = fixture();
    let path = root.path();
    let grandchild = "box/branch/leaf/twig.sy";
    for file in [PARENT, CHILD, grandchild] {
        write(path, file, document(file, "tree"));
    }
    let p = db.preview_local_sync(book, path).unwrap();
    check_added(&p, grandchild, true, Some(CHILD));
    assert!(
        db.apply_sync_selection(book, path, &p.token, vec![add(grandchild), add(CHILD)])
            .is_err()
    );
    assert!(
        db.apply_sync_selection(book, path, &p.token, vec![add(PARENT), add(grandchild)])
            .is_err()
    );
    assert_eq!(db.tree(book).unwrap().len(), 1);
    let branch = db
        .apply_sync_selection(book, path, &p.token, vec![add(PARENT)])
        .unwrap()[0];
    assert_eq!(db.tree(book).unwrap().len(), 2);
    let p = db.preview_local_sync(book, path).unwrap();
    check_added(&p, CHILD, true, None);
    check_added(&p, grandchild, true, Some(CHILD));
    let ids = db
        .apply_sync_selection(book, path, &p.token, vec![add(grandchild), add(CHILD)])
        .unwrap();
    assert_eq!(ids.len(), 2);
    let nodes = db.tree(book).unwrap();
    let leaf = nodes.iter().find(|n| n.title == "leaf").unwrap();
    let twig = nodes.iter().find(|n| n.title == "twig").unwrap();
    assert_eq!(leaf.parent, Some(branch));
    assert_eq!(twig.parent, Some(leaf.id));
}

#[test]
fn single_notebook_pull_uses_relative_paths_and_native_order_without_expanding_scope() {
    let (root, _, _, _) = fixture();
    let path = root.path();
    let notebook = path.join("data/box");
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&notebook).unwrap().books[0];
    write(path, PARENT, document(PARENT, "new in single book"));
    write(path, PEER, document(PEER, "out of scope"));
    fs::write(notebook.join(".siyuan/sort.json"), r#"{"branch":6}"#).unwrap();
    let p = db.preview_local_sync(book, &notebook).unwrap();
    check_added(&p, PARENT, true, None);
    assert!(p.changes.iter().all(|change| change.path != PEER));
    assert!(
        db.apply_sync_selection(book, &notebook, &p.token, vec![add(PEER)])
            .is_err()
    );
    let added = db
        .apply_sync_selection(book, &notebook, &p.token, vec![add(PARENT)])
        .unwrap()[0];
    let tree = db.tree(book).unwrap();
    assert_eq!(tree[0].id, added);
    assert_eq!(tree[0].position, 6);
    let out = path.join("original-single");
    db.export_snapshot(book, &out).unwrap();
    assert!(out.join(BASE).is_file());
    assert!(!out.join(PARENT).exists());
    assert!(!out.join("box/.siyuan/sort.json").exists());
}

#[test]
fn an_incoming_id_claimed_locally_invalidates_the_whole_preview() {
    let (root, mut db, book, _) = fixture();
    let path = root.path();
    write(path, PARENT, document(PARENT, "from source"));
    write(path, PEER, document(PEER, "independent"));
    let p = db.preview_local_sync(book, path).unwrap();
    check_added(&p, PARENT, true, None);
    let local = db
        .import(book, vec![document(PARENT, "locally claimed").to_string()])
        .unwrap()[0];
    assert!(
        db.apply_sync_selection(book, path, &p.token, vec![add(PEER)])
            .is_err()
    );
    let latest = db.preview_local_sync(book, path).unwrap();
    check_added(&latest, PARENT, false, None);
    check_added(&latest, PEER, true, None);
    assert!(db.list(None, false, "independent", 0).unwrap().is_empty());
    assert_eq!(db.get(local).unwrap().body, "locally claimed");
}

#[test]
fn shadow_id_keys_cannot_create_phantom_block_links() {
    let (root, mut db, book, _) = fixture();
    let path = root.path();
    // json_tree indexes both values while a JSON object reader keeps only
    // the last one. Neither document should be allowed to claim a hidden ID.
    fs::write(
        path.join("data").join(PARENT),
        r#"{"Type":"NodeDocument","Spec":"2","ID":"ghost","ID":"branch","Children":[]}"#,
    )
    .unwrap();
    fs::write(path.join("data").join(PEER),
        r#"{"Type":"NodeDocument","Spec":"2","ID":"peer","Children":[{"Type":"NodeParagraph","ID":"hidden","ID":"visible"}]}"#).unwrap();
    let p = db.preview_local_sync(book, path).unwrap();
    for file in [PARENT, PEER] {
        check_added(&p, file, false, None);
        assert!(
            db.apply_sync_selection(book, path, &p.token, vec![add(file)])
                .is_err()
        );
    }
    let base = db.tree(book).unwrap()[0].id;
    assert!(db.resolve_block(base, "ghost").unwrap().is_none());
    assert!(db.resolve_block(base, "hidden").unwrap().is_none());
}

#[test]
fn bad_new_files_and_unknown_notebooks_do_not_block_valid_additions() {
    let (root, mut db, book, _) = fixture();
    let path = root.path();
    fs::create_dir_all(path.join("data/newbook/.siyuan")).unwrap();
    fs::write(
        path.join("data/newbook/.siyuan/conf.json"),
        r#"{"name":"unimported"}"#,
    )
    .unwrap();
    let foreign = "newbook/foreign.sy";
    write(path, foreign, document(foreign, "foreign"));
    write(path, PARENT, document("box/wrong.sy", "bad root"));
    write(path, CHILD, document(CHILD, "descendant"));
    write(path, PEER, document(PEER, "normal addition"));
    let p = db.preview_local_sync(book, path).unwrap();
    for file in [foreign, PARENT, CHILD] {
        check_added(&p, file, false, None);
        assert!(
            db.apply_sync_selection(book, path, &p.token, vec![add(file), add(PEER)])
                .is_err()
        );
    }
    check_added(&p, PEER, true, None);
    let count = db.books().unwrap().len();
    db.apply_sync_selection(book, path, &p.token, vec![add(PEER)])
        .unwrap();
    assert_eq!(db.books().unwrap().len(), count);
    assert_eq!(db.list(None, false, "normal addition", 0).unwrap().len(), 1);
}
