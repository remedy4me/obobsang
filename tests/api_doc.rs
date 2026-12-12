//! Real SQLite reloads and boundaries not covered by the native fixture.
use obobsang::{Store, book_state::Change};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;
const BOX: &str = "20261027110000-box0001";
const OTHER: &str = "20261027110000-box0002";
const DOC: &str = "20261027110100-doc0001";
const SOURCE: &str = "20261027110200-doc0002";
const A: &str = "20261027110102-head001";
const B: &str = "20261027110104-head002";
const P: &str = "20261027110105-para003";
const L: &str = "20261027110106-head003";
const REF: &str = "20261027110201-para006";
const NEW: &str = "20261027110300-missing";
const ANN: &str = "20261019000000-annot01";
const TARGET: &str = "/api/filetree/getDocCreateTarget";
const PLAN: &str = "/api/filetree/planDocCreate";
const CHECK: &str = "/api/block/checkBlockRef";
const LEVEL: &str = "/api/block/getDocHeadingLevelTransaction";
const DOM: &str = "/api/block/getHeadingChildrenDOM";
const FILE_REFS: &str = "/api/block/getRefIDsByFileAnnotationID";

fn seed(data: &Path, config: Value) {
    let nodes = json!([
        {"Type":"NodeHeading","ID":A,"HeadingLevel":1,"Properties":{"id":A,"fold":"1"},"Children":[{"Type":"NodeText","Data":"小节"}]},
        {"Type":"NodeHeading","ID":B,"HeadingLevel":4,"Children":[{"Type":"NodeText","Data":"子标题"}]},
        {"Type":"NodeParagraph","ID":P,"Children":[{"Type":"NodeText","Data":"隐藏内容"}]},
        {"Type":"NodeHeading","ID":L,"HeadingLevel":1,"Children":[{"Type":"NodeText","Data":"末节"}]}
    ]);
    let links = json!([{"Type":"NodeParagraph","ID":REF,"Children":[
        {"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":P,"TextMarkTextContent":"引用","TextMarkBlockRefSubtype":"s"},
        {"Type":"NodeTextMark","TextMarkType":"file-annotation-ref","TextMarkFileAnnotationRefID":format!("assets/test.pdf/{ANN}?page=2"),"TextMarkTextContent":"批注"}
    ]}]);
    for (book, doc, title, items) in [(BOX, DOC, "目标", nodes), (OTHER, SOURCE, "来源", links)]
    {
        let dir = data.join(book);
        fs::create_dir_all(dir.join(".siyuan")).unwrap();
        let mut cfg = if book == BOX {
            config.clone()
        } else {
            json!({})
        };
        cfg["name"] = title.into();
        fs::write(dir.join(".siyuan/conf.json"), cfg.to_string()).unwrap();
        fs::write(dir.join(format!("{doc}.sy")),json!({"Type":"NodeDocument","ID":doc,"Spec":"2","Properties":{"title":title,"id":doc},"Children":items}).to_string()).unwrap();
    }
}
fn fixture(config: Value) -> Store {
    let temp = tempdir().unwrap();
    seed(temp.path(), config);
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(temp.path()).unwrap();
    db
}
fn ok(db: &Store, path: &str, body: Value) -> Value {
    let mut response = db.api(path, &body);
    assert_eq!(response["code"], 0, "{path} {response}");
    response["data"].take()
}
fn fail(db: &Store, path: &str, body: Value) {
    let response = db.api(path, &body);
    assert_ne!(response["code"], 0, "{path} {response}");
    assert!(!response.to_string().contains("/home/"));
}

#[test]
fn heading_previews_preserve_undo_and_never_commit() {
    let db = fixture(json!({}));
    let row = db.list(None, false, "目标", 0).unwrap()[0].id;
    let history = db.history(row).unwrap().len();
    let before = ok(&db, DOM, json!({"id":A,"removeFoldAttr":false}));
    let html = before.as_str().unwrap();
    assert!(html.contains("隐藏内容") && !html.contains("末节"));
    assert_eq!(html.matches("parent-heading").count(), 2);
    assert!(
        !ok(&db, DOM, json!({"id":A}))
            .as_str()
            .unwrap()
            .contains("fold=")
    );
    let batch = ok(
        &db,
        LEVEL,
        json!({"id":DOC,"source":1,"target":5,"withSubheadings":true}),
    );
    assert_eq!(batch["counts"], json!([2, 0, 0, 1, 0, 0]));
    assert_eq!(batch["withSubheadingCounts"], json!([3, 0, 0, 1, 0, 0]));
    let tx = &batch["transaction"];
    assert!(
        tx["doOperations"][1]["data"]
            .as_str()
            .unwrap()
            .contains("data-subtype=\"h6\"")
    );
    assert_eq!(
        tx["undoOperations"][1]["context"]["headingBatchRootID"],
        DOC
    );
    let tx = ok(
        &db,
        "/api/block/getHeadingLevelTransaction",
        json!({"ids":[A,A,L],"level":2}),
    );
    assert_eq!(tx["doOperations"][0]["action"], "unfoldHeading");
    assert_eq!(tx["undoOperations"][3]["action"], "foldHeading");
    let delete = ok(
        &db,
        "/api/block/getHeadingDeleteTransaction",
        json!({"id":A}),
    );
    assert_eq!(delete["undoOperations"][2]["previousID"], B);
    assert_eq!(
        delete["undoOperations"][2]["context"]["ignoreProcess"],
        "true"
    );
    let insert = ok(
        &db,
        "/api/block/getHeadingInsertTransaction",
        json!({"id":A}),
    );
    let key = insert["doOperations"][0]["id"].as_str().unwrap();
    assert_ne!(key, A);
    assert_eq!(insert["undoOperations"][0]["id"], key);
    assert_eq!(
        ok(&db, "/api/block/checkBlockExist", json!({"id":key})),
        false
    );
    assert_eq!(ok(&db, DOM, json!({"id":A,"removeFoldAttr":false})), before);
    assert_eq!(db.history(row).unwrap().len(), history);
    assert_eq!(db.get(row).unwrap().revision, 1);
}

#[test]
fn tree_reference_checks_see_closed_trashed_and_reopened_books() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path().join("data");
    seed(
        &dir,
        json!({"refCreateSaveBox":OTHER,"refCreateSavePath":"计划"}),
    );
    let path = tmp.path().join("test.db");
    let mut writer = Store::open(&path).unwrap();
    writer.import_workspace(&dir).unwrap();
    let db = Store::read_only(&path).unwrap();
    let books = writer.book_catalog().unwrap();
    let other = books
        .books
        .iter()
        .find(|b| b.folder.as_deref() == Some(OTHER))
        .unwrap()
        .id;
    let note = writer.list(Some(other), false, "", 0).unwrap()[0].id;
    let visible = |visible: bool| {
        for body in [
            json!({"ids":[P]}),
            json!({"ids":[DOC]}),
            json!({"scope":"documents","paths":[format!("/{DOC}.sy")]}),
            json!({"scope":"notebook","notebook":BOX}),
        ] {
            assert_eq!(ok(&db, CHECK, body), visible);
        }
        let refs = ok(&db, FILE_REFS, json!({"id":ANN}));
        assert_eq!(
            refs["refDefs"].as_array().unwrap().len(),
            usize::from(visible)
        );
    };
    visible(true);
    assert_eq!(ok(&db, CHECK, json!({"ids":[P,REF]})), false);
    assert_eq!(ok(&db, CHECK, json!({"ids":[A]})), false);
    let target = json!({"notebook":BOX,"purpose":"reference"});
    assert_eq!(ok(&db, TARGET, target.clone())["target"]["path"], "/计划");
    writer
        .change_book(other, &books.stamp, Change::Close)
        .unwrap();
    visible(false);
    fail(&db, TARGET, target.clone());
    fail(&db, LEVEL, json!({"id":SOURCE}));
    fail(
        &db,
        "/api/filetree/getShorthandSavePath",
        json!({"notebook":OTHER}),
    );
    writer
        .change_book(other, &writer.book_catalog().unwrap().stamp, Change::Open)
        .unwrap();
    visible(true);
    writer.trash(note, 1, true).unwrap();
    visible(false);
    writer
        .trash(note, writer.get(note).unwrap().revision, false)
        .unwrap();
    visible(true);
    assert_eq!(ok(&db, TARGET, target)["target"]["notebook"], OTHER);
}

#[test]
fn structured_plan_uses_literal_titles_and_never_creates_ancestors() {
    let db = fixture(
        json!({"docCreateTarget":{"version":2,"notebook":BOX,"anchor":{"kind":"notebookRoot"},"up":0,
        "parents":["目标","2026/日报"],"title":"草稿","onMissingParent":"create"}}),
    );
    let mut body = json!({"notebook":BOX,"purpose":"document"});
    let response = ok(&db, TARGET, body.clone());
    let revision = &response["revision"];
    body["id"] = NEW.into();
    body["targetRevision"] = revision.clone();
    let plan = ok(&db, PLAN, body.clone());
    let steps = plan["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0]["title"]["text"], "2026/日报");
    assert_eq!(steps[0]["parentID"], DOC);
    assert_eq!(steps[1]["parentID"], steps[0]["id"]);
    assert_eq!(steps[1]["expectedTarget"]["revision"], *revision);
    assert!(steps[1].get("expectedParentRevision").is_none());
    assert_eq!(db.list(None, false, "", 0).unwrap().len(), 2);
    body["targetRevision"] = "stale".into();
    fail(&db, PLAN, body.clone());
    body["targetRevision"] = revision.clone();
    body["id"] = A.into();
    fail(&db, PLAN, body.clone());
    body["id"] = NEW.into();
    body["contextID"] = DOC.into();
    body["placement"] = "child".into();
    let step = &ok(&db, PLAN, body)["steps"][0];
    assert_eq!(step["parentID"], DOC);
    assert!(step.get("expectedTarget").is_none());
}

#[test]
fn logical_plans_reject_untrusted_paths_scripts_and_ambiguous_names() {
    for config in [
        json!({"docCreateTemplatePath":"/home/private/notes.md"}),
        json!({"docCreateSavePath":"../other"}),
        json!({"docCreateSavePath":"{{querySQL \"SELECT 1\"}}"}),
        json!({"docCreateSavePath":"https://example.invalid"}),
    ] {
        let db = fixture(config);
        fail(
            &db,
            PLAN,
            json!({"notebook":BOX,"purpose":"document","id":NEW}),
        );
    }
    let tmp = tempdir().unwrap();
    seed(tmp.path(), json!({"refCreateSavePath":"目标/新文档"}));
    let old = tmp.path().join(BOX).join(format!("{DOC}.sy"));
    let duplicate = "20261027110600-doc0004";
    fs::write(old.with_file_name(format!("{duplicate}.sy")),json!({"Type":"NodeDocument","ID":duplicate,"Spec":"2","Properties":{"title":"目标"},"Children":[]} ).to_string()).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(tmp.path()).unwrap();
    fail(
        &db,
        PLAN,
        json!({"notebook":BOX,"purpose":"reference","id":NEW}),
    );
}
#[test]
fn scoped_errors_and_unsafe_dom_do_not_fall_back_to_other_content() {
    let db = fixture(json!({}));
    fail(&db, LEVEL, json!({"notebook":OTHER,"id":DOC}));
    fail(&db, CHECK, json!({"notebook":OTHER,"ids":[P]}));
    fail(
        &db,
        CHECK,
        json!({"scope":"documents","paths":["../../bad.sy"]}),
    );
    fail(&db, CHECK, json!({"ids":vec![P;501]}));
    fail(
        &db,
        PLAN,
        json!({"notebook":OTHER,"contextID":DOC,"id":NEW,"purpose":"reference"}),
    );
    fail(
        &db,
        "/api/block/getDOMText",
        json!({"dom":"<script>alert(1)</script>"}),
    );
    assert_eq!(
        ok(&db, FILE_REFS, json!({"notebook":BOX,"id":ANN})),
        json!({"refDefs":[]})
    );
    let valid = ok(&db, DOM, json!({"id":A}));
    assert_eq!(
        ok(&db, "/api/block/getDOMText", json!({"dom":valid})),
        "小节"
    );
}
