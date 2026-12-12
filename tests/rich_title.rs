use obobsang::rich_title::{parse_source, read};
use serde_json::{Value, json};

fn doc(content: &str) -> Value {
    json!({"Type":"NodeDocument","ID":"20261025000000-title01","Spec":"7",
        "Properties":{"title":"stale cache"},"Children":[],
        "DocumentTitle":{"spec":1,"format":"inline-ast","content":content}})
}

fn check(nodes: Value, expected: &str) {
    let mut root = doc(&nodes.to_string());
    root["Unrelated"] = json!({"DocumentTitle":"outside of node tree"});
    let before = root.to_string();
    let parsed = parse_source(&format!("\u{feff}{before}")).unwrap().unwrap();
    assert_eq!(parsed.text, expected);
    assert_eq!(parsed.nodes, nodes.as_array().unwrap().as_slice());
    assert_eq!(parsed, read(&root).unwrap().unwrap());
    assert_eq!(root.to_string(), before);
    assert_eq!(
        serde_json::to_value(parsed).unwrap(),
        json!({"text":expected,"nodes":nodes})
    );
}

fn reject(root: Value) {
    assert!(parse_source(&root.to_string()).is_err());
    assert!(read(&root).is_err());
}

#[test]
fn kernel_rich_title_test_paragraph() {
    // kernel/treenode/document_title_test.go: richTitleTestParagraph
    check(
        json!([
            {"Type":"NodeText","Data":"A/B "},
            {"Type":"NodeTextMark","TextMarkType":"strong em","TextMarkTextContent":"bold"},
            {"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":"20261025000000-target1","TextMarkBlockRefSubtype":"d","TextMarkTextContent":"target"},
            {"Type":"NodeTextMark","TextMarkType":"inline-math","TextMarkInlineMathContent":"x+y"},
            {"Type":"NodeTextMark","TextMarkType":"inline-memo","TextMarkTextContent":"note","TextMarkInlineMemoContent":"private memo"}
        ]),
        "A/B boldtargetx+ynote",
    );
    check(json!([]), "");
    let plain = json!({"Spec":"7","Type":"NodeDocument","Children":[],"Properties":{"DocumentTitle":"metadata","title":"**literal**"}});
    assert!(parse_source(&plain.to_string()).unwrap().is_none());
    assert!(read(&plain).unwrap().is_none());
}

#[test]
fn summary_uses_visible_text_only_and_keeps_original_fields() {
    check(
        json!([
            {"Type":"NodeText","Data":"A\r\n\u{200b}\u{2060}&amp;","Properties":{"custom-test":"untouched"}},
            {"Type":"NodeHTMLEntity","Data":"&amp;","HtmlEntityTokens":"JmFtcDs="},
            {"Type":"NodeTextMark","TextMarkType":"a mark","TextMarkTextContent":"&amp;#47;_esc_newline_","TextMarkAHref":"hidden"},
            {"Type":"NodeSoftBreak"},{"Type":"NodeHardBreak"},{"Type":"NodeBr"},
            {"Type":"NodeTextMark","TextMarkType":"inline-math strong","TextMarkInlineMathContent":"x&lt;y","TextMarkTextContent":"hidden"},
            {"Type":"NodeBackslash","Children":[{"Type":"NodeBackslashContent","Data":"*"}]},
            {"Type":"NodeEmoji","Children":[{"Type":"NodeEmojiUnicode","Data":"🎈","Children":[{"Type":"NodeEmojiAlias","Data":"hidden"}]}]},
            {"Type":"NodeEmoji","Children":[{"Type":"NodeEmojiImg","Data":"hidden","Children":[{"Type":"NodeEmojiAlias","Data":":alias:"}]}]},
            {"Type":"NodeKramdownSpanIAL","Data":"hidden"}
        ]),
        "A  \u{2060}&amp;&&#47;_esc_newline_   x<y*🎈:alias:",
    );
}

#[test]
fn image_grammar_with_optional_alt_and_title() {
    let mut image = json!({"Type":"NodeImage","LinkType":0,"LinkRefLabel":[65],"Children":[
        {"Type":"NodeBang"},{"Type":"NodeOpenBracket"},{"Type":"NodeLinkText","Data":"alt"},
        {"Type":"NodeCloseBracket"},{"Type":"NodeOpenParen"},{"Type":"NodeLinkDest","Data":"hidden"},
        {"Type":"NodeLinkSpace"},{"Type":"NodeLinkTitle","Data":"hidden"},{"Type":"NodeCloseParen"}]});
    check(json!([image]), "alt");
    image["Children"].as_array_mut().unwrap().remove(2);
    check(json!([image]), "");
    image["Children"].as_array_mut().unwrap().remove(5);
    reject(doc(&json!([image]).to_string()));
    image["Children"].as_array_mut().unwrap().remove(5);
    check(json!([image]), "");
    image["Children"].as_array_mut().unwrap().pop();
    reject(doc(&json!([image]).to_string()));
}

#[test]
fn malformed_sources_and_shadowed_keys_fail_closed() {
    for envelope in [
        "null",
        r#"{"spec":2,"spec":1,"format":"inline-ast","content":"[]"}"#,
        r#"{"spec":1,"format":"inline-ast","content":"secret","con\u0074ent":"[]"}"#,
        r#"{"spec":1,"format":"inline-ast","content":"[]","future":true}"#,
        r#"{"spec":1,"format":"inline-ast","content":[]}"#,
        r#"{"spec":1,"format":"inline-ast","content":"\uD800"}"#,
        r#"{"spec":1,"format":"future","content":"secret"}"#,
        r#"{"spec":2,"format":"inline-ast","content":"[]"}"#,
        r#"{"spec":1,"format":"inline-ast"}"#,
        r#"[1,"inline-ast","[]"]"#,
    ] {
        let raw = format!(
            r#"{{"Type":"NodeDocument","Spec":"7","Children":[],"DocumentTitle":{envelope}}}"#
        );
        assert!(
            !parse_source(&raw)
                .unwrap_err()
                .to_string()
                .contains("secret")
        );
    }
    for field in [
        r#""Spec":"6""#,
        r#""DocumentTitle":null"#,
        r#""documentTitle":null"#,
        r#""DocumentT\u0069tle":null"#,
        r#""Type":"NodeParagraph""#,
        r#""Children":[]"#,
    ] {
        let raw = doc("[]")
            .to_string()
            .replacen('{', &format!("{{{field},"), 1);
        assert!(parse_source(&raw).is_err());
    }
    let mut root = doc("[]");
    root["Spec"] = json!("6");
    reject(root);
    let mut root = doc("[]");
    root["Type"] = json!("NodeParagraph");
    reject(root);
    let mut root = doc("[]");
    root["Children"] = json!([doc("[]")]);
    reject(root);
    let mut root = doc("[]");
    root["documenttitle"] = root
        .as_object_mut()
        .unwrap()
        .remove("DocumentTitle")
        .unwrap();
    reject(root);
}

#[test]
fn invalid_inline_source_never_reinterpreted_as_plain_text() {
    for content in [
        "null",
        "{}",
        "[] []",
        "[null]",
        r#"[{"Type":"NodeParagraph"}]"#,
        r#"[{"Type":"NodeText","Type":"NodeText"}]"#,
        r#"[{"Type":"NodeText","Data":"\u0000"}]"#,
        r#"[{"Type":"NodeText","Data":"\uD800"}]"#,
        r#"[{"Type":"NodeText","Data":null}]"#,
        r#"[{"Type":"NodeText","Properties":{"id":"x"}}]"#,
        r#"[{"Type":"NodeText","Properties":{"name":"x","n\u0061me":"y"}}]"#,
        r#"[{"Type":"NodeText","Properties":{"style":false}}]"#,
        r#"[{"Type":"NodeText","ID":"unexpected"}]"#,
        r#"[{"Type":"NodeText","unexpected":"x"}]"#,
        r#"[{"Type":"NodeText","Children":[{"Type":"NodeText"}]}]"#,
        r#"[{"Type":"NodeTextMark","TextMarkType":"strong unknown"}]"#,
        r#"[{"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":"20261025000000-target1","TextMarkBlockRefSubtype":"x"}]"#,
        r#"[{"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":"20261025000000-TARGET1","TextMarkBlockRefSubtype":"s"}]"#,
        r#"[{"Type":"NodeBackslash"}]"#,
        r#"[{"Type":"NodeInlineHTML"}]"#,
        r#"[{"Type":"NodeHTMLEntity","HtmlEntityTokens":"!"}]"#,
        r#"[{"Type":"NodeText","CodeMarkerLen":"2"}]"#,
    ] {
        reject(doc(content));
    }
}

#[test]
fn size_and_node_limits_apply_to_the_complete_source() {
    let mut content = format!("[]{}", " ".repeat((1 << 20) - 2));
    assert!(parse_source(&doc(&content).to_string()).is_ok());
    content.push(' ');
    reject(doc(&content));
    let raw = doc("[]").to_string().replace(
        r#""spec":1"#,
        &format!(r#""spec":{}1"#, " ".repeat(6 << 20)),
    );
    assert!(parse_source(&raw).is_err());
    let mut nodes = vec![json!({"Type":"NodeBackslash","Children":[{"Type":"NodeText"}]}); 4096];
    assert!(parse_source(&doc(&serde_json::to_string(&nodes).unwrap()).to_string()).is_ok());
    nodes.push(json!({"Type":"NodeBr"}));
    reject(doc(&serde_json::to_string(&nodes).unwrap()));
}

#[test]
fn store_keeps_authoritative_source_through_body_edits_restore_and_workspace_export() {
    use obobsang::{Draft, Store, blocks::Edit};
    let mut root = doc(
        r#"[ { "Type":"NodeTextMark", "TextMarkType":"strong", "TextMarkTextContent":"A &amp; B" } ]"#,
    );
    root["Children"] = json!([{"Type":"NodeParagraph","ID":"20261025000001-body001","Children":[{"Type":"NodeText","Data":"body"}]}]);
    root["Properties"]["custom-sy-title-empty"] = json!("true");
    let raw = format!("\u{feff}{root}");
    let mut store = Store::open(":memory:").unwrap();
    let id = store.import(1, vec![raw.clone()]).unwrap()[0];
    assert_eq!(store.get(id).unwrap().title, "A & B");
    assert!(
        store
            .save(
                id,
                1,
                Draft {
                    title: "replace".into(),
                    body: "body".into()
                }
            )
            .is_err()
    );
    assert!(store.history(id).unwrap().is_empty());
    store
        .edit(
            id,
            1,
            vec![Edit::Text {
                path: vec![0, 0],
                text: "changed".into(),
            }],
        )
        .unwrap();
    let changed = store.document(id, 2).unwrap();
    assert_eq!(changed["DocumentTitle"], root["DocumentTitle"]);
    assert_eq!(changed["Properties"]["title"], "A &amp; B");
    assert!(changed["Properties"].get("custom-sy-title-empty").is_none());
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("export");
    store.export_current(1, &dest).unwrap();
    let mut copy = Store::open(":memory:").unwrap();
    let report = copy.import_workspace(&dest).unwrap();
    let other = copy.list(Some(report.books[0]), false, "", 0).unwrap()[0].id;
    assert_eq!(copy.get(other).unwrap().body, "changed");
    assert_eq!(
        copy.document(other, 1).unwrap()["DocumentTitle"],
        root["DocumentTitle"]
    );
    store.restore(id, 2, 1).unwrap();
    assert_eq!(store.get(id).unwrap().body, "body");
    assert_eq!(
        store.document(id, 3).unwrap()["DocumentTitle"],
        root["DocumentTitle"]
    );
    assert_eq!(store.original(id).unwrap(), raw);
}

#[test]
fn only_body_nodes_can_use_null_for_children() {
    let mut root = doc("[]");
    root["Children"] = Value::Null;
    reject(root.clone());
    root.as_object_mut().unwrap().remove("Children");
    reject(root);
    reject(doc(
        r#"[{"Type":"NodeText","Data":"title","Children":null}]"#,
    ));
    reject(doc(
        r#"[{"Type":"NodeBackslash","Children":[{"Type":"NodeText","Children":null}]}]"#,
    ));

    let mut root = doc("[]");
    root["Children"] = json!([{"Type":"NodeParagraph","Children":null}]);
    let raw = root
        .to_string()
        .replace(r#""Children":null"#, r#""Children":null,"Children":[]"#);
    assert!(parse_source(&raw).is_err());
    root["Children"][0]["DocumentTitle"] = root["DocumentTitle"].clone();
    reject(root);
}

#[test]
fn title_edit_and_reopen_preserve_legacy_null_body_children() {
    use obobsang::{Store, title_edit::TitleEdit};
    for rich in [false, true] {
        let mut root = doc(
            r#"[{"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"before"}]"#,
        );
        if !rich {
            root.as_object_mut().unwrap().remove("DocumentTitle");
            root["Spec"] = json!("2");
            root["Properties"]["title"] = json!("before");
        }
        root["Children"] = json!([
            {"Type":"NodeParagraph","ID":"20261025000001-body001","Children":null},
            {"Type":"NodeParagraph","ID":"20261025000002-body002","Children":[{"Type":"NodeText","Data":"body","Children":null}]}
        ]);
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("notes.db");
        let mut store = Store::open(&db).unwrap();
        let raw = root.to_string();
        let id = store.import(1, vec![raw.clone()]).unwrap()[0];
        let before = store.get(id).unwrap();
        assert_eq!(store.title_parts(id, 1).unwrap()[0].text, "before");
        let rev = store
            .edit_title(
                id,
                1,
                vec![TitleEdit {
                    index: Some(0),
                    text: "A & B".into(),
                    styles: vec!["em".into()],
                }],
            )
            .unwrap();
        drop(store);
        let store = Store::open(&db).unwrap();
        let updated = store.document(id, rev).unwrap();
        assert_eq!(updated["Children"], root["Children"]);
        assert_eq!(store.get(id).unwrap().body, before.body);
        assert_eq!(store.original(id).unwrap(), raw);
        assert_eq!(store.title_parts(id, rev).unwrap()[0].text, "A & B");
        let title = read(&updated).unwrap().unwrap();
        assert_eq!(title.text, "A & B");
        assert_eq!(title.nodes[0]["TextMarkType"], "em");
        assert_eq!(parse_source(&updated.to_string()).unwrap().unwrap(), title);
    }
}
