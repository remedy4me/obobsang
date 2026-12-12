use obobsang::{Store, block_dom};
use serde_json::{Value, json};

const UPDATE: &str = "/api/block/updateBlock";
const INSERT: &str = "/api/block/insertBlock";
const APPEND: &str = "/api/block/appendBlock";
const PREPEND: &str = "/api/block/prependBlock";
const DOC: &str = "20261212123456-wrt0000";
const A: &str = "20261212123456-wrt0001";
const B: &str = "20261212123456-wrt0002";
const C: &str = "20261212123456-wrt0003";
const QUOTE: &str = "20261212123456-wrt0004";
const SUB: &str = "20261212123456-wrt0005";

fn paragraph(id: &str, s: &str) -> Value {
    json!({"ID":id,"Type":"NodeParagraph","Properties":{"id":id,"updated":"20261212123456"},"Children":[{"Type":"NodeText","Data":s}]})
}
fn fixture() -> Value {
    json!({"Type":"NodeDocument","Spec":"5","ID":DOC,"Properties":{"id":DOC,"title":"根"},"Children":[paragraph(A,"甲"),
        {"Type":"NodeBlockquote","ID":QUOTE,"Properties":{"id":QUOTE},"Children":[
            {"Type":"NodeBlockquoteMarker","Data":">","future":12},paragraph(SUB,"内嵌")]},
        paragraph(B,"乙")]})
}
fn setup(doc: Value) -> Store {
    let mut db = Store::open(":memory:").unwrap();
    db.import(1, vec![doc.to_string()]).unwrap();
    db
}
fn write(db: &Store, path: &str, b: Value) -> Value {
    assert_ne!(db.api(path, &b)["code"], 0);
    let result = db.write_api(path, &b);
    assert_eq!(result["code"], 0, "{path} {b} -> {result}");
    let tx = &result["data"][0];
    assert_eq!(tx["timestamp"], 0);
    assert!(tx["undoOperations"].is_null());
    assert_eq!(tx["doOperations"].as_array().unwrap().len(), 1);
    let op = &tx["doOperations"][0];
    assert_eq!(
        op["action"],
        if path == UPDATE { "update" } else { "insert" }
    );
    let forest = block_dom::parse(op["data"].as_str().unwrap()).unwrap();
    assert_eq!(forest[0]["ID"], op["id"]);
    op.clone()
}
fn reject(db: &Store, path: &str, b: Value) {
    let before = db.get(1).unwrap();
    let r = db.write_api(path, &b);
    assert_eq!(r["code"], -1, "unexpected success {path} {b}: {r}");
    assert!(r["data"].is_null());
    assert_eq!(db.get(1).unwrap().revision, before.revision);
}
fn dom(db: &Store, id: &str) -> String {
    let response = db.api("/api/block/getBlockDOM", &json!({"id":id}));
    response["data"]["dom"]
        .as_str()
        .unwrap_or_else(|| panic!("{response}"))
        .to_owned()
}
fn md(id: &str, s: &str) -> Value {
    json!({"id":id,"dataType":"markdown","data":s})
}

#[test]
fn sibling_order_forest_nested_positions_and_history() {
    let db = setup(fixture());
    let original = db.original(1).unwrap();
    let first = write(
        &db,
        PREPEND,
        json!({"parentID":DOC,"dataType":"markdown","data":"前言","ifRevision":1}),
    );
    assert_eq!(first["previousID"], "");
    let op = write(
        &db,
        INSERT,
        json!({"parentID":DOC,"nextID":A,"previousID":first["id"],"dataType":"markdown","data":"## 标题\n\n新段"}),
    );
    assert_eq!(op["parentID"], DOC);
    assert_eq!(op["previousID"], first["id"]);
    assert_eq!(op["nextID"], A);
    let tree = db.document(1, 3).unwrap();
    assert_eq!(tree["Children"][1]["ID"], op["id"]);
    assert_eq!(tree["Children"][2]["Children"][0]["Data"], "新段");
    assert_eq!(tree["Children"][3]["ID"], A);
    write(
        &db,
        INSERT,
        json!({"parentID":QUOTE,"previousID":null,"dataType":"markdown","data":"引述首段"}),
    );
    let tail = write(
        &db,
        APPEND,
        json!({"parentID":QUOTE,"dataType":"markdown","data":"引述末段"}),
    );
    assert_eq!(tail["previousID"], SUB);
    write(&db, UPDATE, md(SUB, "内嵌已改"));
    let quote = &db.document(1, 6).unwrap()["Children"][4];
    assert_eq!(quote["Children"][0]["future"], 12);
    assert_eq!(quote["Children"][1]["Children"][0]["Data"], "引述首段");
    assert_eq!(quote["Children"][2]["ID"], SUB);
    assert_eq!(quote["Children"][2]["Children"][0]["Data"], "内嵌已改");
    assert!(quote["Properties"]["updated"].is_string());
    assert_eq!(quote["Children"][3]["ID"], tail["id"]);
    assert_eq!(db.history(1).unwrap().len(), 5);
    assert_eq!(db.original(1).unwrap(), original);
    assert_eq!(db.restore(1, 6, 1).unwrap(), 7);
    assert_eq!(
        db.document(1, 7).unwrap()["Children"],
        fixture()["Children"]
    );
    assert_eq!(
        db.api("/api/block/getBlockDOM", &json!({"id":tail["id"]}))["code"],
        -1
    );
}

#[test]
fn markdown_type_lock_opaque_content_and_native_links() {
    let db = setup(fixture());
    reject(
        &db,
        UPDATE,
        json!({"id":A,"dataType":"markdown","data":"# 标题","lockType":true}),
    );
    let op = write(
        &db,
        UPDATE,
        json!({"id":format!(" {A} "),"dataType":" markdown ","data":"# 标题","lockType":null}),
    );
    assert_eq!(op["id"], A);
    assert_eq!(op["parentID"], "");
    assert!(dom(&db, A).contains("data-subtype=\"h1\""));
    write(
        &db,
        UPDATE,
        md(
            A,
            &format!("**粗体** (({B} \"静态\")) (({SUB} '动态')) [{B}](siyuan://blocks/{B})"),
        ),
    );
    let html = dom(&db, A);
    assert!(html.contains("NodeParagraph"));
    assert!(html.contains("data-subtype=\"s\"") && html.contains("data-subtype=\"d\""));
    assert!(html.contains("data-href=\"siyuan://blocks/"));
    write(&db, UPDATE, md(A, "`#不解析#` 和 $x < y$"));
    assert!(!dom(&db, A).contains("data-type=\"tag\""));
    let code = write(
        &db,
        APPEND,
        json!({"parentID":DOC,"dataType":"markdown","data":"```rust\n#示例#\n<script>\n```"}),
    );
    let payload = code["data"].as_str().unwrap();
    assert!(payload.contains("&lt;script&gt;") && !payload.contains("data-type=\"tag\""));
    write(&db, UPDATE, md(A, ""));
    assert!(!dom(&db, A).contains("不解析"));
}
#[test]
fn tag_dates_are_generated_preserved_removed_and_protected() {
    let db = setup(fixture());
    let dates = || {
        let result = db.api("/api/attr/getBlockAttrs", &json!({"id":A}));
        let raw = result["data"]["custom-sy-tag-created"]
            .as_str()
            .unwrap_or("{}");
        serde_json::from_str::<Value>(raw).unwrap()
    };
    write(&db, UPDATE, md(A, "#旧标签# #重复# #重复#"));
    let first = dates();
    assert_eq!(first.as_object().unwrap().len(), 2);
    let stamp = first["旧标签"].as_i64().unwrap();
    assert!(stamp > 1_000_000_000_000);
    let html = dom(&db, A);
    reject(
        &db,
        UPDATE,
        json!({"id":A,"dataType":"dom","data":html.replace(&stamp.to_string(),"10")}),
    );
    reject(
        &db,
        APPEND,
        json!({"parentID":DOC,"dataType":"dom","data":html.replace(A,C)}),
    );
    write(&db, UPDATE, md(A, "#旧标签# #新标签#"));
    assert_eq!(dates()["旧标签"], stamp);
    assert!(dates()["新标签"].is_i64());
    assert!(dates()["重复"].is_null());
    write(&db, UPDATE, md(A, "正文"));
    assert_eq!(dates(), json!({}));
    assert!(!dom(&db, A).contains("custom-sy-tag-created"));
}

#[test]
fn strict_dom_edit_preserves_extension_data_and_block_identity() {
    let mut tree = fixture();
    tree["Children"][0]["Properties"]["custom-value"] = json!("旧属性");
    tree["Children"][0]["future"] = json!({"x":42});
    let db = setup(tree);
    reject(&db, UPDATE, md(A, "不丢失属性"));
    let old = dom(&db, A);
    reject(
        &db,
        UPDATE,
        json!({"id":A,"dataType":"dom","data":old.replace(A,B)}),
    );
    reject(
        &db,
        UPDATE,
        json!({"id":A,"dataType":"dom","data":old.replace("旧属性","篡改")}),
    );
    write(
        &db,
        UPDATE,
        json!({"id":A,"dataType":"dom","data":old.replace("甲","甲改")}),
    );
    assert_eq!(db.document(1, 2).unwrap()["Children"][0]["future"]["x"], 42);
    let quote = dom(&db, QUOTE);
    reject(
        &db,
        UPDATE,
        json!({"id":QUOTE,"dataType":"dom","data":quote.replace(SUB,C)}),
    );
    write(
        &db,
        UPDATE,
        json!({"id":QUOTE,"dataType":"dom","data":quote.replace("内嵌","更新引述")}),
    );
    assert!(dom(&db, SUB).contains("更新引述"));
    let fresh = block_dom::render(&paragraph(C, "新")).unwrap();
    reject(
        &db,
        APPEND,
        json!({"parentID":DOC,"dataType":"dom","data":format!("{fresh}{old}")}),
    );
    assert_eq!(
        db.api("/api/block/checkBlockExist", &json!({"id":C}))["data"],
        false
    );
    write(
        &db,
        APPEND,
        json!({"parentID":DOC,"dataType":"dom","data":fresh}),
    );
    assert_eq!(db.get(1).unwrap().revision, 4);
}

#[test]
fn malformed_unsupported_and_ambiguous_requests_never_partially_write() {
    let db = setup(fixture());
    let before = db.document(1, 1).unwrap();
    for bad in [
        json!({"id":A,"dataType":"markdown","data":"不写","ifRevision":2}),
        json!({"id":A,"dataType":"markdown","data":"不写","extra":false}),
        json!({"id":A,"dataType":"markdown","data":"不写","lockType":1}),
        json!({"id":A,"dataType":"html","data":"x"}),
        md(DOC, "不允许整篇覆盖"),
        md(A, "第一段\n\n第二段"),
        md(QUOTE, "目标为容器"),
        md(A, "图片 ![a](assets/img.png)"),
        md(A, "<script>bad</script>"),
        md(A, "{{query}}"),
        md(A, "[链接](javascript:bad)"),
        md(A, "[链接](../bad)"),
        md(A, "[链接](file:///tmp/foo)"),
        md(A, "A\n{: id=\"xxx\"}"),
        md(A, "\0"),
        md(A, "((bad))"),
        md(A, "[[引用]]"),
    ] {
        reject(&db, UPDATE, bad)
    }
    for address in [
        json!({}),
        json!({"previousID":DOC}),
        json!({"nextID":B,"previousID":A}),
        json!({"parentID":DOC,"nextID":SUB}),
        json!({"parentID":A}),
        json!({"parentID":DOC,"previousID":B,"nextID":A}),
    ] {
        let mut b = address;
        b["dataType"] = json!("markdown");
        b["data"] = json!("无效");
        reject(&db, INSERT, b)
    }
    assert_eq!(db.document(1, 1).unwrap(), before);
    assert!(db.history(1).unwrap().is_empty());
    db.trash(1, 1, true).unwrap();
    reject(&db, UPDATE, md(A, "回收站"));
}

#[test]
fn duplicate_ids_cannot_retarget_another_note_or_nested_block() {
    let mut tree = fixture();
    tree["Children"][2]["ID"] = json!(SUB);
    let db = setup(tree);
    reject(&db, UPDATE, md(SUB, "重复"));
    let mut db = setup(fixture());
    let other = json!({"Type":"NodeDocument","Spec":"5","ID":C,"Properties":{"title":"另一个"},"Children":[paragraph(B,"重复")]});
    db.import(1, vec![other.to_string()]).unwrap();
    db.trash(2, 1, true).unwrap();
    reject(&db, UPDATE, md(B, "冲突"));
    reject(
        &db,
        INSERT,
        json!({"previousID":B,"dataType":"markdown","data":"冲突"}),
    );
    let inserted = block_dom::render(&paragraph(C, "重用已删除的 ID")).unwrap();
    reject(
        &db,
        APPEND,
        json!({"parentID":DOC,"dataType":"dom","data":inserted}),
    );
}

#[test]
fn list_insertion_keeps_markers_and_rejects_malformed_paths() {
    let db = setup(fixture());
    let op = write(
        &db,
        APPEND,
        json!({"parentID":DOC,"dataType":"markdown","data":"- [ ] 待办"}),
    );
    let list = block_dom::parse(op["data"].as_str().unwrap()).unwrap();
    let item = &list[0]["Children"][0];
    let first = &item["Children"][1]["ID"];
    let added = write(
        &db,
        PREPEND,
        json!({"parentID":item["ID"],"dataType":"markdown","data":"首段"}),
    );
    write(&db, UPDATE, md(first.as_str().unwrap(), "待办内容"));
    let root = db.document(1, 4).unwrap();
    let list_item = &root["Children"][3]["Children"][0];
    assert_eq!(list_item["Children"][0]["Type"], "NodeTaskListItemMarker");
    assert_eq!(list_item["Children"][1]["ID"], added["id"]);
    assert_eq!(list_item["Children"][2]["Children"][0]["Data"], "待办内容");
    let mut broken = root;
    broken["Children"][3]["Children"][0]["ListData"]["Typ"] = json!(1);
    let malformed = setup(broken);
    reject(&malformed, UPDATE, md(first.as_str().unwrap(), "冲突"));
    reject(
        &malformed,
        PREPEND,
        json!({"parentID":item["ID"],"dataType":"markdown","data":"不写"}),
    );
}
