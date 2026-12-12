use obobsang::{Draft, Error, Store, title_edit::TitleEdit};
use serde_json::{Value, json};

fn doc() -> Value {
    json!({"Type":"NodeDocument","Spec":"2","ID":"20261025000000-title01",
    "Properties":{"title":"A &amp; B","custom-field":"untouched"},
    "Children":[{"Type":"NodeParagraph","ID":"20261025000000-body001","Children":[{"Type":"NodeText","Data":"body"}]}]})
}

fn rich(content: &str) -> Value {
    let mut root = doc();
    root["Spec"] = json!("7");
    root["DocumentTitle"] = json!({"spec":1,"format":"inline-ast","content":content});
    root
}

fn edit(index: usize, text: &str, styles: &[&str]) -> TitleEdit {
    TitleEdit {
        index: Some(index),
        text: text.into(),
        styles: styles.iter().map(|s| s.to_string()).collect(),
    }
}

fn nodes(root: &Value) -> Vec<Value> {
    serde_json::from_str(root["DocumentTitle"]["content"].as_str().unwrap()).unwrap()
}

#[test]
fn plain_title_to_marks_and_back_with_literal_entities() {
    let mut store = Store::open(":memory:").unwrap();
    let raw = format!("\u{feff}{}", doc());
    let id = store.import(1, vec![raw.clone()]).unwrap()[0];
    assert_eq!(
        serde_json::to_value(store.title_parts(id, 1).unwrap()).unwrap(),
        json!([{"index":0,"text":"A & B","styles":[],"editable":true}])
    );
    let literal = "A &amp; <测试> \"B\" /";
    let append: TitleEdit = serde_json::from_value(json!({"text":"🌏","styles":[]})).unwrap();
    assert_eq!(
        store
            .edit_title(id, 1, vec![edit(0, literal, &["strong", "em"]), append])
            .unwrap(),
        2
    );
    let root = store.document(id, 2).unwrap();
    assert_eq!(root["Spec"], "7");
    assert_eq!(root["Properties"]["custom-field"], "untouched");
    assert_eq!(root["Children"], doc()["Children"]);
    assert_eq!(
        root["Properties"]["title"],
        "A &amp;amp; &lt;测试&gt; &quot;B&quot; /🌏"
    );
    assert_eq!(
        nodes(&root),
        vec![
            json!({"Type":"NodeTextMark","TextMarkType":"strong em","TextMarkTextContent":"A &amp;amp; &lt;测试&gt; &quot;B&quot; /"}),
            json!({"Type":"NodeText","Data":"🌏"})
        ]
    );
    assert_eq!(store.get(id).unwrap().title, format!("{literal}🌏"));
    assert_eq!(store.title_parts(id, 2).unwrap()[0].text, literal);
    assert_eq!(store.list(None, false, "测试>", 0).unwrap().len(), 1);
    store
        .edit_title(id, 2, vec![edit(0, literal, &[])])
        .unwrap();
    let plain = store.document(id, 3).unwrap();
    assert_eq!(plain["Spec"], "7");
    assert!(plain.get("DocumentTitle").is_none());
    assert_eq!(
        store.title_parts(id, 3).unwrap()[0].text,
        format!("{literal}🌏")
    );
    store.edit_title(id, 3, vec![edit(0, "", &[])]).unwrap();
    assert_eq!(
        store.document(id, 4).unwrap()["Properties"]["custom-sy-title-empty"],
        "true"
    );
    assert_eq!(store.title_parts(id, 4).unwrap()[0].text, "");
    store
        .edit_title(id, 4, vec![edit(0, "again", &["code"])])
        .unwrap();
    assert!(
        store.document(id, 5).unwrap()["Properties"]
            .get("custom-sy-title-empty")
            .is_none()
    );
    store.restore(id, 5, 2).unwrap();
    assert_eq!(store.document(id, 6).unwrap(), root);
    store.restore(id, 6, 1).unwrap();
    assert_eq!(store.document(id, 7).unwrap(), doc());
    assert_eq!(store.original(id).unwrap(), raw);
}

#[test]
fn immutable_segments_survive_deletion_and_in_place_edits() {
    let mut store = Store::open(":memory:").unwrap();
    let formula = r#"{ "Type" : "NodeTextMark", "TextMarkType":"inline-math","TextMarkInlineMathContent":"x&lt;y" }"#;
    let reference = r#"{"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":"20261025000000-target1","TextMarkBlockRefSubtype":"d","TextMarkTextContent":"target"}"#;
    let memo = r#"{"Type":"NodeTextMark","TextMarkType":"inline-memo","TextMarkTextContent":"visible","TextMarkInlineMemoContent":"private"}"#;
    let odd = r#"{"Type":"NodeTextMark","TextMarkType":"strong","TextMarkAHref":"unused","TextMarkTextContent":"hidden metadata"}"#;
    let content = format!(
        r#"[{{"Type":"NodeText","Data":"remove"}},{formula},{reference},{memo},{odd},{{"Type":"NodeText","Data":"edit","Properties":{{"custom-attr":"keep"}}}}]"#
    );
    let mut target = doc();
    target["ID"] = json!("20261025000000-target1");
    target["Children"] = json!([]);
    let ids = store
        .import(1, vec![rich(&content).to_string(), target.to_string()])
        .unwrap();
    let id = ids[0];
    let parts = store.title_parts(id, 1).unwrap();
    assert!(parts[0].editable && parts[5].editable);
    assert_eq!(parts[1].text, "x<y");
    assert_eq!(parts[2].text, "target");
    assert_eq!(parts[3].text, "visible");
    for locked in &parts[1..=4] {
        assert!(!locked.editable);
        assert!(
            store
                .edit_title(
                    id,
                    1,
                    vec![edit(0, "bad", &[]), edit(locked.index, "", &[])]
                )
                .is_err()
        );
    }
    assert!(store.history(id).unwrap().is_empty());
    store
        .edit_title(
            id,
            1,
            vec![edit(0, "", &[]), edit(5, "<&>", &["u", "s", "mark"])],
        )
        .unwrap();
    let root = store.document(id, 2).unwrap();
    let current = root["DocumentTitle"]["content"].as_str().unwrap();
    for original in [formula, reference, memo, odd] {
        assert!(current.contains(original));
    }
    assert_eq!(nodes(&root)[4]["Properties"]["custom-attr"], "keep");
    assert_eq!(nodes(&root)[4]["TextMarkTextContent"], "&lt;&amp;&gt;");
    assert_eq!(store.links(id).unwrap()[0].id, ids[1]);
    store.edit_title(id, 2, vec![edit(4, "<&>", &[])]).unwrap();
    let restored = nodes(&store.document(id, 3).unwrap());
    assert_eq!(
        restored[4],
        json!({"Type":"NodeText","Data":"<&>","Properties":{"custom-attr":"keep"}})
    );
    assert_eq!(store.get(id).unwrap().body, "body");
}

#[test]
fn rejects_unsafe_requests_without_generating_history() {
    let mut store = Store::open(":memory:").unwrap();
    let id = store.import(1, vec![doc().to_string()]).unwrap()[0];
    for edits in [
        vec![],
        vec![edit(0, "x", &["em"]), edit(0, "y", &[])],
        vec![edit(1, "x", &[])],
        vec![edit(0, "x", &["strong", "strong"])],
        vec![edit(0, "x", &["block-ref"])],
        vec![edit(0, "x", &["strong em"])],
        vec![edit(0, "x\ny", &[])],
        vec![edit(0, "x\0", &[])],
        vec![edit(0, &"x".repeat(4097), &[])],
        vec![TitleEdit {
            index: None,
            text: "x".repeat(4096),
            styles: vec![],
        }],
    ] {
        assert!(store.edit_title(id, 1, edits).is_err());
        assert_eq!(store.document(id, 1).unwrap(), doc());
    }
    assert!(store.history(id).unwrap().is_empty());
    store.trash(id, 1, true).unwrap();
    assert!(matches!(
        store.edit_title(id, 2, vec![edit(0, "x", &[])]),
        Err(Error::Conflict)
    ));
    assert!(store.title_parts(id, 2).is_err());
    let native = store
        .create(
            1,
            Draft {
                title: "".into(),
                body: "body".into(),
            },
        )
        .unwrap();
    assert!(store.title_parts(native, 1).is_err());
    assert!(
        store
            .edit_title(native, 1, vec![edit(0, "x", &[])])
            .is_err()
    );
    assert!(!store.get(native).unwrap().structured);
    store.document(native, 1).unwrap();
    assert_eq!(store.title_parts(native, 1).unwrap()[0].text, "");
}

#[test]
fn a_stale_writer_cannot_overwrite_another_window() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("notes.db");
    let mut a = Store::open(&path).unwrap();
    let id = a.import(1, vec![doc().to_string()]).unwrap()[0];
    let mut b = Store::open(&path).unwrap();
    b.title_parts(id, 1).unwrap();
    a.edit_title(id, 1, vec![edit(0, "saved", &["mark"])])
        .unwrap();
    assert!(matches!(b.title_parts(id, 1), Err(Error::Conflict)));
    assert!(matches!(
        b.edit_title(id, 1, vec![edit(0, "stale", &[])]),
        Err(Error::Conflict)
    ));
    assert_eq!(b.get(id).unwrap().title, "saved");
    assert_eq!(a.history(id).unwrap().len(), 1);
}
