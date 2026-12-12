use obobsang::{
    Draft, Error, Store,
    blocks::Edit,
    math_edit::{MathEdit, apply},
};
use serde_json::{Value, json};

fn edit(value: Value) -> Edit {
    serde_json::from_value(json!({"kind":"math","edit":value})).unwrap()
}

fn note() -> (Store, i64) {
    let store = Store::open(":memory:").unwrap();
    let id = store
        .create(
            1,
            Draft {
                title: "公式".into(),
                body: "前😀x<y后".into(),
            },
        )
        .unwrap();
    store.document(id, 1).unwrap();
    (store, id)
}

#[test]
fn block_and_inline_sources_roundtrip_with_distinct_escape_rules() {
    let (db, id) = note();
    let source = r#"x<y & z>"a" + \text{'&lt;'}"#;
    let encoded = r#"x&lt;y &amp; z&gt;&quot;a&quot; + \text{'&amp;lt;'}"#;
    let revision = db
        .edit(
            id,
            1,
            vec![
                edit(json!({"kind":"append","index":0,"source":source})),
                edit(json!({"kind":"create","index":1,"source":format!("{source}\r\nx\ry")})),
            ],
        )
        .unwrap();
    let root = db.document(id, revision).unwrap();
    let mark = &root["Children"][0]["Children"][1];
    assert_eq!(
        *mark,
        json!({"Type":"NodeTextMark","TextMarkType":"inline-math","TextMarkInlineMathContent":encoded})
    );
    let display = &root["Children"][1];
    let nodes = &display["Children"];
    assert_eq!(display["Type"], "NodeMathBlock");
    assert_eq!(nodes[0], json!({"Type":"NodeMathBlockOpenMarker"}));
    assert_eq!(nodes[1]["Type"], "NodeMathBlockContent");
    assert_eq!(nodes[1]["Data"], format!("{source}\nx\ny"));
    assert_eq!(nodes[2], json!({"Type":"NodeMathBlockCloseMarker"}));
    assert_eq!(display["ID"], display["Properties"]["id"]);
    assert_eq!(display["ID"].as_str().unwrap().len(), 22);
    assert!(nodes[1].get("ID").is_none());
    assert!(nodes[1].get("Properties").is_none());
    let next = db
        .edit(
            id,
            revision,
            vec![
                edit(json!({"kind":"replace","path":[0,1],"source":"a&b"})),
                edit(json!({"kind":"replace","path":[1,1],"source":"x<y\n& z"})),
            ],
        )
        .unwrap();
    let updated = db.document(id, next).unwrap();
    assert_eq!(
        updated["Children"][0]["Children"][1]["TextMarkInlineMathContent"],
        "a&amp;b"
    );
    assert_eq!(updated["Children"][1]["ID"], display["ID"]);
    assert!(updated["Children"][1]["Children"][1].get("ID").is_none());
    assert_eq!(updated["Children"][1]["Children"][1]["Data"], "x<y\n& z");
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("export");
    db.export_current(1, &path).unwrap();
    let mut imported = Store::open(":memory:").unwrap();
    let book = imported.import_workspace(&path).unwrap().books[0];
    let other = imported.tree(book).unwrap()[0].id;
    assert_eq!(imported.document(other, 1).unwrap(), updated);
    let restored = db.restore(id, next, revision).unwrap();
    assert_eq!(db.document(id, restored).unwrap(), root);
}

#[test]
fn selection_offsets_are_utf16_and_invalid_edits_roll_back() {
    let (db, id) = note();
    let before = db.document(id, 1).unwrap();
    for bad in [
        json!({"kind":"convert","path":[0,0],"start":2,"end":6}),
        json!({"kind":"convert","path":[0,0],"start":1,"end":2}),
        json!({"kind":"convert","path":[0,0],"start":1,"end":8}),
        json!({"kind":"convert","path":[0,0],"start":1,"end":1}),
        json!({"kind":"replace","path":[0,0],"source":"not math"}),
        json!({"kind":"replace","path":[],"source":"x"}),
        json!({"kind":"replace","path":vec![0;65],"source":"x"}),
        json!({"kind":"append","index":0,"source":"x\ny"}),
        json!({"kind":"append","index":0,"source":"x\ry"}),
        json!({"kind":"append","index":1,"source":"x"}),
        json!({"kind":"create","index":2,"source":"x"}),
        json!({"kind":"create","index":0,"source":" \t\n"}),
        json!({"kind":"create","index":0,"source":"x\0y"}),
        json!({"kind":"create","index":0,"source":"π".repeat(16385)}),
    ] {
        assert!(
            db.edit(
                id,
                1,
                vec![
                    edit(json!({"kind":"append","index":0,"source":"valid"})),
                    edit(bad)
                ]
            )
            .is_err()
        );
        assert_eq!(db.document(id, 1).unwrap(), before);
    }
    let convert = || edit(json!({"kind":"convert","path":[0,0],"start":3,"end":6}));
    let revision = db.edit(id, 1, vec![convert()]).unwrap();
    let root = db.document(id, revision).unwrap();
    let children = &root["Children"][0]["Children"];
    assert_eq!(children[0]["Data"], "前😀");
    assert_eq!(children[1]["TextMarkInlineMathContent"], "x&lt;y");
    assert!(children[1].get("Data").is_none());
    assert_eq!(children[2]["Data"], "后");
    assert!(matches!(
        db.edit(id, 1, vec![convert()]),
        Err(Error::Conflict)
    ));
}

#[test]
fn nested_edits_preserve_unknown_fields_and_legacy_content_id() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    let mut root = json!({"Type":"NodeDocument","Children":[
    {"Type":"NodeHeading","ID":"heading","Properties":{"id":"heading","custom-head":"a"}},
    {"Type":"NodeBlockquote","ID":"quote","Children":[
        {"Type":"NodeParagraph","Children":[
            {"Type":"NodeTextMark","TextMarkType":"strong inline-math","TextMarkInlineMathContent":"old",
             "Properties":{"style":"color:red"},"future":true}]},
        {"Type":"NodeMathBlock","ID":"block","Children":[
            {"Type":"NodeMathBlockOpenMarker"},{"Type":"NodeMathBlockContent","Data":"old","future":1,"ID":"content","Properties":{"id":"content","custom-test":"keep"}},
            {"Type":"NodeMathBlockCloseMarker"}]}
    ]}]});
    let now = "20251122123456";
    for op in [
        MathEdit::Append {
            index: 0,
            source: "a".repeat(32768),
        },
        MathEdit::Replace {
            path: vec![1, 0, 0],
            source: "a<b".into(),
        },
        MathEdit::Replace {
            path: vec![1, 1, 1],
            source: "a<b".into(),
        },
    ] {
        apply(&db, &mut root, op, now).unwrap();
    }
    assert_eq!(root["Children"][0]["Properties"]["custom-head"], "a");
    let quote = &root["Children"][1];
    assert_eq!(quote["Properties"]["updated"], now);
    let leaf = &quote["Children"][0]["Children"][0];
    assert_eq!(leaf["TextMarkType"], "strong inline-math");
    assert_eq!(leaf["Properties"]["style"], "color:red");
    assert_eq!(leaf["TextMarkInlineMathContent"], "a&lt;b");
    assert_eq!(leaf["future"], true);
    assert_eq!(
        quote["Children"][1]["Children"][1],
        json!({"Type":"NodeMathBlockContent","Data":"a<b","future":1,"ID":"content","Properties":{"id":"content","custom-test":"keep","updated":now}})
    );
}

#[test]
fn rich_projections_and_ambiguous_sources_are_protected() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    for parent in [
        json!({"Type":"NodeTableCell","TableCellRich":{"content":"$a$"},"Children":[
              {"Type":"NodeTextMark","TextMarkType":"inline-math","TextMarkInlineMathContent":"a"}]}),
        json!({"Type":"NodeParagraph","Children":[
              {"Type":"NodeTextMark","TextMarkType":"inline-math inline-math","TextMarkInlineMathContent":"a"}]}),
        json!({"Type":"NodeParagraph","Children":[
              {"Type":"NodeTextMark","TextMarkType":"inline-math block-ref","TextMarkInlineMathContent":"a"}]}),
        json!({"Type":"NodeMathBlock","Children":[{"Type":"NodeMathBlockOpenMarker"},
              {"Type":"NodeMathBlockContent","Data":"one"},{"Type":"NodeMathBlockContent","Data":"two"},
              {"Type":"NodeMathBlockCloseMarker"}]}),
    ] {
        let index = usize::from(parent["Type"] == "NodeMathBlock");
        let mut root = json!({"Type":"NodeDocument","Children":[parent]});
        let before = root.clone();
        assert!(
            apply(
                &db,
                &mut root,
                MathEdit::Replace {
                    path: vec![0, index],
                    source: "x".into()
                },
                "now"
            )
            .is_err()
        );
        assert_eq!(root, before);
    }
}

#[test]
fn convert_uses_webview_newlines_and_protects_styled_spans() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    let original = json!({"Type":"NodeDocument","Children":[
        {"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"a\r\nx&y 后"}]}]});
    let mut root = original.clone();
    let selection = || MathEdit::Convert {
        path: vec![0, 0],
        start: 2,
        end: 5,
    };
    apply(&db, &mut root, selection(), "now").unwrap();
    let parts = &root["Children"][0]["Children"];
    assert_eq!(parts[0]["Data"], "a\r\n");
    assert_eq!(parts[1]["TextMarkInlineMathContent"], "x&amp;y");
    assert_eq!(parts[2]["Data"], " 后");
    let mut styled = original;
    styled["Children"][0]["Children"]
        .as_array_mut()
        .unwrap()
        .push(json!({"Type":"NodeKramdownSpanIAL","Data":"{: style=\"color:red\"}"}));
    let before = styled.clone();
    assert!(apply(&db, &mut styled, selection(), "now").is_err());
    assert_eq!(styled, before);
}
