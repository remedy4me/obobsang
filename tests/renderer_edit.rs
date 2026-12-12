use obobsang::{Store, block_dom};
use regex::Regex;
use serde_json::Value;

// The live kernel uses its wall clock for ancestor timestamps and moved
// nodes. Check all other attributes, including IDs, hierarchy and indexes.
fn canonical(s: &str) -> String {
    let times = Regex::new(r#" updated="[0-9]{14}""#).unwrap();
    times.replace_all(s, "").to_string()
}

fn canonical_reply(mut reply: Value) -> Value {
    if let Some(batch) = reply["data"].as_array_mut() {
        for tx in batch {
            for op in tx["doOperations"].as_array_mut().unwrap() {
                if op["action"] == "unfoldHeading"
                    && let Some(s) = op["retData"].as_str()
                {
                    op["retData"] = Value::String(canonical(s));
                }
            }
        }
    }
    reply
}
#[test]
#[ignore = "run python3 -B tests/renderer_edit_native.py"]
fn native_replay() {
    let trace: Value = serde_json::from_slice(
        &std::fs::read(std::env::var_os("OBOBSANG_EDIT_TRACE").unwrap()).unwrap(),
    )
    .unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let row = db.import(1, vec![trace["doc"].to_string()]).unwrap()[0];
    let mut rev = db.get(row).unwrap().revision;
    for (i, c) in trace["cases"].as_array().unwrap().iter().enumerate() {
        let (reply, next) = if let Some(path) = c["path"].as_str() {
            db.renderer_history_for(row, path, &c["body"], rev)
        } else {
            db.renderer_transactions_for(row, &c["body"], rev)
        }
        .unwrap_or_else(|e| panic!("case {i}: {e:?}"));
        if canonical_reply(reply.clone()) != canonical_reply(c["response"].clone()) {
            let left = reply.to_string();
            let right = c["response"].to_string();
            let at = left
                .chars()
                .zip(right.chars())
                .take_while(|(a, b)| a == b)
                .count()
                .saturating_sub(60);
            panic!(
                "reply {i}: {} vs {}",
                left.chars().skip(at).take(350).collect::<String>(),
                right.chars().skip(at).take(350).collect::<String>()
            )
        }
        let doc = db.document(row, next).unwrap();
        let actual = canonical(&block_dom::render(&doc).unwrap());
        let expected = canonical(c["dom"].as_str().unwrap());
        if actual != expected {
            let at = actual
                .chars()
                .zip(expected.chars())
                .take_while(|(a, b)| a == b)
                .count()
                .saturating_sub(60);
            panic!(
                "dom {i}: {} vs {}",
                actual.chars().skip(at).take(350).collect::<String>(),
                expected.chars().skip(at).take(350).collect::<String>()
            )
        }
        rev = next;
    }
}

use serde_json::json;

const DOC: &str = "20261027110100-doc0001";
const A: &str = "20261027110101-para001";
const H: &str = "20261027110102-head001";
const B: &str = "20261027110103-para002";
const H2: &str = "20261027110104-head002";
const L: &str = "20261027110720-list010";
const I: &str = "20261027110721-item010";
const J: &str = "20261027110722-item011";
const P: &str = "20261027110723-leaf010";
const Q: &str = "20261027110724-leaf011";
const N: &str = "20261027110725-list011";
fn block(key: &str, kind: &str, children: Vec<Value>) -> Value {
    json!({"Type":kind,"ID":key,"Properties":{"id":key,"updated":&key[..14]},"Children":children})
}
fn paragraph(key: &str, text: &str) -> Value {
    block(
        key,
        "NodeParagraph",
        vec![json!({"Type":"NodeText","Data":text})],
    )
}
fn heading(key: &str) -> Value {
    let mut v = paragraph(key, "章节");
    v["Type"] = json!("NodeHeading");
    v["HeadingLevel"] = json!(1);
    v
}
fn doc() -> Value {
    let mut d = block(
        DOC,
        "NodeDocument",
        vec![
            paragraph(A, "开头"),
            heading(H),
            paragraph(B, "内容"),
            heading(H2),
            block(
                L,
                "NodeList",
                vec![
                    block(I, "NodeListItem", vec![paragraph(P, "甲")]),
                    block(J, "NodeListItem", vec![paragraph(Q, "乙")]),
                ],
            ),
        ],
    );
    d["Spec"] = json!("2");
    d["Properties"]["title"] = json!("编辑");
    d
}
fn open(d: &Value) -> (Store, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let row = db.import(1, vec![d.to_string()]).unwrap()[0];
    (db, row)
}
fn dispatch(ops: Value, undo: Value) -> Value {
    json!({"reqId":1234,"transactions":[{"doOperations":ops,"undoOperations":undo}]})
}
fn edit(node: &Value) -> Value {
    json!({"action":"update","id":node["ID"],"data":block_dom::render(node).unwrap()})
}
fn history(db: &Store, id: i64, revision: i64, action: &str) -> Value {
    let (result, next) = db
        .renderer_history_for(
            id,
            &format!("/api/transactions/{action}"),
            &json!({"rootID":DOC}),
            revision,
        )
        .unwrap();
    assert_eq!(result["data"]["isUndo"], action == "undo", "{result}");
    assert_eq!(next, revision + 1);
    db.document(id, next).unwrap()
}

#[test]
fn nested_tab_reorders_by_id_and_preserves_opaque_item_fields() {
    let mut source = doc();
    source["Children"][4]["Children"][1]["ListData"] = json!({"Typ":0,"future":88});
    source["Children"][4]["Children"][1]["Children"][0]["future"] = json!({"value":42});
    let (db, row) = open(&source);
    let initial = &source["Children"][4];
    let mut list = initial.clone();
    let child = list["Children"].as_array_mut().unwrap().pop().unwrap();
    list["Children"][0]["Children"]
        .as_array_mut()
        .unwrap()
        .push(block(N, "NodeList", vec![child]));
    let tx = dispatch(json!([edit(&list)]), json!([edit(initial)]));
    let (_, next) = db.renderer_transactions_for(row, &tx, 1).unwrap();
    let nested = db.document(row, next).unwrap();
    let second = &nested["Children"][4]["Children"][0]["Children"][1]["Children"][0];
    assert_eq!(second["ID"], J);
    assert_eq!(second["ListData"]["future"], 88);
    assert_eq!(second["Children"][0]["future"]["value"], 42);
    assert_eq!(history(&db, row, next, "undo"), source);
    assert_eq!(history(&db, row, next + 1, "redo"), nested);
    list["Children"][0]["Children"]
        .as_array_mut()
        .unwrap()
        .pop();
    assert!(
        db.renderer_transactions_for(row, &dispatch(json!([edit(&list)]), Value::Null), next + 2)
            .is_err()
    );
    assert_eq!(db.document(row, next + 2).unwrap(), nested);
}

#[test]
fn folded_drag_captures_children_and_replays_only_the_original_group() {
    let source = doc();
    let (db, row) = open(&source);
    let fold = json!({"action":"foldHeading","id":H});
    let unfold = json!({"action":"unfoldHeading","id":H});
    let (result, next) = db
        .renderer_transactions_for(row, &dispatch(json!([fold]), json!([unfold])), 1)
        .unwrap();
    assert_eq!(result["data"][0]["doOperations"][0]["retData"], json!([B]));
    let before = db.document(row, next).unwrap();
    let drag = dispatch(
        json!([{"action":"move","id":H,"previousID":H2,"parentID":DOC}]),
        json!([{"action":"move","id":H,"nextID":H2,"parentID":DOC}]),
    );
    let (reply, rev) = db.renderer_transactions_for(row, &drag, next).unwrap();
    for field in ["doOperations", "undoOperations"] {
        assert_eq!(reply["data"][0][field][0]["blockIDs"], json!([B]))
    }
    let moved = db.document(row, rev).unwrap();
    assert_eq!(moved["Children"][2]["ID"], H);
    assert_eq!(moved["Children"][3]["ID"], B);
    assert_eq!(history(&db, row, rev, "undo"), before);
    assert_eq!(history(&db, row, rev + 1, "redo"), moved);
    assert_eq!(history(&db, row, rev + 2, "undo"), before);
    assert_eq!(history(&db, row, rev + 3, "undo"), source);
}

#[test]
fn nested_cycle_invalid_parent_stale_and_forged_fold_are_atomic() {
    let source = doc();
    let (db, row) = open(&source);
    let mut a = paragraph(A, "改写");
    a["Properties"]["updated"] = json!("20261027130100");
    for op in [
        json!({"action":"move","id":I,"parentID":I}),
        json!({"action":"move","id":L,"previousID":P}),
        json!({"action":"move","id":A,"parentID":L}),
        json!({"action":"move","id":DOC,"previousID":A}),
        json!({"action":"move","id":H,"parentID":DOC,"blockIDs":[A]}),
        json!({"action":"move","id":H,"parentID":I,"previousID":A}),
        json!({"action":"move","id":B,"nextID":N}),
        json!({"action":"foldHeading","id":P}),
        json!({"action":"setAttrs","id":L,"data":r#"{"fold":"1","bookmark":"test"}"#}),
        json!({"action":"setAttrs","id":I,"data":r#"{"fold":"1"}"#}),
        json!({"action":"insert","id":N,"previousID":P,"data":format!(r#"<div data-node-id="{N}" class="list" data-type="NodeList" data-subtype="u"><div class="protyle-attr" contenteditable="false"></div></div>"#)}),
    ] {
        let req = dispatch(json!([edit(&a), op]), Value::Null);
        assert!(db.renderer_transactions_for(row, &req, 1).is_err(), "{req}");
        assert!(db.history(row).unwrap().is_empty());
        assert_eq!(db.document(row, 1).unwrap(), source);
    }
}

#[test]
fn rich_selection_boundaries_merge_and_escape_without_permitting_html_or_injected_attributes() {
    let source = doc();
    let (db, row) = open(&source);
    let html = block_dom::render(&source["Children"][0]).unwrap();
    let change = |s: &str| {
        dispatch(
            json!([{"action":"update","id":A,"data":html.replace("开头",s)}]),
            json!([edit(&source["Children"][0])]),
        )
    };
    for unsafe_dom in [
        r#"<span data-type="em" onclick="alert(1)">X</span>"#,
        r#"<span data-type="a" data-href="javascript:alert(1)">点击</span>"#,
        r#"<span data-type="code"><svg></svg></span>"#,
        r#"<span data-type="s" style="background:url(x)">拦截</span>"#,
    ] {
        assert!(
            db.renderer_transactions_for(row, &change(unsafe_dom), 1)
                .is_err()
        );
    }
    let request = change(
        r#"中<span data-type="strong em"> A</span><span data-type="strong em">B </span><span data-type="code">&lt;script&gt;</span>"#,
    );
    let (_, rev) = db.renderer_transactions_for(row, &request, 1).unwrap();
    let d = db.document(row, rev).unwrap();
    let rendered = block_dom::render(&d["Children"][0]).unwrap();
    assert!(rendered.contains(r#"中 <span data-type="strong em">AB</span> "#));
    assert!(rendered.contains("&lt;script&gt;"));
    assert_eq!(history(&db, row, rev, "undo"), source);
}

#[test]
fn queued_list_conversion_allows_immediate_child_edits_and_atomic_reversal() {
    let source = doc();
    let (db, row) = open(&source);
    let item = "20261027110726-item020";
    let wrapper = block(
        A,
        "NodeList",
        vec![block(item, "NodeListItem", vec![paragraph(N, "")])],
    );
    let mut wrapper = wrapper;
    wrapper["Children"][0]["Children"][0]["Children"] = json!([]);
    let old = source["Children"][0].clone();
    let mut req = dispatch(json!([edit(&wrapper)]), json!([edit(&old)]));
    let mut second = dispatch(
        json!([edit(&paragraph(N, "第一项"))]),
        json!([edit(&wrapper["Children"][0]["Children"][0])]),
    );
    req["transactions"]
        .as_array_mut()
        .unwrap()
        .push(second["transactions"][0].take());
    let (_, next) = db.renderer_transactions_for(row, &req, 1).unwrap();
    let changed = db.document(row, next).unwrap();
    assert_eq!(
        changed["Children"][0]["Children"][0]["Children"][0]["Children"][0]["Data"],
        "第一项"
    );
    assert_eq!(history(&db, row, next, "undo"), source);
    assert_eq!(history(&db, row, next + 1, "redo"), changed);
}

#[test]
fn paste_checks_every_root_before_committing_and_supports_undo() {
    let source = doc();
    let (db, row) = open(&source);
    let last = "20261027110726-para020";
    let insert = |second: &str| {
        let first = block_dom::render(&paragraph(N, "合法")).unwrap();
        dispatch(
            json!([{"action":"insert","id":N,"previousID":A,"data":first+second}]),
            json!([{"action":"delete","id":last},{"action":"delete","id":N}]),
        )
    };
    let second = block_dom::render(&paragraph(last, "尾部")).unwrap();
    for bad in [
        second.replace(last, B),
        second.replace(last, N),
        second.replace("尾部", "<img src=\"x\">"),
        second.replace(
            "尾部",
            r#"<span data-type="a" data-href="../secret">越界</span>"#,
        ),
    ] {
        assert!(db.renderer_transactions_for(row, &insert(&bad), 1).is_err());
    }
    assert_eq!(db.document(row, 1).unwrap(), source);
    let (reply, next) = db
        .renderer_transactions_for(row, &insert(&second), 1)
        .unwrap();
    assert!(
        reply["data"][0]["doOperations"][0]["data"]
            .as_str()
            .unwrap()
            .contains("data-node-index=\"2\"")
    );
    let pasted = db.document(row, next).unwrap();
    assert_eq!(pasted["Children"][1]["ID"], N);
    assert_eq!(pasted["Children"][2]["ID"], last);
    assert_eq!(history(&db, row, next, "undo"), source);
    assert_eq!(history(&db, row, next + 1, "redo"), pasted);
}

#[test]
fn duplicate_nested_ids_and_foreign_descendants_refuse_whole_list_edits() {
    let source = doc();
    let (mut db, row) = open(&source);
    let mut other = block(
        N,
        "NodeDocument",
        vec![paragraph("20261027110726-para020", "外部内容")],
    );
    other["Spec"] = json!("2");
    other["Properties"]["title"] = json!("另一篇");
    db.import(1, vec![other.to_string()]).unwrap();
    for key in [P, A, "20261027110726-para020", N] {
        let mut change = edit(&source["Children"][4]);
        change["data"] = json!(change["data"].as_str().unwrap().replace(Q, key));
        assert!(
            db.renderer_transactions_for(row, &dispatch(json!([change]), Value::Null), 1)
                .is_err()
        );
    }
    assert!(db.history(row).unwrap().is_empty());
}
