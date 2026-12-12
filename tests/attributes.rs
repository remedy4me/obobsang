use obobsang::{Error, Store, attributes::AttributePatch};
use serde_json::json;

fn sample() -> (Store, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let raw=json!({"ID":"doc","Type":"NodeDocument","Spec":"2","Properties":{
        "id":"doc","title":"原文","custom-dailynote-20240229":"20240229","bookmark":"保留",
        "custom-state":"A&amp;B","custom-sy-title-empty":"false"},
        "Children":[{"ID":"list","Type":"NodeList","Children":[
            {"ID":"nested","Type":"NodeParagraph","Properties":{"id":"nested","alias":"旧名","custom-avs":"abc"},
             "FutureField":{"source":true},"Children":[{"Type":"NodeText","Data":"内文"}]}
        ]}]}).to_string();
    let id = db.import(1, vec![raw]).unwrap()[0];
    (db, id)
}
fn patch(block: &str, name: &str, value: Option<&str>) -> AttributePatch {
    AttributePatch {
        block: block.into(),
        values: [(name.into(), value.map(str::to_owned))].into(),
    }
}
#[test]
fn document_and_nested_edits_preserve_source_ids_and_history() {
    let (db, id) = sample();
    let attrs = db.attributes(id, 1).unwrap();
    assert_eq!(attrs.len(), 3);
    assert_eq!(attrs[2].preview, "内文");
    assert_eq!(attrs[0].values["custom-state"], "A&B");
    assert!(!attrs[2].values.contains_key("custom-avs"));
    let original = db.document(id, 1).unwrap();
    let body = db.get(id).unwrap().body;
    let value = "第一段 & <标记> \"引号\"\n{第二段} _esc_newline_";
    let mut nested = patch("nested", "memo", Some(value));
    nested
        .values
        .insert("alias".into(), Some("a, b, a, ,c".into()));
    nested
        .values
        .insert("custom-project".into(), Some("甲".into()));
    db.save_attributes(id, 1, vec![patch("doc", "name", Some("新命名")), nested])
        .unwrap();
    assert_eq!(db.get(id).unwrap().body, body);
    let root = db.document(id, 2).unwrap();
    assert_eq!(root["Properties"]["custom-dailynote-20240229"], "20240229");
    assert_eq!(root["Properties"]["bookmark"], "保留");
    let node = &root["Children"][0]["Children"][0];
    assert_eq!(node["ID"], "nested");
    assert_eq!(node["Properties"]["custom-avs"], "abc");
    assert_eq!(node["Properties"]["alias"], "a,b,c");
    assert_eq!(
        node["Properties"]["memo"],
        "第一段 &amp; &lt;标记&gt; &quot;引号&quot;_esc_newline_&#123;第二段&#125; &#95;esc_newline_"
    );
    assert_eq!(node["FutureField"]["source"], true);
    let mut reopened = Store::open(":memory:").unwrap();
    let other = reopened.import(1, vec![root.to_string()]).unwrap()[0];
    let attrs = reopened.attributes(other, 1).unwrap();
    assert_eq!(attrs[2].values["memo"], value);
    assert_eq!(attrs[2].values["custom-project"], "甲");
    assert_eq!(attrs[0].values["name"], "新命名");
    db.save_attributes(id, 2, vec![patch("nested", "custom-project", None)])
        .unwrap();
    assert!(
        !db.attributes(id, 3).unwrap()[2]
            .values
            .contains_key("custom-project")
    );
    db.restore(id, 3, 1).unwrap();
    assert_eq!(db.document(id, 4).unwrap(), original);
}

#[test]
fn protected_invalid_and_missing_targets_are_atomic() {
    let (db, id) = sample();
    let before = db.document(id, 1).unwrap();
    for key in [
        "id",
        "title",
        "updated",
        "bookmark",
        "custom-avs",
        "custom-sy-readonly",
        "custom-dailynote-20240229",
        "custom-riff-decks",
        "custom-1",
        "custom-a b",
        "custom-",
        "custom-A",
    ] {
        assert!(
            db.save_attributes(
                id,
                1,
                vec![
                    patch("doc", "alias", Some("valid")),
                    patch("nested", key, Some("blocked"))
                ]
            )
            .is_err()
        );
    }
    for bad in [
        patch("missing", "memo", Some("ok")),
        patch("nested", "alias", Some("\0")),
        patch("doc", "memo", None),
    ] {
        assert!(
            db.save_attributes(id, 1, vec![patch("doc", "alias", Some("a")), bad])
                .is_err()
        );
    }
    assert_eq!(db.document(id, 1).unwrap(), before);
    assert!(db.history(id).unwrap().is_empty());
    db.save_attributes(id, 1, vec![patch("doc", "name", Some("first"))])
        .unwrap();
    assert!(matches!(
        db.save_attributes(id, 1, vec![patch("doc", "name", Some("second"))]),
        Err(Error::Conflict)
    ));
    assert_eq!(db.attributes(id, 2).unwrap()[0].values["name"], "first");
}
