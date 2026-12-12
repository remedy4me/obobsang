use obobsang::{Draft, Store};
use pulldown_cmark::{Event, Options, Parser, Tag};
use serde_json::{Value, json};

fn export(title: Value, children: Value) -> String {
    let root = json!({"Type":"NodeDocument","Spec":"7","ID":"20261025000000-title01",
        "Properties":{"title":"stale title"},
        "DocumentTitle":{"spec":1,"format":"inline-ast","content":title.to_string()},
        "Children":children});
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![root.to_string()]).unwrap()[0];
    let before = db.document(id, 1).unwrap();
    let result = db.markdown(id).unwrap();
    assert_eq!(db.document(id, 1).unwrap(), before);
    result
}

#[test]
fn rich_heading_keeps_visible_marks_and_decodes_entities_once() {
    let md = export(
        json!([
            {"Type":"NodeText","Data":"计划 A/B & [原文] "},
            {"Type":"NodeTextMark","TextMarkType":"strong em","TextMarkTextContent":"预算&amp;成本"},
            {"Type":"NodeBr"},
            {"Type":"NodeTextMark","TextMarkType":"inline-math","TextMarkInlineMathContent":"x&lt;y"},
            {"Type":"NodeTextMark","TextMarkType":"inline-memo","TextMarkTextContent":"注","TextMarkInlineMemoContent":"private"},
            {"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":"20261025000000-target1","TextMarkBlockRefSubtype":"d","TextMarkTextContent":"正文"},
            {"Type":"NodeHTMLEntity","Data":"&lt;"},
            {"Type":"NodeEmoji","Children":[{"Type":"NodeEmojiUnicode","Data":"🎈","Children":[{"Type":"NodeEmojiAlias","Data":"hidden"}]}]},
            {"Type":"NodeText","Data":"\u{200b}\r\n终"}
        ]),
        json!([{"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"body"}]}]),
    );
    assert_eq!(
        md,
        "# 计划 A/B &amp; \\[原文\\] ***预算&amp;成本*** $x&lt;y$注[正文](siyuan://blocks/20261025000000-target1)&lt;🎈 终\n\nbody"
    );
}

#[test]
fn html_and_unsafe_links_in_titles_are_inert() {
    let md = export(
        json!([
            {"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"&lt;script&gt;*x*","Properties":{"style":"color:red"}},
            {"Type":"NodeTextMark","TextMarkType":"a","TextMarkTextContent":"链接","TextMarkAHref":"javascript&#58;alert(1)"},
            {"Type":"NodeTextMark","TextMarkType":"a","TextMarkTextContent":"文档","TextMarkAHref":"https://example.org/a b"},
            {"Type":"NodeImage","Children":[{"Type":"NodeBang"},{"Type":"NodeOpenBracket"},{"Type":"NodeLinkText","Data":"图]"},{"Type":"NodeCloseBracket"},{"Type":"NodeOpenParen"},{"Type":"NodeLinkDest","Data":"assets/image.png"},{"Type":"NodeCloseParen"}]}
        ]),
        json!([]),
    );
    assert_eq!(
        md,
        "# **&lt;script>\\*x\\***链接[文档](https://example.org/a%20b)![图\\]](assets/image.png)\n\n"
    );
    assert!(!Parser::new(&md).any(|e| matches!(e, Event::Html(_) | Event::InlineHtml(_))));
}

#[test]
fn plain_title_stays_literal_and_body_is_verbatim() {
    let db = Store::open(":memory:").unwrap();
    let id = db
        .create(
            1,
            Draft {
                title: "*标题* & <x> ##".into(),
                body: "**body**".into(),
            },
        )
        .unwrap();
    assert_eq!(
        db.markdown(id).unwrap(),
        "# \\*标题\\* &amp; &lt;x> \\##\n\n**body**"
    );
}

#[test]
fn table_projection_keeps_cell_boundaries_and_multiline_code() {
    let md = export(
        json!([{"Type":"NodeText","Data":"表"}]),
        json!([
            {"Type":"NodeTable","Children":[
                {"Type":"NodeTableHead","Children":[{"Type":"NodeTableRow","Children":[
                    {"Type":"NodeTableCell","Children":[{"Type":"NodeText","Data":"投影"}]},
                    {"Type":"NodeTableCell","Children":[{"Type":"NodeText","Data":"原文"}]}
                ]}]},
                {"Type":"NodeTableRow","Children":[
                    {"Type":"NodeTableCell","TableCellRich":{"spec":1,"format":"kramdown","content":"- **一**\n\n```go\na | b\nc < d\n```"},
                     "Children":[{"Type":"NodeText","Data":"- "},{"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"一"},
                        {"Type":"NodeBr","Data":"<br />"},{"Type":"NodeTextMark","TextMarkType":"code","TextMarkTextContent":"a | b\nc &lt; d"},
                        {"Type":"NodeKramdownSpanIAL","Data":"hidden"}]},
                    {"Type":"NodeTableCell","TableCellRich":{"spec":1,"format":"kramdown","content":"a|b\r\n<span data-type=\"text\">c</span>"}}
                ]}
            ]}
        ]),
    );
    assert!(
        md.ends_with("| - **一**<br>`a \\| b`<br>`c < d` | [富文本单元格，详见 .sy] |"),
        "{md}"
    );
    let events = Parser::new_ext(&md, Options::ENABLE_TABLES).collect::<Vec<_>>();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Start(Tag::TableCell)))
            .count(),
        4
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e,Event::Code(t) if t.as_ref()=="a | b"))
    );
    for event in events {
        if let Event::Html(html) | Event::InlineHtml(html) = event {
            assert_eq!(html.as_ref(), "<br>");
        }
    }
}

fn export_cell(source: &str, projection: Value) -> String {
    export(
        json!([{"Type":"NodeText","Data":"表"}]),
        json!([{"Type":"NodeTable","Children":[
            {"Type":"NodeTableRow","Children":[{"Type":"NodeTableCell",
                "TableCellRich":{"spec":1,"format":"kramdown","content":source},
                "Children":projection}]}
        ]}]),
    )
}

#[test]
fn simple_cell_source_supersedes_a_stale_projection() {
    for (source, expected) in [
        ("新文字 & 甲|乙\r\n第二行", "新文字 &amp; 甲\\|乙<br>第二行"),
        ("- **最新**\n- *内容*", "- **最新**<br>- *内容*"),
        ("3. 甲\n4. 乙", "3. 甲<br>4. 乙"),
        ("__格式__ 与 _强调_", "**格式** 与 *强调*"),
        ("", ""),
    ] {
        for projection in [json!([]), json!([{"Type":"NodeText","Data":"过期数据"}])] {
            let md = export_cell(source, projection);
            assert_eq!(md, format!("# 表\n\n| {expected} |\n| --- |"));
        }
    }
}

#[test]
fn private_kramdown_never_falls_back_to_source() {
    for source in [
        r#"注释{: id="20260921000000-code001" custom-note="保密内容"}"#,
        r#"<span data-type="inline-memo" data-inline-memo-content="保密内容">注释</span>"#,
        r#"注释&#123;: custom-note="保密内容"&#125;"#,
        r#"((20260921000000-code001 '保密内容'))"#,
        r#"[注释](assets/a.png "保密内容")"#,
    ] {
        let empty = export_cell(source, json!([]));
        assert_eq!(empty, "# 表\n\n| [富文本单元格，详见 .sy] |\n| --- |");
        let visible = export_cell(
            source,
            json!([
                {"Type":"NodeTextMark","TextMarkType":"inline-memo strong","TextMarkTextContent":"注释","TextMarkInlineMemoContent":"隐藏"},
                {"Type":"NodeKramdownSpanIAL","Data":"隐藏"},
                {"Type":"NodeInlineHTML","Data":"隐藏"}
            ]),
        );
        assert_eq!(visible, "# 表\n\n| **注释** |\n| --- |");
    }
}
