use obobsang::{Error, Store, blocks::Edit, live::Line};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/live.sy");

#[test]
fn semantic_markup_keeps_visible_text_and_rejects_active_content() {
    let db = Store::open(":memory:").unwrap();
    let html = r#"<h2>标题</h2><p>A &amp; B<br><strong><em>粗斜</em></strong><a href="https://example.org/" title="条目">链接</a></p>"#;
    let blocks = json!(db.parse_clipboard("html", html).unwrap());
    assert_eq!(blocks[0]["level"], 2);
    let p = blocks[1]["parts"].as_array().unwrap();
    assert_eq!(
        p.iter()
            .map(|x| x["text"].as_str().unwrap())
            .collect::<String>(),
        "A & B\n粗斜链接"
    );
    assert!(p.iter().any(|x| x["style"] == "strong em"));
    assert_eq!(p.last().unwrap()["title"], "条目");
    for markup in [
        "<img src='https://example.org/'>",
        "<svg><script>1</script></svg>",
        "<p onclick='go()'>不可用</p>",
        "<div data-node-id='20261218000001-live001'>冒名</div>",
        "<a href='javascript:alert(1)'>坏</a>",
        "<a href='file:///root'>坏</a>",
        "<i>未闭合",
        "<div style='background:url(http://example.org/)'>样式</div>",
        "<!--备注-->1",
    ] {
        assert!(db.parse_clipboard("html", markup).is_err(), "{markup}");
    }
    assert!(db.parse_clipboard("html", &"<p>1</p>".repeat(257)).is_err());
    assert!(db.parse_clipboard("html", &"a".repeat(524289)).is_err());
}

#[test]
fn webkit_annotated_html_matches_unstyled_source_without_accepting_arbitrary_css() {
    let db = Store::open(":memory:").unwrap();
    let defaults = "caret-color: rgb(0, 0, 0); color: rgb(0, 0, 0); font-style: normal; font-variant-caps: normal; font-weight: 400; letter-spacing: normal; orphans: 2; text-align: start; text-indent: 0px; text-transform: none; white-space: normal; widows: 2; word-spacing: 0px; -webkit-tap-highlight-color: rgba(0, 0, 0, 0.4); -webkit-text-stroke-width: 0px; text-decoration-line: none; text-decoration-thickness: auto; text-decoration-style: solid;";
    let input = format!(r#"<p style="{defaults}"><strong>跨程序</strong></p>"#);
    let result = json!(db.parse_clipboard("html", &input).unwrap());
    assert_eq!(
        result,
        json!(
            db.parse_clipboard("html", "<p><strong>跨程序</strong></p>")
                .unwrap()
        )
    );
    for suffix in [
        "color:url(foo)",
        "color:rgb(1,2,3,4)",
        "font-weight:bold",
        "display:none",
        "text-decoration-line:underline",
        "color:rgba(1,2,3,2)",
        "color:rgb(1,2,3) url(x)",
        "broken",
    ] {
        let html = format!(r#"<div style="{defaults}{suffix}">片段</div>"#);
        assert!(db.parse_clipboard("html", &html).is_err(), "{suffix}");
    }
    assert!(
        db.parse_clipboard(
            "html",
            &format!(r#"<span style="{defaults}" onclick="go()">x</span>"#)
        )
        .is_err()
    );
}

#[test]
fn markdown_is_opt_in_and_never_trusts_external_nodes() {
    let db = Store::open(":memory:").unwrap();
    let md = "## 标题\n\n**粗体** [网站](https://example.org/) $x^2$";
    let blocks = json!(db.parse_clipboard("markdown", md).unwrap());
    assert_eq!(blocks[0]["level"], 2);
    let p = blocks[1]["parts"].as_array().unwrap();
    for style in ["strong", "a", "inline-math"] {
        assert!(p.iter().any(|x| x["style"] == style), "{p:?}");
    }
    for md in [
        "![img](https://example.org/a.png)",
        "[坏](javascript:alert)",
        "<script>foo()</script>",
        "# 名称\n\n{: id=\"20261218000001-live001\"}",
    ] {
        assert!(db.parse_clipboard("markdown", md).is_err(), "{md}");
    }
}

fn action(blocks: Value) -> Edit {
    serde_json::from_value(
        json!({"kind":"paste_rich","insertion":{"path":[0],"index":0,"offset":1,"blocks":blocks}}),
    )
    .unwrap()
}
fn lines(level: usize) -> Vec<Line> {
    serde_json::from_value(json!([
 {"path":[0],"level":0,"parts":[["NodeText",null,"首"],["NodeTextMark","strong","甲&乙"]]},
 {"path":[1],"level":level,"parts":[["NodeText",null,"标题"],["NodeText",null,"段"],["NodeTextMark","strong","样式"]]}
 ])).unwrap()
}
#[test]
fn one_transaction_checks_prediction_and_generates_unique_ids() {
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![FIXTURE.into()]).unwrap()[0];
    let payload = json!(
        db.parse_clipboard("html", "<p><b>甲&amp;乙</b></p><h3>标题</h3>")
            .unwrap()
    );
    let edit = |rev, level| db.edit_live(id, rev, vec![action(payload.clone())], lines(level));
    assert!(edit(1, 2).is_err());
    assert!(db.history(id).unwrap().is_empty());
    let result = edit(1, 3).unwrap();
    let doc = db.document(id, result.revision).unwrap();
    assert_eq!(
        doc["Children"][0]["Children"][1]["TextMarkTextContent"],
        "甲&amp;乙"
    );
    let second = &doc["Children"][1];
    assert_eq!(second["ID"], second["Properties"]["id"]);
    assert_ne!(second["ID"], doc["Children"][2]["ID"]);
    assert_eq!(
        doc["Children"][2]["Children"][0]["TextMarkBlockRefID"],
        doc["Children"][0]["ID"]
    );
    assert_eq!(db.original(id).unwrap(), FIXTURE);
    assert!(matches!(edit(1, 3), Err(Error::Conflict)));
    let rev = db.restore(id, 2, 1).unwrap();
    assert_eq!(
        db.document(id, rev).unwrap(),
        serde_json::from_str::<Value>(FIXTURE).unwrap()
    );
    db.trash(id, rev, true).unwrap();
    assert!(matches!(edit(rev, 3), Err(Error::Conflict)));
}
#[test]
fn forged_actions_cannot_bypass_clipboard_validation_or_leave_a_partial_edit() {
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![FIXTURE.into()]).unwrap()[0];
    let before = db.document(id, 1).unwrap();
    assert!(serde_json::from_value::<Edit>(json!({"kind":"paste_rich","insertion":{"path":[0],"index":0,"blocks":[{"level":0,"parts":[],"ID":"20261218000001-live001"}]}})).is_err());
    for bad in [
        json!({"text":"危险","style":"a","href":"javascript:alert()"}),
        json!({"text":"链接","style":"block-ref","target":"bad","subtype":"s"}),
        json!({"text":"注入","style":"strong\" onclick=\"x"}),
        json!({"text":"裸字","target":"20261218000001-live001"}),
    ] {
        let edit = action(json!([{"level":0,"parts":[bad.clone()]}]));
        let line=serde_json::from_value(json!({"path":[0],"parts":[["NodeText",null,"首"],["NodeTextMark",bad["style"],null],["NodeText",null,"段"],["NodeTextMark","strong","先改"]]})).unwrap();
        assert!(
            db.edit_live(
                id,
                1,
                vec![
                    Edit::Text {
                        path: vec![0, 1],
                        text: "先改".into()
                    },
                    edit
                ],
                vec![line]
            )
            .is_err()
        );
        assert_eq!(db.document(id, 1).unwrap(), before);
    }
}

#[test]
#[ignore = "requires Node.js"]
fn native_clipboard_output_roundtrips_in_rust() {
    let node = std::process::Command::new("node")
        .arg("tests/clipboard_trace.mjs")
        .output()
        .unwrap();
    assert!(node.status.success());
    let trace: Value = serde_json::from_slice(&node.stdout).unwrap();
    let db = Store::open(":memory:").unwrap();
    let blocks = db
        .parse_clipboard(
            "siyuan",
            trace["clipboard"]["text/siyuan"].as_str().unwrap(),
        )
        .unwrap();
    assert_eq!(json!(blocks), trace["blocks"]);
    let md = db
        .parse_clipboard(
            "markdown",
            trace["clipboard"]["text/markdown"].as_str().unwrap(),
        )
        .unwrap();
    assert_eq!(json!(md), trace["blocks"]);
}

#[test]
fn webkit_and_native_selection_fragments_do_not_need_whole_blocks() {
    let db = Store::open(":memory:").unwrap();
    let payload = r#"<span data-type="strong">字</span>"#;
    let native = json!(db.parse_clipboard("siyuan", payload).unwrap());
    let web = json!(
        db.parse_clipboard("html", "<!--StartFragment--><b>字</b><!--EndFragment-->")
            .unwrap()
    );
    assert_eq!(native, web);
    assert!(
        db.parse_clipboard(
            "siyuan",
            r#"<span data-type="strong" onclick="alert()">攻击</span>"#
        )
        .is_err()
    );
    let code = db
        .parse_clipboard(
            "siyuan",
            "\u{200b}<span data-type=\"code\">\u{2060}x</span>\u{200b}",
        )
        .unwrap();
    assert_eq!(
        json!(code)[0]["parts"],
        json!([{"text":"x","style":"code"}])
    );
}

#[test]
fn link_and_title_are_encoded_once_across_saves() {
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![FIXTURE.into()]).unwrap()[0];
    let blocks = json!(
        db.parse_clipboard(
            "html",
            r#"<a href="https://example.org/?a=1&amp;b=2" title="A &amp; B">链接</a>"#
        )
        .unwrap()
    );
    let line=serde_json::from_value(json!({"path":[0],"parts":[["NodeText",null,"首"],["NodeTextMark","a",null],["NodeText",null,"段"],["NodeTextMark","strong","样式"]]})).unwrap();
    db.edit_live(id, 1, vec![action(blocks.clone())], vec![line])
        .unwrap();
    let raw = db.document(id, 2).unwrap();
    assert_eq!(
        raw["Children"][0]["Children"][1]["TextMarkAHref"],
        "https://example.org/?a=1&amp;b=2"
    );
    let visible = db.display_document(id, 2).unwrap();
    let link = &visible["Children"][0]["Children"][1];
    assert_eq!(link["TextMarkAHref"], blocks[0]["parts"][0]["href"]);
    assert_eq!(link["TextMarkATitle"], blocks[0]["parts"][0]["title"]);
}
