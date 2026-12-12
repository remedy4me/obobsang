use obobsang::Store;
use serde_json::{Value, json};

fn read(db: &Store, key: &str) -> String {
    let response = db.api("/api/block/getBlockDOM", &json!({"id":key}));
    response["data"]["dom"]
        .as_str()
        .unwrap_or_else(|| panic!("{response}"))
        .into()
}

fn compare(i: usize, actual: &str, expected: &str) {
    // Go iterates a map of IALs. These two adjacent attributes can occur
    // in either order. Preserve their values and every other DOM byte.
    let attrs = regex::Regex::new(r#"(updated="[0-9]{14}") (colgroup="[^"]*")"#).unwrap();
    let actual = attrs.replace_all(actual, "$2 $1");
    let expected = attrs.replace_all(expected, "$2 $1");
    if actual != expected {
        let at = actual
            .chars()
            .zip(expected.chars())
            .take_while(|(a, b)| a == b)
            .count()
            .saturating_sub(62);
        panic!(
            "case {i}: {} vs {}",
            actual.chars().skip(at).take(220).collect::<String>(),
            expected.chars().skip(at).take(220).collect::<String>()
        )
    }
}

#[test]
#[ignore = "run python3 -B tests/renderer_formats_native.py"]
fn native_replay() {
    let trace: Value = serde_json::from_slice(
        &std::fs::read(std::env::var_os("OBOBSANG_FORMATS_TRACE").unwrap()).unwrap(),
    )
    .unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let row = db.import(1, vec![trace["doc"].to_string()]).unwrap()[0];
    let mut rev = db.get(row).unwrap().revision;
    for (i, c) in trace["cases"].as_array().unwrap().iter().enumerate() {
        let path = c["path"].as_str().unwrap();
        let (reply, next) = if path == "/api/transactions" {
            db.renderer_transactions_for(row, &c["body"], rev)
        } else {
            db.renderer_history_for(row, path, &c["body"], rev)
        }
        .unwrap_or_else(|e| panic!("case {i}: {e:?}"));
        assert_eq!(reply, c["response"], "reply {i}");
        compare(
            i,
            &read(&db, c["key"].as_str().unwrap()),
            c["dom"].as_str().unwrap(),
        );
        compare(
            i,
            &read(&db, trace["doc"]["ID"].as_str().unwrap()),
            c["full"].as_str().unwrap(),
        );
        rev = next;
    }
}

const DOC: &str = "20261027110100-doc0001";
const CODE: &str = "20261027110700-code001";
const MATH: &str = "20261027110701-math001";
const TABLE: &str = "20261027110702-tabl001";
fn open() -> (Store, i64, Value) {
    let cell = |s: &str| json!({"Type":"NodeTableCell","Children":[{"Type":"NodeText","Data":s}]});
    let mut source = json!({"Type":"NodeDocument","ID":DOC,"Spec":"2","Properties":{"id":DOC,"title":"fixture","type":"doc"},"Children":[
        {"ID":CODE,"Type":"NodeCodeBlock","Properties":{"id":CODE,"updated":&CODE[..14]},"IsFencedCodeBlock":true,
            "CodeBlockInfo":"cnVzdA==","CodeBlockOpenFence":"YGBg","CodeBlockCloseFence":"YGBg","CodeBlockFenceLen":3,"Children":[
            {"Type":"NodeCodeBlockFenceOpenMarker","Data":"```"},
            {"Type":"NodeCodeBlockFenceInfoMarker","CodeBlockInfo":"cnVzdA=="},
            {"Type":"NodeCodeBlockCode","Data":"let x = 0;","custom-hidden-value":true},
            {"Type":"NodeCodeBlockFenceCloseMarker","Data":"```"}]},
        {"ID":MATH,"Type":"NodeMathBlock","Properties":{"id":MATH,"updated":&MATH[..14]},"Children":[
            {"Type":"NodeMathBlockOpenMarker","Data":"$$"},
            {"Type":"NodeMathBlockContent","Data":"x^2","custom-hidden-value":true},
            {"Type":"NodeMathBlockCloseMarker","Data":"$$"}]},
        {"ID":TABLE,"Type":"NodeTable","Properties":{"id":TABLE,"updated":&TABLE[..14]},"TableAligns":[0,0],"Children":[
            {"Type":"NodeTableHead","Children":[{"Type":"NodeTableRow","Children":[cell("名称"),cell("值")]}]},
            {"Type":"NodeTableRow","Children":[cell("条目"),cell("原文")]}]}
    ]});
    source["Children"][2]["Children"][1]["Children"][0]["opaque"] = json!([1, 2, 3]);
    let mut db = Store::open(":memory:").unwrap();
    let row = db.import(1, vec![source.to_string()]).unwrap()[0];
    (db, row, source)
}
fn batch(edits: &[(&str, &str, &str)]) -> Value {
    let op = |key: &str, dom: &str| json!({"action":"update","id":key,"data":dom});
    let forward: Vec<_> = edits.iter().map(|(k, _, new)| op(k, new)).collect();
    let reverse: Vec<_> = edits.iter().rev().map(|(k, old, _)| op(k, old)).collect();
    json!({"reqId":123,"transactions":[{"doOperations":forward,"undoOperations":reverse}]})
}
fn undo(db: &Store, row: i64, rev: i64) -> Value {
    let (result, next) = db
        .renderer_history_for(row, "/api/transactions/undo", &json!({"rootID":DOC}), rev)
        .unwrap();
    assert_eq!(result["data"]["isUndo"], true, "{result}");
    db.document(row, next).unwrap()
}
#[test]
fn format_edits_preserve_extensions_and_undo_restores_absent_width_cache() {
    let (db, row, original) = open();
    let (c, m, t) = (read(&db, CODE), read(&db, MATH), read(&db, TABLE));
    let body = batch(&[
        (
            CODE,
            &c,
            &c.replace(
                "let x = 0;",
                r#"<span class="hljs-keyword">let</span> x = "&lt;script&gt;";"#,
            ),
        ),
        (MATH, &m, &m.replace("x^2", "πr^2")),
        (TABLE, &t, &t.replace("条目", "新条目")),
    ]);
    let (_, next) = db.renderer_transactions_for(row, &body, 1).unwrap();
    assert!(db.renderer_transactions_for(row, &body, 1).is_err());
    let edited = db.document(row, next).unwrap();
    let code = &edited["Children"][0]["Children"][2];
    assert_eq!(code["Data"], r#"let x = "<script>";"#);
    assert_eq!(code["custom-hidden-value"], true);
    let math = &edited["Children"][1]["Children"][1];
    assert_eq!(math["Data"], "πr^2");
    assert_eq!(math["custom-hidden-value"], true);
    let table = &edited["Children"][2];
    assert_eq!(
        table["Children"][1]["Children"][0]["opaque"],
        json!([1, 2, 3])
    );
    assert_eq!(table["Properties"]["colgroup"], "|");
    assert_eq!(undo(&db, row, next), original);
}
#[test]
fn invalid_cache_merged_cells_and_lossy_reshape_roll_back_whole_batch() {
    let (db, row, original) = open();
    let (c, m, t) = (read(&db, CODE), read(&db, MATH), read(&db, TABLE));
    for (key, old, new) in [
        (
            CODE,
            &c,
            c.replace(
                "let x",
                r#"<span class="hljs-keyword" onclick="x()">let</span> x"#,
            ),
        ),
        (
            MATH,
            &m,
            m.replace(
                "class=\"render-node\"",
                "class=\"render-node\" data-render=\"true\"",
            )
            .replace(
                "<div spin=\"1\"></div>",
                r#"<div spin="1"><span style="background:url(x)">x</span></div>"#,
            ),
        ),
        (TABLE, &t, t.replace("<td>条目", "<td colspan=\"2\">条目")),
        (
            TABLE,
            &t,
            t.replace("</tbody>", "<tr><td>添</td><td>加</td></tr></tbody>"),
        ),
        (
            TABLE,
            &t,
            t.replace("<col />", "<col style=\"width: url(bad);\" />"),
        ),
    ] {
        assert_ne!(old, &new);
        assert!(
            db.renderer_transactions_for(
                row,
                &batch(&[(CODE, &c, &c.replace("0;", "1;")), (key, old, &new)]),
                1
            )
            .is_err(),
            "{new}"
        );
        assert_eq!(db.document(row, 1).unwrap(), original);
    }
}
fn paste(path: &str) -> String {
    format!(
        r##"<span contenteditable="false" data-type="img" class="img"><span> </span><span><span class="protyle-action protyle-icons"><span class="protyle-icon protyle-icon--only"><svg><use xlink:href="#iconMore"></use></svg></span></span><img src="{path}" data-src="{path}" alt="image" /><span class="protyle-action__drag"></span><span class="protyle-action__title"></span></span><span> </span></span>"##
    )
}
#[test]
fn local_table_images_are_validated_even_inside_cells() {
    let (db, row, original) = open();
    let upload = db
        .renderer_upload(
            DOC,
            vec![(
                "image.png".into(),
                include_bytes!("fixtures/ocr-eng.png").to_vec(),
            )],
        )
        .unwrap();
    let path = upload["data"]["succMap"]["image.png"].as_str().unwrap();
    let t = read(&db, TABLE);
    let dom = t.replace(
        "原文",
        &format!(r#"{}<span data-type="strong">图像</span>"#, paste(path)),
    );
    let bad = dom.replace(path, "assets/missing-20261027110108-miss001.png");
    assert!(
        db.renderer_transactions_for(row, &batch(&[(TABLE, &t, &bad)]), 1)
            .is_err()
    );
    let (_, next) = db
        .renderer_transactions_for(row, &batch(&[(TABLE, &t, &dom)]), 1)
        .unwrap();
    assert!(read(&db, TABLE).contains(path));
    assert_eq!(undo(&db, row, next), original);
}

#[test]
fn legacy_language_and_fences_agree_with_source_after_edit() {
    let (db, row, original) = open();
    let c = read(&db, CODE);
    let new = c
        .replace(">rust<", ">js<")
        .replace("let x = 0;", "let x = '```';");
    let (_, next) = db
        .renderer_transactions_for(row, &batch(&[(CODE, &c, &new)]), 1)
        .unwrap();
    let doc = db.document(row, next).unwrap();
    let block = &doc["Children"][0];
    assert_eq!(block["CodeBlockInfo"], "anM=");
    assert_eq!(block["CodeBlockFenceLen"], 4);
    assert_eq!(block["CodeBlockOpenFence"], "YGBgYA==");
    assert_eq!(block["CodeBlockCloseFence"], "YGBgYA==");
    assert_eq!(block["Children"][0]["Data"], "````");
    assert_eq!(undo(&db, row, next), original);
}
