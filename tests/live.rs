use obobsang::{Error, Store, blocks::Edit, live::Line};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/live.sy");
fn open(raw: &str) -> (Store, i64) {
    let mut store = Store::open(":memory:").unwrap();
    let id = store.import(1, vec![raw.into()]).unwrap()[0];
    (store, id)
}
fn line(path: Vec<usize>, parts: Value) -> Line {
    serde_json::from_value(json!({"path":path,"parts":parts})).unwrap()
}
fn text(path: &[usize], value: &str) -> Edit {
    Edit::Text {
        path: path.into(),
        text: value.into(),
    }
}
fn intro(value: &str) -> Line {
    line(
        vec![0],
        json!([
            ["NodeText", null, value],
            ["NodeTextMark", "strong", "样式"]
        ]),
    )
}

#[test]
fn text_and_marks_use_visible_offsets_and_return_the_committed_body() {
    let (db, id) = open(FIXTURE);
    let result = db
        .edit_live(
            id,
            1,
            vec![
                text(&[0, 0], "草稿🌱"),
                text(&[0, 1], "A & B"),
                Edit::FormatRange {
                    parent: vec![0],
                    first: 0,
                    start: 2,
                    last: 1,
                    end: 3,
                    style: "em".into(),
                },
            ],
            vec![line(
                vec![0],
                json!([
                    ["NodeText", null, "草稿"],
                    ["NodeTextMark", "em", "🌱"],
                    ["NodeTextMark", "strong em", "A &"],
                    ["NodeTextMark", "strong", " B"]
                ]),
            )],
        )
        .unwrap();
    assert_eq!(result.ids, vec![Some("20261218000001-live001".into())]);
    assert_eq!(result.body, db.get(id).unwrap().body);
    assert_eq!(result.revision, 2);
    assert_eq!(
        db.document(id, 2).unwrap()["Children"][0]["Children"][2]["TextMarkTextContent"],
        "A &amp;"
    );
    assert_eq!(db.original(id).unwrap(), FIXTURE);
    assert_eq!(db.history(id).unwrap().len(), 1);
    let restored = db.restore(id, 2, 1).unwrap();
    assert_eq!(
        db.document(id, restored).unwrap(),
        serde_json::from_str::<Value>(FIXTURE).unwrap()
    );
}

#[test]
fn wrong_prediction_stale_window_and_trash_cannot_overwrite_drafts() {
    let (db, id) = open(FIXTURE);
    let before = db.document(id, 1).unwrap();
    for wrong in [
        intro("显示与保存不一致"),
        line(vec![0],json!([["NodeText",null,"草稿"]])),
        line(vec![0],json!([["NodeText",null,"草稿"],["NodeTextMark","em","样式"]])),
        serde_json::from_value(json!({"id":"other","path":[0],"parts":[["NodeText",null,"草稿"],["NodeTextMark","strong","样式"]]})).unwrap()
    ]{
        assert!(db.edit_live(id,1,vec![text(&[0,0],"草稿")],vec![wrong]).is_err());
        assert_eq!(db.document(id,1).unwrap(),before);
        assert!(db.history(id).unwrap().is_empty());
    }
    let edit = |revision| {
        db.edit_live(
            id,
            revision,
            vec![text(&[0, 0], "提交")],
            vec![intro("提交")],
        )
    };
    let version = edit(1).unwrap().revision;
    assert!(matches!(edit(1), Err(Error::Conflict)));
    db.trash(id, version, true).unwrap();
    assert!(matches!(edit(version), Err(Error::Conflict)));
}

#[test]
fn references_math_and_opaque_attributes_survive_text_insertion() {
    let (db, id) = open(FIXTURE);
    let old = db.document(id, 1).unwrap();
    for bad in [
        text(&[1, 0], "覆盖引用"),
        text(&[1, 1], "覆盖公式"),
        Edit::Delete { index: 1 },
    ] {
        assert!(db.edit_live(id, 1, vec![bad], vec![intro("首段")]).is_err());
    }
    let result = db
        .edit_live(
            id,
            1,
            vec![Edit::InsertInline {
                parent: vec![1],
                index: 1,
                text: "中文".into(),
            }],
            vec![line(
                vec![1],
                json!([
                    ["NodeTextMark", "block-ref", null],
                    ["NodeText", null, "中文"],
                    ["NodeTextMark", "inline-math", null]
                ]),
            )],
        )
        .unwrap();
    let updated = db.document(id, result.revision).unwrap();
    let parts = &updated["Children"][1]["Children"];
    assert_eq!(parts[0], old["Children"][1]["Children"][0]);
    assert_eq!(parts[2], old["Children"][1]["Children"][1]);
    assert_eq!(parts[1]["Data"], "中文");
}

#[test]
fn paired_ial_and_nested_split_keep_markers_and_generated_ids() {
    let mut source: Value = serde_json::from_str(FIXTURE).unwrap();
    let nodes = &mut source["Children"][0]["Children"];
    nodes[1]["Properties"] = json!({"memo":"keep"});
    nodes
        .as_array_mut()
        .unwrap()
        .push(json!({"Type":"NodeKramdownSpanIAL","Data":r#"{: memo="keep"}"#}));
    let (db, id) = open(&source.to_string());
    assert!(
        db.edit_live(
            id,
            1,
            vec![Edit::InsertInline {
                parent: vec![0],
                index: 2,
                text: "断开".into()
            }],
            vec![line(vec![2], json!([["NodeText", null, "第三段"]]))]
        )
        .is_err()
    );
    let saved = db
        .edit_live(
            id,
            1,
            vec![
                Edit::SplitNested {
                    path: vec![3, 1, 0],
                    offset: 1,
                },
                text(&[3, 2, 0], "新段"),
            ],
            vec![
                line(vec![3, 1], json!([["NodeText", null, "引"]])),
                line(vec![3, 2], json!([["NodeText", null, "新段"]])),
            ],
        )
        .unwrap();
    let root = db.document(id, saved.revision).unwrap();
    assert_eq!(saved.ids[1].as_ref().unwrap().len(), 22);
    assert_eq!(
        root["Children"][3]["Children"][2]["ID"],
        json!(saved.ids[1])
    );
    assert_eq!(
        root["Children"][3]["Children"][0],
        source["Children"][3]["Children"][0]
    );
    assert_eq!(root["Children"][0], source["Children"][0]);
}

#[test]
fn removing_a_referenced_paragraph_rolls_back_the_entire_insert_and_join() {
    let mut source: Value = serde_json::from_str(FIXTURE).unwrap();
    let ref_node = &mut source["Children"][1]["Children"][0];
    ref_node["TextMarkBlockRefID"] = json!("20261218000002-live002");
    let (db, id) = open(&source.to_string());
    let result = db.edit_live(
        id,
        1,
        vec![text(&[0, 0], "合并"), Edit::JoinPrevious { index: 1 }],
        vec![line(
            vec![0],
            json!([
                ["NodeText", null, "合并"],
                ["NodeTextMark", "strong", "样式"],
                ["NodeTextMark", "block-ref", null],
                ["NodeTextMark", "inline-math", null]
            ]),
        )],
    );
    assert!(matches!(result,Err(Error::Invalid(message)) if message.contains("引用")));
    assert_eq!(db.document(id, 1).unwrap(), source);
    assert!(db.history(id).unwrap().is_empty());
}
