use obobsang::Store;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    sync::{Arc, Barrier},
    thread,
};

const BOX: &str = "20261207001236-book001";
const OTHER: &str = "20261028040506-page001";
const META: &str = ".siyuan/boxDoc.json";
const NAME: &str = "工作 / A & <B> 👩‍💻";

fn seed(root: &Path) -> std::path::PathBuf {
    let dir = root.join(BOX);
    fs::create_dir_all(dir.join(".siyuan")).unwrap();
    fs::write(
        dir.join(".siyuan/conf.json"),
        json!({"name":NAME,"icon":"1f4d4"}).to_string(),
    )
    .unwrap();
    dir
}
fn read(path: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
fn native_id(db: &Store, book: i64) -> String {
    let name = db
        .books()
        .unwrap()
        .into_iter()
        .find(|b| b.id == book)
        .unwrap()
        .name;
    let response = db.api("/api/notebook/lsNotebooks", &json!({}));
    response["data"]["notebooks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == name)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}

#[test]
fn imported_notebook_creates_a_local_indexed_root_and_keeps_snapshot_pristine() {
    let tmp = tempfile::tempdir().unwrap();
    let source = seed(tmp.path());
    let mut db = Store::open(":memory:").unwrap();
    db.add_book(NAME).unwrap();
    let book = db.import_workspace(&source).unwrap().books[0];
    assert!(
        db.books()
            .unwrap()
            .iter()
            .any(|b| b.id == book && b.name != NAME)
    );
    let note = db.ensure_notebook_document(book).unwrap();
    let n = db.get(note).unwrap();
    assert!(n.structured && !n.imported);
    assert_eq!(n.title, NAME);
    assert_eq!(n.revision, 1);
    assert!(n.body.is_empty());
    let root = db.document(note, 1).unwrap();
    assert_eq!(root["ID"], BOX);
    assert_eq!(root["Spec"], "6");
    assert_eq!(root["Properties"]["id"], BOX);
    assert_eq!(root["Properties"]["updated"], &BOX[..14]);
    assert_eq!(root["Properties"]["custom-hidden"], "true");
    assert_eq!(root["Properties"]["title"], "工作 / A &amp; &lt;B&gt; 👩‍💻");
    assert_eq!(root["Properties"]["icon"], "1f4d4");
    let child = &root["Children"][0];
    assert_eq!(child["Type"], "NodeParagraph");
    assert_eq!(child["ID"], child["Properties"]["id"]);
    assert_eq!(
        child["Properties"]["updated"],
        &child["ID"].as_str().unwrap()[..14]
    );
    for id in [&root["ID"], &child["ID"]] {
        let result = db.api("/api/block/getBlockInfo", &json!({"id":id}));
        assert_eq!(result["data"]["rootID"], BOX, "{result}");
    }
    assert_eq!(db.ensure_notebook_document(book).unwrap(), note);
    assert_eq!(db.tree(book).unwrap().len(), 1);
    assert!(db.history(note).unwrap().is_empty());
    let out = tmp.path().join("current");
    db.export_current(book, &out).unwrap();
    assert_eq!(
        read(out.join(BOX).join(META)),
        json!({"spec":1,"boxDocID":BOX})
    );
    let file = format!("{BOX}.sy");
    assert_eq!(read(out.join(BOX).join(&file)), root);
    let snapshot = tmp.path().join("snapshot");
    db.export_snapshot(book, &snapshot).unwrap();
    for folder in [source, snapshot.join(BOX)] {
        assert!(!folder.join(META).exists());
        assert!(!folder.join(&file).exists());
    }
    assert!(db.import_workspace(&out).is_err());
    let mut fresh = Store::open(":memory:").unwrap();
    let imported = fresh.import_workspace(&out).unwrap().books[0];
    let reopened = fresh.ensure_notebook_document(imported).unwrap();
    assert_eq!(fresh.document(reopened, 1).unwrap(), root);
}

#[test]
fn rich_hidden_document_is_not_rewritten_or_reconciled() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = seed(tmp.path());
    let mut rich: Value = serde_json::from_str(include_str!("fixtures/rich-title.sy")).unwrap();
    rich["ID"] = json!(BOX);
    rich["Properties"]["id"] = json!(BOX);
    rich["Properties"]["custom-hidden"] = json!("true");
    fs::write(dir.join(format!("{BOX}.sy")), rich.to_string()).unwrap();
    let metadata = format!(r#"{{ "spec":1,"boxDocID":"{BOX}","extension":7 }}"#);
    fs::write(dir.join(META), &metadata).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&dir).unwrap().books[0];
    let note = db.tree(book).unwrap()[0].id;
    assert_eq!(db.ensure_notebook_document(book).unwrap(), note);
    assert_eq!(db.document(note, 1).unwrap(), rich);
    assert!(db.history(note).unwrap().is_empty());
    let out = tmp.path().join("out");
    db.export_current(book, &out).unwrap();
    assert_eq!(
        fs::read_to_string(out.join(BOX).join(META)).unwrap(),
        metadata
    );
}

#[test]
fn conflicts_and_invalid_metadata_do_not_claim_or_create_notes() {
    for case in [
        "child",
        "ordinary",
        "wrong-id",
        "invalid-meta",
        "duplicate-meta",
        "nested",
        "duplicate-root",
        "duplicate-book",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = seed(tmp.path());
        let mut root = json!({"ID":BOX,"Type":"NodeDocument","Spec":"2","Properties":{"id":BOX,"custom-hidden":"true","title":NAME},"Children":[]});
        let file = dir.join(format!("{BOX}.sy"));
        match case {
            "ordinary" => {
                root["Properties"]["custom-hidden"] = json!("false");
                fs::write(&file, root.to_string()).unwrap();
            }
            "wrong-id" => {
                root["Properties"]["id"] = json!(OTHER);
                fs::write(&file, root.to_string()).unwrap();
            }
            "child" | "nested" => {
                let mut parent = json!({"ID":OTHER,"Type":"NodeDocument","Spec":"2","Properties":{"id":OTHER,"title":"父"},"Children":[]});
                if case == "child" {
                    parent["Children"] =
                        json!([{"ID":BOX,"Type":"NodeParagraph","Properties":{"id":BOX}}]);
                } else {
                    fs::create_dir_all(dir.join(OTHER)).unwrap();
                    fs::write(dir.join(OTHER).join(format!("{BOX}.sy")), root.to_string()).unwrap();
                }
                fs::write(dir.join(format!("{OTHER}.sy")), parent.to_string()).unwrap();
            }
            "invalid-meta" => fs::write(
                dir.join(META),
                json!({"spec":1,"boxDocID":OTHER}).to_string(),
            )
            .unwrap(),
            "duplicate-meta" => fs::write(
                dir.join(META),
                format!(r#"{{"spec":2,"spec":1,"boxDocID":"{BOX}"}}"#),
            )
            .unwrap(),
            "duplicate-root" => {
                root["Children"] =
                    json!([{"ID":BOX,"Type":"NodeParagraph","Properties":{"id":BOX}}]);
                fs::write(&file, root.to_string()).unwrap();
            }
            _ => (),
        }
        let mut db = Store::open(":memory:").unwrap();
        let book = db.import_workspace(&dir).unwrap().books[0];
        if case == "duplicate-book" {
            db.import_workspace(&dir).unwrap();
        }
        let before = db.tree(book).unwrap().len();
        let resources = db.resources(book).unwrap().len();
        assert!(db.ensure_notebook_document(book).is_err(), "{case}");
        assert_eq!(db.tree(book).unwrap().len(), before, "{case}");
        assert_eq!(db.resources(book).unwrap().len(), resources, "{case}");
    }
}

#[test]
fn independent_connections_create_one_standalone_root_and_export_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("notes.db");
    let db = Store::open(&file).unwrap();
    let book = db.add_book("测试").unwrap();
    let folder = native_id(&db, book);
    let barrier = Arc::new(Barrier::new(2));
    let jobs: Vec<_> = (0..2)
        .map(|_| {
            let barrier = barrier.clone();
            let other = Store::open(&file).unwrap();
            thread::spawn(move || {
                barrier.wait();
                other.ensure_notebook_document(book)
            })
        })
        .collect();
    let ids: Vec<_> = jobs
        .into_iter()
        .map(|j| j.join().unwrap().unwrap())
        .collect();
    assert_eq!(ids[0], ids[1]);
    assert_eq!(db.tree(book).unwrap().len(), 1);
    let doc = db.document(ids[0], 1).unwrap();
    assert_eq!(doc["ID"], folder);
    assert_eq!(doc["Spec"], "2");
    assert!(doc["Properties"].get("icon").is_none());
    let out = tmp.path().join("out");
    db.export_current(book, &out).unwrap();
    assert_eq!(
        read(out.join(&folder).join(META)),
        json!({"spec":1,"boxDocID":folder})
    );
}

#[test]
fn storage_failure_rolls_back_the_index_and_legacy_trashed_roots_stay_trashed() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = seed(tmp.path());
    let profile = tmp.path().join("test.db");
    let mut store = Store::open(&profile).unwrap();
    let book = store.import_workspace(&dir).unwrap().books[0];
    let db = rusqlite::Connection::open(&profile).unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail_meta BEFORE INSERT ON resources
        WHEN new.path GLOB '*/.siyuan/boxDoc.json'
        BEGIN SELECT RAISE(ABORT,'metadata failure'); END;",
    )
    .unwrap();
    assert!(store.ensure_notebook_document(book).is_err());
    assert!(store.tree(book).unwrap().is_empty());
    assert_eq!(
        db.query_row("SELECT count(*) FROM source_blocks", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    db.execute_batch("DROP TRIGGER fail_meta").unwrap();
    let row = store.ensure_notebook_document(book).unwrap();
    let local:bool=db.query_row("SELECT source IS NULL AND source_id IS NULL AND source_path IS NULL FROM notes WHERE id=?",[row],|r|r.get(0)).unwrap();
    assert!(local);
    // A profile predating the notebook-document safeguards may already
    // have moved the same-ID root to the trash.
    db.execute("UPDATE notes SET trash=1 WHERE id=?", [row])
        .unwrap();
    assert!(store.ensure_notebook_document(book).is_err());
    assert!(store.get(row).unwrap().trash);
    assert!(store.tree(book).unwrap().is_empty());
}

#[test]
fn current_workspace_configuration_is_used_for_locally_added_books() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = seed(tmp.path());
    let mut store = Store::open(":memory:").unwrap();
    let workspace = store.import_workspace(&dir).unwrap().workspace;
    let added = store.add_workspace_book(workspace, "新建").unwrap();
    store.rename_book(added, "新建", "改名").unwrap();
    let native = native_id(&store, added);
    let note = store.ensure_notebook_document(added).unwrap();
    let doc = store.document(note, 1).unwrap();
    assert_eq!(doc["ID"], native);
    assert_eq!(doc["Properties"]["title"], "改名");
    let out = tmp.path().join("out");
    store.export_current(added, &out).unwrap();
    assert_eq!(read(out.join(&native).join(META))["boxDocID"], native);
    let snapshot = tmp.path().join("original");
    store.export_snapshot(added, &snapshot).unwrap();
    assert!(!snapshot.join(native).exists());
}

#[test]
fn missing_metadata_is_recovered_without_rewriting_an_imported_document() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = seed(tmp.path());
    let file = format!("{BOX}.sy");
    let raw=json!({"ID":BOX,"Type":"NodeDocument","Spec":"2","Properties":{"id":BOX,"custom-hidden":"true","title":"保留原值"},"Children":[]}).to_string();
    fs::write(dir.join(&file), &raw).unwrap();
    let mut store = Store::open(":memory:").unwrap();
    let book = store.import_workspace(&dir).unwrap().books[0];
    let row = store.ensure_notebook_document(book).unwrap();
    assert_eq!(store.get(row).unwrap().title, "保留原值");
    assert_eq!(store.get(row).unwrap().revision, 1);
    assert!(store.history(row).unwrap().is_empty());
    let out = tmp.path().join("out");
    store.export_current(book, &out).unwrap();
    assert_eq!(read(out.join(BOX).join(META))["boxDocID"], BOX);
    let snapshot = tmp.path().join("original");
    store.export_snapshot(book, &snapshot).unwrap();
    assert!(!snapshot.join(BOX).join(META).exists());
    assert_eq!(
        fs::read_to_string(snapshot.join(BOX).join(file)).unwrap(),
        raw
    );
}

#[test]
fn generated_root_is_a_virtual_move_target_and_cannot_be_trashed_or_reimported() {
    let tmp = tempfile::tempdir().unwrap();
    let source = seed(tmp.path());
    let mut store = Store::open(":memory:").unwrap();
    let report = store.import_workspace(&source).unwrap();
    let book = report.books[0];
    let other = store
        .add_workspace_book(report.workspace, "临时本")
        .unwrap();
    let root = store.ensure_notebook_document(book).unwrap();
    assert!(store.get(root).unwrap().notebook_document);
    assert!(store.tree(book).unwrap()[0].notebook_document);
    let count = || {
        store.api("/api/notebook/getNotebookInfo",&json!({"notebook":BOX}))["data"]["boxInfo"]["docCount"].clone()
    };
    assert_eq!(count(), 0);
    assert!(store.trash(root, 1, true).is_err());
    assert!(store.move_note(root, 1, None, other).is_err());
    let ordinary = store
        .create(
            other,
            obobsang::Draft {
                title: "记录".to_string(),
                body: String::new(),
            },
        )
        .unwrap();
    assert!(store.move_note(ordinary, 1, Some(root), other).is_err());
    store.move_note(ordinary, 1, Some(root), book).unwrap();
    let row = store
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|r| r.id == ordinary)
        .unwrap();
    assert!(!row.notebook_document);
    assert_eq!(row.parent, None);
    assert_eq!(store.get(root).unwrap().revision, 1);
    assert_eq!(
        store.api("/api/notebook/getNotebookInfo", &json!({"notebook":BOX}))["data"]["boxInfo"]["docCount"],
        1
    );
    let out = tmp.path().join("current");
    store.export_current(book, &out).unwrap();
    assert!(!out.join(BOX).join(BOX).exists());
    let old_count = store.books().unwrap().len();
    assert!(store.import_workspace(&out).is_err());
    assert_eq!(store.books().unwrap().len(), old_count);
    assert_eq!(store.ensure_notebook_document(book).unwrap(), root);
}

#[test]
fn renaming_an_import_with_a_local_suffix_uses_the_original_configuration_name() {
    let tmp = tempfile::tempdir().unwrap();
    let mut db = Store::open(":memory:").unwrap();
    db.add_book(NAME).unwrap();
    let book = db.import_workspace(&seed(tmp.path())).unwrap().books[0];
    let root = db.ensure_notebook_document(book).unwrap();
    let alias = format!("{NAME} (2)");
    assert_eq!(db.get(root).unwrap().title, NAME);
    assert_eq!(db.rename_book(book, &alias, "资料").unwrap(), Some(root));
    let second = db.get(root).unwrap();
    assert_eq!(second.title, "资料");
    db.save(
        root,
        second.revision,
        obobsang::Draft {
            title: "  资料集  ".to_owned(),
            body: second.body,
        },
    )
    .unwrap();
    let out = tmp.path().join("current");
    db.export_current(book, &out).unwrap();
    let mut other = Store::open(":memory:").unwrap();
    let new_book = other.import_workspace(&out).unwrap().books[0];
    assert_eq!(
        other
            .books()
            .unwrap()
            .iter()
            .find(|b| b.id == new_book)
            .unwrap()
            .name,
        "  资料集  "
    );
    assert_eq!(
        other
            .get(other.ensure_notebook_document(new_book).unwrap())
            .unwrap()
            .title,
        "  资料集  "
    );
}
