use obobsang::{Store, block_dom};
use serde_json::{Value, json};

const DOC: &str = "20261020123000-d005000";
const A: &str = "20261020123000-a005000";
const B: &str = "20261020123000-p005000";
const C: &str = "20261212123000-new0001";
fn paragraph(key: &str, text: &str) -> Value {
    json!({"Type":"NodeParagraph","ID":key,"Properties":{"id":key,"updated":"20261020123000"},"Children":[{"Type":"NodeText","Data":text}]})
}
fn sample() -> Value {
    json!({"ID":DOC,"Type":"NodeDocument","Spec":"2","Properties":{"id":DOC,"title":"项目笔记 005000"},"Children":[paragraph(A,"工作记录 5000 第 1 段。"),paragraph(B,"后续段落")]})
}
fn open(doc: &Value) -> (Store, i64, i64) {
    let mut store = Store::open(":memory:").unwrap();
    let row = store.import(1, vec![doc.to_string()]).unwrap()[0];
    let rev = store.get(row).unwrap().revision;
    (store, row, rev)
}
fn batch(operations: Value) -> Value {
    json!({"reqId":1721192242354i64,"app":"test","session":"window","transactions":[{"doOperations":operations}]})
}
fn dom(key: &str, text: &str) -> String {
    block_dom::render(&paragraph(key, text)).unwrap()
}
fn update(key: &str, text: &str) -> Value {
    json!({"action":"update","id":key,"data":dom(key,text)})
}
#[test]
fn protyle_update_preserves_attributes_and_extensions_and_roundtrips() {
    let mut doc = sample();
    doc["Children"][0]["future"] = json!({"metadata":true});
    doc["Children"][0]["Properties"]["custom-a"] = json!("属性");
    let (db, id, rev) = open(&doc);
    let html = block_dom::render(&doc["Children"][0]).unwrap();
    let typed = html
        .replace("工作记录 5000 第 1 段。", "新的 &amp; 输入")
        .replace("class=\"p\"", "class=\"p\" data-editing=\"true\"");
    let mut body = batch(json!([{"id":A,"action":"update","data":typed}]));
    body["transactions"][0]["undoOperations"] = json!([{"action":"update","id":A,"data":html.replace("工作记录 5000","工作记录 5000<wbr>")}]);
    let (result, next) = db.renderer_transactions_for(id, &body, rev).unwrap();
    assert_eq!(next, rev + 1);
    assert_eq!(result["data"][0]["timestamp"], 1721192242354i64);
    assert_eq!(result["data"][0]["doOperations"][0]["data"], typed);
    assert_eq!(result["data"][0]["doOperations"][0]["rootID"], "");
    assert!(
        result["data"][0]["undoOperations"][0]["data"]
            .as_str()
            .unwrap()
            .contains("<wbr>")
    );
    let read = db.document(id, next).unwrap();
    assert_eq!(read["Children"][0]["future"], json!({"metadata":true}));
    assert_eq!(read["Children"][0]["Properties"]["custom-a"], "属性");
    assert_eq!(read["Children"][0]["Children"][0]["Data"], "新的 & 输入");
    assert!(db.get(id).unwrap().body.contains("新的 & 输入"));
    assert!(db.renderer_transactions(&body, rev).is_err());
    assert!(db.renderer_transactions_for(id + 1, &body, next).is_err());
    let undo = batch(result["data"][0]["undoOperations"].clone());
    db.renderer_transactions(&undo, next).unwrap();
    assert_eq!(db.document(id, next + 1).unwrap(), {
        let mut d = doc;
        let n = db.document(id, next + 1).unwrap();
        d["Properties"]["updated"] = n["Properties"]["updated"].clone();
        d["Children"][0]["Properties"]["updated"] =
            n["Children"][0]["Properties"]["updated"].clone();
        d
    });
}
#[test]
fn split_one_revision_and_undo() {
    let (db, id, rev) = open(&sample());
    let html = dom(C, "右")
        .replace(" updated=\"20261020123000\"", "")
        .replace(">右<", "><wbr>右<");
    let split =
        batch(json!([update(A,"左"),{"action":"insert","id":C,"previousID":A,"data":html}]));
    let (_, next) = db.renderer_transactions_for(id, &split, rev).unwrap();
    assert_eq!(next, rev + 1);
    let root = db.document(id, next).unwrap();
    assert_eq!(root["Children"][1]["ID"], C);
    assert_eq!(root["Children"][1]["Children"][0]["Data"], "右");
    assert_eq!(root["Children"][2]["ID"], B);
    let undo = batch(json!([{"action":"delete","id":C},update(A,"左右")]));
    db.renderer_transactions_for(id, &undo, next).unwrap();
    assert_eq!(db.document(id, next + 1).unwrap()["Children"][1]["ID"], B);
}

#[test]
#[ignore = "run python3 -B tests/renderer_transactions_native.py"]
fn native_replay() {
    let trace: Value = serde_json::from_slice(
        &std::fs::read(std::env::var_os("OBOBSANG_PROTYLE_TRACE").unwrap()).unwrap(),
    )
    .unwrap();
    let (db, id, mut rev) = open(&trace["doc"]);
    for (index, case) in trace["cases"].as_array().unwrap().iter().enumerate() {
        let (reply, next) = if let Some(path) = case["path"].as_str() {
            db.renderer_history_for(id, path, &case["body"], rev)
        } else {
            db.renderer_transactions_for(id, &case["body"], rev)
        }
        .unwrap_or_else(|err| panic!("case {index}: {err:?}"));
        if let Some(title) = case.get("title") {
            assert_eq!(db.get(id).unwrap().title, title["text"]);
            assert_eq!(
                db.document(id, next).unwrap()["DocumentTitle"],
                title["source"]
            );
        }
        if let Some(expected) = case.get("response") {
            assert_eq!(&reply, expected, "reply {index}");
        } else {
            assert_eq!(reply["code"], 0);
        }
        let doc = db.document(id, next).unwrap();
        if let Some(state) = case.get("state") {
            assert_eq!(reply["data"]["canUndo"], state[0]);
            assert_eq!(reply["data"]["canRedo"], state[1]);
        }
        if let Some(plain) = case["plain"].as_str() {
            assert_eq!(db.get(id).unwrap().title, plain);
        }
        if let Some(deleted) = case["deleted"].as_array() {
            for key in deleted {
                assert!(
                    !doc["Children"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|n| n["ID"] == *key)
                );
            }
        }
        assert_ne!(reply["data"]["failed"], true);
        for (key, dom) in case["dom"].as_object().unwrap() {
            let node = doc["Children"]
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n["ID"] == *key)
                .unwrap();
            assert_eq!(
                block_dom::render(node).unwrap(),
                dom.as_str().unwrap(),
                "readback {index} {key}"
            );
        }
        rev = next;
    }
}

fn history(db: &Store, row: i64, rev: i64, action: &str) -> (Value, i64) {
    let (r, next) = db
        .renderer_history_for(
            row,
            &format!("/api/transactions/{action}"),
            &json!({"rootID":DOC}),
            rev,
        )
        .unwrap();
    assert_eq!(r["code"], 0);
    (r["data"].clone(), next)
}

fn typing(from: &str, to: &str) -> Value {
    let mut body = batch(json!([update(A, to)]));
    body["transactions"][0]["undoOperations"] = json!([update(A, from)]);
    body
}

#[test]
fn rejects_unknown_properties_metadata_loss_wrong_targets_and_mixed_batches() {
    let mut source = sample();
    source["Children"][1]["Properties"]["custom-important"] = json!("勿删");
    source["Children"][1]["extra"] = json!(123);
    let (mut db, row, rev) = open(&source);
    let other = json!({"ID":"20261020123000-doc0002","Type":"NodeDocument","Spec":"2","Properties":{"title":"第二篇"},"Children":[paragraph(C,"另一篇")]});
    let second = db.import(1, vec![other.to_string()]).unwrap()[0];
    let good = update(A, "修改一");
    let unsupported = vec![
        json!({"id":B,"action":"delete"}),
        update(B, "丢属性"),
        update(C, "越界"),
        json!({"action":"update","id":A,"data":dom(B,"ID 不符")}),
        json!({"action":"update","id":A,"data":dom(A,"异常").replace("异常","<span onclick=\"alert(1)\">异常</span>")}),
        json!({"action":"update","id":A,"data":dom(A,"异常").replace("异常","<img src=\"remote\">")}),
        json!({"action":"update","id":A,"data":dom(A,"异常"),"unknown":1}),
        json!({"action":"move","id":A}),
        json!({"action":"insert","id":C,"previousID":A,"data":dom(C,"重用已有 ID")}),
    ];
    for bad in unsupported {
        let request = batch(json!([good, bad]));
        assert!(
            db.renderer_transactions_for(row, &request, rev).is_err(),
            "{request}"
        );
    }
    let mut nested = batch(json!([good]));
    nested["transactions"][0]["undoOperations"] = json!([update(C, "别的文档")]);
    assert!(db.renderer_transactions_for(row, &nested, rev).is_err());
    assert!(db.history(row).unwrap().is_empty());
    assert_eq!(db.document(row, rev).unwrap(), source);
    assert_eq!(db.document(second, rev).unwrap(), other);
    let request = batch(json!([good]));
    assert_ne!(db.write_api("/api/transactions", &request)["code"], 0);
    assert_ne!(db.api("/api/transactions", &request)["code"], 0);
    db.trash(row, rev, true).unwrap();
    assert!(
        db.renderer_transactions_for(row, &request, db.get(row).unwrap().revision)
            .is_err()
    );
}

#[test]
fn undo_redo_uses_saved_revisions_and_forgets_the_abandoned_branch() {
    let source = sample();
    let (db, row, mut rev) = open(&source);
    let mut from = "工作记录 5000 第 1 段。";
    for next in ["h", "he", "hel", "hell", "hello"] {
        rev = db
            .renderer_transactions_for(row, &typing(from, next), rev)
            .unwrap()
            .1;
        from = next;
    }
    assert_eq!(history(&db, row, rev - 1, "undo").0["failed"], true);
    assert!(
        db.renderer_history_for(row, "/api/transactions/undo", &json!({"rootID":A}), rev)
            .is_err()
    );
    let (undo, rev) = history(&db, row, rev, "undo");
    assert_eq!(undo["canRedo"], true);
    assert_eq!(
        db.document(row, rev).unwrap()["Children"][0]["Children"][0]["Data"],
        "hell"
    );
    let (redo, rev) = history(&db, row, rev, "redo");
    assert_eq!(redo["canRedo"], false);
    let (_, rev) = history(&db, row, rev, "undo");
    let (_, rev) = db
        .renderer_transactions_for(row, &typing("hell", "新的分支"), rev)
        .unwrap();
    assert_eq!(history(&db, row, rev, "redo").1, rev);
    let (_, rev) = history(&db, row, rev, "undo");
    assert_eq!(history(&db, row, rev, "undoState").0["canRedo"], true);
    let newer = db.restore(row, rev, 1).unwrap();
    assert_eq!(
        history(&db, row, newer, "undoState").0,
        json!({"canUndo":false,"canRedo":false,"peekMutatedRootIDs":null})
    );
    assert_eq!(db.original(row).unwrap(), source.to_string());
}

#[test]
fn forged_inverse_cannot_write_and_failed_replay_rolls_back() {
    let (db, row, rev) = open(&sample());
    let (_, rev) = db
        .renderer_transactions_for(row, &typing("伪造撤销", "新内容"), rev)
        .unwrap();
    for _ in 0..2 {
        let (failed, same) = history(&db, row, rev, "undo");
        assert_eq!(failed["failed"], true);
        assert_eq!(same, rev);
        assert_eq!(db.get(row).unwrap().revision, rev);
        assert!(db.get(row).unwrap().body.contains("新内容"));
        assert_eq!(db.history(row).unwrap().len(), 1);
    }
    history(&db, row, rev, "clearHistory");
    assert_eq!(history(&db, row, rev, "undoState").0["canUndo"], false);
}

#[test]
fn inserted_block_referenced_since_creation_prevents_undo() {
    let (mut db, row, rev) = open(&sample());
    let mut request =
        batch(json!([{"action":"insert","id":C,"previousID":A,"data":dom(C,"新段落")}]));
    request["transactions"][0]["undoOperations"] = json!([{"action":"delete","id":C}]);
    let (_, rev) = db.renderer_transactions_for(row, &request, rev).unwrap();
    let reference = json!({"ID":"20261020123000-doc0002","Type":"NodeDocument","Spec":"2","Properties":{"title":"第二篇"},"Children":[{"Type":"NodeParagraph","ID":"20261020123000-para002","Children":[{"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":C,"TextMarkBlockRefSubtype":"s","TextMarkTextContent":"目标"}]}]});
    let other = db.import(1, vec![reference.to_string()]).unwrap()[0];
    assert_eq!(history(&db, row, rev, "undo").0["failed"], true);
    assert!(
        db.renderer_transactions_for(
            row,
            &batch(json!([update(A,"一并撤回"),{"action":"delete","id":C}])),
            rev
        )
        .is_err()
    );
    assert_eq!(db.document(row, rev).unwrap()["Children"][1]["ID"], C);
    db.trash(other, db.get(other).unwrap().revision, true)
        .unwrap();
    let (undo, next) = history(&db, row, rev, "undo");
    assert_eq!(undo["isUndo"], true);
    assert_eq!(db.document(row, next).unwrap(), sample());
}

#[test]
fn titles_compare_both_revisions_preserve_body_and_reject_opaque_html() {
    let mut doc = sample();
    doc["Properties"]["title"] = json!("父文档");
    let (db, row, rev) = open(&doc);
    let first = "1:6cf6305ace3d8077cf8946dd99cb9fe8c687eef3d0726e10d2a769ddb0ee57bd";
    let change = |stamp: &str, html: &str| {
        batch(
            json!([{"action":"setDocTitle","id":DOC,"data":{"expectedRevision":stamp,
        "blockDOM":format!(r#"<div data-node-id="{A}" data-type="NodeParagraph" class="p"><div class="protyle-title__input" contenteditable="true">{html}</div></div>"#)}}]),
        )
    };
    for value in [
        "<script>x</script>",
        "<span data-type=\"a\" data-href=\"unknown\">危险</span>",
        "<div>嵌套</div>",
    ] {
        assert!(
            db.renderer_transactions_for(row, &change(first, value), rev)
                .is_err()
        );
    }
    let request = change(
        first,
        r#"<span data-type="strong">新标题</span> &amp; 今天"#,
    );
    let (result, next) = db.renderer_transactions_for(row, &request, rev).unwrap();
    assert_eq!(
        result["data"][0]["doOperations"][0]["retData"],
        "1:fed094c5e48a004db8dec3ef88490001dec63c4036de4905a34199f0283f0fb0"
    );
    assert!(matches!(
        db.renderer_transactions_for(row, &request, next),
        Err(obobsang::Error::Api { code: -409, .. })
    ));
    assert_eq!(db.document(row, next).unwrap()["Children"], doc["Children"]);
    let (_, rev) = history(&db, row, next, "undo");
    assert_eq!(db.document(row, rev).unwrap(), doc);
    let (_, rev) = history(&db, row, rev, "redo");
    assert_eq!(db.get(row).unwrap().revision, rev);
    assert_eq!(db.get(row).unwrap().title, "新标题 & 今天");
}

#[test]
fn nested_update_preserves_container_and_unrelated_opaque_nodes() {
    let mut source = sample();
    source["Children"][0] = json!({"Type":"NodeBlockquote","ID":C,"Properties":{"id":C,"custom-a":"扩展"},"Children":[{"Type":"NodeBlockquoteMarker","Data":">"},source["Children"][0]]});
    source["Children"][1]["Children"][0]["Future"] = json!(42);
    let (db, row, rev) = open(&source);
    assert!(
        db.renderer_transactions_for(row, &batch(json!([update(B, "改写扩展")])), rev)
            .is_err()
    );
    let (_, next) = db
        .renderer_transactions_for(row, &typing("工作记录 5000 第 1 段。", "引用中输入"), rev)
        .unwrap();
    let root = db.document(row, next).unwrap();
    assert_eq!(root["Children"][1], source["Children"][1]);
    assert_eq!(root["Children"][0]["Properties"]["custom-a"], "扩展");
    assert_eq!(
        root["Children"][0]["Children"][1]["Children"][0]["Data"],
        "引用中输入"
    );
    assert_eq!(history(&db, row, next, "undo").0["isUndo"], true);
}

#[test]
fn session_history_is_bounded_and_closed_books_are_inaccessible() {
    use obobsang::book_state::Change;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("renderer.db");
    let mut db = Store::open(&path).unwrap();
    let row = db.import(1, vec![sample().to_string()]).unwrap()[0];
    let mut rev = db.get(row).unwrap().revision;
    let mut before = "工作记录 5000 第 1 段。".to_owned();
    for n in 1..=32 {
        let after = n.to_string();
        rev = db
            .renderer_transactions_for(row, &typing(&before, &after), rev)
            .unwrap()
            .1;
        before = after;
    }
    for _ in 0..15 {
        let (undo, next) = history(&db, row, rev, "undo");
        assert_eq!(undo["isUndo"], true);
        rev = next;
    }
    assert_eq!(history(&db, row, rev, "undoState").0["canUndo"], false);
    assert_eq!(
        db.document(row, rev).unwrap()["Children"][0]["Children"][0]["Data"],
        "17"
    );
    for _ in 0..15 {
        let (redo, next) = history(&db, row, rev, "redo");
        assert_eq!(redo["isUndo"], false);
        rev = next;
    }
    assert_eq!(
        db.document(row, rev).unwrap()["Children"][0]["Children"][0]["Data"],
        "32"
    );
    db.change_book(1, &db.book_catalog().unwrap().stamp, Change::Close)
        .unwrap();
    assert!(
        db.renderer_history_for(
            row,
            "/api/transactions/undoState",
            &json!({"rootID":DOC}),
            rev
        )
        .is_err()
    );
    assert!(
        db.renderer_transactions_for(row, &typing("32", "覆盖"), rev)
            .is_err()
    );
    db.change_book(1, &db.book_catalog().unwrap().stamp, Change::Open)
        .unwrap();
    drop(db);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.get(row).unwrap().revision, rev);
    assert_eq!(
        history(&reopened, row, rev, "undoState").0["canUndo"],
        false
    );
    assert_eq!(reopened.history(row).unwrap().len(), 30);
}

#[test]
fn multiple_queued_dispatches_use_one_atomic_undo_and_keep_order() {
    let (db, row, rev) = open(&sample());
    let mut req = typing("工作记录 5000 第 1 段。", "中");
    req["transactions"]
        .as_array_mut()
        .unwrap()
        .push(typing("中", "中文")["transactions"][0].take());
    let (result, next) = db.renderer_transactions_for(row, &req, rev).unwrap();
    assert_eq!(next, rev + 1);
    assert_eq!(result["data"].as_array().unwrap().len(), 2);
    assert_eq!(
        db.document(row, next).unwrap()["Children"][0]["Children"][0]["Data"],
        "中文"
    );
    let (undo, back) = history(&db, row, next, "undo");
    assert_eq!(undo["doOperations"][0]["data"], dom(A, "中"));
    assert_eq!(undo["canUndo"], false);
    assert_eq!(db.document(row, back).unwrap(), sample());
}

#[test]
fn first_input_in_a_blank_note_preserves_undo_without_saving_the_prompt() {
    let mut source = sample();
    source["Children"] = json!([paragraph(A, "")]);
    let (db, row, rev) = open(&source);
    let marker = "class=\"protyle-wysiwyg--empty\" placeholder=\"写点什么，或按下 ' / ' 查看命令\"";
    let before = dom(A, "")
        .replace("data-node-index=\"1\"", "data-node-index=\"0\"")
        .replace(
            "spellcheck=\"false\">",
            &format!("spellcheck=\"false\" {marker}><wbr>"),
        );
    assert!(block_dom::parse(&before).is_err());
    let mut request = typing("", "w");
    let submit = |html: String| {
        let mut edit = request.clone();
        edit["transactions"][0]["undoOperations"][0]["data"] = html.into();
        db.renderer_transactions_for(row, &edit, rev)
    };
    for html in [
        before.replace("placeholder=", "onfocus="),
        before.replace("placeholder=", "title=\"x\" placeholder="),
        before.replace("protyle-wysiwyg--empty", "other"),
        before.replace("写点什么", "<b>提示</b>"),
    ] {
        assert!(submit(html).is_err());
    }
    let (_, next) = submit(before).unwrap();
    assert_eq!(db.get(row).unwrap().body, "w");
    assert!(
        !db.document(row, next)
            .unwrap()
            .to_string()
            .contains("placeholder")
    );
    let (_, next) = history(&db, row, next, "undo");
    assert_eq!(db.get(row).unwrap().body, "");
    let (_, next) = history(&db, row, next, "redo");
    assert_eq!(db.get(row).unwrap().body, "w");
    request = typing("w", "wo");
    request["transactions"][0]["undoOperations"][0]["data"] = dom(A, "w")
        .replace(
            "spellcheck=\"false\">",
            &format!("spellcheck=\"false\" {marker}>"),
        )
        .into();
    db.renderer_transactions_for(row, &request, next).unwrap();
    assert_eq!(db.get(row).unwrap().body, "wo");
}
