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

#[test]
fn embedded_title_references_share_search_graph_and_dynamic_updates() {
    let mut db = Store::open(":memory:").unwrap();
    let target_id = "20261025000000-target1";
    let source_id = "20261025000000-source1";
    let mut heading = json!([text("新版项目 & "), link(target_id)]);
    let mut root = json!({
        "ID":source_id,"Spec":"7","Type":"NodeDocument","Properties":{"title":"stale"},
        "DocumentTitle":{"spec":1,"format":"inline-ast","content":heading.to_string()},
        "Children":[p("p",vec![text("普通正文")])]
    });
    let raw = root.to_string();
    let ids = db
        .import(
            1,
            vec![
                raw.clone(),
                doc(target_id, vec![p("b", vec![text("目标")])]),
            ],
        )
        .unwrap();
    let (from, to) = (ids[0], ids[1]);
    let links = db.links(to).unwrap();
    assert_eq!(links.len(), 1);
    assert!(links[0].incoming);
    assert_eq!(links[0].id, from);
    assert_eq!(db.graph(from).unwrap().neighbors[0].id, to);
    assert_eq!(db.list(None, false, "新版项目", 0).unwrap()[0].id, from);
    assert!(db.list(None, false, "stale", 0).unwrap().is_empty());
    let api = db.api("/api/attr/getBlockAttrs", &json!({"id":source_id}));
    assert_eq!(api["data"]["title"], "新版项目 & 旧锚文本");
    let resolved = db.dynamic_anchors(from, 1).unwrap();
    assert!(resolved.items[0].title);
    assert_eq!(resolved.items[0].path, [1]);
    db.save(
        to,
        1,
        Draft {
            title: "目标 &amp; <A>".into(),
            body: "目标".into(),
        },
    )
    .unwrap();
    assert_eq!(labels(&db, from), ["目标 &amp; <A>"]);
    db.edit(
        from,
        1,
        vec![Edit::Text {
            path: vec![0, 0],
            text: "正文变更".into(),
        }],
    )
    .unwrap();
    assert_eq!(
        db.dynamic_anchors(from, 2).unwrap().items[0].text,
        "目标 &amp; <A>"
    );
    db.restore(from, 2, 1).unwrap();
    assert_eq!(db.links(to).unwrap().len(), 1);
    assert_eq!(db.original(from).unwrap(), raw);
    heading[1]["TextMarkBlockRefSubtype"] = json!("s");
    root["DocumentTitle"]["content"] = json!(heading.to_string());
    root["ID"] = json!("20261025000000-source2");
    root["Children"] = json!([p("p2", vec![link(target_id)])]);
    let other = db.import(1, vec![root.to_string()]).unwrap()[0];
    let anchors = db.dynamic_anchors(other, 1).unwrap();
    assert_eq!(anchors.items.len(), 1);
    assert!(!anchors.items[0].title);
    assert_eq!(anchors.items[0].path, [0, 0]);
}
