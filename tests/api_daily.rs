use obobsang::Store;
use serde_json::{Value, json};
use std::{fs, path::Path};

const API: &str = "/api/filetree/getDailyNoteInfo";
const BOX: &str = "20261027110000-box0001";
const OTHER: &str = "20261027110001-box0002";
const P: &str = "20261027110101-doc0001";
const A: &str = "20261027110102-doc0002";
const B: &str = "20261027110103-doc0003";
const C: &str = "20261027110104-doc0004";
const D: &str = "20261027110105-doc0005";

fn conf(root: &Path, id: &str, mut config: Value) {
    let folder = root.join(id).join(".siyuan");
    fs::create_dir_all(&folder).unwrap();
    config["name"] = json!(id);
    if config["closed"].is_null() {
        config["closed"] = json!(false);
    }
    fs::write(folder.join("conf.json"), config.to_string()).unwrap();
}
fn doc(dir: &Path, id: &str, title: &str, days: &[&str]) {
    fs::create_dir_all(dir).unwrap();
    let mut root = json!({"Type":"NodeDocument","Spec":"2","ID":id,"Properties":{"id":id,"title":title},"Children":[
        {"Type":"NodeParagraph","Properties":{"custom-dailynote-20240201":"20240201"},"Children":[{"Type":"NodeText","Data":"正文"}]}
    ]});
    for day in days {
        root["Properties"][format!("custom-dailynote-{day}")] = json!(day);
    }
    root["Properties"]["custom-dailynote-20240202"] = json!("20240203");
    fs::write(dir.join(format!("{id}.sy")), format!("\u{feff}{root}")).unwrap();
}
fn data(db: &Store, date: &str) -> Value {
    let mut response = db.api(API, &json!({"notebook":BOX,"date":date}));
    assert_eq!(response["code"], 0, "{response}");
    response["data"].take()
}
fn expected(id: &str, path: &str, title: &str) -> Value {
    json!({"id":id,"hPath":path,"title":title,"existed":!id.is_empty()})
}
fn fixture(config: Value) -> Store {
    let tmp = tempfile::tempdir().unwrap();
    conf(tmp.path(), BOX, config);
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(tmp.path()).unwrap();
    db
}

#[test]
fn default_and_calendar_are_read_only_and_use_the_stored_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("test.sqlite");
    let data_dir = tmp.path().join("data");
    conf(
        &data_dir,
        BOX,
        json!({"dailyNoteTemplatePath":"not-present.md"}),
    );
    Store::open(&path)
        .unwrap()
        .import_workspace(&data_dir)
        .unwrap();
    // The notebook does not have to be present on disk at query time.
    fs::rename(&data_dir, tmp.path().join("offline")).unwrap();
    let db = Store::read_only(path).unwrap();
    assert_eq!(
        data(&db, "2024-02-29"),
        expected("", "/daily note/2024/02/2024-02-29", "2024-02-29")
    );
    for body in [
        json!({"notebook":BOX}),
        json!({"notebook":BOX,"date":null}),
        json!({"notebook":BOX,"date":""}),
    ] {
        let resp = db.api(API, &body);
        assert_eq!(resp["code"], 0, "{resp}");
        assert_eq!(resp["data"]["existed"], false);
        let date = resp["data"]["title"].as_str().unwrap();
        assert_eq!(date.len(), 10);
        assert_eq!(resp["data"], data(&db, date));
    }
    let custom = fixture(
        json!({"dailyNoteSavePath":r#"笔记//.././日志/{{ now | date "2006年01月" }}/{{now|date "02 Monday"}}.sy"#}),
    );
    assert_eq!(
        data(&custom, "2024-02-29"),
        expected("", "/日志/2024年02月/29 Thursday", "29 Thursday")
    );
    let folder = fixture(json!({"dailyNoteSavePath":"/归档/"}));
    assert_eq!(data(&folder, "2024-02-29"), expected("", "/归档/", ""));
}

#[test]
fn date_attribute_beats_path_and_preserves_the_exact_plan_when_possible() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    conf(&root, BOX, json!({"dailyNoteSavePath":"/父文档/计划"}));
    conf(&root, OTHER, json!({}));
    let book = root.join(BOX);
    doc(&book, P, "父文档", &[]);
    doc(&book, A, "其他一", &["20240228", "20240229"]);
    doc(&book.join(P), B, "其他二", &["20240227", "20240228"]);
    doc(&book.join(P), C, "计划", &["20240229"]);
    doc(&root.join(OTHER), D, "不同笔记本", &["20240201"]);
    let path = tmp.path().join("notes.sqlite");
    Store::open(&path).unwrap().import_workspace(&root).unwrap();
    let db = Store::read_only(path).unwrap();
    for day in ["2024-02-01", "2024-02-02", "2024-02-29"] {
        assert_eq!(data(&db, day), expected(C, "/父文档/计划", "计划"));
    }
    assert_eq!(
        data(&db, "2024-02-27"),
        expected(B, "/父文档/其他二", "其他二")
    );
    assert_eq!(data(&db, "2024-02-28"), expected(A, "/其他一", "其他一"));
}

#[test]
fn ambiguous_parent_uses_only_root_attributes_else_returns_a_proposal() {
    let tmp = tempfile::tempdir().unwrap();
    conf(tmp.path(), BOX, json!({"dailyNoteSavePath":"/父/日记"}));
    let book = tmp.path().join(BOX);
    doc(&book, P, "父", &[]);
    doc(&book, A, "父", &[]);
    doc(&book.join(P), B, "日记", &[]);
    doc(&book.join(A), C, "归档", &["20240229"]);
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(tmp.path()).unwrap();
    assert_eq!(data(&db, "2024-02-28"), expected("", "/父/日记", "日记"));
    assert_eq!(data(&db, "2024-02-29"), expected(C, "/父/归档", "归档"));
}

#[test]
fn malformed_dates_are_rejected_before_notebook_lookup() {
    let db = fixture(json!({"closed":true}));
    for key in [BOX, OTHER, "missing", ""] {
        assert_eq!(
            db.api(API, &json!({"notebook":key,"date":"2024-02-29"})),
            json!({"code":1,"msg":"notebook not found","data":null})
        );
    }
    for (date, msg) in [
        (
            json!(false),
            "Field [date] has an invalid type: json: cannot unmarshal bool into Go value of type string",
        ),
        (
            json!("2026-02-29"),
            r#"parsing time "2026-02-29": day out of range"#,
        ),
        (
            json!("2024-00-01"),
            r#"parsing time "2024-00-01": month out of range"#,
        ),
        (
            json!("2026-9-25"),
            r#"parsing time "2026-9-25" as "2006-01-02": cannot parse "9-25" as "01""#,
        ),
        (json!("0000-01-01"), "invalid daily note date [0000-01-01]"),
        (
            json!("2024-12-31 "),
            r#"parsing time "2024-12-31 ": extra text: " ""#,
        ),
    ] {
        assert_eq!(
            db.api(API, &json!({"notebook":"missing","date":date})),
            json!({"code":-1,"msg":msg,"data":null})
        );
    }
    for body in [json!({}), json!({"notebook":null}), json!({"notebook":12})] {
        assert_eq!(db.api(API, &body)["code"], -1);
    }
}

#[test]
fn supported_structured_root_and_rejection_of_unknown_or_active_templates() {
    let target = json!({"version":2,"notebook":BOX,"anchor":{"kind":"notebookRoot"},"up":0,
        "parents":["W/Y"],"title":r#"{{now | date "2006/01/02"}}"#,"onMissingParent":"create"});
    let db = fixture(json!({"dailyNoteTarget":target}));
    assert_eq!(
        data(&db, "2024-02-29"),
        expected("", "/W/Y/2024/02/29", "2024/02/29")
    );
    let mut strict = target.clone();
    strict["onMissingParent"] = json!("error");
    let strict = fixture(json!({"dailyNoteTarget":strict}));
    assert_eq!(
        strict.api(API, &json!({"notebook":BOX,"date":"2024-02-29"})),
        json!({"code":-1,"msg":"document ancestor [W/Y] does not exist","data":null})
    );
    let mut foreign = target.clone();
    foreign["notebook"] = json!(OTHER);
    for conf in [
        json!({"dailyNoteTarget":foreign}),
        json!({"dailyNoteSavePath":"/"}),
        json!({"dailyNoteSavePath":"{{unknownFunction}}"}),
        json!({"dailyNoteSavePath":"/a/b/c/d/e/f/g/h"}),
    ] {
        let db = fixture(conf);
        let response = db.api(API, &json!({"notebook":BOX,"date":"2024-02-29"}));
        assert_eq!(response["code"], -1, "{response}");
        assert!(response["data"].is_null());
    }
}

#[test]
fn exact_title_ambiguity_and_trash_do_not_choose_an_arbitrary_note() {
    let tmp = tempfile::tempdir().unwrap();
    conf(tmp.path(), BOX, json!({"dailyNoteSavePath":"/计划"}));
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(tmp.path()).unwrap().books[0];
    let notes=db.import(book,[A,B].into_iter().map(|id|json!({
       "ID":id,"Spec":"2","Type":"NodeDocument","Properties":{"title":"计划","custom-dailynote-20240229":"20240229"},"Children":[]
    }).to_string()).collect()).unwrap();
    assert_eq!(data(&db, "2024-02-28"), expected("", "/计划", "计划"));
    assert_eq!(data(&db, "2024-02-29"), expected(A, "/计划", "计划"));
    db.trash(notes[0], 1, true).unwrap();
    assert_eq!(data(&db, "2024-02-29"), expected(B, "/计划", "计划"));
    db.trash(notes[1], 1, true).unwrap();
    assert_eq!(data(&db, "2024-02-29"), expected("", "/计划", "计划"));
}

#[test]
fn only_local_books_without_configuration_receive_the_default_path() {
    let db = Store::open(":memory:").unwrap();
    let notebooks = db.api("/api/notebook/lsNotebooks", &json!({}));
    let local = &notebooks["data"]["notebooks"][0]["id"];
    let actual = db.api(API, &json!({"notebook":local,"date":"2026-12-12"}));
    assert_eq!(actual["code"], 0, "{actual}");
    assert_eq!(
        actual["data"],
        expected("", "/daily note/2026/12/2026-12-12", "2026-12-12")
    );

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    conf(&root, BOX, json!({}));
    let sqlite = tmp.path().join("missing.sqlite");
    Store::open(&sqlite)
        .unwrap()
        .import_workspace(&root)
        .unwrap();
    // Simulate an incomplete snapshot in this disposable database.
    rusqlite::Connection::open(&sqlite)
        .unwrap()
        .execute(
            "UPDATE resources SET path='offline' WHERE path=?",
            [format!("{BOX}/.siyuan/conf.json")],
        )
        .unwrap();
    let db = Store::read_only(sqlite).unwrap();
    assert_eq!(
        db.api(API, &json!({"notebook":BOX,"date":"2026-12-12"})),
        json!({"code":-1,"msg":"notebook configuration is missing","data":null})
    );
}
