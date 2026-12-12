use obobsang::Store;
use serde_json::{Value, json};
use std::{fs, path::Path};

// The first four identities match kernel/api/contract_document_path_test.go.
const BOOK: &str = "20261022120000-rawbox1";
const PARENT: &str = "20261023010000-parent1";
const CHILD: &str = "20261023010001-child01";
const MISSING: &str = "20261023010002-missing";
const BLOCK: &str = "20261023010003-para001";
const OTHER: &str = "20261022120001-rawbox2";
const OTHER_DOC: &str = "20261023010004-other01";
const SLASH: &str = "20261026000003-slash01";
const EMPTY: &str = "20261026000005-empty01";

fn add_book(root: &Path, id: &str, name: &str, closed: bool) {
    let dir = root.join(id).join(".siyuan");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("conf.json"),
        json!({"name":name,"closed":closed}).to_string(),
    )
    .unwrap();
}

fn add_doc(dir: &Path, id: &str, title: &str, icon: &str) {
    fs::create_dir_all(dir).unwrap();
    let mut doc = json!({"Type":"NodeDocument","Spec":"2","ID":id,
        "Properties":{"id":id,"title":title,"icon":icon},"Children":[]});
    if id == CHILD {
        doc["Children"] = json!([{"Type":"NodeParagraph","ID":BLOCK,"Children":[]}]);
    }
    if id == EMPTY {
        doc["Properties"]["custom-sy-title-empty"] = json!("true");
    }
    if title.contains('/') {
        doc["Spec"] = json!("6");
    }
    fs::write(dir.join(format!("{id}.sy")), format!("\u{feff}{doc}")).unwrap();
}

fn fixture(root: &Path) {
    add_book(root, BOOK, "Documents", false);
    add_book(root, OTHER, "Elsewhere", false);
    add_doc(&root.join(BOOK), PARENT, "A", "1f600");
    add_doc(&root.join(BOOK).join(PARENT), CHILD, "B", "custom-icon.svg");
    add_doc(&root.join(OTHER), OTHER_DOC, "A", "");
}

fn response(db: &Store, op: &str, args: Value) -> Value {
    db.api(&format!("/api/filetree/{op}"), &args)
}
fn data(db: &Store, op: &str, args: Value) -> Value {
    let mut r = response(db, op, args);
    assert_eq!(r["code"], 0, "{r}");
    r["data"].take()
}
fn request(db: &Store, op: &str, path: &str) -> Value {
    data(db, op, json!({"notebook":BOOK,"path":path}))
}

#[test]
fn document_paths_are_document_only_ordered_deduplicated_and_read_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("source");
    fixture(&root);
    let sqlite = tmp.path().join("notes.db");
    Store::open(&sqlite)
        .unwrap()
        .import_workspace(&root)
        .unwrap();
    let db = Store::read_only(sqlite).unwrap();
    let mut body =
        json!({"notebook":BOOK,"ids":[CHILD,MISSING,PARENT,CHILD,BLOCK,OTHER_DOC,MISSING]});
    let baseline = data(&db, "getDocPaths", body.clone());
    let a = json!({"id":PARENT,"text":"A","empty":false});
    let b = json!({"id":CHILD,"text":"B","empty":false});
    assert_eq!(
        baseline,
        json!({
            "documents":[
            {"id":CHILD,"notebook":BOOK,"parentID":PARENT,"depth":2,
            "path":format!("/{PARENT}/{CHILD}.sy"),"displayPath":"/A/B",
            "segments":[a,b],"title":{"format":"plain","text":"B","empty":false},
            "revision":"1:9877e01a9aae816723c963ec0203d810d6a2eee940b930a41bd12f6ef26afc6b"},
            {"id":PARENT,"notebook":BOOK,"parentID":null,"depth":1,
            "path":format!("/{PARENT}.sy"),"displayPath":"/A",
            "segments":[a],"title":{"format":"plain","text":"A","empty":false},
            "revision":"1:68981d3ffb6a5db64160637a19a047368b6fd71197055ae0953dae9fe56ca296"}],
            "missingIDs":[MISSING,BLOCK,OTHER_DOC]
        })
    );
    body["includeIcons"] = json!(false);
    assert_eq!(data(&db, "getDocPaths", body.clone()), baseline);
    body["includeIcons"] = json!(true);
    body["ids"] = json!([CHILD, CHILD]);
    let result = data(&db, "getDocPaths", body);
    assert_eq!(
        result["icons"],
        json!({(PARENT):"1f600",(CHILD):"custom-icon.svg"})
    );
    assert_eq!(result["documents"][0], baseline["documents"][0]);
    let missing = data(
        &db,
        "getDocPaths",
        json!({"notebook":BOOK,"ids":[MISSING],"includeIcons":true}),
    );
    assert_eq!(missing, json!({"documents":[],"missingIDs":[MISSING]}));
}

#[test]
fn physical_and_human_paths_follow_current_tree_not_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    fixture(tmp.path());
    let mut db = Store::open(":memory:").unwrap();
    let books = db.import_workspace(tmp.path()).unwrap().books;
    let child = db
        .tree(books[0])
        .unwrap()
        .into_iter()
        .find(|n| n.parent.is_some())
        .unwrap()
        .id;
    let path = format!("/{PARENT}/{CHILD}.sy");
    assert_eq!(request(&db, "getHPathByPath", "/"), "/");
    assert_eq!(request(&db, "getHPathByPath", &path), "/A/B");
    assert_eq!(request(&db, "getIDsByHPath", "/A/B"), json!([CHILD]));
    assert_eq!(request(&db, "getIDsByHPath", "/A"), json!([PARENT]));
    assert_eq!(request(&db, "getIDsByHPath", "/missing"), json!([]));
    for wrong in [
        json!({"notebook":OTHER,"path":path}),
        json!({"notebook":BOOK,"path":format!("/{CHILD}.sy")}),
        json!({"notebook":BOOK,"path":format!("/{PARENT}/{BLOCK}.sy")}),
    ] {
        assert_eq!(response(&db, "getHPathByPath", wrong)["code"], -1);
    }
    let batch = data(
        &db,
        "getHPathsByPaths",
        json!({"paths":[path,path,format!("/{MISSING}.sy"),format!("/{OTHER_DOC}.sy")]}),
    );
    assert_eq!(batch, json!(["Documents/A/B", "Elsewhere/A"]));
    db.move_note(child, 1, None, books[1]).unwrap();
    assert_eq!(request(&db, "getIDsByHPath", "/A/B"), json!([]));
    assert_eq!(
        response(&db, "getHPathByPath", json!({"notebook":BOOK,"path":path}))["code"],
        -1
    );
    assert_eq!(
        data(
            &db,
            "getHPathByPath",
            json!({"notebook":OTHER,"path":format!("/{CHILD}.sy")})
        ),
        "/B"
    );
    assert_eq!(
        data(&db, "getHPathsByPaths", json!({"paths":[path]})),
        json!(["Elsewhere/B"])
    );
    db.trash(child, 2, true).unwrap();
    assert!(data(&db, "getHPathsByPaths", json!({"paths":[path]})).is_null());
}

#[test]
fn literal_slashes_and_placeholder_titles_preserve_candidate_groups() {
    let tmp = tempfile::tempdir().unwrap();
    fixture(tmp.path());
    let dir = tmp.path().join(BOOK);
    add_doc(&dir, SLASH, "A/B", "");
    add_doc(&dir, EMPTY, "Empty", "");
    add_doc(&dir.join(SLASH), MISSING, "C", "");
    let twin = "20261023010009-child02";
    add_doc(&dir.join(PARENT), twin, "B", "");
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(tmp.path()).unwrap().books[0];
    let err = |path: &str| response(&db, "getIDsByHPath", json!({"notebook":BOOK,"path":path}));
    assert_eq!(err("/A/B")["code"], -1);
    assert_eq!(
        err("/A/B")["data"],
        json!({"reason":"pathAmbiguous","cleanIDs":[CHILD,twin],"unsupportedIDs":[SLASH]})
    );
    for (path, id) in [("/Empty", EMPTY), ("/A/B/C", MISSING)] {
        assert_eq!(
            err(path)["data"],
            json!({"reason":"legacyPathUnsupported","unsupportedIDs":[id]})
        );
    }
    let typed = data(
        &db,
        "getDocPaths",
        json!({"notebook":BOOK,"ids":[SLASH,EMPTY]}),
    );
    assert_eq!(typed["documents"][0]["depth"], 1);
    assert_eq!(typed["documents"][1]["title"]["empty"], true);
    let slash = db
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|n| n.title == "A/B")
        .unwrap()
        .id;
    db.trash(slash, 1, true).unwrap();
    assert_eq!(request(&db, "getIDsByHPath", "/A/B"), json!([CHILD, twin]));
}

#[test]
fn refuse_ambiguous_or_closed_notebooks_and_malformed_requests() {
    let tmp = tempfile::tempdir().unwrap();
    fixture(tmp.path());
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(tmp.path()).unwrap();
    for body in [
        json!({"notebook":BOOK}),
        json!({"path":"/A"}),
        json!({"notebook":null,"path":"/A"}),
    ] {
        assert!(data(&db, "getIDsByHPath", body).is_null());
    }
    for ids in [
        json!([]),
        json!(vec![PARENT; 129]),
        json!(["not-a-doc"]),
        json!([true]),
    ] {
        assert_eq!(
            response(&db, "getDocPaths", json!({"notebook":BOOK,"ids":ids}))["code"],
            -1
        );
    }
    for include in [Value::Null, json!("true"), json!(1), json!([true])] {
        assert_eq!(
            response(
                &db,
                "getDocPaths",
                json!({"notebook":BOOK,"ids":[PARENT],"includeIcons":include})
            )["code"],
            -1
        );
    }
    let extra = tempfile::tempdir().unwrap();
    add_book(extra.path(), BOOK, "copy", false);
    let closed = "20261022000000-closed1";
    add_book(extra.path(), closed, "closed", true);
    db.import_workspace(extra.path()).unwrap();
    for id in [BOOK, closed] {
        assert_eq!(
            response(&db, "getDocPaths", json!({"notebook":id,"ids":[PARENT]}))["code"],
            -1
        );
    }
    assert_eq!(
        response(
            &db,
            "getHPathsByPaths",
            json!({"paths":[format!("/{PARENT}.sy")]})
        )["code"],
        -1
    );
}

#[test]
fn structured_titles_use_the_full_source_revision_and_the_visible_summary() {
    let tmp = tempfile::tempdir().unwrap();
    add_book(tmp.path(), BOOK, "Title", false);
    let key = "20261025000000-title01";
    fs::write(
        tmp.path().join(BOOK).join(format!("{key}.sy")),
        include_str!("fixtures/rich-title.sy"),
    )
    .unwrap();
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(tmp.path()).unwrap();
    let result = data(
        &db,
        "getDocPaths",
        json!({"notebook":BOOK,"ids":[key],"includeIcons":true}),
    );
    let doc = &result["documents"][0];
    assert_eq!(doc["displayPath"], "/计划 A/B & 预算x+y注正文");
    assert_eq!(doc["title"]["format"], "inline-ast");
    assert_eq!(doc["depth"], 1);
    assert_eq!(
        doc["revision"],
        "1:31ea8aebddeee57645f82b8a0400bc860d698b2c9feb2fa216a1b2e7ba16ec23"
    );
    assert_eq!(result["icons"][key], "");
}

#[test]
fn local_structured_documents_use_materialized_ids_without_creating_new_ones() {
    let db = Store::open(":memory:").unwrap();
    let book =
        db.api("/api/notebook/lsNotebooks", &json!({}))["data"]["notebooks"][0]["id"].clone();
    let note = db
        .create(
            1,
            obobsang::Draft {
                title: "native".into(),
                body: "hello".into(),
            },
        )
        .unwrap();
    assert_eq!(
        response(
            &db,
            "getIDsByHPath",
            json!({"notebook":book,"path":"/native"})
        )["code"],
        -1
    );
    assert!(!db.get(note).unwrap().structured);
    let id = db.document(note, 1).unwrap()["ID"].clone();
    assert_eq!(
        data(
            &db,
            "getIDsByHPath",
            json!({"notebook":book,"path":"/native"})
        ),
        json!([id])
    );
    assert_eq!(
        data(&db, "getDocPaths", json!({"notebook":book,"ids":[id]}))["documents"][0]["id"],
        id
    );
}

#[test]
fn path_revision_tracks_ancestor_titles_but_not_body_edits() {
    let tmp = tempfile::tempdir().unwrap();
    fixture(tmp.path());
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(tmp.path()).unwrap().books[0];
    let parent = db
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|r| r.parent.is_none())
        .unwrap()
        .id;
    let info =
        || data(&db, "getDocPaths", json!({"notebook":BOOK,"ids":[CHILD]}))["documents"][0].clone();
    let original = info();
    let revision = db
        .save(
            parent,
            1,
            obobsang::Draft {
                title: "A".into(),
                body: "edited".into(),
            },
        )
        .unwrap();
    assert_eq!(original, info());
    db.save(
        parent,
        revision,
        obobsang::Draft {
            title: "Plan & budget".into(),
            body: "edited".into(),
        },
    )
    .unwrap();
    let renamed = info();
    assert_eq!(renamed["displayPath"], "/Plan & budget/B");
    assert_ne!(renamed["revision"], original["revision"]);
    assert_eq!(renamed["path"], original["path"]);
}

#[test]
fn list_doc_tree_matches_native_directory_order_and_nested_shape() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("source");
    fixture(&root);
    let dir = root.join(BOOK).join(PARENT);
    // Native directory order is by ID, independent of titles or local sort.
    add_doc(&dir, EMPTY, "AA", "");
    add_doc(&dir, SLASH, "BB/CC", "");
    add_doc(&dir.join(CHILD), MISSING, "Nested", "");
    let sqlite = tmp.path().join("tree.sqlite");
    Store::open(&sqlite)
        .unwrap()
        .import_workspace(&root)
        .unwrap();
    let db = Store::read_only(&sqlite).unwrap();
    let expected = json!({"tree":[
        {"id":CHILD,"children":[{"id":MISSING}]},
        {"id":SLASH},{"id":EMPTY}
    ]});
    for path in [
        PARENT.to_owned(),
        format!("/{PARENT}.sy"),
        format!("/{PARENT}/"),
    ] {
        assert_eq!(request(&db, "listDocTree", &path), expected);
    }
    assert_eq!(
        request(&db, "listDocTree", &format!("/{PARENT}/{CHILD}.sy")),
        json!({"tree":[{"id":MISSING}]})
    );
}

#[test]
fn list_doc_tree_uses_current_ancestry_not_import_files_or_hidden_notes() {
    let tmp = tempfile::tempdir().unwrap();
    fixture(tmp.path());
    let mut db = Store::open(":memory:").unwrap();
    let books = db.import_workspace(tmp.path()).unwrap().books;
    let child = db
        .tree(books[0])
        .unwrap()
        .into_iter()
        .find(|n| n.parent.is_some())
        .unwrap()
        .id;
    let parent = db.tree(books[1]).unwrap()[0].id;
    let read = |db: &Store, book: &str, parent: &str| {
        response(
            db,
            "listDocTree",
            json!({"notebook":book,"path":format!("/{parent}.sy")}),
        )
    };
    let expected = json!({"tree":[{"id":CHILD}]});
    assert_eq!(read(&db, BOOK, PARENT)["data"], expected);
    db.move_note(child, 1, Some(parent), books[1]).unwrap();
    assert_eq!(read(&db, BOOK, PARENT)["code"], -1);
    assert_eq!(read(&db, BOOK, OTHER_DOC)["code"], -1);
    assert_eq!(read(&db, OTHER, OTHER_DOC)["data"], expected);
    db.trash(child, db.get(child).unwrap().revision, true)
        .unwrap();
    assert_eq!(read(&db, OTHER, OTHER_DOC)["code"], -1);
    db.trash(child, db.get(child).unwrap().revision, false)
        .unwrap();
    assert_eq!(read(&db, OTHER, OTHER_DOC)["data"], expected);
}

#[test]
fn list_doc_tree_rejects_ambiguous_paths_and_unindexed_children_without_mutating() {
    let tmp = tempfile::tempdir().unwrap();
    fixture(tmp.path());
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(tmp.path()).unwrap().books[0];
    let route = "listDocTree";
    for (args, msg) in [
        (json!({}), "Field [notebook] is required"),
        (json!({"notebook":"invalid"}), "invalid ID argument"),
        (json!({"notebook":BOOK}), "Field [path] is required"),
        (
            json!({"notebook":BOOK,"path":null}),
            "Field [path] must not be null",
        ),
        (
            json!({"notebook":BOOK,"path":"/"}),
            "path escapes notebook directory",
        ),
        (
            json!({"notebook":BOOK,"path":"../"}),
            "path must not contain '..'",
        ),
    ] {
        assert_eq!(
            response(&db, route, args),
            json!({"code":-1,"msg":msg,"data":null})
        );
    }
    for path in [
        format!("/{CHILD}"),
        format!("/{PARENT}/{BLOCK}"),
        format!("/{CHILD}/{PARENT}"),
        "/tmp/directory".into(),
    ] {
        assert_eq!(
            response(&db, route, json!({"notebook":BOOK,"path":path}))["code"],
            -1
        );
    }
    let parent = db
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|n| n.parent.is_none())
        .unwrap()
        .id;
    let draft = db
        .create(
            book,
            obobsang::Draft {
                title: "plain".into(),
                body: "".into(),
            },
        )
        .unwrap();
    db.move_note(draft, 1, Some(parent), book).unwrap();
    let before = db.get(draft).unwrap();
    let answer = response(&db, route, json!({"notebook":BOOK,"path":PARENT}));
    assert_eq!(answer["code"], -1);
    assert_eq!(answer["msg"], "文档尚未生成原生 ID");
    let after = db.get(draft).unwrap();
    assert_eq!(before.revision, after.revision);
    assert!(!after.structured);
}
