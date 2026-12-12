use obobsang::{Draft, Store};
use serde_json::{Value, json};
use std::{fs, path::Path};

const BOX: &str = "20261027110000-box0001";
const DOC: &str = "20261027110100-doc0001";
const CHILD: &str = "20261027110200-doc0002";
const OTHER: &str = "20261027110300-doc0003";
const HIDDEN: &str = "20261027110400-doc0004";
const MISSING: &str = "20261027110500-missing";
const CLOSED: &str = "20261027110600-closed1";
const PINS: &str = "storage/pinned-docs.json";
const LIST: &str = "listDocsByPath";
const RANGE: &str = "listDocTreeRange";
const LOCATE: &str = "locateDocTreeItem";
const SEARCH: &str = "searchDocs";
const PINNED: &str = "getPinnedDocs";

fn write(path: &Path, doc: Value) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, doc.to_string()).unwrap();
}
fn fixture(root: &Path) {
    let dir = root.join(BOX);
    write(
        &dir.join(".siyuan/conf.json"),
        json!({"name":"阅读","sortMode":4,"icon":"1f600"}),
    );
    write(
        &root.join(CLOSED).join(".siyuan/conf.json"),
        json!({"name":"关本","closed":true}),
    );
    for (id, title, parent) in [
        (DOC, "Note10", ""),
        (CHILD, "Child", DOC),
        (OTHER, "Note2", ""),
        (HIDDEN, "Hidden", ""),
    ] {
        let mut properties = json!({"id":id,"title":title,"updated":&id[..14]});
        match id {
            DOC => properties["custom-sy-subdoc-sort-mode"] = json!("3"),
            CHILD => {
                properties["alias"] = json!("Exact,其他");
                properties["memo"] = json!("A &amp; B");
                properties["name"] = json!("测试");
            }
            HIDDEN => properties["custom-hidden"] = json!("true"),
            _ => (),
        }
        write(
            &dir.join(parent).join(format!("{id}.sy")),
            json!({"ID":id,"Spec":"2","Type":"NodeDocument","Properties":properties,
            "Children":[{"ID":id.replace("doc","blk"),"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"bodyonly"}]}]}),
        );
    }
    write(
        &root.join(PINS),
        json!({"version":1,"extra":1,"docs":[
            {"notebook":BOX,"id":CHILD},{"notebook":BOX,"id":MISSING},{"notebook":BOX,"id":HIDDEN},
            {"notebook":CLOSED,"id":"20261027110700-missing"},{"notebook":BOX,"id":DOC}
        ]}),
    );
}
fn request(db: &Store, op: &str, args: Value) -> Value {
    db.api(&format!("/api/filetree/{op}"), &args)
}
fn data(db: &Store, op: &str, args: Value) -> Value {
    let mut reply = request(db, op, args);
    assert_eq!(reply["code"], 0, "{reply}");
    reply["data"].take()
}
fn ids(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect()
}
fn imported(dir: &Path) -> (Store, i64, i64) {
    fixture(dir);
    let mut db = Store::open(":memory:").unwrap();
    let report = db.import_workspace(dir).unwrap();
    (db, report.books[0], report.workspace)
}

#[test]
fn paging_sort_inheritance_and_locate_use_one_visible_order() {
    let dir = tempfile::tempdir().unwrap();
    let (db, book, _) = imported(dir.path());
    let options = json!({"notebook":BOX,"parentID":"","offset":0,"limit":1});
    let page = data(&db, RANGE, options.clone());
    assert_eq!(page["effectiveSortMode"], 4);
    assert_eq!(page["files"][0]["id"], OTHER);
    assert_eq!(page["total"], 2);
    assert_eq!(page["stale"], false);
    let token = &page["revision"];
    let next = json!({"notebook":BOX,"parentID":"","revision":token,"offset":1});
    let file = &data(&db, RANGE, next.clone())["files"][0];
    assert_eq!(file["id"], DOC);
    assert_eq!(file["childrenSortMode"], 3);
    assert_eq!(file["subFileCount"], 1);
    let steps = &data(&db, LOCATE, json!({"notebook":BOX,"id":CHILD}))["steps"];
    assert_eq!(ids(steps), [DOC, CHILD]);
    assert_eq!(steps[0]["revision"], *token);
    assert_eq!(steps[0]["index"], 1);
    assert_eq!(steps[1]["effectiveSortMode"], 3);
    let files = &data(
        &db,
        LIST,
        json!({"notebook":BOX,"path":"/","sort":0,"showHidden":true}),
    )["files"];
    assert_eq!(ids(files), [HIDDEN, DOC, OTHER]);
    let note = db
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|n| n.title == "Note2")
        .unwrap()
        .id;
    db.trash(note, 1, true).unwrap();
    let stale = data(&db, RANGE, next);
    assert_eq!(stale["stale"], true);
    assert_eq!(stale["total"], 1);
    assert_eq!(stale["files"], json!([]));
    assert_ne!(stale["revision"], *token);
    assert_eq!(data(&db, SEARCH, json!({"k":OTHER})), json!([]));
    assert_eq!(
        request(&db, LOCATE, json!({"notebook":BOX,"id":OTHER}))["code"],
        -1
    );
    db.trash(note, 2, false).unwrap();
    assert_eq!(data(&db, RANGE, options)["revision"], *token);
}

#[test]
fn search_by_id_or_all_terms_uses_live_ancestry_and_metadata_not_body() {
    let dir = tempfile::tempdir().unwrap();
    let (db, book, _) = imported(dir.path());
    let search = |k: &str| data(&db, SEARCH, json!({"k":k}));
    assert_eq!(search("阅读 missing")[0]["path"], "/");
    assert_eq!(search("关本"), json!([]));
    assert_eq!(search("bodyonly"), json!([]));
    let hit = search("nOtE10  EXACT 测试 &");
    assert_eq!(hit, search(CHILD));
    assert_eq!(hit[0]["hPath"], "阅读/Note10/Child");
    assert_eq!(hit[0]["name"], "测试");
    assert_eq!(hit[0]["alias"], "Exact,其他");
    assert_eq!(
        data(&db, SEARCH, json!({"k":"note10","excludeIDs":[DOC]})),
        json!([])
    );
    assert_eq!(
        data(&db, SEARCH, json!({"k":CHILD,"excludeIDs":[DOC]})),
        hit
    );
    let note = db
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|n| n.title == "Note10")
        .unwrap()
        .id;
    db.save(
        note,
        1,
        Draft {
            title: "改名".into(),
            body: db.get(note).unwrap().body,
        },
    )
    .unwrap();
    assert_eq!(search("note10"), json!([]));
    assert_eq!(search("改名 child")[0]["hPath"], "阅读/改名/Child");
    assert_eq!(data(&db, PINNED, json!({}))[2]["name"], "改名");
}

#[test]
fn pins_follow_moves_to_new_book_without_rewriting_storage_or_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("source");
    let (mut db, book, workspace) = imported(&root);
    let original = fs::read(root.join(PINS)).unwrap();
    let pins = data(&db, PINNED, json!({}));
    assert_eq!(ids(&pins), [CHILD, "20261027110700-missing", DOC]);
    assert_eq!(pins[0]["memo"], "A & B");
    assert_eq!(pins[1]["unavailable"], true);
    assert_eq!(pins[1]["path"], "");
    assert_eq!(pins[2]["subFileCount"], 1);
    let added = db.add_workspace_book(workspace, "新本").unwrap();
    let child = db
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|n| n.parent.is_some())
        .unwrap()
        .id;
    db.move_note(child, 1, None, added).unwrap();
    let moved = data(&db, PINNED, json!({}));
    let target = &moved[0]["notebook"];
    assert_ne!(target, BOX);
    assert_eq!(moved[0]["path"], format!("/{CHILD}.sy"));
    assert_eq!(moved[2]["subFileCount"], 0);
    assert_eq!(data(&db, SEARCH, json!({"k":CHILD}))[0]["box"], *target);
    assert_eq!(
        data(&db, LOCATE, json!({"notebook":target,"id":CHILD}))["steps"][0]["path"],
        "/"
    );
    assert_eq!(
        request(&db, LOCATE, json!({"notebook":BOX,"id":CHILD}))["code"],
        -1
    );
    let current = tmp.path().join("current");
    let snapshot = tmp.path().join("snapshot");
    db.export_current(added, &current).unwrap();
    db.export_snapshot(book, &snapshot).unwrap();
    for dir in [&root, &snapshot, &current] {
        assert_eq!(fs::read(dir.join(PINS)).unwrap(), original);
    }
    assert!(
        snapshot
            .join(BOX)
            .join(DOC)
            .join(format!("{CHILD}.sy"))
            .exists()
    );
    assert!(
        current
            .join(target.as_str().unwrap())
            .join(format!("{CHILD}.sy"))
            .exists()
    );
    let db_path = tmp.path().join("new.sqlite");
    Store::open(&db_path)
        .unwrap()
        .import_workspace(&current)
        .unwrap();
    let readonly = Store::read_only(&db_path).unwrap();
    let after = data(&readonly, PINNED, json!({}));
    assert_eq!(after[0]["notebook"], *target);
    assert_eq!(after[0]["path"], moved[0]["path"]);
}

#[test]
fn single_book_never_reads_global_pins_and_errors_are_not_silent_empty_results() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("source");
    fixture(&root);
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&root.join(BOX)).unwrap().books[0];
    assert_eq!(data(&db, PINNED, json!({})), json!([]));
    let output = tmp.path().join("exported");
    db.export_current(book, &output).unwrap();
    assert!(!output.join(PINS).exists());
    for bad in [
        json!({"version":2,"docs":[]}),
        json!({"version":1,"docs":null}),
        json!({"version":1,"docs":[{"id":DOC,"notebook":BOX},{"id":DOC,"notebook":BOX}]}),
    ] {
        write(&root.join(PINS), bad);
        let mut db = Store::open(":memory:").unwrap();
        db.import_workspace(&root).unwrap();
        assert_eq!(request(&db, PINNED, json!({}))["code"], -1);
    }
}

#[test]
fn reject_path_traversal_hidden_ancestors_and_unsupported_modes() {
    let tmp = tempfile::tempdir().unwrap();
    let (db, _, _) = imported(tmp.path());
    for (op, body) in [
        (LIST, json!({"notebook":BOX,"path":"/../data"})),
        (LIST, json!({"notebook":BOX,"path":format!("/{CHILD}.sy")})),
        (LIST, json!({"notebook":BOX,"path":"/","flashcard":true})),
        (LIST, json!({"notebook":CLOSED,"path":"/"})),
        (RANGE, json!({"notebook":BOX,"parentID":HIDDEN,"offset":0})),
        (RANGE, json!({"notebook":BOX,"parentID":"","offset":-1})),
        (
            RANGE,
            json!({"notebook":BOX,"parentID":"","offset":0,"limit":10241}),
        ),
        (LOCATE, json!({"notebook":BOX,"id":HIDDEN})),
        (SEARCH, json!({"k":1})),
        (SEARCH, json!({"k":"a","excludeIDs":[null]})),
    ] {
        assert_eq!(request(&db, op, body.clone())["code"], -1, "{op} {body}");
    }
}

#[test]
fn pins_are_workspace_scoped_and_changes_are_reported_as_resources() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source");
    let other = tmp.path().join("other");
    let (mut db, book, _) = imported(&source);
    let target = "20261028120000-target1";
    write(
        &other.join(target).join(".siyuan/conf.json"),
        json!({"name":"另一工作空间"}),
    );
    write(
        &other.join(target).join(format!("{MISSING}.sy")),
        json!({"ID":MISSING,"Type":"NodeDocument",
        "Spec":"2","Properties":{"id":MISSING,"title":"无关文档"},"Children":[]}),
    );
    db.import_workspace(&other).unwrap();
    let pins = data(&db, PINNED, json!({}));
    assert_eq!(ids(&pins), [CHILD, "20261027110700-missing", DOC]);
    let initial = db.preview_local_sync(book, &source).unwrap();
    assert!(initial.changes.iter().all(|c| c.path != PINS));
    write(&source.join(PINS), json!({"version":1,"docs":[]}));
    let changed = db.preview_local_sync(book, &source).unwrap();
    assert!(
        changed
            .changes
            .iter()
            .any(|c| c.path == PINS && c.kind == "resource" && !c.selectable)
    );
    assert_eq!(data(&db, PINNED, json!({})), pins);
}

#[cfg(unix)]
#[test]
fn pin_storage_cannot_follow_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("source");
    fixture(&root);
    let outside = dir.path().join("outside");
    fs::rename(root.join(PINS), &outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join(PINS)).unwrap();
    assert!(
        Store::open(":memory:")
            .unwrap()
            .import_workspace(&root)
            .is_err()
    );
    let mut single = Store::open(":memory:").unwrap();
    single.import_workspace(&root.join(BOX)).unwrap();
    assert_eq!(data(&single, PINNED, json!({})), json!([]));
}
