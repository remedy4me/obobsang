use obobsang::Store;
use serde_json::{Value, json};

fn data(db: &Store, api: &str, body: Value) -> Value {
    let mut result = db.api(api, &body);
    assert_eq!(result["code"], 0, "{api} returned {result}");
    result["data"].take()
}

fn book_id(db: &Store, name: &str) -> String {
    let books = data(db, "/api/notebook/lsNotebooks", json!({}));
    books["notebooks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|book| book["name"] == name)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

const DATE: &str = "2024-02-29";
fn daily(db: &Store, id: &str) -> Value {
    data(
        db,
        "/api/filetree/getDailyNoteInfo",
        json!({"notebook":id,"date":DATE}),
    )
}

#[test]
fn daily_can_be_resolved_immediately_after_creation() {
    let db = Store::open(":memory:").unwrap();
    let book = db.add_book("日记").unwrap();
    let id = book_id(&db, "日记");
    let preview = daily(&db, &id);
    assert_eq!(preview["existed"], false);
    let note = db.daily(book, DATE).unwrap();
    db.rename_book(book, "日记", "本地日记").unwrap();
    assert_eq!(book_id(&db, "本地日记"), id);
    let info = daily(&db, &id);
    verify_path(&db, &id, "本地日记", &info);
    assert_eq!(info["existed"], true);
    assert_eq!(info["hPath"], preview["hPath"]);
    assert_eq!(
        info["id"],
        db.document(note, db.get(note).unwrap().revision).unwrap()["ID"]
    );
}

const BOX: &str = "20261027110000-box0001";
const PARENT: &str = "20261027110001-doc0001";
const CONF: &str = "/api/notebook/getNotebookConf";
const INFO: &str = "/api/notebook/getNotebookInfo";

fn fixture(root: &std::path::Path) {
    let dir = root.join(BOX);
    std::fs::create_dir_all(dir.join(".siyuan")).unwrap();
    std::fs::write(dir.join(".siyuan/conf.json"),json!({
        "name":"旧本","icon":"1f4d6","sortMode":6,"dailyNoteSavePath":r#"/日志/{{now | date "2006-01-02"}}"#,
        "private":"never expose"
    }).to_string()).unwrap();
    std::fs::write(
        dir.join(format!("{PARENT}.sy")),
        json!({
            "ID":PARENT,"Type":"NodeDocument","Spec":"2",
            "Properties":{"id":PARENT,"title":"日志","bookmark":"原书签"},
            "Children":[{"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"原有正文"}]}]
        })
        .to_string(),
    )
    .unwrap();
}

fn verify_path(db: &Store, book: &str, name: &str, info: &Value) {
    let body = json!({"id":info["id"]});
    let path = data(db, "/api/filetree/getPathByID", body.clone());
    assert_eq!(path["notebook"], book);
    assert_eq!(
        data(db, "/api/filetree/getHPathByPath", path),
        info["hPath"]
    );
    assert_eq!(
        data(db, "/api/filetree/getFullHPathByID", body),
        format!("{name}{}", info["hPath"].as_str().unwrap())
    );
}

#[test]
fn imported_rename_preserves_settings_and_existing_parent() {
    let tmp = tempfile::tempdir().unwrap();
    fixture(tmp.path());
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(tmp.path()).unwrap().books[0];
    let parent = db.tree(book).unwrap()[0].id;
    let rev = db.get(parent).unwrap().revision;
    let before = db.document(parent, rev).unwrap();
    let history = db.history(parent).unwrap().len();
    db.rename_book(book, "旧本", "研发 & 设计").unwrap();
    assert_eq!(book_id(&db, "研发 & 设计"), BOX);
    let conf = data(&db, CONF, json!({"notebook":BOX}));
    assert_eq!(conf["name"], "研发 & 设计");
    assert_eq!(conf["conf"]["icon"], "1f4d6");
    assert_eq!(conf["conf"]["sortMode"], 6);
    assert_eq!(conf["conf"]["dailyNoteSavePath"], "");
    assert!(!conf.to_string().contains("never expose"));
    let stats = data(&db, INFO, json!({"notebook":BOX}));
    assert_eq!(stats["boxInfo"]["name"], "研发 &amp; 设计");
    assert_eq!(daily(&db, BOX)["hPath"], "/日志/2024-02-29");
    db.daily(book, DATE).unwrap();
    let info = daily(&db, BOX);
    assert_eq!(info["existed"], true);
    assert_eq!(info["hPath"], "/日志/2024-02-29");
    verify_path(&db, BOX, "研发 & 设计", &info);
    assert_eq!(db.document(parent, rev).unwrap(), before);
    assert_eq!(db.history(parent).unwrap().len(), history);
}

#[test]
fn added_book_configuration_survives_rename_and_read_only_reopen() {
    for single in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("db.sqlite");
        let data_dir = tmp.path().join("data");
        fixture(&data_dir);
        let mut db = Store::open(&profile).unwrap();
        let source = if single { data_dir.join(BOX) } else { data_dir };
        let workspace = db.import_workspace(&source).unwrap().workspace;
        let book = db.add_workspace_book(workspace, "新本").unwrap();
        let id = book_id(&db, "新本");
        assert_ne!(id, BOX);
        let args = json!({"notebook":id});
        assert_eq!(data(&db, CONF, args.clone())["conf"]["name"], "新本");
        assert_eq!(data(&db, INFO, args.clone())["boxInfo"]["docCount"], 0);
        let plan = daily(&db, &id);
        assert_eq!(plan["existed"], false);
        let note = db.daily(book, DATE).unwrap();
        db.rename_book(book, "新本", "归档").unwrap();
        assert_eq!(db.daily(book, DATE).unwrap(), note);
        drop(db);
        let db = Store::read_only(&profile).unwrap();
        assert_eq!(book_id(&db, "归档"), id);
        assert_eq!(data(&db, CONF, args.clone())["conf"]["name"], "归档");
        assert_eq!(data(&db, INFO, args)["boxInfo"]["name"], "归档");
        let info = daily(&db, &id);
        assert_eq!(info["existed"], true);
        assert_eq!(info["hPath"], plan["hPath"]);
        verify_path(&db, &id, "归档", &info);
        assert_eq!(daily(&db, BOX)["existed"], false);
        assert_eq!(book_id(&db, "旧本"), BOX);
    }
}

#[test]
fn daily_does_not_convert_existing_plain_parents() {
    let db = Store::open(":memory:").unwrap();
    let parent = db
        .create(
            1,
            obobsang::Draft {
                title: "daily note".into(),
                body: "原始笔记".into(),
            },
        )
        .unwrap();
    let was = db.get(parent).unwrap();
    assert!(!was.structured);
    db.daily(1, DATE).unwrap();
    let now = db.get(parent).unwrap();
    assert!(!now.structured);
    assert_eq!(now.body, was.body);
    assert_eq!(now.revision, was.revision);
    assert!(db.history(parent).unwrap().is_empty());
}
