use obobsang::{Draft, Error, Store, blocks::Edit};
use serde_json::{Value, json};

fn doc(id: &str, children: Vec<Value>) -> String {
    json!({"ID":id,"Type":"NodeDocument","Spec":"2","Properties":{"title":format!("文档 {id}")},"Children":children}).to_string()
}
fn p(id: &str, children: Vec<Value>) -> Value {
    json!({"Type":"NodeParagraph","ID":id,"Children":children})
}
fn text(value: &str) -> Value {
    json!({"Type":"NodeText","Data":value})
}
fn link(target: &str) -> Value {
    json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefSubtype":"d","TextMarkBlockRefID":target,"TextMarkTextContent":"旧锚文本"})
}
fn labels(db: &Store, origin: i64) -> Vec<String> {
    let result = db.dynamic_anchors(origin, 1).unwrap();
    assert!(!result.truncated);
    result.items.into_iter().map(|e| e.text).collect()
}

#[test]
fn reading_dynamic_labels_tracks_target_without_writing_source() {
    let mut db = Store::open(":memory:").unwrap();
    let mut fixed = link("b");
    fixed["TextMarkBlockRefSubtype"] = json!("s");
    let origin = doc("a", vec![p("a1", vec![link("b"), fixed, link("b1")])]);
    let target = doc("b", vec![p("b1", vec![text("正文")])]);
    let ids = db.import(1, vec![origin.clone(), target]).unwrap();
    let (source, target) = (ids[0], ids[1]);
    let before = db.document(source, 1).unwrap();
    let anchors = db.dynamic_anchors(source, 1).unwrap();
    assert_eq!(anchors.items.len(), 2);
    assert_eq!(anchors.items[0].path, [0, 0]);
    assert_eq!(anchors.items[1].path, [0, 2]);
    assert_eq!(anchors.items[1].target, "b1");
    assert_eq!(labels(&db, source), ["文档 b", "正文"]);
    db.save(
        target,
        1,
        Draft {
            title: "新标题".into(),
            body: "正文".into(),
        },
    )
    .unwrap();
    db.edit(
        target,
        2,
        vec![Edit::Text {
            path: vec![0, 0],
            text: "当前内容".into(),
        }],
    )
    .unwrap();
    assert_eq!(labels(&db, source), ["新标题", "当前内容"]);
    db.trash(target, 3, true).unwrap();
    assert_eq!(labels(&db, source), ["b", "b1"]);
    db.trash(target, 4, false).unwrap();
    assert_eq!(labels(&db, source), ["新标题", "当前内容"]);
    db.edit(target, 5, vec![Edit::Delete { index: 0 }]).unwrap();
    assert_eq!(labels(&db, source), ["新标题", "b1"]);
    assert_eq!(db.document(source, 1).unwrap(), before);
    assert_eq!(db.original(source).unwrap(), origin);
    assert!(db.history(source).unwrap().is_empty());
    assert!(matches!(
        db.dynamic_anchors(source, 2),
        Err(Error::Conflict)
    ));
}

#[test]
fn cycle_edges_use_local_text_and_external_edges_use_expanded_labels() {
    let mut db = Store::open(":memory:").unwrap();
    let source = doc(
        "root",
        vec![
            p("a", vec![text("A "), link("b")]),
            p("b", vec![text("B "), link("a")]),
            p("c", vec![link("a"), link("b")]),
            p("self", vec![text("我 "), link("self")]),
            p("empty", vec![link("empty")]),
            p("last", vec![link("self"), link("empty")]),
        ],
    );
    let id = db.import(1, vec![source]).unwrap()[0];
    assert_eq!(
        labels(&db, id),
        ["B", "A", "A B", "B A", "我", "empty", "我 我", "empty"]
    );
}

#[test]
fn names_override_text_containers_use_first_leaf_and_static_marks_do_not_expand() {
    let mut db = Store::open(":memory:").unwrap();
    let mut named = p("named", vec![text("正文"), link("missing")]);
    named["Properties"] = json!({"name":"A &amp; B"});
    let mut fixed = link("missing");
    fixed["TextMarkBlockRefSubtype"] = json!("s");
    let source = doc(
        "a",
        vec![p("a1", vec![link("named"), link("group"), link("static")])],
    );
    let dest = doc(
        "b",
        vec![
            json!({"Type":"NodeBlockquote","ID":"group","Children":[named,p("second",vec![text("第二段")])]}),
            p("static", vec![fixed]),
        ],
    );
    let id = db.import(1, vec![source, dest]).unwrap()[0];
    assert_eq!(labels(&db, id), ["A & B", "正文missing", "旧锚文本"]);
}

#[test]
fn every_hop_resolves_in_its_own_notebook_and_workspace() {
    let mut db = Store::open(":memory:").unwrap();
    let other = db.add_book("other").unwrap();
    db.import(1, vec![doc("early", vec![p("dup", vec![text("early")])])])
        .unwrap();
    db.import(
        other,
        vec![doc(
            "target",
            vec![
                p("dup", vec![text("same book")]),
                p("middle", vec![link("dup")]),
            ],
        )],
    )
    .unwrap();
    let source = doc(
        "source",
        vec![
            p("a", vec![link("dup"), link("middle")]),
            p("dup", vec![text("same note")]),
        ],
    );
    let id = db.import(1, vec![source]).unwrap()[0];
    assert_eq!(labels(&db, id), ["same note", "same book"]);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(".siyuan");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("conf.json"), r#"{"name":"separate"}"#).unwrap();
    std::fs::write(
        root.path().join("external.sy"),
        doc(
            "external",
            vec![p("external-a", vec![link("dup"), link("middle")])],
        ),
    )
    .unwrap();
    let book = db.import_workspace(root.path()).unwrap().books[0];
    assert_eq!(labels(&db, db.tree(book).unwrap()[0].id), ["dup", "middle"]);
}

#[test]
fn limits_work_for_multibyte_and_many_occurrences_on_read_only_connection() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("db.sqlite");
    let mut db = Store::open(&path).unwrap();
    let ids = db
        .import(
            1,
            vec![
                doc("a", vec![p("source", vec![link("short"); 300])]),
                doc("b", vec![p("source2", vec![link("long"); 300])]),
                doc(
                    "target",
                    vec![
                        p("long", vec![text(&"🌱".repeat(530))]),
                        p("short", vec![text("x")]),
                    ],
                ),
            ],
        )
        .unwrap();
    drop(db);
    let db = Store::read_only(&path).unwrap();
    let simple = db.dynamic_anchors(ids[0], 1).unwrap();
    assert_eq!(simple.items.len(), 256);
    assert!(simple.truncated);
    let large = db.dynamic_anchors(ids[1], 1).unwrap();
    assert!(large.truncated);
    assert_eq!(large.items[0].text, format!("{}...", "🌱".repeat(512)));
    assert!(large.items.len() < 256);
    assert!(serde_json::to_vec(&large).unwrap().len() <= 65536);
}
