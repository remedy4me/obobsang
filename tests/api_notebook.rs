use obobsang::{Draft, Store};
use serde_json::{Value, json};
use std::{fs, path::Path};

const CONF: &str = "/api/notebook/getNotebookConf";
const INFO: &str = "/api/notebook/getNotebookInfo";
const BOOK: &str = "20991231000000-box0001";
const CLOSED: &str = "20251231000000-closed1";
const DOC: &str = "20261027110100-doc0001";
const CHILD: &str = "20261027110200-doc0002";

fn notebook(dir: &Path, id: &str, conf: Value) {
    let meta = dir.join(id).join(".siyuan");
    fs::create_dir_all(&meta).unwrap();
    fs::write(meta.join("conf.json"), conf.to_string()).unwrap();
}

fn query(db: &Store, path: &str, id: &str) -> Value {
    let response = db.api(path, &json!({"notebook":id}));
    assert_eq!(response["code"], 0, "{response}");
    response["data"].clone()
}

fn error(db: &Store, path: &str, args: Value, message: &str) {
    assert_eq!(
        db.api(path, &args),
        json!({"code":-1,"msg":message,"data":null})
    );
}

#[test]
fn reader_conf_whitelists_public_fields_even_for_closed_books() {
    let tmp = tempfile::tempdir().unwrap();
    notebook(
        tmp.path(),
        CLOSED,
        json!({
            "name":"Closed & notebook","closed":true,"sort":21,"sortMode":6,"icon":"1f4d6",
            "docCreateTarget":{"secret":"token"},"refCreateTarget":{"id":"private"},"dailyNoteTarget":{"type":"private"},
            "docCreateSavePath":"private","docCreateSaveBox":"private","docCreateTemplatePath":"secret",
            "refCreateSavePath":"private","refCreateSaveBox":"private",
            "dailyNoteSavePath":"secret","dailyNoteTemplatePath":"secret",
            "token":"secret","unrecognized":{"password":"private"},"documentCapabilities":{"revision":"secret"}
        }),
    );
    let mut store = Store::open(":memory:").unwrap();
    store.import_workspace(tmp.path()).unwrap();
    assert_eq!(
        query(&store, CONF, CLOSED),
        json!({
            "box":CLOSED,"name":"Closed & notebook","conf":{
                "name":"Closed & notebook","sort":21,"sortMode":6,"closed":true,"icon":"1f4d6",
                "encrypted":false,"boxCrypt":null,"docCreateSaveBox":"","docCreateSavePath":"",
                "docCreateTemplatePath":"","refCreateSaveBox":"","refCreateSavePath":"",
                "dailyNoteSavePath":"","dailyNoteTemplatePath":""
            }
        })
    );
    error(
        &store,
        INFO,
        json!({"notebook":CLOSED}),
        &format!("notebook [{CLOSED}] not found"),
    );
}

#[test]
fn active_documents_only_and_raw_utf8_sizes_match_native_box_info() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    notebook(&data, BOOK, json!({"name":"O' & <box>"}));
    let book = data.join(BOOK);
    fs::create_dir_all(book.join(DOC)).unwrap();
    // The native kernel counts exact filesystem sizes, including whitespace,
    // for .sy documents at all levels. Assets and the config are excluded.
    for (name, path, len) in [(DOC, book.clone(), 3075), (CHILD, book.join(DOC), 797)] {
        let mut raw=json!({"Type":"NodeDocument","ID":name,"Spec":"2","Properties":{"id":name,"title":"文档"},"Children":[]}).to_string();
        raw.push_str(&" ".repeat(len - raw.len()));
        fs::write(path.join(format!("{name}.sy")), raw).unwrap();
    }
    fs::create_dir(book.join("assets")).unwrap();
    fs::write(book.join("assets/extra.txt"), "excluded").unwrap();
    let profile = tmp.path().join("notes.sqlite");
    let mut store = Store::open(&profile).unwrap();
    let row = store.import_workspace(&data).unwrap().books[0];
    let db = Store::read_only(&profile).unwrap();
    let conf = query(&db, CONF, BOOK);
    assert_eq!(conf["name"], "O' & <box>");
    assert_eq!(conf["conf"]["sortMode"], 15);
    let info = query(&db, INFO, &format!(" {BOOK} "));
    let b = &info["boxInfo"];
    assert_eq!(b["name"], "O&#39; &amp; &lt;box&gt;");
    assert_eq!(b["id"], BOOK);
    assert_eq!(b["docCount"], 2);
    assert_eq!(b["size"], 3872);
    assert_eq!(b["hSize"], "3.88 kB");
    assert!(b["ctime"].is_i64());
    assert_eq!(b["mtime"], b["ctime"]);
    assert!(
        b["hCtime"]
            .as_str()
            .unwrap()
            .starts_with("2099-12-31 00:00:00, ")
    );
    assert_eq!(b["hMtime"], b["hCtime"]);
    let child = store
        .tree(row)
        .unwrap()
        .into_iter()
        .find(|entry| entry.parent.is_some())
        .unwrap()
        .id;
    store.trash(child, 1, true).unwrap();
    let info = query(&db, INFO, BOOK);
    assert_eq!(info["boxInfo"]["docCount"], 1);
    assert_eq!(info["boxInfo"]["size"], 3075);
    assert_eq!(info["boxInfo"]["hSize"], "3.08 kB");
}

#[test]
fn local_defaults_do_not_materialize_a_draft_or_count_notebook_as_a_document() {
    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("notes.sqlite");
    let mut db = Store::open(&profile).unwrap();
    let notebook = db.api("/api/notebook/lsNotebooks", &json!({}))["data"]["notebooks"][0].clone();
    let key = notebook["id"].as_str().unwrap();
    let read = Store::read_only(&profile).unwrap();
    let conf = query(&read, CONF, key);
    for field in ["name", "sort", "sortMode", "icon", "closed", "encrypted"] {
        assert_eq!(conf["conf"][field], notebook[field]);
    }
    assert_eq!(query(&read, INFO, key)["boxInfo"]["hSize"], "0 B");
    let id = db
        .create(
            1,
            Draft {
                title: "draft".into(),
                body: "中a".into(),
            },
        )
        .unwrap();
    let root=json!({"Type":"NodeDocument","ID":key,"Spec":"2","Properties":{"id":key,"title":"book"},"Children":[]}).to_string();
    db.import(1, vec![root.clone()]).unwrap();
    let info = query(&read, INFO, key);
    assert_eq!(info["boxInfo"]["docCount"], 1);
    assert_eq!(info["boxInfo"]["size"], root.len() + 4);
    assert!(db.history(id).unwrap().is_empty());
    assert_eq!(db.get(id).unwrap().revision, 1);
    assert!(read.document(id, 1).is_err());
}

#[test]
fn missing_mistyped_unknown_and_duplicate_ids_fail_without_returning_configuration() {
    let mut db = Store::open(":memory:").unwrap();
    for path in [CONF, INFO] {
        error(&db, path, json!({}), "Field [notebook] is required");
        error(
            &db,
            path,
            json!({"notebook":null}),
            "Field [notebook] must not be null",
        );
        error(
            &db,
            path,
            json!({"notebook":false}),
            "Field [notebook] has an invalid type: json: cannot unmarshal bool into Go value of type string",
        );
        error(&db, path, json!({"notebook":"abc"}), "invalid ID argument");
        error(
            &db,
            path,
            json!({"notebook":BOOK}),
            &format!("notebook [{BOOK}] not found"),
        );
    }
    error(
        &db,
        CONF,
        json!({"notebook":format!(" {BOOK} ")}),
        "invalid ID argument",
    );
    error(
        &db,
        INFO,
        json!({"notebook":" "}),
        "Field [notebook] must not be empty",
    );
    for name in ["first", "second"] {
        let dir = tempfile::tempdir().unwrap();
        notebook(dir.path(), BOOK, json!({"name":name}));
        db.import_workspace(dir.path()).unwrap();
    }
    for path in [CONF, INFO] {
        error(&db, path, json!({"notebook":BOOK}), "存在重复笔记本 ID");
    }
}

#[test]
fn malformed_config_cannot_publish_arbitrary_positional_values() {
    let tmp = tempfile::tempdir().unwrap();
    notebook(tmp.path(), BOOK, json!({"name":"test"}));
    let profile = tmp.path().join("notes.sqlite");
    let mut store = Store::open(&profile).unwrap();
    store.import_workspace(tmp.path()).unwrap();
    let connection = rusqlite::Connection::open(&profile).unwrap();
    for malformed in [
        json!([0, 15, "private", false, false, null]),
        json!({"icon":{"secret":"hidden"}}),
    ] {
        connection
            .execute(
                "UPDATE resources SET data=? WHERE path LIKE '%/.siyuan/conf.json'",
                [malformed.to_string().into_bytes()],
            )
            .unwrap();
        for path in [INFO, CONF] {
            error(&store, path, json!({"notebook":BOOK}), "笔记本配置无效");
        }
    }
}
