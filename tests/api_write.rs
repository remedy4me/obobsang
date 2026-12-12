use obobsang::{
    Store,
    api::write::{ROUTES, parse_body},
};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

const BOX: &str = "20261027110000-box0001";
const DOC: &str = "20261027110100-doc0001";
const BLOCK: &str = "20261027110200-blk0001";
const CREATE: &str = "/api/filetree/createDocWithMd";
const RENAME: &str = "/api/filetree/renameDocByID";
const SET: &str = "/api/attr/setBlockAttrs";

fn fixture(root: &Path) {
    let dir = root.join(BOX);
    fs::create_dir_all(dir.join(".siyuan")).unwrap();
    fs::write(
        dir.join(".siyuan/conf.json"),
        json!({"name":"Seed","sort":1,"closed":false}).to_string(),
    )
    .unwrap();
    fs::write(dir.join(format!("{DOC}.sy")),json!({"Type":"NodeDocument","Spec":"2","ID":DOC,"Properties":{"type":"doc","id":DOC,"title":"Original","updated":&DOC[..14]},"Children":[
        {"Type":"NodeParagraph","ID":BLOCK,"Properties":{"id":BLOCK,"updated":&BLOCK[..14]},"Children":[{"Type":"NodeText","Data":"Seed text"}]}
    ]}).to_string()).unwrap();
}

fn write(db: &Store, path: &str, body: Value) -> Value {
    let response = db.write_api(path, &body);
    assert_eq!(response["code"], 0, "{path} {body} returned {response}");
    response["data"].clone()
}
fn fail(db: &Store, path: &str, body: Value) {
    let response = db.write_api(path, &body);
    assert_eq!(response["code"], -1, "{path} {body} returned {response}");
}
fn attrs(db: &Store, id: &str) -> Value {
    db.api("/api/attr/getBlockAttrs", &json!({"id":id}))["data"].clone()
}

#[test]
#[ignore = "Requires a local SiYuan kernel and development application files"]
fn native_write_read_and_reopen() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("seed");
    fixture(&root);
    let seed = root.join(BOX).join(format!("{DOC}.sy"));
    let mut doc: Value = serde_json::from_slice(&fs::read(&seed).unwrap()).unwrap();
    doc["Properties"]["tags"] = json!("Alpha,Beta,Gamma,Delta,Epsilon");
    fs::write(seed, doc.to_string()).unwrap();
    fs::write(
        root.join(BOX).join(".siyuan/boxDoc.json"),
        json!({"spec":1,"boxDocID":BOX}).to_string(),
    )
    .unwrap();
    fs::write(root.join(BOX).join(format!("{BOX}.sy")),json!({"Type":"NodeDocument","ID":BOX,"Spec":"2","Properties":{"id":BOX,"type":"doc","custom-hidden":"true","title":"Seed","updated":&BOX[..14]},"Children":[{"Type":"NodeParagraph","ID":"20261027110300-root001","Properties":{"id":"20261027110300-root001","updated":"20261027110300"}}]}).to_string()).unwrap();
    let profile = tmp.path().join("profile.sqlite");
    let mut db = Store::open(&profile).unwrap();
    let book = db.import_workspace(&root).unwrap().books[0];
    let run = |mode: &str| {
        let dir = tmp.path().join(mode);
        fs::create_dir_all(&dir).unwrap();
        assert!(
            Command::new("python3")
                .arg("tests/api_write_native.py")
                .arg(dir)
                .arg(env!("CARGO_BIN_EXE_obobsang-cli"))
                .arg(mode)
                .status()
                .unwrap()
                .success()
        );
    };
    run("compare");
    let output = tmp.path().join("verify/workspace");
    fs::create_dir_all(&output).unwrap();
    db.export_current(book, &output.join("data")).unwrap();
    run("verify");
    let mut reimport = Store::open(":memory:").unwrap();
    let books = reimport
        .import_workspace(&output.join("data"))
        .unwrap()
        .books;
    let readback = reimport.api("/api/block/getBlockDOM", &json!({"id":BLOCK}));
    assert!(
        readback["data"]["dom"]
            .as_str()
            .unwrap()
            .contains("内核回写段落")
    );
    assert!(books.into_iter().any(|book| {
        reimport
            .tree(book)
            .unwrap()
            .iter()
            .any(|node| node.title == "原版修改")
    }));
}

#[test]
fn raw_requests_and_untrusted_targets_fail_closed() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("uncreated.sqlite");
    assert!(Store::open_writer(&path).is_err());
    assert!(!path.exists());
    for raw in [
        r#"{"name":"A","name":"B"}"#,
        r#"{"attrs":{"a":1,"\u0061":2}}"#,
        "null",
        "[]",
        "",
    ] {
        assert!(parse_body(raw.as_bytes()).is_err());
    }
    assert!(parse_body(&vec![b' '; 65537]).is_err());
    let mut db = Store::open(&path).unwrap();
    let root = tmp.path().join("source");
    fixture(&root);
    db.import_workspace(&root).unwrap();
    let reader = Store::read_only(&path).unwrap();
    let request = json!({"id":DOC,"title":"denied","attrs":{"memo":"unsafe"}});
    assert_eq!(ROUTES.len(), 28);
    for path in ROUTES {
        assert!(include_str!("../docs/write-api.md").contains(path));
        assert_ne!(reader.api(path, &request)["code"], 0);
        assert_ne!(db.api(path, &request)["code"], 0);
        fail(&reader, path, request.clone());
    }
    fail(&reader, RENAME, json!({"id":DOC,"title":"unsafe"}));
    for route in [
        "/api/block/deleteBlock",
        "/api/file/putFile",
        "/api/network/forwardProxy",
        "/api/system/exit",
        "/api/notebook/removeNotebook",
        "/api/notebook/lsNotebooks",
    ] {
        assert!(!ROUTES.contains(&route));
        fail(&db, route, request.clone());
    }
    for bad in [
        json!({"id":"invalid","title":"oops"}),
        json!({"id":BLOCK,"title":"oops"}),
        json!({"id":DOC,"title":"oops","unknown":true}),
        json!({"id":DOC,"title":null}),
    ] {
        fail(&db, RENAME, bad);
    }
    assert_eq!(attrs(&reader, DOC)["title"], "Original");
}

#[test]
fn nested_document_writes_and_restore_keep_source_and_indexes() {
    let tmp = tempdir().unwrap();
    let profile = tmp.path().join("data.sqlite");
    let source = tmp.path().join("source");
    fixture(&source);
    let mut owner = Store::open(&profile).unwrap();
    let book = owner.import_workspace(&source).unwrap().books[0];
    let row = owner.tree(book).unwrap()[0].id;
    let reader = Store::read_only(&profile).unwrap();
    let writer = Store::open_writer(&profile).unwrap();
    let before = owner.original(row).unwrap();
    let next = write(
        &writer,
        CREATE,
        json!({"notebook":BOX,"path":"/A/B/C","markdown":"# Hello\n\n**Text**"}),
    );
    let human =
        |db: &Store| db.api("/api/filetree/getHPathByID", &json!({"id":next}))["data"].clone();
    assert_eq!(human(&reader), "/A/B/C");
    write(
        &writer,
        RENAME,
        json!({"id":DOC,"title":"Changed & <ok>","ifRevision":1}),
    );
    assert_eq!(attrs(&reader, DOC)["title"], "Changed & <ok>");
    assert_eq!(owner.history(row).unwrap().len(), 1);
    fail(
        &writer,
        RENAME,
        json!({"id":DOC,"title":"Lost","ifRevision":1}),
    );
    assert_eq!(owner.list(None, false, "Changed", 0).unwrap().len(), 1);
    let stale = owner.api("/api/filetree/getPathByID", &json!({"id":next}))["data"]["path"].clone();
    write(
        &writer,
        "/api/filetree/moveDocsByID",
        json!({"fromIDs":[next],"toID":DOC}),
    );
    assert_eq!(human(&reader), "/Changed & <ok>/C");
    fail(
        &writer,
        "/api/filetree/renameDoc",
        json!({"notebook":BOX,"path":stale,"title":"old"}),
    );
    fail(&writer, "/api/filetree/removeDocByID", json!({"id":DOC}));
    let backup = tmp.path().join("saved.sqlite");
    owner.backup(&backup).unwrap();
    owner.restore(row, 2, 1).unwrap();
    assert_eq!(human(&reader), "/Original/C");
    write(
        &writer,
        "/api/filetree/removeDocByID",
        json!({"id":next,"ifRevision":2}),
    );
    assert_eq!(reader.list(Some(book), true, "", 0).unwrap().len(), 1);
    assert_eq!(owner.original(row).unwrap(), before);
    let out = tmp.path().join("snapshot");
    owner.export_snapshot(book, &out).unwrap();
    assert_eq!(
        fs::read_to_string(out.join(BOX).join(format!("{DOC}.sy"))).unwrap(),
        before
    );
    assert_eq!(fs::read_dir(out.join(BOX)).unwrap().count(), 2);
    let copy = tmp.path().join("restored.sqlite");
    obobsang::backup::copy_from(&backup, &copy).unwrap();
    let restored = Store::open_writer(&copy).unwrap();
    assert_eq!(human(&restored), "/Changed & <ok>/C");
    assert_eq!(restored.history(row).unwrap().len(), 1);
}

#[test]
fn attrs_and_bookmarks_batch_atomically_and_respect_scope() {
    let tmp = tempdir().unwrap();
    fixture(tmp.path());
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(tmp.path()).unwrap().books[0];
    let row = db.tree(book).unwrap()[0].id;
    let batch = "/api/attr/batchSetBlockAttrs";
    write(
        &db,
        batch,
        json!({"blockAttrs":[
            {"id":DOC,"attrs":{"alias":"a, b, a","memo":"  line 1\nline 2  ","bookmark":"A & B"}},
            {"id":BLOCK,"attrs":{"bookmark":"A & B","custom-note":"<text> & {1}"}}
        ]}),
    );
    assert_eq!(attrs(&db, DOC)["alias"], "a, b, a");
    assert_eq!(attrs(&db, DOC)["memo"], "line 1\nline 2");
    assert_eq!(attrs(&db, BLOCK)["custom-note"], "<text> & {1}");
    assert_eq!(db.get(row).unwrap().revision, 2);
    for key in [
        "updated",
        "id",
        "title",
        "custom-hidden",
        "custom-sy-title-empty",
        "custom-dailynote-20260712",
        "custom-Data",
        "custom-av-foo",
        "style",
        "onclick",
    ] {
        fail(&db, SET, json!({"id":BLOCK,"attrs":{key:"bad"}}));
    }
    fail(
        &db,
        batch,
        json!({"blockAttrs":[{"id":DOC,"attrs":{"memo":"wrong"}},{"id":BLOCK,"attrs":{"custom-x":false}}]}),
    );
    fail(
        &db,
        batch,
        json!({"blockAttrs":[{"id":DOC,"attrs":{"memo":"wrong"}},{"id":DOC,"attrs":{"alias":"wrong"}}]}),
    );
    let rename = "/api/bookmark/renameBookmark";
    write(
        &db,
        rename,
        json!({"oldBookmark":"A & B","newBookmark":"Next"}),
    );
    assert_eq!(db.get(row).unwrap().revision, 3);
    for id in [DOC, BLOCK] {
        assert_eq!(attrs(&db, id)["bookmark"], "Next");
    }
    write(&db, SET, json!({"id":BLOCK,"attrs":{"custom-note":null}}));
    assert!(attrs(&db, BLOCK).get("custom-note").is_none());
    let local = db.book_catalog().unwrap().books[0].folder.clone().unwrap();
    let other = write(
        &db,
        CREATE,
        json!({"notebook":local,"path":"Another","markdown":"local"}),
    );
    write(&db, SET, json!({"id":other,"attrs":{"bookmark":"Next"}}));
    fail(
        &db,
        rename,
        json!({"oldBookmark":"Next","newBookmark":"Wrong"}),
    );
    fail(
        &db,
        batch,
        json!({"blockAttrs":[{"id":DOC,"attrs":{"memo":"bad"}},{"id":other,"attrs":{"name":"bad"}}]}),
    );
    fail(
        &db,
        "/api/filetree/moveDocsByID",
        json!({"fromIDs":[other],"toID":DOC}),
    );
    assert_eq!(attrs(&db, DOC)["memo"], "line 1\nline 2");
    assert_eq!(attrs(&db, other.as_str().unwrap())["bookmark"], "Next");
    write(&db, SET, json!({"id":other,"attrs":{"bookmark":""}}));
    write(
        &db,
        "/api/bookmark/removeBookmark",
        json!({"bookmark":"Next"}),
    );
    for id in [DOC, BLOCK] {
        assert!(attrs(&db, id).get("bookmark").is_none());
    }
}

#[test]
fn collision_closed_book_and_failed_path_creation_do_not_modify_any_document() {
    let tmp = tempdir().unwrap();
    fixture(tmp.path());
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(tmp.path()).unwrap().books[0];
    let row = db.tree(book).unwrap()[0].id;
    let payload = |path: &str| json!({"notebook":BOX,"path":path,"markdown":"test"});
    for path in [
        "Original",
        "/new/../oops",
        "/broken//child",
        "/extra/",
        "/bad/\\path",
    ] {
        fail(&db, CREATE, payload(path));
    }
    assert_eq!(db.tree(book).unwrap().len(), 1);
    write(&db, "/api/notebook/closeNotebook", json!({"notebook":BOX}));
    fail(&db, CREATE, payload("closed"));
    fail(&db, SET, json!({"id":BLOCK,"attrs":{"memo":"bad"}}));
    fail(
        &db,
        "/api/notebook/renameNotebook",
        json!({"notebook":BOX,"name":"bad"}),
    );
    write(&db, "/api/notebook/openNotebook", json!({"notebook":BOX}));
    fail(
        &db,
        "/api/notebook/renameNotebook",
        json!({"notebook":BOX,"name":"bad","ifName":"Other"}),
    );
    let original = db.original(row).unwrap();
    db.import(1, vec![original.replace(DOC, "20261027110100-doc0002")])
        .unwrap();
    fail(&db, SET, json!({"id":BLOCK,"attrs":{"memo":"bad"}}));
    let folder = db.book_catalog().unwrap().books[0].folder.clone().unwrap();
    write(
        &db,
        "/api/notebook/closeNotebook",
        json!({"notebook":folder}),
    );
    fail(&db, SET, json!({"id":BLOCK,"attrs":{"memo":"still bad"}}));
    assert_eq!(db.get(row).unwrap().revision, 1);
}

#[test]
fn failure_on_second_document_rolls_back_first_and_history() {
    let tmp = tempdir().unwrap();
    let source = tmp.path().join("src");
    fixture(&source);
    let profile = tmp.path().join("data.sqlite");
    let mut db = Store::open(&profile).unwrap();
    let book = db.import_workspace(&source).unwrap().books[0];
    let row = db.tree(book).unwrap()[0].id;
    let other = write(
        &db,
        CREATE,
        json!({"notebook":BOX,"path":"Other","markdown":""}),
    );
    rusqlite::Connection::open(profile).unwrap().execute_batch("CREATE TRIGGER fail_second BEFORE UPDATE ON notes WHEN OLD.title='Other' BEGIN SELECT RAISE(ABORT,'private diagnostic'); END").unwrap();
    let response=db.write_api("/api/attr/batchSetBlockAttrs",&json!({"blockAttrs":[{"id":DOC,"attrs":{"memo":"bad"}},{"id":other,"attrs":{"memo":"bad"}}]}));
    assert_eq!(response["code"], -1);
    assert!(!response.to_string().contains("private diagnostic"));
    assert!(attrs(&db, DOC).get("memo").is_none());
    assert_eq!(db.get(row).unwrap().revision, 1);
    assert!(db.history(row).unwrap().is_empty());
}

#[test]
fn reorder_stays_in_scope_and_preserves_other_slots() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("data");
    fixture(&root);
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(&root).unwrap();
    let create = "/api/notebook/createNotebook";
    let add = |name| {
        write(&db, create, json!({"name":name,"workspaceNotebook":BOX}))["notebook"]["id"].clone()
    };
    let b = add("Second");
    let c = add("Third");
    let d = add("Fourth");
    let foreign = write(&db, create, json!({"name":"Local"}))["notebook"]["id"].clone();
    let order = || {
        let mut books = db.book_catalog().unwrap().books;
        books.sort_by_key(|b| b.sort);
        books
            .into_iter()
            .filter(|b| b.workspace.is_some())
            .map(|b| json!(b.folder))
            .collect::<Vec<_>>()
    };
    let relative = "/api/notebook/reorder";
    let absolute = "/api/notebook/changeSortNotebook";
    let request = json!({"sourceIDs":[d,c],"position":"before","targetID":BOX});
    assert_eq!(
        write(&db, relative, request.clone()),
        json!({"changed":true})
    );
    assert_eq!(write(&db, relative, request), json!({"changed":false}));
    assert_eq!(order(), vec![d.clone(), c.clone(), json!(BOX), b.clone()]);
    write(&db, absolute, json!({"notebooks":[b,d]}));
    assert_eq!(order(), vec![b.clone(), c.clone(), json!(BOX), d.clone()]);
    write(&db, "/api/notebook/closeNotebook", json!({"notebook":c}));
    let stamp = db.book_catalog().unwrap().stamp;
    for invalid in [json!([b, c]), json!([b, b]), json!([b, foreign]), json!([])] {
        fail(&db, absolute, json!({"notebooks":invalid}));
    }
    fail(
        &db,
        relative,
        json!({"sourceIDs":[d],"position":"before","targetID":foreign}),
    );
    assert_eq!(stamp, db.book_catalog().unwrap().stamp);
}

#[test]
fn slash_titles_and_unsafe_links_do_not_leave_parent_documents() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("data");
    fixture(&root);
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&root).unwrap().books[0];
    write(&db, RENAME, json!({"id":DOC,"title":"Parent/Child"}));
    fail(
        &db,
        CREATE,
        json!({"notebook":BOX,"path":"/Parent/Child/Extra","markdown":"text"}),
    );
    for text in [
        "[Open](file:///outside)",
        "[Link](javascript:unsafe)",
        "![Image](../private.png)",
    ] {
        fail(
            &db,
            CREATE,
            json!({"notebook":BOX,"path":"/A/B","markdown":text}),
        );
    }
    assert_eq!(db.tree(book).unwrap().len(), 1);
    write(
        &db,
        CREATE,
        json!({"notebook":BOX,"path":"/A/B","markdown":"[ok](https://example.com) ![ok](assets/test.png)"}),
    );
}
