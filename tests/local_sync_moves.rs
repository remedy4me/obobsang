use obobsang::{
    Draft, Store,
    book_state::Change,
    local_sync::{Action, Choice, Preview},
};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};

fn file(root: &Path, path: &str, text: impl AsRef<[u8]>) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}
fn doc(root: &Path, path: &str, title: &str, body: &str) {
    let id = path.rsplit('/').next().unwrap().trim_end_matches(".sy");
    file(root,path,json!({"ID":id,"Type":"NodeDocument","Spec":"2","Properties":{"title":title,"custom-extra":"intact"},
    "Children":[{"Type":"NodeParagraph","ID":format!("p-{id}"),"Children":[{"Type":"NodeText","Data":body}]}]}).to_string());
}
fn setup() -> TempDir {
    let root = tempdir().unwrap();
    let dir = root.path();
    file(dir, "box/.siyuan/conf.json", r#"{"name":"Box"}"#);
    doc(dir, "box/base.sy", "base", "root");
    doc(dir, "box/item.sy", "item", "old");
    doc(dir, "box/gone.sy", "gone", "trashablebody");
    root
}
fn load(dir: &Path) -> (Store, i64) {
    let mut db = Store::open(dir.join("cache.sqlite")).unwrap();
    db.import_workspace(dir).unwrap();
    let book = db
        .book_catalog()
        .unwrap()
        .books
        .iter()
        .find(|b| b.name == "Box")
        .unwrap()
        .id;
    (db, book)
}
fn id(db: &Store, book: i64, title: &str) -> i64 {
    db.tree(book)
        .unwrap()
        .iter()
        .find(|d| d.title == title)
        .unwrap()
        .id
}
fn mv(root: &Path, from: &str, to: &str) {
    let to = root.join(to);
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    fs::rename(root.join(from), to).unwrap();
}
fn choice(path: &str, action: Action) -> Choice {
    Choice {
        path: path.into(),
        action,
    }
}
fn row<'a>(p: &'a Preview, path: &str) -> &'a obobsang::local_sync::Change {
    p.changes.iter().find(|c| c.path == path).unwrap()
}
fn selected(
    db: &mut Store,
    book: i64,
    dir: &Path,
    path: &str,
    action: Action,
) -> obobsang::Result<Vec<i64>> {
    let p = db.preview_local_sync(book, dir)?;
    db.apply_sync_selection(book, dir, &p.token, vec![choice(path, action)])
}

#[test]
fn explicit_subtree_move_rename_recycle_reopen_and_repeat() {
    let tmp = setup();
    let dir = tmp.path();
    doc(dir, "box/item/sub.sy", "sub", "child");
    let imported = fs::read(dir.join("box/item.sy")).unwrap();
    let (mut db, book) = load(dir);
    let base = id(&db, book, "base");
    let item = id(&db, book, "item");
    let sub = id(&db, book, "sub");
    let gone = id(&db, book, "gone");
    mv(dir, "box/item.sy", "box/base/item.sy");
    mv(dir, "box/item", "box/base/item");
    doc(dir, "box/base/item.sy", "new name", "new text");
    fs::remove_file(dir.join("box/gone.sy")).unwrap();
    let p = db.preview_local_sync(book, dir).unwrap();
    assert_eq!(p.ready, 0);
    let moved = row(&p, "box/item.sy");
    assert!(
        moved.selectable
            && moved.detail.contains("new name")
            && moved.detail.contains("box/base/item.sy")
    );
    let compare = db
        .local_sync_compare(book, dir, &p.token, "box/item.sy")
        .unwrap();
    assert_eq!(compare.local.body, "old");
    assert_eq!(compare.incoming.body, "new text");
    assert!(
        db.local_sync_compare(book, dir, &p.token, "box/gone.sy")
            .is_err()
    );
    assert!(!row(&p, "box/item/sub.sy").selectable);
    assert!(row(&p, "box/gone.sy").selectable);
    assert!(db.apply_local_sync(book, dir, &p.token).unwrap().is_empty());
    assert!(selected(&mut db, book, dir, "box/gone.sy", Action::Update).is_err());
    assert!(selected(&mut db, book, dir, "box/item.sy", Action::UseSource).is_err());
    db.apply_sync_selection(
        book,
        dir,
        &p.token,
        vec![
            choice("box/item.sy", Action::Move),
            choice("box/gone.sy", Action::Recycle),
        ],
    )
    .unwrap();
    assert_eq!(db.history(item).unwrap()[0].title, "item");
    assert_eq!(db.get(item).unwrap().body, "new text");
    assert_eq!(db.get(sub).unwrap().revision, 1);
    assert!(db.get(gone).unwrap().trash);
    assert_eq!(
        db.list(Some(book), true, "trashablebody", 0).unwrap()[0].id,
        gone
    );
    assert!(
        db.list(Some(book), false, "trashablebody", 0)
            .unwrap()
            .is_empty()
    );
    assert!(
        db.tree(book)
            .unwrap()
            .iter()
            .any(|d| d.id == item && d.parent == Some(base))
    );
    drop(db);
    let mut db = Store::open(dir.join("cache.sqlite")).unwrap();
    let p = db.preview_local_sync(book, dir).unwrap();
    assert_eq!(p.unchanged, 3);
    assert!(!row(&p, "box/gone.sy").selectable);
    db.export_snapshot(book, &dir.join("snapshot")).unwrap();
    db.export_current(book, &dir.join("published")).unwrap();
    assert_eq!(
        fs::read(dir.join("snapshot/box/item.sy")).unwrap(),
        imported
    );
    assert!(dir.join("snapshot/box/gone.sy").is_file());
    assert!(!dir.join("published/box/gone.sy").exists());
    assert!(dir.join("published/box/base/item/sub.sy").is_file());
    assert!(!dir.join("box/gone.sy").exists());
    // Remove disposable exports from the selected source without deleting.
    let saved = tempdir().unwrap();
    fs::rename(dir.join("snapshot"), saved.path().join("snapshot")).unwrap();
    fs::rename(dir.join("published"), saved.path().join("published")).unwrap();
    doc(dir, "box/base/item/sub.sy", "renamed child", "child");
    let p = db.preview_local_sync(book, dir).unwrap();
    assert!(row(&p, "box/base/item/sub.sy").detail.contains("改名"));
    assert_eq!(db.apply_local_sync(book, dir, &p.token).unwrap(), [sub]);
    assert_eq!(db.get(sub).unwrap().title, "renamed child");
    mv(dir, "box/base/item.sy", "box/item.sy");
    mv(dir, "box/base/item", "box/item");
    selected(&mut db, book, dir, "box/base/item.sy", Action::Move).unwrap();
    assert_eq!(db.preview_local_sync(book, dir).unwrap().unchanged, 3);
    db.trash(gone, db.get(gone).unwrap().revision, false)
        .unwrap();
    assert!(selected(&mut db, book, dir, "box/gone.sy", Action::Recycle).is_err());
    doc(dir, "box/gone.sy", "restored", "different");
    let p = db.preview_local_sync(book, dir).unwrap();
    assert_eq!(row(&p, "box/gone.sy").kind, "conflict");
}

#[test]
fn refuse_children_scope_ambiguity_and_cascades() {
    for case in [
        "moved",
        "edited",
        "absent",
        "child_changed",
        "new_child",
        "assets",
        "trash",
        "cross",
        "local_child",
    ] {
        let root = setup();
        let dir = root.path();
        doc(dir, "box/item/sub.sy", "sub", "child");
        file(dir, "other/.siyuan/conf.json", r#"{"name":"Other"}"#);
        if case == "assets" {
            doc(dir, "box/item.sy", "item", "assets/a.jpg");
            file(dir, "box/item/assets/a.jpg", "image");
        }
        let (mut db, book) = load(dir);
        let item = id(&db, book, "item");
        let sub = id(&db, book, "sub");
        let target = if case == "cross" { "other" } else { "box/base" };
        mv(dir, "box/item.sy", &format!("{target}/item.sy"));
        mv(dir, "box/item", &format!("{target}/item"));
        match case {
            "edited" => {
                db.save(
                    item,
                    1,
                    Draft {
                        title: "updated".into(),
                        body: "old".into(),
                    },
                )
                .unwrap();
            }
            "moved" => db
                .move_note(item, 1, Some(id(&db, book, "gone")), book)
                .unwrap(),
            "absent" => fs::remove_file(dir.join("box/base/item/sub.sy")).unwrap(),
            "child_changed" => doc(dir, "box/base/item/sub.sy", "sub", "edited"),
            "new_child" => doc(dir, "box/base/item/sub2.sy", "sub2", "new"),
            "trash" => db.trash(sub, 1, true).unwrap(),
            "local_child" => {
                let new = db
                    .create(
                        book,
                        Draft {
                            title: "local".into(),
                            body: "".into(),
                        },
                    )
                    .unwrap();
                db.move_note(new, 1, Some(item), book).unwrap();
            }
            _ => (),
        }
        let p = db.preview_local_sync(book, dir).unwrap();
        assert!(!row(&p, "box/item.sy").selectable, "{case}");
        assert!(selected(&mut db, book, dir, "box/item.sy", Action::Move).is_err());
    }
}

#[test]
fn recycle_rejects_missing_book_parents_unknowns_and_links() {
    for case in [
        "directory",
        "child",
        "orphan",
        "edited",
        "ref",
        "url",
        "av",
        "closed",
        "riff",
        "renamed_file",
    ] {
        let root = setup();
        let dir = root.path();
        file(dir, "other/.siyuan/conf.json", r#"{"name":"Other"}"#);
        doc(dir, "other/peer.sy", "peer", "peer");
        match case {
            "child" => doc(dir, "box/gone/sub.sy", "sub", "child"),
            "ref" => {
                let path = dir.join("other/peer.sy");
                let mut val: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                val["Children"][0]["Children"][0] = json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":"p-gone","TextMarkTextContent":"ref","TextMarkBlockRefSubtype":"s"});
                fs::write(path, val.to_string()).unwrap();
            }
            "url" => doc(dir, "other/peer.sy", "peer", "siyuan://blocks/p-gone"),
            "av" => file(dir, "storage/av/key.json", r#"{"blockID":"p-gone"}"#),
            "riff" => file(dir, "storage/riff/test.json", r#"{"doc":"gone"}"#),
            _ => (),
        }
        let (mut db, book) = load(dir);
        let other = db
            .book_catalog()
            .unwrap()
            .books
            .iter()
            .find(|b| b.name == "Other")
            .unwrap()
            .id;
        let gone = id(&db, book, "gone");
        let from = if ["closed", "directory"].contains(&case) {
            other
        } else {
            book
        };
        if case == "renamed_file" {
            mv(dir, "box/gone.sy", "box/unknown.sy")
        } else {
            fs::remove_file(dir.join("box/gone.sy")).unwrap()
        }
        match case {
            "directory" => mv(dir, "box", "hidden/box"),
            "child" => fs::remove_file(dir.join("box/gone/sub.sy")).unwrap(),
            "orphan" => doc(dir, "box/gone/new.sy", "new", "new"),
            "closed" => db
                .change_book(book, &db.book_catalog().unwrap().stamp, Change::Close)
                .unwrap(),
            "edited" => {
                db.save(
                    gone,
                    1,
                    Draft {
                        title: "local".into(),
                        body: "trashablebody".into(),
                    },
                )
                .unwrap();
            }
            _ => (),
        }
        let p = db.preview_local_sync(from, dir).unwrap();
        assert!(!row(&p, "box/gone.sy").selectable, "{case}");
        assert!(
            selected(&mut db, from, dir, "box/gone.sy", Action::Recycle).is_err(),
            "{case}"
        );
    }
}

#[test]
fn stale_windows_and_new_references_cancel_entire_mixed_batch() {
    let root = setup();
    let dir = root.path();
    let (mut db, book) = load(dir);
    let second = Store::open(dir.join("cache.sqlite")).unwrap();
    let gone = id(&db, book, "gone");
    fs::remove_file(dir.join("box/gone.sy")).unwrap();
    mv(dir, "box/item.sy", "box/base/item.sy");
    let p = db.preview_local_sync(book, dir).unwrap();
    for change in [Change::Close, Change::Open] {
        second
            .change_book(book, &second.book_catalog().unwrap().stamp, change)
            .unwrap();
    }
    let batch = || {
        vec![
            choice("box/gone.sy", Action::Recycle),
            choice("box/item.sy", Action::Move),
        ]
    };
    assert!(
        db.apply_sync_selection(book, dir, &p.token, batch())
            .is_err()
    );
    let before = db.preview_local_sync(book, dir).unwrap();
    doc(dir, "box/new.sy", "new", "siyuan://blocks/p-gone");
    assert!(
        db.apply_sync_selection(book, dir, &before.token, batch())
            .is_err()
    );
    let p = db.preview_local_sync(book, dir).unwrap();
    let mut changes = batch();
    changes.push(choice("box/new.sy", Action::Add));
    assert!(
        db.apply_sync_selection(book, dir, &p.token, changes)
            .is_err()
    );
    assert_eq!(db.preview_local_sync(book, dir).unwrap().token, p.token);
    assert!(!db.get(gone).unwrap().trash);
    assert_eq!(db.tree(book).unwrap().len(), 3);
    let new = second
        .create(
            book,
            Draft {
                title: "new".into(),
                body: String::new(),
            },
        )
        .unwrap();
    // A new local-only note also participates in the token.
    assert!(
        db.apply_sync_selection(book, dir, &p.token, batch())
            .is_err()
    );
    assert!(db.get(new).is_ok());
}

#[test]
fn later_additions_keep_their_source_path_out_of_the_snapshot() {
    let root = setup();
    let dir = root.path();
    let single = dir.join("box");
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&single).unwrap().books[0];
    doc(dir, "box/new.sy", "added", "body");
    let added = selected(&mut db, book, &single, "box/new.sy", Action::Add).unwrap()[0];
    mv(dir, "box/new.sy", "box/base/new.sy");
    assert_eq!(
        selected(&mut db, book, &single, "box/new.sy", Action::Move).unwrap(),
        [added]
    );
    fs::remove_file(dir.join("box/base/new.sy")).unwrap();
    selected(&mut db, book, &single, "box/base/new.sy", Action::Recycle).unwrap();
    assert!(db.get(added).unwrap().trash);
    db.export_snapshot(book, &dir.join("snapshot")).unwrap();
    assert!(!dir.join("snapshot/box/new.sy").exists());
    assert!(!dir.join("snapshot/box/base/new.sy").exists());
}
