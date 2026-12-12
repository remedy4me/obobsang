use obobsang::{Draft, Store};
use serde_json::{Value, json};

const ROUTE: &str = "/api/block/getBlockDefIDsByRefText";
fn id(n: u32) -> String {
    format!("20261025110000-{n:07}")
}
fn doc(n: u32, title: &str, nodes: Vec<Value>) -> String {
    json!({"Type":"NodeDocument","Spec":"2","ID":id(n),"Properties":{"title":title},"Children":nodes}).to_string()
}
fn para(n: u32, nodes: Vec<Value>) -> Value {
    json!({"Type":"NodeParagraph","ID":id(n),"Children":nodes})
}
fn link(n: u32, anchor: &str) -> Value {
    json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefSubtype":"s",
       "TextMarkBlockRefID":id(n),"TextMarkTextContent":anchor})
}
fn check(db: &Store, anchor: &str, expected: &[u32]) {
    let result = db.api(ROUTE, &json!({"anchor":anchor}));
    let defs: Vec<_> = expected
        .iter()
        .map(|n| json!({"refID":id(*n),"defIDs":[]}))
        .collect();
    assert_eq!(
        result,
        json!({"code":0,"msg":"","data":{"refDefs":defs}}),
        "{anchor}"
    );
}

#[test]
fn read_only_query_unions_titles_names_exact_aliases_and_saved_anchors_in_descending_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("labels.sqlite");
    let mut db = Store::open(&path).unwrap();
    let mut named = para(11, vec![]);
    named["Properties"] = json!({"name":"A &amp; B","alias":"comma,Math%_\\,A &amp; B"});
    let mut aliased = para(12, vec![]);
    aliased["Properties"] = json!({"alias":"first,Math%_\\,last"});
    let mut marked = link(21, "Math%_\\");
    marked["TextMarkType"] = json!("strong block-ref");
    let records = db
        .import(
            1,
            vec![
                doc(10, "Math%_\\", vec![named, aliased]),
                doc(20, "Other", vec![para(21, vec![])]),
                doc(
                    30,
                    "Source",
                    vec![
                        para(
                            31,
                            vec![
                                marked,
                                link(21, "ignored"),
                                link(10, "Math%_\\"),
                                link(22, "Math%_\\"),
                            ],
                        ),
                        para(32, vec![link(21, "A &amp; B"), link(12, "Math%_\\")]),
                        para(33, vec![json!({"Type":"NodeText","Data":"Math%_\\"})]),
                    ],
                ),
            ],
        )
        .unwrap();
    drop(db);
    let db = Store::read_only(path).unwrap();
    check(&db, "math%_\\", &[21, 12, 11, 10]);
    check(&db, "A & B", &[11]);
    check(&db, "A &amp; B", &[21]);
    check(&db, "last", &[12]);
    for term in [
        "Math",
        "%",
        "_",
        "MathXX\\",
        "Math%_\\ ",
        "las",
        "ignored",
        "missing",
        "",
    ] {
        check(&db, term, &[]);
    }
    assert_eq!(db.get(records[2]).unwrap().revision, 1);
    assert!(db.history(records[2]).unwrap().is_empty());
}

#[test]
fn dynamic_references_keep_the_stored_label_and_exclude_trashed_sources_and_targets() {
    let mut db = Store::open(":memory:").unwrap();
    let mut dynamic = link(10, "存档锚文本");
    dynamic["TextMarkBlockRefSubtype"] = json!("d");
    let notes = db
        .import(
            1,
            vec![
                doc(
                    10,
                    "原始标题",
                    vec![json!({"Type":"NodeTable","ID":id(11),"Children":[
            {"Type":"NodeTableRow","ID":id(12),"Properties":{"name":"非块"}}]})],
                ),
                doc(
                    20,
                    "来源",
                    vec![para(
                        21,
                        vec![dynamic, link(12, "非块"), link(99, "缺失目标")],
                    )],
                ),
            ],
        )
        .unwrap();
    check(&db, "非块", &[]);
    check(&db, "缺失目标", &[]);
    db.save(
        notes[0],
        1,
        Draft {
            title: "新标题".into(),
            body: "".into(),
        },
    )
    .unwrap();
    check(&db, "存档锚文本", &[10]);
    check(&db, "新标题", &[10]);
    check(&db, "原始标题", &[]);
    db.trash(notes[1], 1, true).unwrap();
    check(&db, "存档锚文本", &[]);
    db.trash(notes[1], 2, false).unwrap();
    check(&db, "存档锚文本", &[10]);
    db.trash(notes[0], 2, true).unwrap();
    check(&db, "存档锚文本", &[]);
    check(&db, "新标题", &[]);
}

#[test]
fn rich_title_uses_its_projection_and_contributes_nested_reference_labels() {
    let mut db = Store::open(":memory:").unwrap();
    let title = json!([{"Type":"NodeText","Data":"计划 "},link(1,"链接")]);
    let rich = json!({"Type":"NodeDocument","Spec":"7","ID":id(2),"Properties":{"title":"过期缓存"},
        "DocumentTitle":{"spec":1,"format":"inline-ast","content":title.to_string()},"Children":[]});
    db.import(1, vec![doc(1, "目标", vec![]), rich.to_string()])
        .unwrap();
    check(&db, "链接", &[1]);
    check(&db, "计划 链接", &[2]);
    check(&db, "过期缓存", &[]);
}

#[test]
fn title_limit_does_not_hide_other_matches_and_invalid_requests_fail() {
    let mut db = Store::open(":memory:").unwrap();
    let mut docs: Vec<_> = (1..=34).map(|n| doc(n, "Topic", vec![])).collect();
    let mut named = para(110, vec![]);
    named["Properties"] = json!({"name":"Topic"});
    docs.push(doc(100, "outer", vec![named]));
    db.import(1, docs).unwrap();
    check(
        &db,
        "topic",
        &std::iter::once(110)
            .chain((1..=32).rev())
            .collect::<Vec<_>>(),
    );
    for body in [
        json!({}),
        json!({"anchor":null}),
        json!({"anchor":false}),
        json!({"anchor":["Topic"]}),
    ] {
        let response = db.api(ROUTE, &body);
        assert_eq!(response["code"], -1);
        assert!(response["data"].is_null());
    }
}
