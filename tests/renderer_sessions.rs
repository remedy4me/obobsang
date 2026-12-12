use obobsang::{Store, api::renderer::Editors, block_dom};
use serde_json::{Value, json};

const DOC: &str = "20261020123000-d005000";
const ID: &str = "20261020123000-a005000";

fn paragraph(text: &str) -> Value {
    json!({"ID":ID,"Type":"NodeParagraph","Properties":{"id":ID,"updated":"20261020123000"},
        "Children":[{"Type":"NodeText","Data":text}]})
}
fn fixture() -> (Store, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let data = json!({"ID":DOC,"Type":"NodeDocument","Spec":"2","Properties":{"id":DOC,"title":"工作记录"},"Children":[paragraph("起点")]});
    let row = db.import(1, vec![data.to_string()]).unwrap()[0];
    (db, row)
}
fn read(session: &str) -> Value {
    json!({"id":DOC,"includeDocInfo":true,"obobsangSession":session})
}
fn edit(session: &str, text: &str) -> Value {
    let dom = |text: &str| block_dom::render(&paragraph(text)).unwrap();
    json!({"app":"test","session":session,"reqId":1744201752314_i64,"transactions":[{
        "doOperations":[{"action":"update","id":ID,"data":dom(text)}],
        "undoOperations":[{"action":"update","id":ID,"data":dom("起点")}]
    }]})
}
#[test]
fn preview_and_newer_session_do_not_authorize_stale_writes() {
    let (db, row) = fixture();
    let mut editors = Editors::default();
    assert!(editors.apply(&db, &edit("A", "no")).is_err());
    editors.open(&db, &read("A")).unwrap();
    editors.open(&db, &read("B")).unwrap();
    assert_eq!(editors.apply(&db, &edit("A", "已保存")).unwrap()["code"], 0);
    assert_eq!(db.api("/api/filetree/getDoc", &json!({"id":ID}))["code"], 0);
    assert!(editors.open(&db, &read("B")).is_err());
    assert!(editors.apply(&db, &edit("B", "过时")).is_err());
    assert!(db.get(row).unwrap().body.contains("已保存"));
    editors.close("A");
    assert!(editors.apply(&db, &edit("A", "关闭")).is_err());
}
#[test]
fn undo_redo_moves_only_the_owner_revision() {
    let (db, row) = fixture();
    let mut editors = Editors::default();
    editors.open(&db, &read("A")).unwrap();
    editors.apply(&db, &edit("A", "修改")).unwrap();
    let body = json!({"rootID":DOC,"app":"test","session":"A"});
    let result = editors
        .history(&db, "/api/transactions/undoState", &json!({"rootID":DOC}))
        .unwrap();
    assert_eq!(result["data"]["canUndo"], true);
    editors
        .history(&db, "/api/transactions/undo", &body)
        .unwrap();
    assert!(db.get(row).unwrap().body.contains("起点"));
    editors
        .history(&db, "/api/transactions/redo", &body)
        .unwrap();
    assert!(db.get(row).unwrap().body.contains("修改"));
    assert!(editors.apply(&db, &edit("A", "继续")).is_ok());
    assert!(db.get(row).unwrap().body.contains("继续"));
}
#[test]
fn public_read_routes_do_not_gain_ipc_writes() {
    let (db, row) = fixture();
    let rev = db.get(row).unwrap().revision;
    for path in [
        "/api/transactions",
        "/api/transactions/undo",
        "/api/system/setUILayout",
        "/api/filetree/createDocByParent",
    ] {
        assert_ne!(db.api(path, &edit("test", "被拒绝"))["code"], 0)
    }
    assert_eq!(rev, db.get(row).unwrap().revision);
}
