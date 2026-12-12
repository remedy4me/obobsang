use obobsang::{Store, block_dom};
use serde_json::{Value, json};

const PAGE: &str = "/api/filetree/getDoc";
const BLOCK: &str = "/api/block/getBlockDOM";
const DOC: &str = "20261201094500-doc0001";
const P: &str = "20261201094500-par0001";

fn store(block: Value) -> (Store, i64) {
    let raw = json!({"ID":DOC,"Type":"NodeDocument","Spec":"2","Properties":{"id":DOC,"title":"临时样本","type":"doc"},"Children":[block]});
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![raw.to_string()]).unwrap()[0];
    (db, id)
}
fn image(src: &str) -> Value {
    json!({"ID":P,"Type":"NodeParagraph","Properties":{"id":P,"updated":"20261201094501"},"Children":[
        {"Type":"NodeImage","Data":"span","Properties":{"style":"width: 32vw;","parent-style":"max-width: 180px;"},"Children":[
            {"Type":"NodeBang"},{"Type":"NodeOpenBracket"},{"Type":"NodeLinkText","Data":"图\" onload=\"x"},
            {"Type":"NodeCloseBracket"},{"Type":"NodeOpenParen"},{"Type":"NodeLinkDest","Data":src},
            {"Type":"NodeLinkSpace"},{"Type":"NodeLinkTitle","Data":"<script>标题</script>"},{"Type":"NodeCloseParen"}]},
        {"Type":"NodeKramdownSpanIAL","Data":"{: style=\"width: 32vw;\" parent-style=\"max-width: 180px;\"}"}]})
}
fn content(db: &Store) -> String {
    let result = db.api(
        PAGE,
        &json!({"id":DOC,"includeDocInfo":true,"mode":0,"size":192}),
    );
    assert_eq!(result["code"], 0, "{result}");
    result["data"]["content"].as_str().unwrap().to_owned()
}
fn reject(block: Value) {
    let (db, _) = store(block);
    for (route, id) in [(PAGE, DOC), (BLOCK, P)] {
        let result = db.api(route, &json!({"id":id}));
        assert_ne!(result["code"], 0, "{result}");
        assert_eq!(result["data"], Value::Null);
    }
}

#[test]
fn local_images_are_addressed_without_relaxing_write_validation() {
    let block = image("assets/sub/图片 1.png");
    let (db, id) = store(block.clone());
    let dom = content(&db);
    assert!(dom.contains("data-node-index=\"0\""));
    assert!(dom.contains("updated=\"20261201094501\""));
    assert!(dom.contains(r#"style="max-width: 180px;""#));
    assert!(dom.contains(r#"style="width: 32%;""#));
    assert!(dom.contains(
        r#"<img src="assets/sub/图片 1.png" data-src="assets/sub/图片 1.png" loading="lazy""#
    ));
    assert!(dom.contains("&lt;script&gt;标题&lt;/script&gt;"));
    assert!(!dom.contains("<script>") && !dom.contains(" onload=\""));
    let one = db.api(BLOCK, &json!({"id":P}));
    assert_eq!(
        one["data"]["dom"],
        dom.replace("data-node-index=\"0\"", "data-node-index=\"1\"")
    );
    assert!(block_dom::render(&block).is_err());
    assert!(db.replace_block_dom(id, 1, P, &dom).is_err());
    assert_eq!(db.document(id, 1).unwrap()["Children"][0], block);
    assert!(db.history(id).unwrap().is_empty());
}

#[test]
fn external_images_path_escapes_and_untrusted_css_fail_closed() {
    for src in [
        "../source.png",
        "assets/../other.png",
        "assets//x.png",
        "assets/\\host.png",
        "assets/%2f.png",
        "assets/a.png?a=1",
        "assets/f.svg",
        "assets/a.png#foo",
        "assets/a' onload='x.png",
        "https://example.invalid/a.png",
        "//host/image.jpg",
        "file:///secret.png",
        "data:image/png;base64,aW1n",
        "javascript:alert(1)",
    ] {
        reject(image(src));
    }
    let mut style = image("assets/local.png");
    style["Children"][0]["Properties"]["style"] =
        json!("width: 2px; background: url(https://invalid.example/);");
    style["Children"].as_array_mut().unwrap().pop();
    reject(style);
    let mut malformed = image("assets/local.png");
    malformed["Children"][1]["Data"] = json!("{: style=\"height: 8px;\"}");
    reject(malformed);
}

#[test]
fn table_spans_are_native_and_cannot_introduce_attributes() {
    let mut table = json!({"Type":"NodeTable","ID":P,"Properties":{"id":P,"colgroup":"min-width: 50px;|"},
        "Children":[{"Type":"NodeTableHead","Children":[{"Type":"NodeTableRow","Children":[
          {"Type":"NodeTableCell","TableCellAlign":1},{"Type":"NodeTableCell","TableCellAlign":3}]}]},
          {"Type":"NodeTableRow","Children":[{"Type":"NodeTableCell","Properties":{"colspan":"2"},"Children":[
            {"Type":"NodeKramdownSpanIAL","Data":"{: colspan=\"2\"}"},{"Type":"NodeText","Data":"<正文>"},
            {"Type":"NodeBr","Data":"br"},{"Type":"NodeBackslash","Children":[{"Type":"NodeText","Data":"|"}]}]}]}]});
    let (db, _) = store(table.clone());
    let dom = content(&db);
    for part in [
        r#"<table contenteditable="true" spellcheck="false"><colgroup><col style="min-width: 50px;" /><col /></colgroup>"#,
        r#"<th style="text-align: left;"></th><th style="text-align: right;"></th>"#,
        r#"<td colspan="2">&lt;正文&gt;<br /><span data-type="backslash">|</span></td>"#,
        "protyle-action__table",
    ] {
        assert!(dom.contains(part), "{dom}");
    }
    let mut evil = table.clone();
    evil["Properties"]["colgroup"] = json!("width: 8px;|background: url(https://invalid.example)");
    reject(evil);
    table["Children"][1]["Children"][0]["Properties"]["onclick"] = json!("javascript:alert(1)");
    reject(table);
}

#[test]
fn container_children_keep_ids_and_zoom_omits_layout_markers() {
    let mut db = Store::open(":memory:").unwrap();
    db.import(1, vec![include_str!("fixtures/nested.sy").into()])
        .unwrap();
    let full = db.api(PAGE, &json!({"id":"20261027110200-doc0002"}));
    let html = full["data"]["content"].as_str().unwrap();
    assert!(html.contains(r#"data-sb-layout="col""#) && html.contains("sb__resize"));
    assert_eq!(html.matches("data-node-index=").count(), 4);
    let item = db.api(PAGE, &json!({"id":"20261203120013-nest013","mode":0}));
    assert_eq!(item["data"]["parentID"], "20261203120012-nest012");
    assert_eq!(item["data"]["parent2ID"], "20261203120002-nest002");
    let zoom = db.api(PAGE, &json!({"id":"20261203120011-nest011","mode":0}));
    assert_eq!(zoom["data"]["parentID"], "20261203120010-nest010");
    assert_eq!(
        zoom["data"]["content"]
            .as_str()
            .unwrap()
            .matches("data-node-id=")
            .count(),
        2
    );
    let callout = json!({"Type":"NodeCallout","ID":P,"CalloutType":"NOTE","CalloutIcon":"<svg>","CalloutTitle":"<script>",
        "Children":[{"Type":"NodeParagraph","ID":"20261201094500-par0002"}]});
    let (db, _) = store(callout);
    let dom = content(&db);
    assert!(dom.contains("class=\"callout-icon\">&lt;svg&gt;"));
    assert!(dom.contains("class=\"callout-title\">&lt;script&gt;"));
    assert!(dom.contains("class=\"callout-content\"><div data-node-id=\"20261201094500-par0002\""));
}
