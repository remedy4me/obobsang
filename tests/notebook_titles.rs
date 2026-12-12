use obobsang::{Draft, Error, Store, title_edit::TitleEdit};
use serde_json::{Value, json};
use std::{fs, path::Path};

const BOX: &str = "20261017111011-box0001";
const OTHER: &str = "20261017111012-doc0001";
const SOURCE: &str = "custom-sy-notebook-title-source";
const CONF: &str = ".siyuan/conf.json";
const META: &str = ".siyuan/boxDoc.json";
const ORIGINAL: &str = "研究本";

fn fixture(dir: &Path) -> (Store, i64, i64, i64) {
    let folder = dir.join("data").join(BOX);
    fs::create_dir_all(folder.join(".siyuan")).unwrap();
    let conf = json!({"name":ORIGINAL,"closed":false,"encrypted":false,"boxCrypt":null,"sort":3,"icon":"1f4d6","unknown":{"keep":true}});
    fs::write(folder.join(CONF), conf.to_string()).unwrap();
    fs::write(
        folder.join(META),
        json!({"spec":1,"boxDocID":BOX}).to_string(),
    )
    .unwrap();
    for (id, title, paragraph) in [
        (BOX, ORIGINAL, "20261017111013-para001"),
        (OTHER, "普通文档", "20261017111014-para002"),
    ] {
        let mut doc = json!({"Spec":"7","ID":id,"Type":"NodeDocument",
            "Properties":{"id":id,"title":title,"custom-preserve":"保留"},
            "Children":[{"Type":"NodeParagraph","ID":paragraph,"Children":[{"Type":"NodeText","Data":"旧正文"}]}]});
        if id == BOX {
            doc["Properties"]["custom-hidden"] = json!("true");
        }
        fs::write(folder.join(format!("{id}.sy")), doc.to_string()).unwrap();
    }
    let mut db = Store::open(dir.join("profile.db")).unwrap();
    let book = db.import_workspace(dir).unwrap().books[0];
    let tree = db.tree(book).unwrap();
    let lookup = |title: &str| tree.iter().find(|e| e.title == title).unwrap().id;
    (db, book, lookup(ORIGINAL), lookup("普通文档"))
}

fn draft(title: &str, body: &str) -> Draft {
    Draft {
        title: title.into(),
        body: body.into(),
    }
}

fn rich(title: &str) -> Vec<TitleEdit> {
    vec![TitleEdit {
        index: Some(0),
        text: title.into(),
        styles: vec!["strong".into()],
    }]
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn check(db: &Store, book: i64, note: i64, revision: i64, title: &str) {
    let saved = db.get(note).unwrap();
    assert_eq!(saved.revision, revision);
    assert_eq!(saved.title, title);
    let title = if title.is_empty() {
        "未命名文档"
    } else {
        title
    };
    assert_eq!(
        db.books()
            .unwrap()
            .iter()
            .find(|b| b.id == book)
            .unwrap()
            .name,
        title
    );
    let conf = db.api("/api/notebook/getNotebookConf", &json!({"notebook":BOX}));
    assert_eq!(conf["code"], 0);
    assert_eq!(conf["data"]["name"], title);
    let list = db.api("/api/notebook/lsNotebooks", &json!({}));
    let current = list["data"]["notebooks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == BOX)
        .unwrap();
    assert_eq!(current["name"], title);
}

#[test]
fn plain_title_writes_through_to_book_config_and_ordinary_note_does_not() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let (db, book, note, other) = fixture(path);
    db.save(other, 1, draft("另一标题", "普通正文")).unwrap();
    check(&db, book, note, 1, ORIGINAL);
    let new = "设计 & 研究";
    assert_eq!(db.save(note, 1, draft(new, "新正文")).unwrap(), 2);
    check(&db, book, note, 2, new);
    let info = db.api("/api/notebook/getNotebookInfo", &json!({"notebook":BOX}));
    assert_eq!(info["data"]["boxInfo"]["name"], "设计 &amp; 研究");
    assert_eq!(db.history(note).unwrap()[0].title, ORIGINAL);
    db.export_current(book, &path.join("current")).unwrap();
    db.export_snapshot(book, &path.join("snapshot")).unwrap();
    let src = path.join("data").join(BOX);
    let out = path.join("current").join(BOX);
    let file = format!("{BOX}.sy");
    let doc = read(&out.join(&file));
    assert_eq!(doc["Properties"]["title"], "设计 &amp; 研究");
    assert_eq!(doc["Properties"][SOURCE], "document");
    assert_eq!(doc["Properties"]["custom-hidden"], "true");
    assert_eq!(doc["Properties"]["custom-preserve"], "保留");
    assert_eq!(doc["Children"][0]["Children"][0]["Data"], "新正文");
    let mut expected = read(&src.join(CONF));
    expected["name"] = json!(new);
    assert_eq!(read(&out.join(CONF)), expected);
    assert_eq!(
        fs::read(out.join(META)).unwrap(),
        fs::read(src.join(META)).unwrap()
    );
    for name in [CONF, META, &file, &format!("{OTHER}.sy")] {
        assert_eq!(
            fs::read(src.join(name)).unwrap(),
            fs::read(path.join("snapshot").join(BOX).join(name)).unwrap()
        );
    }
    drop(db);
    let reopened = Store::open(path.join("profile.db")).unwrap();
    check(&reopened, book, note, 2, new);
    assert_eq!(reopened.restore(note, 2, 1).unwrap(), 3);
    check(&reopened, book, note, 3, ORIGINAL);
    assert_eq!(reopened.get(note).unwrap().body, "旧正文");
    assert_eq!(reopened.get(other).unwrap().title, "另一标题");
}

#[test]
fn rich_title_and_history_restore_book_name_as_plain_text_without_losing_styles() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut db, book, note, _) = fixture(tmp.path());
    let name = "富标题 & 样式";
    db.edit_title(note, 1, rich(name)).unwrap();
    check(&db, book, note, 2, name);
    let marked = db.document(note, 2).unwrap();
    assert_eq!(marked["Properties"][SOURCE], "document");
    assert_eq!(marked["DocumentTitle"]["format"], "inline-ast");
    assert_eq!(db.title_parts(note, 2).unwrap()[0].styles, ["strong"]);
    db.edit_title(note, 2, rich("第二版")).unwrap();
    check(&db, book, note, 3, "第二版");
    db.restore(note, 3, 2).unwrap();
    check(&db, book, note, 4, name);
    assert_eq!(
        db.document(note, 4).unwrap()["DocumentTitle"],
        marked["DocumentTitle"]
    );
    db.restore(note, 4, 1).unwrap();
    check(&db, book, note, 5, ORIGINAL);
    assert!(db.document(note, 5).unwrap().get("DocumentTitle").is_none());
    assert_eq!(db.get(note).unwrap().body, "旧正文");
}

#[test]
fn notebook_rename_followed_by_document_undo_updates_both_entities_once() {
    let tmp = tempfile::tempdir().unwrap();
    let (db, book, note, _) = fixture(tmp.path());
    assert_eq!(
        db.rename_book(book, ORIGINAL, "从笔记本改名").unwrap(),
        Some(note)
    );
    assert_eq!(
        db.document(note, 2).unwrap()["Properties"][SOURCE],
        "document"
    );
    check(&db, book, note, 2, "从笔记本改名");
    db.restore(note, 2, 1).unwrap();
    check(&db, book, note, 3, ORIGINAL);
    assert_eq!(db.history(note).unwrap().len(), 2);
}

#[test]
fn duplicate_name_rolls_back_plain_edit_rich_edit_and_history_restore() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut db, book, note, _) = fixture(tmp.path());
    db.save(note, 1, draft("当前名", "当前正文")).unwrap();
    let occupied = db.add_book(ORIGINAL).unwrap();
    let doc = db.document(note, 2).unwrap();
    assert!(db.save(note, 2, draft(ORIGINAL, "不应写入")).is_err());
    assert!(db.edit_title(note, 2, rich(ORIGINAL)).is_err());
    assert!(db.restore(note, 2, 1).is_err());
    check(&db, book, note, 2, "当前名");
    assert_eq!(db.get(note).unwrap().body, "当前正文");
    assert_eq!(db.document(note, 2).unwrap(), doc);
    assert_eq!(db.history(note).unwrap().len(), 1);
    db.rename_book(occupied, ORIGINAL, "释放原名").unwrap();
    db.restore(note, 2, 1).unwrap();
    check(&db, book, note, 3, ORIGINAL);
}

#[test]
fn stale_editor_cannot_revert_a_second_connections_rename() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut db, book, note, _) = fixture(tmp.path());
    let other = Store::open(tmp.path().join("profile.db")).unwrap();
    db.save(note, 1, draft("版本二", "新正文")).unwrap();
    other.rename_book(book, "版本二", "另一窗口").unwrap();
    assert!(matches!(
        db.save(note, 2, draft("旧编辑", "旧编辑")),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        db.edit_title(note, 2, rich("旧富标题")),
        Err(Error::Conflict)
    ));
    assert!(matches!(db.restore(note, 2, 1), Err(Error::Conflict)));
    check(&db, book, note, 3, "另一窗口");
    assert_eq!(db.history(note).unwrap().len(), 2);
    assert_eq!(other.get(note).unwrap().body, "新正文");
}

#[test]
fn document_titles_keep_whitespace_and_the_empty_name_fallback_is_only_for_the_book() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut db, book, note, _) = fixture(tmp.path());
    let long = format!("  {}  ", "字".repeat(513));
    db.save(note, 1, draft(&long, "旧正文")).unwrap();
    check(&db, book, note, 2, &long);
    db.save(note, 2, draft("", "旧正文")).unwrap();
    check(&db, book, note, 3, "");
    assert_eq!(
        db.document(note, 3).unwrap()["Properties"]["custom-sy-title-empty"],
        "true"
    );
    db.edit_title(note, 3, rich("重新命名")).unwrap();
    check(&db, book, note, 4, "重新命名");
    db.edit_title(note, 4, rich("")).unwrap();
    check(&db, book, note, 5, "");
}

#[test]
fn storage_failure_rolls_back_the_note_book_configuration_and_history() {
    for target in ["notes", "resources"] {
        let tmp = tempfile::tempdir().unwrap();
        let (db, book, note, _) = fixture(tmp.path());
        let before = db.document(note, 1).unwrap();
        let other = rusqlite::Connection::open(tmp.path().join("profile.db")).unwrap();
        other
            .execute_batch(&format!(
                "CREATE TRIGGER stop_update AFTER UPDATE ON {target}
            BEGIN SELECT RAISE(ABORT,'write failure'); END;"
            ))
            .unwrap();
        assert!(db.save(note, 1, draft("不应生效", "修改正文")).is_err());
        check(&db, book, note, 1, ORIGINAL);
        assert_eq!(db.document(note, 1).unwrap(), before);
        assert!(db.history(note).unwrap().is_empty());
        let out = tmp.path().join("failed");
        db.export_current(book, &out).unwrap();
        assert_eq!(
            fs::read(out.join(BOX).join(CONF)).unwrap(),
            fs::read(tmp.path().join("data").join(BOX).join(CONF)).unwrap()
        );
        other.execute_batch("DROP TRIGGER stop_update;").unwrap();
        db.save(note, 1, draft("重试成功", "修改正文")).unwrap();
        check(&db, book, note, 2, "重试成功");
    }
}

#[test]
fn editing_only_the_root_body_leaves_title_source_and_configuration_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let (db, book, note, _) = fixture(tmp.path());
    let observer = rusqlite::Connection::open(tmp.path().join("profile.db")).unwrap();
    observer
        .execute_batch(
            "CREATE TRIGGER no_config_update BEFORE UPDATE ON resources
        BEGIN SELECT RAISE(ABORT,'unexpected configuration write'); END;",
        )
        .unwrap();
    db.save(note, 1, draft(ORIGINAL, "只改正文")).unwrap();
    check(&db, book, note, 2, ORIGINAL);
    assert_eq!(db.get(note).unwrap().body, "只改正文");
    assert!(
        db.document(note, 2).unwrap()["Properties"]
            .get(SOURCE)
            .is_none()
    );
}
